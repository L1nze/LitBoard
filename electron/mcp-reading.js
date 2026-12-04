/* """按附件哈希合并已索引的全文命中，按消息预算分页返回可回读的位置和正文。""" */
'use strict';

const { fitsResponse, fittingEnd, resultLimit, offsetOf } = require('./mcp-budget.js');

const snippetGroups = 24;
const snippetsPerGroup = 3;
const pageChars = 3500;
const cutMarker = '…[截断]';

/** 解析短英文整词与显式匹配模式。 */
function effectiveMode(query, mode = 'auto') {
  if (mode === 'auto') return /^[a-z]{1,2}$/i.test(query) ? 'word' : 'substring';
  if (mode === 'word' || mode === 'substring') return mode;
  throw new Error('matchMode must be auto, word or substring');
}

/** 取当前挂载自己的哈希与主附件身份。 */
function attachmentInfo(paper) {
  if (!paper || paper.deletedAt) return null;
  const primary = paper.attachments.find(item => item.kind === 'pdf') || paper.attachments.find(item => item.kind === 'epub');
  return new Map(paper.attachments.map(attachment => {
    const hash = [attachment.fingerprint, attachment.cloudHash].find(value => /^[a-f0-9]{64}$/i.test(value));
    return [attachment.id, { fingerprint: hash ? hash.toLowerCase() : '', primary: attachment === primary }];
  }));
}

/** 按标识的字符顺序打破并列。 */
function compareId(a, b) {
  return a < b ? -1 : a > b ? 1 : 0;
}

/** 优先命中页多的挂载，再按标识排序。 */
function compareHits(a, b) {
  return b.count - a.count || compareId(a.paperId, b.paperId) || compareId(a.attachmentId, b.attachmentId);
}

/** 聚合同内容的可见挂载并选定代表。 */
function groupHits(db, hits) {
  const papers = new Map(), groups = new Map(), primary = new Set();
  let matchedAttachments = 0;
  for (const hit of hits) {
    if (!papers.has(hit.paperId)) papers.set(hit.paperId, attachmentInfo(db.getPaper(hit.paperId)));
    const attachments = papers.get(hit.paperId);
    if (!attachments) continue;
    const attachment = attachments.get(hit.attachmentId), fingerprint = attachment?.fingerprint || '';
    if (attachment?.primary) primary.add(hit);
    const key = fingerprint || JSON.stringify([hit.paperId, hit.attachmentId]);
    if (!groups.has(key)) groups.set(key, { fingerprint, members: [], positions: 0 });
    const group = groups.get(key);
    group.members.push(hit);
    group.positions += hit.pages.length;
    matchedAttachments++;
  }
  const ranked = [...groups.values()];
  const representativeOrder = (a, b) => Number(primary.has(b)) - Number(primary.has(a)) || compareHits(a, b);
  for (const group of ranked) group.members.sort(representativeOrder);
  ranked.sort((a, b) => compareHits(a.members[0], b.members[0]));
  return { ranked, matchedAttachments };
}

/** 截取连续的挂载与页码，外部页码从一开始。 */
function locationWindow(group, start, length) {
  const locations = [];
  let end = start + length;
  for (const member of group.members) {
    if (start < member.pages.length) {
      const pages = member.pages.slice(Math.max(0, start), end).map(index => index + 1);
      locations.push({ paperId: member.paperId, attachmentId: member.attachmentId, pages });
    }
    start -= member.pages.length;
    end -= member.pages.length;
    if (end <= 0) break;
  }
  return locations;
}

/** 标明代表项片段未完整返回的原因。 */
function snippetStatus(hit, snippets, enabled, budgeted) {
  if (!enabled) return 'group_limit';
  if (!budgeted) return 'response_budget';
  if (snippets.length < Math.min(snippetsPerGroup, hit.snippets.length)) return 'position_window';
  if (snippets.length < Math.min(snippetsPerGroup, hit.count)) return 'unavailable';
  return hit.count > snippetsPerGroup ? 'per_hit_limit' : 'complete';
}

/** 保持代表页码、片段和回读地址一致。 */
function projectHit(group, offset, start, length, enabled, budgeted) {
  const rep = group.members[0];
  const locations = locationWindow(group, start, length);
  const pages = start < rep.pages.length ? locations[0].pages : [];
  const snippets = enabled && budgeted ? rep.snippets.slice(0, snippetsPerGroup)
    .filter(item => pages.includes(item.page + 1)).map(item => ({ page: item.page + 1, text: item.text })) : [];
  const status = snippetStatus(rep, snippets, enabled, budgeted);
  return { paperId: rep.paperId, attachmentId: rep.attachmentId, pages, count: rep.count, snippets,
    truncated: !!rep.truncated || status !== 'complete' || length < group.positions, snippetStatus: status,
    fingerprint: group.fingerprint, paperIds: [...new Set(locations.map(item => item.paperId))], locations,
    locationCount: group.members.length, positionCount: group.positions, offset };
}

/** 递增探测组大小，超预算的首组保留位置前缀。 */
function fitGroup(render, length, allowSplit) {
  let high = Math.min(length, 128);
  for (;;) {
    const value = render(high, true);
    if (!fitsResponse(value)) break;
    if (high === length) return value;
    high = Math.min(length, high * 2);
  }
  if (!allowSplit) return null;
  const budgeted = fitsResponse(render(1, true));
  let low = 1, best = null;
  while (low <= high) {
    const size = Math.floor((low + high) / 2);
    const value = render(size, budgeted);
    if (fitsResponse(value)) { best = value; low = size + 1; }
    else high = size - 1;
  }
  if (!best) throw new Error('Query or identifiers exceed the MCP response byte budget');
  return best;
}

/** 依完整响应预算分页，超大单组另续位置。 */
function searchPage(base, ranked, limit) {
  let result = base;
  for (let i = base.offset; i < Math.min(base.offset + limit, ranked.length); i++) {
    const group = ranked[i], start = i === base.offset ? base.positionOffset : 0;
    const remaining = group.positions - start;
    const render = (length, budgeted) => {
      const hit = projectHit(group, i, start, length, i - base.offset < snippetGroups, budgeted);
      const nextPositionOffset = length < remaining ? start + length : null;
      const nextOffset = nextPositionOffset !== null ? i : i + 1 < ranked.length ? i + 1 : null;
      return { ...result, nextOffset, nextPositionOffset, hits: [...result.hits, hit] };
    };
    const candidate = fitGroup(render, remaining, !result.hits.length);
    if (!candidate) break;
    result = candidate;
    if (result.nextPositionOffset !== null) break;
  }
  return result;
}

/** 检索、去重后只为请求窗口的代表项取片段。 */
async function searchFulltext(db, args = {}) {
  const query = String(args.query || '').trim(), matchMode = effectiveMode(query, args.matchMode);
  const offset = offsetOf(args.offset), positionOffset = offsetOf(args.positionOffset), limit = resultLimit(args);
  const base = { query, matchMode, coverage: db.pdfTextCoverage(), total: 0, matchedAttachments: 0,
    truncated: false, totalIsExact: true, offset, positionOffset, nextOffset: null, nextPositionOffset: null, hits: [] };
  if (!fitsResponse(base)) throw new Error('Query exceeds the MCP response byte budget');
  if (!query) return base;
  const { hits, truncated } = await db.pdfTextSearch(query, { matchMode, deferSnippets: true });
  const { ranked, matchedAttachments } = groupHits(db, hits);
  Object.assign(base, { total: ranked.length, matchedAttachments, truncated: !!truncated, totalIsExact: !truncated });
  if (positionOffset && positionOffset >= (ranked[offset]?.positions || 0)) throw new Error('positionOffset outside the selected hit');
  const reps = ranked.slice(offset, offset + Math.min(limit, snippetGroups)).map(group => group.members[0]);
  if (reps.length) await db.pdfTextSnippets(query, reps, { matchMode });
  return searchPage(base, ranked, limit);
}

/** 读取参数中空附件明确指向旧版空键索引。 */
function readRequest(paperId, paper, args) {
  const primary = paper?.attachments.find(item => item.kind === 'pdf' || item.kind === 'epub');
  const attachmentId = String(args.attachmentId ?? primary?.id ?? '').trim();
  const fromPage = Math.max(1, offsetOf(args.fromPage)), fromChar = offsetOf(args.fromChar);
  const end = args.toPage == null ? fromPage + (fromChar ? 0 : 4) : offsetOf(args.toPage);
  const toPage = Math.max(fromPage, Math.min(fromPage + 19, end));
  return { paperId, attachmentId, fromPage, toPage, indexed: false, pages: [], next: null };
}

/** 计算不含截断标记的 UTF-16 续读偏移。 */
function pageWindow(page, length) {
  let end = length;
  const partial = page.charOffset + end < page.charTotal;
  if (partial && /[\uD800-\uDBFF]/.test(page.text[end - 1]) && /[\uDC00-\uDFFF]/.test(page.text[end])) end--;
  const text = page.text.slice(0, end) + (partial ? cutMarker : '');
  return { ...page, text, nextFromChar: partial ? page.charOffset + end : null };
}

/** 生成可直接传回阅读工具的首次未读位置。 */
function nextRead(text, page) {
  const fromPage = page.nextFromChar === null ? page.page + 1 : page.page;
  if (fromPage > text.total) return null;
  return { paperId: text.paperId, attachmentId: text.attachmentId, fromPage, fromChar: page.nextFromChar ?? 0 };
}

/** 将连续页装入消息，停在首个未读字符。 */
function readWindow(base, text) {
  let result = { ...base, indexed: true, total: text.total };
  if (!text.total) return { ...result, reason: 'empty_index' };
  for (const raw of text.pages) {
    const length = Math.min(pageChars, Math.max(0, raw.charTotal - raw.charOffset));
    const render = size => {
      const page = pageWindow(raw, size);
      return { ...result, pages: [...result.pages, page], next: nextRead(text, page) };
    };
    let candidate = render(length);
    if (!fitsResponse(candidate)) {
      const end = fittingEnd(raw.text.slice(0, length), 0, size => fitsResponse(render(size)));
      if (!end) {
        if (!result.pages.length) throw new Error('Identifiers exceed the MCP response byte budget');
        break;
      }
      candidate = render(end);
    }
    result = candidate;
    if (result.pages.at(-1).nextFromChar !== null) break;
  }
  return result;
}

/** 读取可见文献的指定附件与连续页窗口。 */
async function readPaperPages(db, args = {}) {
  const paperId = String(args.paperId || '').trim();
  if (!paperId) throw new Error('paperId is required');
  const found = db.getPaper(paperId), paper = found?.deletedAt ? null : found;
  const base = readRequest(paperId, paper, args);
  if (!fitsResponse({ ...base, reason: 'paper_not_found' })) throw new Error('Identifiers exceed the MCP response byte budget');
  if (!paper) return { ...base, reason: 'paper_not_found' };
  const primaryPdf = paper.attachments.find(item => item.kind === 'pdf');
  // 多取一个码元，识别 3500 边界上完整的代理对。
  const text = await db.pdfTextGetRange(paperId, base.attachmentId, base.fromPage, base.toPage, pageChars + 1,
    offsetOf(args.fromChar), { legacyFallback: primaryPdf?.id === base.attachmentId });
  if (!text) return { ...base, reason: 'not_indexed' };
  return readWindow(base, text);
}

module.exports = { searchFulltext, readPaperPages };

/* """检索可见文献并返回书目、附件与笔记，超长列表和详情字段可续取。""" */
'use strict';

const LitModel = require('../js/model.js');
const { fitsResponse, fittingEnd, offsetOf, resultLimit } = require('./mcp-budget.js');

/** 保留库内顺序并过滤回收站。 */
function activePapers(state) {
  return state.papers.filter(paper => !paper.deletedAt);
}

/** 投影列表所用的书目字段。 */
function paperSummary(paper) {
  return {
    id: paper.id, citekey: paper.key, title: paper.title, authors: paper.authors, year: paper.year,
    venue: paper.venue, doi: paper.doi, tags: paper.tags, attachmentCount: paper.attachments.length
  };
}

/** 单条摘要超预算时保留定位和检索线索。 */
function compactSummary(paper) {
  const shorten = text => text.slice(0, 240).replace(/[\uD800-\uDBFF]$/, '');
  return { ...paper, title: shorten(paper.title), citekey: shorten(paper.citekey), venue: shorten(paper.venue),
    doi: shorten(paper.doi), authors: paper.authors.slice(0, 4).map(shorten), tags: paper.tags.slice(0, 4).map(shorten),
    summaryTruncated: true };
}

/** 组合检索元数据、标签和年份。 */
function paperFilter(args) {
  const query = String(args.query || '').trim().toLowerCase();
  const tag = String(args.tag || '').trim().toLowerCase();
  return paper => {
    if (args.yearFrom != null && (paper.year == null || paper.year < args.yearFrom)) return false;
    if (args.yearTo != null && (paper.year == null || paper.year > args.yearTo)) return false;
    if (tag && !paper.tags.some(value => value.toLowerCase() === tag)) return false;
    return !query || [paper.title, paper.authors.join(' '), paper.venue, paper.doi, paper.key].join(' ').toLowerCase().includes(query);
  };
}

/** 返回当前预算可容纳的一页文献。 */
function searchPapers(db, args) {
  const matches = activePapers(db.loadState()).filter(paperFilter(args));
  const offset = Math.min(offsetOf(args.offset), matches.length);
  const result = { total: matches.length, offset, nextOffset: null, papers: [] };
  for (const paper of matches.slice(offset, offset + resultLimit(args))) {
    result.papers.push(paperSummary(paper));
    const end = offset + result.papers.length;
    result.nextOffset = end < matches.length ? end : null;
    if (fitsResponse(result)) continue;
    const oversized = result.papers.pop();
    if (!result.papers.length) result.papers.push(compactSummary(oversized));
    else result.nextOffset = end - 1;
    break;
  }
  return result;
}

/** 仅投影指定字段。 */
function selectFields(value, names) {
  return Object.fromEntries(names.map(name => [name, value[name]]));
}

/** 标出引文所缺的信息与采集预览。 */
function metadataIssues(paper) {
  const issues = [];
  if (!paper.authors.length) issues.push('missing_authors');
  if (!paper.abstract.trim()) issues.push('missing_abstract');
  const preview = LitModel.abstractPreviewStatus(paper);
  if (preview) issues.push(preview === 'known' ? 'abstract_preview' : 'possible_abstract_preview');
  return issues;
}

/** 整理详情，排除同步和渲染内部字段。 */
function paperDetail(paper, notes) {
  const detail = selectFields(paper, [
    'id', 'key', 'entryType', 'sourceType', 'originalType', 'bibtexFlavor', 'title', 'authors', 'creators', 'date', 'accessDate',
    'year', 'venue', 'volume', 'issue', 'pages', 'publisher', 'place', 'series', 'journalAbbreviation', 'issn',
    'isbn', 'edition', 'language', 'doi', 'url', 'abstract', 'citations', 'citationSource', 'citationUpdatedAt',
    'oaUrl', 'openalexId', 'bibtexExtra', 'folderIds', 'relatedIds', 'researchIds', 'tags', 'status', 'rating',
    'journalRank', 'addedAt', 'updatedAt', 'lastReadAt', 'pdfAnnotations'
  ]);
  detail.attachments = paper.attachments.map(att => selectFields(att, ['id', 'kind', 'fileName']));
  if (!notes.length && paper.notes) detail.notes = paper.notes;
  return { found: true, paper: detail, metadataIssues: metadataIssues(paper), notes };
}

/** 为超长详情保留能独立续读的字段名。 */
function boundedDetail(result) {
  if (fitsResponse(result)) return result;
  const fields = Object.entries(result.paper).filter(([key]) => key !== 'id')
    .map(([key, value]) => ({ key: 'paper.' + key, bytes: Buffer.byteLength(JSON.stringify(value) || '') }));
  fields.push({ key: 'notes', bytes: Buffer.byteLength(JSON.stringify(result.notes)) });
  result.deferredFields = [];
  for (const { key } of fields.sort((a, b) => b.bytes - a.bytes)) {
    result.deferredFields.push(key);
    if (key === 'notes') delete result.notes;
    else delete result.paper[key.slice(6)];
    if (fitsResponse(result)) break;
  }
  return result;
}

/** 按实际编码大小续取一个详情字段。 */
function fieldWindow(result, args) {
  const field = String(args.field);
  const key = field.startsWith('paper.') ? field.slice(6) : '';
  if (field !== 'notes' && !Object.hasOwn(result.paper, key)) throw new Error('Unknown detail field');
  const value = field === 'notes' ? result.notes : result.paper[key];
  const encoding = typeof value === 'string' ? 'text' : 'json';
  const text = encoding === 'text' ? value : JSON.stringify(value);
  const start = Math.min(offsetOf(args.fromChar), text.length);
  const window = end => ({ found: true, paperId: result.paper.id, field, encoding, fromChar: start,
    charTotal: text.length, nextFromChar: end < text.length ? end : null, text: text.slice(start, end) });
  return window(fittingEnd(text, start, end => fitsResponse(window(end))));
}

/** 按 ID 或引文键读取文献与关联笔记。 */
function getPaper(db, args) {
  const id = String(args.id || '').trim();
  const key = String(args.citekey || '').trim().toLowerCase();
  // 旧库可能有空引文键，回退至全库分配后的身份。
  const state = db.paperRecord(id, key) || db.loadState();
  const papers = activePapers(state);
  const paper = papers.find(p => p.id === id) || (key && papers.find(p => p.key.toLowerCase() === key));
  if (!paper) return { found: false };
  const notes = state.notes.filter(n => !n.deletedAt && n.paperId === paper.id)
    .map(note => selectFields(note, ['id', 'title', 'content', 'createdAt', 'updatedAt']));
  const detail = paperDetail(paper, notes);
  return args.field ? fieldWindow(detail, args) : boundedDetail(detail);
}

module.exports = { activePapers, searchPapers, getPaper };

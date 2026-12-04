/* """将 ID 或引文键解析为可见文献，按响应预算无损导出 BibTeX。""" */
'use strict';

const LitBib = require('../js/bibtex.js');
const { activePapers } = require('./mcp-catalog.js');
const { maxResponseBytes, fitsResponse, fittingEnd, offsetOf, resultLimit } = require('./mcp-budget.js');

/** 先匹配精确 ID，再匹配引文键。 */
function selectPapers(visible, ids) {
  if (ids === undefined) return { papers: visible, missing: [] };
  if (!Array.isArray(ids)) throw new TypeError('ids must be an array of paper IDs or citekeys');
  const byId = new Map(visible.map(p => [p.id, p]));
  const byKey = new Map();
  for (const p of visible) if (p.key && !byKey.has(p.key.toLowerCase())) byKey.set(p.key.toLowerCase(), p);
  const selected = new Set();
  const missing = new Map();
  ids.forEach((value, index) => {
    const token = String(value).trim();
    const paper = byId.get(token) || byKey.get(token.toLowerCase());
    if (paper) selected.add(paper.id);
    else if (!missing.has(token)) missing.set(token, { token, index });
  });
  return { papers: visible.filter(p => selected.has(p.id)), missing: [...missing.values()] };
}

/** 游标按条目和条目内字符递进。 */
function cursor(position, char, length) {
  const complete = position >= length;
  return { nextOffset: complete ? null : position, nextFromChar: char || null, complete };
}

/** 保留条目间隔与最后一个换行。 */
function entryText(papers, index) {
  return LitBib.paperToBibtex(papers[index]) + (index + 1 === papers.length ? '\n' : '\n\n');
}

/** 单条过长时只切正文并记录实际位置。 */
function appendEntry(page, text, position, start, length) {
  if (start > text.length) throw new RangeError('fromChar exceeds the BibTeX entry length');
  const make = end => ({ ...page, bibtex: page.bibtex + text.slice(start, end), count: page.count + Number(end === text.length),
    ...cursor(position + Number(end === text.length), end === text.length ? 0 : end, length) });
  if (text.length - start <= maxResponseBytes) {
    const whole = make(text.length);
    if (fitsResponse(whole)) return whole;
  }
  if (page.count) return null;
  const end = fittingEnd(text, start, at => fitsResponse(make(at)));
  return make(end);
}

/** 回报缺失标识，极长输入可由下标定位。 */
function appendMissing(page, item, position, length) {
  const next = { ...page, ...cursor(position + 1, 0, length) };
  const whole = { ...next, missing: [...page.missing, item.token] };
  if (fitsResponse(whole)) return whole;
  if (page.count || page.missing.length || page.missingIndices?.length) return null;
  return { ...next, missingIndices: [item.index] };
}

/** 分页导出，拼接各页即可还原序列。 */
function exportBibtex(db, args) {
  const { papers, missing } = selectPapers(activePapers(db.loadState()), args.ids);
  const length = papers.length + missing.length;
  const offset = Math.min(offsetOf(args.offset), length);
  const fromChar = offsetOf(args.fromChar);
  if (fromChar && offset >= papers.length) throw new RangeError('fromChar requires a BibTeX entry');
  let page = { total: papers.length, count: 0, offset, fromChar, missing: [], bibtex: '', ...cursor(offset, fromChar, length) };
  const end = Math.min(length, offset + (args.limit == null ? 100 : resultLimit(args)));
  for (let i = offset; i < end; i++) {
    const next = i < papers.length
      ? appendEntry(page, entryText(papers, i), i, i === offset ? fromChar : 0, length)
      : appendMissing(page, missing[i - papers.length], i, length);
    if (!next) break;
    page = next;
    if (page.nextFromChar != null) break;
  }
  return page;
}

module.exports = { exportBibtex };

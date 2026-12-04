'use strict';

/* """从 SQLite 分批核验全文候选，保留页码、截断标志，按所选附件生成片段。""" */

const { createMatcher, hasCjkPages } = require('./fulltext-match.js');
const pageLimit = 2000, snippetLimit = 24, snippetsPerHit = 3;
const batchRows = 16, batchChars = 1024 * 1024;
const livePaper = 'EXISTS (SELECT 1 FROM papers p WHERE p.id = paper_id AND p.deleted_at IS NULL)';

/** 在全文读写的同步批次之间让出消息循环。 */
function yieldToLoop() {
  return new Promise(resolve => setImmediate(resolve));
}

/** 识别旧表中的空附件身份及可用的中文标志。 */
function tableLayout(d, table) {
  const names = d.prepare('PRAGMA table_info(' + table + ')').all().map(row => row.name);
  return { attachment: names.includes('attachment_id') ? 'attachment_id' : "''", hasCjk: names.includes('has_cjk') };
}

/** 限定附件及只读连接可见的文献。 */
function filters(scope, layout) {
  return (scope.args.length ? ' AND ' + layout.attachment + ' = ?' : '') + (scope.readOnly ? ' AND ' + livePaper : '');
}

/** 按附件归组并去重页索引。 */
function recordPage(groups, row, page) {
  const paperId = row.paper_id, attachmentId = row.attachment_id || '';
  const key = JSON.stringify([paperId, attachmentId]);
  if (!groups.has(key)) groups.set(key, { paperId, attachmentId, pages: new Set() });
  groups.get(key).pages.add(page);
}

/** 汇总为旧接口的零基页命中形状。 */
function resultHits(groups, truncated) {
  return Array.from(groups.values(), hit => {
    const pages = [...hit.pages].sort((a, b) => a - b);
    return { paperId: hit.paperId, attachmentId: hit.attachmentId, pages, count: pages.length, snippets: [], truncated };
  });
}

/** 按页数及原文长度限制同步核验工作量。 */
function batchFull(batch, text) {
  batch.chars += text.length;
  if (++batch.rows < batchRows && batch.chars < batchChars) return false;
  batch.rows = batch.chars = 0;
  return true;
}

/** 用 FTS 取上限外一行，按 rowid 分批回读候选页。 */
async function searchFts(scope, matcher, groups) {
  const layout = tableLayout(scope.d, 'pdf_fts'), where = filters(scope, layout);
  const ids = scope.d.prepare('SELECT rowid FROM pdf_fts WHERE pdf_fts MATCH ?' + where + ' LIMIT ?')
    .all(matcher.match, ...scope.args, pageLimit + 1);
  const read = scope.d.prepare('SELECT paper_id, ' + layout.attachment + ' AS attachment_id, page, text ' +
    'FROM pdf_fts WHERE rowid = ?' + where);
  const batch = { rows: 0, chars: 0 };
  for (const { rowid } of ids.slice(0, pageLimit)) {
    const row = read.get(rowid, ...scope.args);
    if (row && matcher.find(row.text)) recordPage(groups, row, row.page);
    if (batchFull(batch, row?.text || '')) await yieldToLoop();
  }
  return ids.length > pageLimit;
}

/** 在单个附件中分批匹配短词或中文。 */
async function scanPages(row, pages, matcher, groups) {
  const batch = { rows: 0, chars: 0 };
  for (let page = 0; page < pages.length; page++) {
    const text = String(pages[page] || '');
    if (matcher.find(text)) recordPage(groups, row, page);
    if (batchFull(batch, text)) await yieldToLoop();
  }
}

/** 批量回填旧行，保留并发重建写好的标志。 */
function backfillFlags(d, update, flags) {
  if (!flags.length) return;
  let started = false;
  try {
    d.exec('BEGIN');
    started = true;
    for (const [rowid, flag] of flags) update.run(flag, rowid);
    d.exec('COMMIT');
  } catch (error) {
    if (started) try { d.exec('ROLLBACK'); } catch (rollbackError) { /* 已由 SQLite 回滚。 */ }
  }
}

/** 逐批扫描旧只读索引的原页，免解压附件。 */
async function scanRawIndex(scope, matcher, groups) {
  const layout = tableLayout(scope.d, 'pdf_fts');
  const scan = scope.d.prepare('SELECT rowid, paper_id, ' + layout.attachment + ' AS attachment_id, page, ' +
    'CASE WHEN 1' + filters(scope, layout) + ' THEN text END AS text FROM pdf_fts WHERE rowid > ? ORDER BY rowid LIMIT ?');
  let cursor = Number.MIN_SAFE_INTEGER;
  for (;;) {
    const rows = scan.all(...scope.args, cursor, batchRows);
    for (const row of rows) {
      if (matcher.find(row.text)) recordPage(groups, row, row.page);
      cursor = row.rowid;
    }
    if (rows.length < batchRows) return false;
    await yieldToLoop();
  }
}

/** 按 rowid 翻页扫描，兼容只读库缺少派生列。 */
async function searchScan(scope, matcher, groups) {
  const layout = tableLayout(scope.d, 'pdf_text');
  if (scope.readOnly && (!layout.hasCjk || !matcher.cjk)) return scanRawIndex(scope, matcher, groups);
  const cjkFilter = matcher.cjk && layout.hasCjk ? ' AND (has_cjk IS NULL OR has_cjk = 1)' : '';
  const scan = scope.d.prepare('SELECT rowid, paper_id, ' + layout.attachment + ' AS attachment_id, pages, ' +
    (layout.hasCjk ? 'has_cjk' : 'NULL AS has_cjk') + ' FROM pdf_text WHERE rowid > ?' + filters(scope, layout) +
    cjkFilter + ' ORDER BY rowid LIMIT ?');
  const update = !scope.readOnly && layout.hasCjk && scope.d.prepare('UPDATE pdf_text SET has_cjk = ? WHERE rowid = ? AND has_cjk IS NULL');
  let cursor = Number.MIN_SAFE_INTEGER;
  for (;;) {
    const rows = scan.all(cursor, ...scope.args, batchRows);
    const flags = [];
    for (const row of rows) {
      cursor = row.rowid;
      const pages = await scope.unpack(row.pages, true);
      if (update && row.has_cjk == null) flags.push([cursor, hasCjkPages(pages)]);
      await scanPages(row, pages, matcher, groups);
    }
    backfillFlags(scope.d, update, flags);
    if (rows.length < batchRows) return false;
    await yieldToLoop();
  }
}

/** 仅对代表命中给出的页生成片段。 */
async function fillSnippets(scope, matcher, hits) {
  if (!hits.length || !matcher) return hits;
  const layout = tableLayout(scope.d, 'pdf_text');
  const read = scope.d.prepare('SELECT pages FROM pdf_text WHERE paper_id = ? AND ' + layout.attachment + ' = ?' +
    (scope.readOnly ? ' AND ' + livePaper : ''));
  const batch = { rows: 0, chars: 0 };
  for (const hit of hits) {
    hit.snippets = [];
    const row = read.get(hit.paperId, hit.attachmentId || '');
    if (!row) continue;
    const pages = await scope.unpack(row.pages, true);
    for (const page of hit.pages) {
      const text = String(pages[page] || '');
      const snippet = matcher.find(text, true);
      if (snippet) hit.snippets.push({ page, text: snippet });
      if (batchFull(batch, text)) await yieldToLoop();
      if (hit.snippets.length >= snippetsPerHit) break;
    }
  }
  return hits;
}

/** 创建共用核验与片段预算的全文查询接口。 */
function createFulltextSearch(requireDb, readOnly, unpack) {
  /** 返回候选截断状态和附件命中。 */
  async function pdfTextSearch(query, options = {}) {
    const matcher = createMatcher(query, options.matchMode);
    if (!matcher) return { hits: [], truncated: false };
    const args = options.attachmentId ? [String(options.attachmentId)] : [];
    const scope = { d: requireDb(), readOnly, unpack, args }, groups = new Map();
    const truncated = await (matcher.match ? searchFts : searchScan)(scope, matcher, groups);
    const hits = resultHits(groups, truncated);
    if (!options.deferSnippets) await fillSnippets(scope, matcher, hits.slice(0, snippetLimit));
    return { hits, truncated };
  }
  /** 原地回填调用方所选附件的片段。 */
  function pdfTextSnippets(query, hits, options = {}) {
    return fillSnippets({ d: requireDb(), readOnly, unpack }, createMatcher(query, options.matchMode), hits);
  }
  /** 保持旧调用方的子串、附件过滤及数组返回。 */
  async function pdfTextQuery(query, attachmentId) {
    return (await pdfTextSearch(query, { attachmentId })).hits;
  }
  return { pdfTextSearch, pdfTextSnippets, pdfTextQuery };
}

module.exports = { createFulltextSearch, tableLayout, yieldToLoop };

/* """并行检索指定书目来源，按最终调研身份返回各路命中。""" */
'use strict';

const { selectSources, domesticSources } = require('../js/agentdiscovery.js');
const { fitsPaper, documentTypes, searchYears } = require('./research-paper-filter.js');
const { normalizeDoi } = require('../js/research.js');
const { ingestCandidates } = require('./research-ingest.js');
const { withSignal } = require('./net-throttle.js');
const { sourceBudgetMs } = require('./research-discovery-net.js');
const methods = {
  openalex: 'searchOpenAlex', crossref: 'searchCrossref', arxiv: 'searchArxiv',
  pubmed: 'searchPubmed', preprints: 'searchPreprints'
};
const interruptedMessages = {
  verification_required: '后续页面需要人工验证', timeout: '后续页面加载超时', upstream_error: '后续页面读取失败'
};

/** 校验主进程收到的检索范围。 */
function searchParams(input) {
  const query = String(input.query || '').trim().slice(0, 2000);
  if (!query) throw new Error('请输入论文检索词');
  const documentType = input.documentType ?? null;
  if (documentType !== null && !documentTypes.includes(documentType)) throw new Error('文献类型可选 journal、master、doctoral');
  return { query, ...searchYears(input), documentType, mode: input.mode === 'semantic' ? 'semantic' : 'keyword',
    allowInteraction: input.sources !== undefined, limit: Math.max(1, Math.min(20, Math.floor(Number(input.limit) || 10))) };
}

/** 统一限定单路的排队、请求和读取时间。 */
async function boundedSearch(run, parentSignal) {
  const deadline = AbortSignal.timeout(sourceBudgetMs);
  const signal = parentSignal ? AbortSignal.any([deadline, parentSignal]) : deadline;
  return withSignal(signal, () => run(signal));
}

/** 检索单个来源并标明实际扫描范围。 */
async function searchSource(net, source, params, parentSignal) {
  const domestic = domesticSources.includes(source);
  const result = domestic
    ? await withSignal(parentSignal, () => net.searchChinese(source, { ...params, signal: parentSignal }))
    : await boundedSearch(signal => net[methods[source]]({ ...params, signal }), parentSignal);
  if (!Array.isArray(result?.results)) throw new Error('上游检索响应缺少结果列表');
  const rows = result.results.filter(row => fitsPaper(row, params, domestic));
  let count = result.countIsExact !== false && Number.isFinite(result.count) ? result.count : null;
  let coverage = result.coverage;
  if (!domestic && params.documentType) {
    const exhausted = count !== null && result.results.length >= count;
    coverage = { pagesScanned: 1, recordsScanned: result.results.length, upstreamTotal: count, exhausted };
    count = exhausted ? rows.length : null;
  }
  const selected = rows.slice(0, params.limit).map(row => row.snippet
    ? { ...row, evidenceProviders: { ...row.evidenceProviders, snippet: source } } : row);
  const batch = { rows: selected, count };
  if (coverage) batch.coverage = coverage;
  if (domestic && Object.hasOwn(interruptedMessages, result.interrupted)) batch.interrupted = result.interrupted;
  return batch;
}

/** 将单路故障、局部扫描和零命中分开。 */
async function fetchRoute(net, source, params, signal) {
  try {
    const { interrupted, ...batch } = await searchSource(net, source, params, signal);
    if (interrupted) return { source, ok: false, status: interrupted, ...batch, error: interruptedMessages[interrupted] };
    const incomplete = batch.coverage?.exhausted === false || (batch.count === null && batch.coverage?.recordsScanned > 0);
    const status = batch.rows.length ? 'ok' : incomplete ? 'scan_limit' : 'empty';
    return { source, ok: true, status, ...batch };
  } catch (err) {
    if (signal) signal.throwIfAborted();
    const statuses = ['verification_required', 'closed', 'timeout', 'upstream_error'];
    const status = err?.name === 'TimeoutError' ? 'timeout' : statuses.includes(err?.code) ? err.code : 'upstream_error';
    const error = err?.name === 'TimeoutError' ? '该来源检索超时' : String(err?.message || err);
    return { source, ok: false, status, count: null, rows: [], error: error.slice(0, 400) };
  }
}

/** 按当前身份、归并前身份和 DOI 匹配正式收藏。 */
function isInLibrary(stored, library) {
  return library.has(stored.id) || (stored.previousIds || []).some(id => library.has(id)) ||
    !!(stored.doi && library.has('doi:' + normalizeDoi(stored.doi)));
}

/** 从批前状态、最终身份和正式库生成摘要行。 */
function summarizeHit(hit, stored, library) {
  const doi = normalizeDoi(hit.doi || stored.doi);
  return { id: hit.workId, doi, title: hit.title, year: hit.year, type: hit.type,
    sourceName: hit.sourceName, citedBy: hit.citedBy, existed: hit.existed,
    hasAbstract: !!stored.abstract, snippet: hit.snippet, pageUrl: hit.pageUrl, oaUrl: hit.oaUrl,
    inLibrary: isInLibrary(stored, library) };
}

/** 单次归并后按原有来源与排序回填结果。 */
function storeRoutes(db, fetched, library) {
  const hits = ingestCandidates(db, fetched.flatMap(route => route.rows));
  const ids = [...new Set(hits.filter(Boolean).map(hit => hit.workId))];
  const stored = db.getWorks(ids);
  const byId = new Map(stored.map(row => [row.id, row]));
  let offset = 0;
  const routes = fetched.map(({ rows, ...route }) => {
    const batch = hits.slice(offset, offset + rows.length).filter(Boolean);
    offset += rows.length;
    const works = batch.map(hit => summarizeHit(hit, byId.get(hit.workId), library));
    return { ...route, stored: works.length, works };
  });
  return { routes, stored };
}

/** 执行聚合检索并记录一次调研历史。 */
async function searchPapers(input, ctx, libraryIndex, afterStore, signal) {
  const params = searchParams(input);
  const sources = selectSources(input.sources, input.query);
  const fetched = await Promise.all(sources.map(source => fetchRoute(ctx.researchNet, source, params, signal)));
  const library = await libraryIndex();
  signal.throwIfAborted();
  const { routes, stored } = storeRoutes(ctx.researchDb, fetched, library);
  if (stored.length || routes.some(route => route.ok)) {
    const filters = { sources, mode: params.mode, yearFrom: params.yearFrom, yearTo: params.yearTo };
    if (params.documentType) filters.documentType = params.documentType;
    ctx.researchDb.recordSearch({ q: params.query, filters, count: stored.length });
  }
  if (stored.length) afterStore(stored, input.sources === undefined);
  return { routes, mode: params.mode };
}

module.exports = { searchPapers, searchSource, fetchRoute, boundedSearch, isInLibrary };

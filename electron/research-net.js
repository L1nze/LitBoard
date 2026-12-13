/* """组装主进程学术检索服务，共用节流队列，提供 Scopus 检索及 DOI 摘要回填。""" */
'use strict';

const { crossrefAbstract: parseCrossrefAbstract } = require('../js/research.js');
const { createThrottleQueue, classifyTestError, withSignal } = require('./net-throttle.js');
const { createIndexNet, createEndpointGate, fetchCrossrefMessage } = require('./research-indexes.js');
const { createDiscoveryNet } = require('./research-discovery-net.js');

/** 从 Elsevier 的嵌套摘要字段取第一段正文。 */
function abstractText(node) {
  if (typeof node === 'string') return node;
  if (!node || typeof node !== 'object') return '';
  if (typeof node._ === 'string') return node._;
  if (typeof node.$ === 'string') return node.$;
  for (const child of Object.values(node)) {
    const found = abstractText(child);
    if (found) return found;
  }
  return '';
}

/** 解码 Elsevier 返回的摘要文本。 */
function parseElsevierAbstract(payload) {
  const list = payload?.['abstracts-retrieval-response']?.item?.bibrecord?.head?.abstracts;
  if (!Array.isArray(list)) return '';
  return abstractText(list).replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&quot;/g, '"')
    .replace(/&#0?39;/g, "'").replace(/&amp;/g, '&').replace(/\s+/g, ' ').trim();
}

/** 构造 Scopus 的主题和闭区间发表年份查询。 */
function buildScopusQuery(input) {
  const req = input || {};
  const terms = String(req.query || '').trim().slice(0, 300).replace(/[()]/g, ' ').split(/\s+/).filter(Boolean)
    .map(term => '"' + term.replace(/"/g, '') + '"').join(' ');
  if (!terms) throw new Error('Scopus 检索词为空');
  let query = 'TITLE-ABS-KEY(' + terms + ')';
  const from = Number(req.yearFrom), to = Number(req.yearTo);
  if (Number.isFinite(from) && from > 1000) query += ' AND PUBYEAR AFT ' + Math.floor(from - 1);
  if (Number.isFinite(to) && to > 1000) query += ' AND PUBYEAR BEF ' + Math.floor(to + 1);
  return query;
}

/** 归一化 Scopus 标识、书目信息和引用数。 */
function normalizeScopusHit(entry) {
  const e = entry && typeof entry === 'object' ? entry : {};
  const doi = String(e['prism:doi'] || '').trim().toLowerCase().replace(/^doi:/i, '');
  const creators = Array.isArray(e['dc:creator']) ? e['dc:creator'] : (e['dc:creator'] ? [e['dc:creator']] : []);
  return {
    eid: String(e['dc:identifier'] || '').replace(/^EID:/i, '') || String(e.eid || ''), doi: /^10\.\d{4,9}\//.test(doi) ? doi : '',
    title: String(e['dc:title'] || '').trim(), year: Number(String(e['prism:coverDate'] || '').slice(0, 4)) || null,
    source: String(e['prism:publicationName'] || ''), authors: creators.slice(0, 20).map(name => ({ name: String(name) })),
    citedByScopus: Number(e['citedby-count']) || 0
  };
}

/** 使用已配置 Key 读取 Scopus STANDARD 结果。 */
async function searchScopus(ctx, input) {
  const cfg = await withSignal(input?.signal, ctx.getConfig);
  if (!cfg?.elsevierApiKey) throw Object.assign(new Error('Elsevier API Key 未配置（设置 → 集成与服务 → 检索与元数据服务）'), { code: 'NO_KEY' });
  const req = input || {};
  const params = new URLSearchParams({ query: buildScopusQuery(req), view: 'STANDARD', count: Math.max(1, Math.min(25, Number(req.limit) || 20)), start: '0', httpAccept: 'application/json' });
  let data;
  try { data = await ctx.json('https://api.elsevier.com/content/search/scopus?' + params, { 'X-ELS-APIKey': cfg.elsevierApiKey }, req.signal); }
  catch (error) {
    if (error?.status !== 401 && error?.status !== 403) throw error;
    throw Object.assign(new Error(`Scopus 检索权限不足（HTTP ${error.status}）：Key 未开通 Scopus Search，或需要机构订阅（insttoken）`), { status: error.status });
  }
  const wrapper = data?.['search-results'];
  const hits = (Array.isArray(wrapper?.entry) ? wrapper.entry : []).map(normalizeScopusHit).filter(hit => hit.title || hit.doi);
  return { count: Number(wrapper?.['opensearch:totalResults']) || hits.length, hits };
}

/** 使用 Elsevier 的 DOI 摘要查询接口。 */
async function fetchElsevierAbstract(ctx, doi) {
  const cfg = await ctx.getConfig();
  if (!cfg?.elsevierApiKey) return '';
  const data = await ctx.json('https://api.elsevier.com/content/abstract/doi/' + encodeURIComponent(doi), { 'X-ELS-APIKey': cfg.elsevierApiKey });
  return parseElsevierAbstract(data);
}

/** 依次尝试 Crossref 和 Elsevier，配额耗尽即停止。 */
async function fillRow(ctx, row) {
  for (const source of ['crossref', 'elsevier']) {
    try {
      const abstract = source === 'crossref' ? parseCrossrefAbstract(await fetchCrossrefMessage(ctx, row.doi)) : await fetchElsevierAbstract(ctx, row.doi);
      if (abstract) return { id: row.id, source, abstract };
    } catch (error) { if (error?.status === 429) throw error; }
  }
  return { id: row.id, source: '', abstract: '' };
}

/** 逐条回填摘要并报告已完成数量。 */
async function backfillAbstracts(ctx, rows, callbacks) {
  const list = (Array.isArray(rows) ? rows : []).filter(row => row?.doi);
  const results = [];
  let updated = 0;
  for (const row of list) {
    let hit;
    try { hit = await fillRow(ctx, row); }
    catch (error) {
      if (error?.status !== 429) throw error;
      return { updated, results, stopped: true, reason: 'rate_limited', done: results.length, total: list.length };
    }
    results.push(hit);
    if (hit.abstract) updated++;
    if (typeof callbacks?.onProgress === 'function') callbacks.onProgress({ done: results.length, total: list.length, updated });
  }
  return { updated, results, stopped: false, reason: '', done: list.length, total: list.length };
}

/** 分别测试 Elsevier 摘要和 Scopus 访问权限。 */
async function testElsevier(ctx) {
  if (!(await ctx.getConfig())?.elsevierApiKey) return { status: 'skipped', code: 'missing_key' };
  const result = { status: 'ok', code: '', abstract: false, scopus: '' };
  try { result.abstract = !!(await fetchElsevierAbstract(ctx, '10.1016/j.cell.2011.02.013')); }
  catch (error) {
    const code = classifyTestError(error);
    if (code !== 'not_found') return { status: 'error', code };
  }
  try { await searchScopus(ctx, { query: 'literature management', limit: 1 }); result.scopus = 'ok'; }
  catch (error) { result.scopus = classifyTestError(error); }
  return result;
}

/** 按主机分配配额并绑定各学术检索入口。 */
function createResearchNet(options) {
  const opts = options || {};
  const queue = createThrottleQueue(opts.fetch, opts);
  queue.setPolicy('api.openalex.org', { concurrency: 3, minIntervalMs: 200 });
  queue.setPolicy('api.crossref.org', { concurrency: 2, minIntervalMs: 500 });
  queue.setPolicy('api.elsevier.com', { concurrency: 1, minIntervalMs: 1100 });
  queue.setPolicy('api.semanticscholar.org', { concurrency: 1, minIntervalMs: 1200 });
  const ctx = {
    getConfig: opts.getConfig || (async () => ({})),
    json: (url, headers, signal) => queue.requestJson(url, { signal, headers: { Accept: 'application/json', ...headers } })
  };
  return {
    ...createIndexNet(ctx, opts), ...createDiscoveryNet(queue, opts),
    searchChinese: opts.browserSearch || (async () => { throw new Error('中文数据库检索窗口未就绪'); }),
    searchScopus: input => searchScopus(ctx, input), testElsevier: () => testElsevier(ctx),
    backfillAbstracts: (rows, callbacks) => backfillAbstracts(ctx, rows, callbacks), parseCrossrefAbstract, parseElsevierAbstract
  };
}

module.exports = { createResearchNet, createEndpointGate, createThrottleQueue, classifyTestError, parseCrossrefAbstract, parseElsevierAbstract, buildScopusQuery, normalizeScopusHit };

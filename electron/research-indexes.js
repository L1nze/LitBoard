/* """OpenAlex、Crossref 与 Semantic Scholar 索引客户端，共享主机队列并传递调研调用的取消信号。""" */
'use strict';

const research = require('../js/research.js');
const { upstreamCount } = require('./research-discovery-records.js');
const { classifyTestError, defaultSleep, withSignal } = require('./net-throttle.js');
const worksUrl = 'https://api.openalex.org/works';
const crossrefUrl = 'https://api.crossref.org/works';
const scholarUrl = 'https://api.semanticscholar.org/graph/v1/paper/search';
const noiseTypes = new Set(['peer-review', 'component']);

/** 保留旧页长回退，标明它缺少上游总数。 */
function legacyCount(raw, length, key = 'count') {
  const count = upstreamCount(raw);
  return count === null ? { [key]: length, countIsExact: false } : { [key]: count };
}

/** 串行分发端点请求，取消后立即退队。 */
function createEndpointGate(minIntervalMs, options) {
  const sleep = options?.sleep || defaultSleep, now = options?.now || Date.now;
  const gap = Math.max(0, Number(minIntervalMs) || 0);
  let chain = Promise.resolve(), last = -Infinity;
  return async function gate(signal) {
    signal?.throwIfAborted();
    const run = chain.then(async () => {
      signal?.throwIfAborted();
      const wait = last + gap - now();
      if (wait > 0) await withSignal(signal, () => sleep(wait, signal));
      signal?.throwIfAborted();
      last = now();
    });
    chain = run.catch(() => {});
    return withSignal(signal, () => run);
  };
}

/** 为支持 polite pool 的来源附加已配置邮箱。 */
function emailParams(cfg) {
  const params = new URLSearchParams();
  if (cfg?.openalexEmail) params.set('mailto', String(cfg.openalexEmail).slice(0, 200));
  return params;
}

/** 构造 OpenAlex 凭据、端点参数。 */
function openalexParams(cfg, extra) {
  const params = emailParams(cfg);
  if (cfg?.openalexApiKey) params.set('api_key', String(cfg.openalexApiKey).slice(0, 200));
  for (const [key, value] of Object.entries(extra)) if (value != null && value !== '') params.set(key, value);
  return params;
}

/** 发表年份转为索引 API 接受的闭区间。 */
function dateFilters(req, lower, upper) {
  const filters = [], from = Number(req.yearFrom), to = Number(req.yearTo);
  if (Number.isFinite(from) && from > 1000) filters.push(`${lower}:${Math.floor(from)}-01-01`);
  if (Number.isFinite(to) && to > 1000) filters.push(`${upper}:${Math.floor(to)}-12-31`);
  return filters.join(',');
}

/** 保留 OpenAlex 配额错误分类及恢复指引。 */
async function openalexWorks(ctx, params, signal) {
  try { return await ctx.json(worksUrl + '?' + params, {}, signal); }
  catch (error) {
    if (error?.status !== 429) throw error;
    const hours = Math.max(1, Math.round((error.retryAfterSeconds || 0) / 3600));
    const hint = `OpenAlex 免费额度已用尽（匿名额度按出口 IP 共享、每日重置，本次约 ${hours} 小时后恢复）；` +
      '在「设置 → 检索与元数据服务」填入免费 API Key（openalex.org/settings/api，注册即得）可改用个人每日配额。';
    throw Object.assign(new Error(hint), { status: 429, retryAfterSeconds: error.retryAfterSeconds || 0 });
  }
}

/** 检索 OpenAlex，语义端点按每秒一次发起。 */
async function searchOpenAlex(ctx, gate, req) {
  const mode = req.mode === 'semantic' ? 'semantic' : 'keyword';
  const cfg = await withSignal(req.signal, ctx.getConfig);
  const params = openalexParams(cfg, { per_page: Math.max(1, Math.min(50, Number(req.limit) || 25)), page: Math.max(1, Number(req.page) || 1) });
  const query = String(req.query || '').trim().slice(0, mode === 'semantic' ? 2000 : 500);
  if (query) params.set(mode === 'semantic' ? 'search.semantic' : 'search', query);
  const filters = dateFilters(req, 'from_publication_date', 'to_publication_date');
  if (filters) params.set('filter', filters);
  if (query && mode !== 'semantic') params.set('sort', 'relevance_score:desc');
  if (mode === 'semantic') await gate(req.signal);
  const data = await openalexWorks(ctx, params, req.signal);
  if (!Array.isArray(data?.results)) throw new Error('OpenAlex 检索响应缺少结果列表');
  return { mode, ...legacyCount(data.meta?.count, data.results.length), results: data.results.map(research.normalizeOpenAlexWork).filter(row => row.id) };
}

/** 分批反查 OpenAlex ID 或 DOI，保留批次顺序。 */
async function fetchWorks(ctx, input, byDoi, signal) {
  const normalize = byDoi ? research.normalizeDoi : research.shortWorkId;
  const valid = byDoi ? /^10\.\d{4,9}\// : /^W\d+$/;
  const ids = [...new Set((Array.isArray(input) ? input : []).map(normalize).filter(id => valid.test(id)))];
  const size = byDoi ? 25 : 100, requests = [];
  for (let i = 0; i < ids.length; i += size) {
    const filter = (byDoi ? 'doi:' : 'openalex_id:') + ids.slice(i, i + size).join('|');
    requests.push(withSignal(signal, ctx.getConfig).then(cfg => openalexWorks(ctx, openalexParams(cfg, { filter, per_page: size }), signal)));
  }
  const batches = await Promise.all(requests);
  return batches.flatMap(data => (Array.isArray(data?.results) ? data.results : []).map(research.normalizeOpenAlexWork).filter(row => row.id));
}

/** 通过 OpenAlex 联想解析实体名。 */
async function autocomplete(ctx, entity, query) {
  const kind = ['authors', 'sources', 'institutions', 'publishers', 'funders'].includes(String(entity || '')) ? String(entity) : 'works';
  const term = String(query || '').trim().slice(0, 200);
  if (!term) return [];
  const params = openalexParams(await ctx.getConfig(), { entity: kind, search: term });
  const data = await ctx.json('https://api.openalex.org/autocomplete?' + params);
  return (Array.isArray(data.results) ? data.results : []).slice(0, 10).map(item => ({
    id: String(item.id || ''), name: String(item.display_name || ''), citedBy: Number(item.cited_by_count) || 0, hint: String(item.hint || '')
  }));
}

/** 通过固定 DOI 测试当前 OpenAlex 访问通道。 */
async function testOpenAlex(ctx) {
  try {
    const cfg = await ctx.getConfig();
    const params = openalexParams(cfg, { filter: 'doi:10.1038/nature12373', 'per-page': '1' });
    const data = await ctx.json(worksUrl + '?' + params);
    const count = Number(data?.meta?.count);
    return { status: 'ok', code: '', channel: cfg?.openalexApiKey ? 'key' : (cfg?.openalexEmail ? 'email' : 'anonymous'), count: Number.isFinite(count) ? count : null };
  } catch (error) { return { status: 'error', code: classifyTestError(error) }; }
}

/** 用注册 DOI 从 Crossref 取回单条原始记录。 */
async function fetchCrossrefMessage(ctx, doi) {
  const params = emailParams(await ctx.getConfig());
  const data = await ctx.json(crossrefUrl + '/' + encodeURIComponent(doi) + (params.size ? '?' + params : ''));
  return data?.message;
}

/** 按书目信息检索，排除评审附件和图表部件。 */
async function searchCrossref(ctx, req) {
  const query = String(req.query || '').trim().slice(0, 500);
  if (!query) throw new Error('Crossref 检索词为空');
  const params = emailParams(await withSignal(req.signal, ctx.getConfig));
  params.set('query.bibliographic', query);
  params.set('rows', Math.max(1, Math.min(50, Number(req.limit) || 20)));
  const offset = Math.max(0, Number(req.offset) || 0);
  if (offset) params.set('offset', offset);
  const filters = dateFilters(req, 'from-pub-date', 'until-pub-date');
  if (filters) params.set('filter', filters);
  const data = await ctx.json(crossrefUrl + '?' + params, {}, req.signal);
  const items = data?.message?.items;
  if (!Array.isArray(items)) throw new Error('Crossref 检索响应缺少结果列表');
  const total = legacyCount(data.message['total-results'], items.length);
  const results = items.filter(item => !noiseTypes.has(String(item?.type || '').toLowerCase())).map(research.normalizeCrossrefWork).filter(row => row.title);
  return { ...total, offset, hasMore: offset + items.length < total.count, results };
}

/** 构造 S2 相关度检索的字段、分页和年份。 */
function scholarParams(req) {
  const params = new URLSearchParams({
    query: String(req.query || '').trim().slice(0, 500), limit: Math.max(1, Math.min(100, Number(req.limit) || 20)),
    fields: 'paperId,title,abstract,venue,year,citationCount,authors,externalIds,openAccessPdf,publicationTypes,url,tldr'
  });
  const offset = Math.max(0, Number(req.offset) || 0);
  if (offset) params.set('offset', offset);
  const from = Number(req.yearFrom), to = Number(req.yearTo);
  const start = Number.isFinite(from) && from > 1000 ? Math.floor(from) : '';
  const end = Number.isFinite(to) && to > 1000 ? Math.floor(to) : '';
  if (start || end) params.set('year', `${start}-${end}`);
  if (Number(req.minCitations) > 0) params.set('minCitationCount', Math.floor(Number(req.minCitations)));
  if (req.openAccessOnly === true) params.set('openAccessPdf', '');
  return params;
}

/** 检索 S2，保留独立的总数和偏移量契约。 */
async function searchSemanticScholar(ctx, req) {
  const cfg = await withSignal(req.signal, ctx.getConfig);
  const headers = cfg?.semanticscholarApiKey ? { 'x-api-key': String(cfg.semanticscholarApiKey) } : {};
  const params = scholarParams(req);
  let data;
  try { data = await ctx.json(scholarUrl + '?' + params, headers, req.signal); }
  catch (error) {
    if (error?.status !== 403) throw error;
    throw Object.assign(new Error('Semantic Scholar 拒绝访问（HTTP 403）：API Key 无效，或共享池限流（配置 Key 可提升配额）'), { status: 403 });
  }
  const list = data?.data || (data?.total === 0 ? [] : null);
  if (!Array.isArray(list)) throw new Error('Semantic Scholar 检索响应缺少结果列表');
  return {
    ...legacyCount(data.total, list.length, 'total'), offset: Number(data.offset) || Number(params.get('offset')) || 0,
    hasMore: !!data.next, results: list.map(research.normalizeSemanticScholarPaper).filter(row => row.title)
  };
}

/** 将共享网络环境绑定到原有索引接口。 */
function createIndexNet(ctx, options) {
  const gate = createEndpointGate(1000, options);
  return {
    searchOpenAlex: req => searchOpenAlex(ctx, gate, req || {}),
    searchCrossref: req => searchCrossref(ctx, req || {}),
    searchSemanticScholar: req => searchSemanticScholar(ctx, req || {}),
    fetchCrossrefWork: async doi => {
      const row = research.normalizeCrossrefWork(await fetchCrossrefMessage(ctx, doi));
      return row.title ? row : null;
    },
    fetchWorksByIds: ids => fetchWorks(ctx, ids, false), fetchWorksByDois: (ids, signal) => fetchWorks(ctx, ids, true, signal),
    autocomplete: (entity, query) => autocomplete(ctx, entity, query), testOpenAlex: () => testOpenAlex(ctx)
  };
}

module.exports = { createIndexNet, createEndpointGate, fetchCrossrefMessage };

/* """按论点从本地调研库和学术来源召回候选，逐路保留命中和失败状态。""" */
'use strict';

const { fitsYear } = require('./research-paper-filter.js');
const research = require('../js/research.js');
const web = require('../js/webfetch.js');
const { selectSources, domesticSources } = require('../js/agentdiscovery.js');
const { searchSource, fetchRoute } = require('./research-discovery.js');
const { sourceBudgetMs } = require('./research-discovery-net.js');
const { boundedSearch, runSources, sourceFailure, withProvider, ingestBatches } = require('./research-tasks.js');
const { withSignal } = require('./net-throttle.js');

/** 获取某个语言版本的本地调研候选。 */
async function localHits(ctx, id, params) {
  const db = ctx.researchDb;
  if (id === 'library') {
    const result = db.queryWorks({ q: params.query, limit: 12, yearFrom: params.yearFrom, yearTo: params.yearTo });
    return db.getWorks(result.works.map(row => row.id));
  }
  const embedded = await ctx.embedService.embedTexts({ texts: [params.query], signal: params.signal });
  params.signal.throwIfAborted();
  const vec = new Float32Array(embedded.vectors[0]);
  const hits = db.cosineSearch(Buffer.from(vec.buffer), { limit: 24, model: embedded.model, recipe: research.EMBED_RECIPE });
  return db.getWorks(hits.map(row => row.workId)).filter(row => fitsYear(row, params));
}

/** 保留每个本地查询的状态和来源。 */
async function localRecall(ctx, queries, opts) {
  const groups = [], routes = [];
  for (const id of opts.vectorReady ? ['library', 'library-vector'] : ['library']) {
    for (const query of queries) {
      opts.signal.throwIfAborted();
      try {
        const works = await withSignal(opts.signal, () => localHits(ctx, id, { ...opts, query }));
        groups.push({ provider: id, works });
        routes.push({ id, ok: true, count: works.length, query });
      } catch (err) {
        opts.signal.throwIfAborted();
        routes.push({ id, ok: false, count: 0, query, error: String(err.message || err) });
      }
    }
  }
  return { groups, routes };
}

/** 获取已启用的远端路线。 */
function remoteRoutes(webEnabled, query) {
  const sources = selectSources(undefined, query);
  const routes = ['openalex-semantic', 'openalex-keyword', 'semanticscholar', ...sources.filter(id => id !== 'openalex')];
  if (webEnabled) routes.push('web');
  return routes;
}

/** 为远端来源构造同一检索与预算。 */
async function remoteHits(ctx, id, query, opts) {
  const params = { query, limit: 15, yearFrom: opts.yearFrom, yearTo: opts.yearTo };
  if (id === 'web') {
    const r = await boundedSearch(signal => ctx.webFetchNet.webSearch({ ...params, limit: 10, mode: 'paper', signal }), opts.signal);
    if (!r.shapeOk) throw new Error('网页检索响应形状异常');
    return { rows: r.results.map(web.workFromSearchResult), count: r.total };
  }
  if (id === 'semanticscholar') {
    const r = await boundedSearch(signal => ctx.researchNet.searchSemanticScholar({ ...params, signal }), opts.signal);
    return { rows: r.results.map(row => withProvider(row, id)), count: r.countIsExact === false ? null : r.total };
  }
  if (!id.startsWith('openalex-')) return searchSource(ctx.researchNet, id, params, opts.signal);
  params.mode = id === 'openalex-semantic' ? 'semantic' : 'keyword';
  return searchSource(ctx.researchNet, 'openalex', params, opts.signal);
}

/** 同一来源依次查询语言变体，保留部分成功。 */
async function fetchVariants(ctx, id, queries, opts) {
  if (domesticSources.includes(id)) {
    const params = { query: queries[0], limit: 15, yearFrom: opts.yearFrom, yearTo: opts.yearTo, allowInteraction: false };
    return fetchRoute(ctx.researchNet, id, params, opts.signal);
  }
  const rows = [], errors = [];
  const signal = AbortSignal.any([opts.signal, AbortSignal.timeout(sourceBudgetMs)]);
  let total = null;
  for (const query of queries) {
    opts.signal.throwIfAborted();
    try {
      signal.throwIfAborted();
      const batch = await remoteHits(ctx, id, query, { ...opts, signal });
      rows.push(...batch.rows.filter(row => row && row.title && fitsYear(row, opts)));
      if (Number.isFinite(batch.count)) total = Math.max(total || 0, batch.count);
    } catch (err) {
      opts.signal.throwIfAborted();
      errors.push(sourceFailure(err).error.slice(0, 250));
      if (signal.aborted) break;
    }
  }
  const route = { source: id, ok: !errors.length, count: total };
  if (errors.length) route.error = [...new Set(errors)].join(' / ');
  return { ...route, rows };
}

/** 并发检索并按路由顺序认领最终身份。 */
async function recallForClaim(ctx, claim, opts) {
  const queries = claim.variants;
  const { groups, routes } = await localRecall(ctx, queries, opts);
  if (opts.remote) {
    const sources = remoteRoutes(opts.web, claim.text);
    const results = await runSources(sources, opts.signal, id => fetchVariants(ctx, id, queries, opts));
    for (const { source, count, works, ...route } of ingestBatches(ctx.researchDb, results, opts.signal)) {
      routes.push({ ...route, id: source, total: count, count: works.length });
      groups.push({ provider: source, works });
    }
  } else {
    routes.push({ id: 'remote', ok: true, count: 0, skipped: 'over_budget' });
  }
  return { groups, routes };
}

module.exports = { recallForClaim };

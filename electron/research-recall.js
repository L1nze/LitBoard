/* """按论点从本地调研库和学术来源召回候选，逐路保留命中和失败状态。""" */
'use strict';

const { mergeCandidates } = require('../js/litsearch.js');
const research = require('../js/research.js');
const web = require('../js/webfetch.js');
const { selectSources, domesticSources } = require('../js/agentdiscovery.js');
const { boundedSearch, searchSource, fetchRoute } = require('./research-discovery.js');
const { sourceBudgetMs } = require('./research-discovery-net.js');
const { ingestCandidates } = require('./research-ingest.js');

/** 筛除已知年份超出范围的候选。 */
function fitsYear(row, params) {
  const year = Number(row.year);
  return !(year > 1000 && ((params.yearFrom && year < params.yearFrom) || (params.yearTo && year > params.yearTo)));
}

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
        const works = await localHits(ctx, id, { ...opts, query });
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
    return { rows: r.results, count: r.countIsExact === false ? null : r.total };
  }
  if (!id.startsWith('openalex-')) return searchSource(ctx.researchNet, id, params, opts.signal);
  params.mode = id === 'openalex-semantic' ? 'semantic' : 'keyword';
  return searchSource(ctx.researchNet, 'openalex', params, opts.signal);
}

/** 同一来源依次查询语言变体，保留部分成功。 */
async function fetchVariants(ctx, id, queries, opts) {
  if (domesticSources.includes(id)) {
    const params = { query: queries[0], limit: 15, yearFrom: opts.yearFrom, yearTo: opts.yearTo, allowInteraction: false };
    const { source, rows, count, ...status } = await fetchRoute(ctx.researchNet, id, params, opts.signal);
    return { rows, route: { id: source, ...status, total: count, count: rows.length } };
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
      errors.push(err.name === 'TimeoutError' ? '该来源检索超时' : String(err.message || err).slice(0, 250));
      if (signal.aborted) break;
    }
  }
  const route = { id, ok: !errors.length, total, count: rows.length };
  if (errors.length) route.error = [...new Set(errors)].join(' / ');
  return { route, rows };
}

/** 并发检索并按路由顺序认领最终身份。 */
async function recallForClaim(ctx, claim, opts) {
  const queries = claim.variants;
  const { groups, routes } = await localRecall(ctx, queries, opts);
  if (opts.remote) {
    const results = await Promise.all(remoteRoutes(opts.web, claim.text).map(id => fetchVariants(ctx, id, queries, opts)));
    opts.signal.throwIfAborted();
    const hits = ingestCandidates(ctx.researchDb, results.flatMap(batch => batch.rows));
    let offset = 0;
    for (const { rows, route } of results) {
      const works = hits.slice(offset, offset + rows.length).filter(Boolean);
      offset += rows.length;
      routes.push({ ...route, count: works.length });
      groups.push({ provider: route.id, works });
    }
  } else {
    routes.push({ id: 'remote', ok: true, count: 0, skipped: 'over_budget' });
  }
  return { candidates: mergeCandidates(groups, { canonicalIds: true }), routes };
}

module.exports = { recallForClaim, fitsYear };

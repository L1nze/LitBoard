/* """检索 arXiv、PubMed 和 Europe PMC 预印本，每个来源的所有排队和网络步骤共享期限。""" */
'use strict';

const { normalizePmid } = require('../js/research.js');
const { arxivFeed, pubmedFeed, preprintRow, inYears, upstreamCount, upstreamError } = require('./research-discovery-records.js');
const arxivUrl = 'https://export.arxiv.org/api/query';
const pubmedUrl = 'https://eutils.ncbi.nlm.nih.gov/entrez/eutils/';
const preprintsUrl = 'https://www.ebi.ac.uk/europepmc/webservices/rest/search';
const sourceBudgetMs = 12000;

/** 提取 API 支持的四位年份。 */
function year(value) {
  const n = Math.floor(Number(value));
  return n > 1000 && n <= 9999 ? n : null;
}

/** 校验检索词、闭区间和单页大小。 */
function searchParams(input, source) {
  const query = String(input.query || '').trim().replace(/\s+/g, ' ').slice(0, 500);
  if (!query) throw new Error(`${source} 检索词为空`);
  const yearFrom = year(input.yearFrom), yearTo = year(input.yearTo);
  if (yearFrom && yearTo && yearFrom > yearTo) throw new Error('起始年份晚于终止年份');
  const limit = Math.max(1, Math.min(50, Math.floor(Number(input.limit) || 20)));
  return { query, yearFrom, yearTo, limit };
}

/** 让两个日期参数都使用来源所需的格式。 */
function yearRange(req, sep) {
  return [(req.yearFrom || 1000) + sep + '01' + sep + '01', (req.yearTo || 9999) + sep + '12' + sep + '31'];
}

/** 合并原生 arXiv 查询与首次提交日期过滤。 */
async function searchArxiv(queue, req, signal) {
  const terms = /(?:^|\s)\w+:|\b(?:AND|OR|ANDNOT)\b|"/i.test(req.query) ? req.query : req.query.split(' ').map(term => 'all:' + term).join(' AND ');
  const [from, to] = yearRange(req, '');
  const query = req.yearFrom || req.yearTo ? `(${terms}) AND submittedDate:[${from}0000 TO ${to}2359]` : terms;
  const params = new URLSearchParams({ search_query: query, start: '0', max_results: req.limit, sortBy: 'relevance', sortOrder: 'descending' });
  const raw = await queue.requestText(arxivUrl + '?' + params, { signal, headers: { Accept: 'application/atom+xml, application/xml' } });
  return arxivFeed(raw);
}

/** 构建按发表日期过滤的 ESearch 请求。 */
function pubmedParams(req) {
  const structured = /\[|"|\b(?:AND|OR|NOT)\b/i.test(req.query);
  const term = structured ? req.query : req.query.split(' ').map(word => word + '[tiab]').join(' AND ');
  const params = new URLSearchParams({ db: 'pubmed', tool: 'LitBoard', retmode: 'json', retmax: req.limit, sort: 'relevance', term });
  if (req.yearFrom || req.yearTo) {
    const [from, to] = yearRange(req, '/');
    params.set('datetype', 'pdat');
    params.set('mindate', from);
    params.set('maxdate', to);
  }
  return params;
}

/** 校验 ESearch 包装并提取去重后的 PMID。 */
function pubmedIds(data, limit) {
  const result = data?.esearchresult;
  if (data?.error || result?.ERROR || result?.error) throw upstreamError('PubMed', data?.error || result.ERROR || result.error);
  if (!Array.isArray(result?.idlist)) throw upstreamError('PubMed', 'ESearch 缺少 PMID 列表');
  const ids = [...new Set(result.idlist.map(normalizePmid))].slice(0, limit);
  const count = upstreamCount(result.count);
  const noMatch = count === 0 && !ids.length;
  const fatal = Object.entries(result.errorlist || {}).some(([key, value]) => value?.length && !(noMatch && key === 'phrasesnotfound'));
  if (fatal) throw upstreamError('PubMed', result.errorlist);
  if (ids.includes('') || (!ids.length && count > 0)) throw upstreamError('PubMed', 'ESearch 的 PMID 列表无效');
  return { ids, count };
}

/** ESearch 后一次性取回该页所有结构化摘要。 */
async function searchPubmed(queue, req, signal) {
  const search = await queue.requestJson(pubmedUrl + 'esearch.fcgi?' + pubmedParams(req), { signal, headers: { Accept: 'application/json' } });
  const { ids, count } = pubmedIds(search, req.limit);
  if (!ids.length) return { count, results: [] };
  const params = new URLSearchParams({ db: 'pubmed', tool: 'LitBoard', retmode: 'xml', id: ids.join(',') });
  const xml = await queue.requestText(pubmedUrl + 'efetch.fcgi?' + params, { signal, headers: { Accept: 'application/xml, text/xml' } });
  return { count, results: pubmedFeed(xml, ids, req) };
}

/** 用首次公开日期约束 Europe PMC 的预印本集合。 */
async function searchPreprints(queue, req, signal) {
  const structured = /["():]|\b(?:AND|OR|NOT)\b/i.test(req.query);
  const terms = structured ? req.query : `TITLE_ABS:(${req.query.split(' ').map(term => `"${term}"`).join(' AND ')})`;
  const filters = [`(${terms})`, 'SRC:PPR'];
  if (req.yearFrom || req.yearTo) filters.push(`FIRST_PDATE:[${yearRange(req, '-').join(' TO ')}]`);
  const params = new URLSearchParams({ query: filters.join(' AND '), format: 'json', resultType: 'core', pageSize: req.limit });
  const data = await queue.requestJson(preprintsUrl + '?' + params, { signal, headers: { Accept: 'application/json' } });
  if (data?.error || data?.errMsg) throw upstreamError('Europe PMC', data.error || data.errMsg);
  const list = data?.resultList?.result, count = upstreamCount(data?.hitCount);
  if (!Array.isArray(list)) {
    if (!list && count === 0) return { count, results: [] };
    throw upstreamError('Europe PMC', '响应缺少预印本列表');
  }
  return { count, results: list.map(preprintRow).filter(Boolean) };
}

/** 在共享队列上绑定三个有独立期限的来源。 */
function createDiscoveryNet(queue, options) {
  queue.setPolicy(new URL(arxivUrl).host, { concurrency: 1, minIntervalMs: 3000 });
  queue.setPolicy(new URL(pubmedUrl).host, { concurrency: 1, minIntervalMs: 400 });
  queue.setPolicy(new URL(preprintsUrl).host, { concurrency: 1, minIntervalMs: 400 });
  const budget = Math.min(sourceBudgetMs, Number(options.timeoutMs) > 0 ? Math.max(1, Math.floor(options.timeoutMs)) : sourceBudgetMs);
  /** 让排队、重试、读正文和后续请求共用信号。 */
  function bind(source, search) {
    return async (input = {}) => {
      const timeout = AbortSignal.timeout(budget);
      const signal = input.signal ? AbortSignal.any([input.signal, timeout]) : timeout;
      signal.throwIfAborted();
      const req = searchParams(input, source);
      const { count, results } = await search(queue, req, signal);
      signal.throwIfAborted();
      return { count, results: results.filter(row => inYears(row.year, req)).slice(0, req.limit) };
    };
  }
  return { searchArxiv: bind('arXiv', searchArxiv), searchPubmed: bind('PubMed', searchPubmed), searchPreprints: bind('Europe PMC', searchPreprints) };
}

module.exports = { createDiscoveryNet, sourceBudgetMs };

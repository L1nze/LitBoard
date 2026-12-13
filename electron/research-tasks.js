/* """统一来源任务的取消、错误状态、证据标记及批量入库。""" */
'use strict';

const {withSignal} = require('./net-throttle.js');
const {ingestCandidates} = require('./research-ingest.js');
const {sourceBudgetMs} = require('./research-discovery-net.js');
const statuses = new Set(['verification_required', 'closed', 'timeout', 'upstream_error', 'busy']);

/** 保留父级停止原因，区分来源超时与上游错误。 */
function sourceFailure(error) {
  const timeout = error?.name === 'TimeoutError';
  const status = timeout ? 'timeout' : statuses.has(error?.code) ? error.code : 'upstream_error';
  return {status, error: timeout ? '该来源检索超时' : String(error?.message || error).slice(0,400)};
}

/** 限定单路排队、请求及响应读取时间。 */
function boundedSearch(run, parent) {
  const deadline = AbortSignal.timeout(sourceBudgetMs);
  const signal = parent ? AbortSignal.any([deadline, parent]) : deadline;
  return withSignal(signal, () => run(signal));
}

/** 各来源独立失败，按请求顺序返回，父级取消立即结束。 */
function runSources(sources, signal, run) {
  return withSignal(signal, () => Promise.all(sources.map(async source => {
    signal?.throwIfAborted();
    try { return await run(source); }
    catch (error) {
      signal?.throwIfAborted();
      return {source, ok:false, count:null, rows:[], ...sourceFailure(error)};
    }
  })));
}

/** 只标注来源实际提供的字段。 */
function withProvider(row, source) {
  if (!row?.abstract && !row?.snippet) return row;
  const evidenceProviders = {...row.evidenceProviders};
  if (row.abstract) evidenceProviders.abstract = source;
  if (row.snippet) evidenceProviders.snippet = source;
  return {...row, evidenceProviders};
}

/** 统一提交各来源候选，按原下标拆回各路命中。 */
function ingestBatches(db, batches, signal) {
  signal.throwIfAborted();
  const hits = ingestCandidates(db, batches.flatMap(batch => batch.rows));
  let offset = 0;
  return batches.map(({rows, ...route}) => {
    const works = hits.slice(offset, offset + rows.length).filter(Boolean);
    offset += rows.length;
    return {...route, works};
  });
}

module.exports = {boundedSearch, runSources, sourceFailure, withProvider, ingestBatches};

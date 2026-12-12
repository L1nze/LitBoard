/* """在临时 Electron 窗口运行中文检索，按需交给用户验证，最多扫描三页并补全可读详情。""" */
'use strict';

const { defaultSleep, withSignal } = require('./net-throttle.js');
const { normalizeChineseId } = require('../js/research.js');
const { domesticSources } = require('../js/agentdiscovery.js');
const { documentTypes } = require('./research-paper-filter.js');
const { SearchWindow, searchError, createDeadline, siteUrl } = require('./chinese-search-window.js');
const { listRecord, mergeDetail, uniqueRecords, pageKey, outcome, matches, mayMatch } = require('./chinese-search-records.js');
const busySources = new Set();
const slowDetailLimits = { detailTimeoutMs: 8000, detailBudgetMs: 20000 };
const defaults = { pageTimeoutMs: 25000, verificationTimeoutMs: 240000, pollMs: 300,
  detailTimeoutMs: 3500, detailBudgetMs: 10000, clickTimeoutMs: 1200,
  loadSite: source => require('./chinese-page-' + source + '.js') };

/** 选出允许传入站点函数的公开查询字段。 */
function publicParams(input) {
  const query = String(input.query || '').trim().slice(0, 2000);
  const documentType = input.documentType ?? null;
  if (!query || (documentType !== null && !documentTypes.includes(documentType))) throw searchError('invalid_input', '检索词或文献类型无效');
  const years = [input.yearFrom, input.yearTo].map(value => value == null ? null : Number(value));
  if (years.some(year => year !== null && (!Number.isInteger(year) || year <= 1000 || year > 9999)) || (years[0] && years[1] && years[0] > years[1])) {
    throw searchError('invalid_input', '检索年份范围无效');
  }
  return { query, documentType, yearFrom: years[0], yearTo: years[1], allowInteraction: input.allowInteraction === true,
    limit: Math.max(1, Math.min(20, Math.floor(Number(input.limit) || 10))) };
}

/** 在当前窗口等待一次人工验证。 */
function handleVerification(ctx, state, deadline) {
  if (state === 'verify' && !ctx.verifying) {
    const error = searchError('verification_required', '该来源需要人工验证');
    if (!ctx.params.allowInteraction || ctx.verifiedOnce) throw error;
    ctx.verifying = ctx.verifiedOnce = true;
    deadline.reset(ctx.options.verificationTimeoutMs, searchError('verification_required', '等待人工验证已超时'));
    ctx.view.win.show();
  } else if (ctx.verifying && state !== 'verify' && state !== 'loading') {
    ctx.verifying = false;
    ctx.view.win.hide();
    deadline.reset();
  }
}

/** 只在当前表单提交一次查询。 */
async function submitForm(ctx, signal) {
  if (ctx.submitted) return;
  ctx.submitted = true;
  if (!ctx.site.submit || !(await ctx.view.execute('submit', ctx.params, signal))) throw searchError('upstream_error', '站点检索表单提交失败');
}

/** 等待确认的空页或实际更新过的列表。 */
async function readPage(ctx, scan, deadline, previous) {
  while (true) {
    const page = await ctx.view.execute('inspect', ctx.params, deadline.signal);
    handleVerification(ctx, page?.state, deadline);
    if (page?.state === 'empty') return page;
    if (page?.state === 'results') {
      if (!Array.isArray(page.rows) || !page.rows.length) throw searchError('upstream_error', '结果页缺少可识别的书目');
      const key = pageKey(page);
      if (!scan.pages.has(key)) return page;
      if (key !== previous) return null;
    } else if (page?.state === 'form' && !scan.pages.size) await submitForm(ctx, deadline.signal);
    else if (!['loading', 'verify', 'form'].includes(page?.state)) throw searchError('upstream_error', '站点未返回有效的检索页面');
    await defaultSleep(ctx.options.pollMs, deadline.signal);
  }
}

/** 确认需点击的来源身份，再收录匹配条目。 */
async function collectRow(ctx, scan, raw, signal) {
  const { source, site, params, view } = ctx;
  const base = view.currentUrl();
  let row = listRecord(raw, source, site.hosts, base);
  if (!mayMatch(row, params)) return;
  if (!matches(row, params) && (!site.detail || (!row.pageUrl && !site.openRow))) { scan.unknownFields = true; return; }
  if (site.openRow && !row.pageUrl) {
    const resolved = await view.captureRow(raw, params, signal, ctx.options.clickTimeoutMs);
    row = resolved && listRecord({ ...raw, ...resolved }, source, site.hosts, base);
    if (!row?.pageUrl) { scan.unresolved = true; return; }
    raw = { ...raw, ...resolved };
  }
  const link = siteUrl(raw.detailUrl || (row.pageUrl && raw.pageUrl), site.hosts, base);
  const linkId = normalizeChineseId(source, link);
  if (!linkId || !row[source + 'Id'] || linkId === row[source + 'Id']) ctx.links.set(row, link);
  scan.rows.push(row);
}

/** 统计已读原始行，并核对分页终点。 */
async function collectPage(ctx, scan, page, signal) {
  ctx.view.expectPopup = false;
  scan.pages.add(page.state === 'empty' ? 'empty' : pageKey(page));
  if (scan.upstreamTotal === null && Number.isSafeInteger(page.count) && page.count >= 0) scan.upstreamTotal = page.count;
  const rows = page.rows || [];
  scan.recordsScanned += rows.length;
  for (const raw of rows) await collectRow(ctx, scan, raw, signal);
  scan.rows = uniqueRecords(scan.rows, ctx.source);
  const allCounted = scan.upstreamTotal !== null && scan.recordsScanned >= scan.upstreamTotal;
  const atEnd = page.state === 'empty' || page.hasNext === false || (page.hasNext !== true && allCounted);
  scan.exhausted = atEnd && (scan.upstreamTotal === null || allCounted);
}

/** 在同一自动检索期限内扫描最多三页。 */
async function scanLists(ctx) {
  const deadline = createDeadline(ctx.view.signal, ctx.options.pageTimeoutMs);
  const scan = { pages: new Set(), rows: [], recordsScanned: 0, upstreamTotal: null, exhausted: false, unresolved: false };
  let previous;
  try {
    const url = ctx.site.startUrl(ctx.params.query, ctx.params);
    await withSignal(deadline.signal, () => ctx.view.load(url));
    while (scan.pages.size < 3) {
      const page = await readPage(ctx, scan, deadline, previous);
      if (!page) break;
      await collectPage(ctx, scan, page, deadline.signal);
      const enough = scan.rows.filter(row => matches(row, ctx.params)).length >= ctx.params.limit;
      if (scan.exhausted || page.state === 'empty' || page.hasNext === false || scan.pages.size === 3 || enough) break;
      if (!ctx.site.next || !(await ctx.view.execute('next', ctx.params, deadline.signal))) break;
      previous = pageKey(page);
    }
    if (!scan.rows.length && scan.unresolved) throw searchError('upstream_error', '站点返回了书目，但未能确认其详情地址');
    return scan;
  } catch (error) {
    ctx.view.signal.throwIfAborted();
    const reason = deadline.signal.reason || error;
    if (!scan.rows.some(row => matches(row, ctx.params))) throw reason;
    scan.interrupted = ['timeout', 'verification_required'].includes(reason?.code) ? reason.code : 'upstream_error';
    return scan;
  } finally { deadline.clear(); ctx.view.expectPopup = false; }
}

/** 在单篇期限内等待动态详情或站点验证。 */
async function readDetail(ctx, row, url, remaining) {
  const deadline = createDeadline(ctx.view.signal, Math.min(remaining, ctx.options.detailTimeoutMs));
  let previous;
  try {
    await withSignal(deadline.signal, () => ctx.view.load(url));
    while (true) {
      const fields = await ctx.view.execute('detail', { ...ctx.params, row, detailUrl: url }, deadline.signal);
      if (fields?.state === 'error') { handleVerification(ctx, 'error', deadline); return; }
      if (!fields?.state && mergeDetail(row, fields, ctx.source, ctx.site.hosts)) {
        handleVerification(ctx, 'results', deadline);
        const current = JSON.stringify([row.doi, row.abstract, row.year, row.type]);
        const settled = current === previous && (ctx.source !== 'cqvip' || !!row.abstract);
        if ((row.doi && row.abstract) || settled) return;
        previous = current;
      } else if (fields?.state) handleVerification(ctx, fields.state, deadline);
      await defaultSleep(ctx.options.pollMs, deadline.signal);
    }
  } catch (error) { deadline.signal.throwIfAborted(); throw error; }
  finally { deadline.clear(); }
}

/** 将详情故障限制在单条候选内。 */
async function enrichRows(ctx, rows) {
  if (!ctx.site.detail) return;
  const end = Date.now() + ctx.options.detailBudgetMs;
  let matched = 0;
  for (const row of rows) {
    const remaining = end - Date.now();
    if (remaining <= 0 || matched >= ctx.params.limit) break;
    const url = ctx.links.get(row) || row.pageUrl;
    try { if (url) await readDetail(ctx, row, url, remaining); }
    catch (error) {
      ctx.parentSignal?.throwIfAborted();
      if (ctx.view.signal.reason?.code === 'closed') throw ctx.view.signal.reason;
      if (error?.code === 'verification_required' || ctx.verifying || ctx.view.signal.aborted) break;
    }
    if (matches(row, ctx.params)) matched++;
  }
}

/** 在独立会话中执行列表读取和可选详情回填。 */
async function searchInWindow(options, source, input) {
  const params = publicParams(input);
  const site = options.loadSite(source);
  const view = new SearchWindow(options, site, input.signal);
  const ctx = { options, source, params, site, view, parentSignal: input.signal, links: new WeakMap() };
  try {
    view.configure();
    const scan = await scanLists(ctx);
    if (!scan.interrupted) await enrichRows(ctx, scan.rows);
    input.signal?.throwIfAborted();
    if (view.signal.reason?.code === 'closed') throw view.signal.reason;
    const result = outcome(scan, params, source);
    if (scan.interrupted) result.interrupted = scan.interrupted;
    return result;
  } finally { await view.dispose(); }
}

/** 创建四站检索入口，同一来源只运行一个窗口。 */
function createChineseBrowserSearch(dependencies) {
  return async function search(source, input) {
    input.signal?.throwIfAborted();
    if (!domesticSources.includes(source)) throw searchError('invalid_source', '未知的中文检索来源');
    if (busySources.has(source)) throw searchError('busy', '该来源已有检索窗口');
    busySources.add(source);
    try {
      const options = { ...defaults, ...(['cqvip', 'cnki'].includes(source) ? slowDetailLimits : {}), ...dependencies };
      const result = await searchInWindow(options, source, input);
      input.signal?.throwIfAborted();
      return result;
    } catch (error) {
      input.signal?.throwIfAborted();
      if (['invalid_input', 'verification_required', 'closed', 'timeout', 'upstream_error'].includes(error?.code)) throw error;
      throw searchError('upstream_error', '无法读取该来源的检索页面');
    } finally { busySources.delete(source); }
  };
}

module.exports = { createChineseBrowserSearch };

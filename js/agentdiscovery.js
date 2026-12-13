/* """校验论文检索来源，按最终文献身份合并排名，在完整 JSON 的预算内展示各路结果。""" */
'use strict';
{
  const international = { openalex: 'OpenAlex', crossref: 'Crossref', arxiv: 'arXiv', pubmed: 'PubMed', preprints: 'Europe PMC 预印本' };
  const domestic = { cnki: '中国知网', wanfang: '万方', cqvip: '维普', pubscholar: 'PubScholar 公益学术平台' };
  const labels = { ...international, ...domestic };
  const internationalSources = Object.freeze(Object.keys(international));
  const domesticSources = Object.freeze(Object.keys(domestic));
  const research = typeof module === 'object' && module.exports ? require('./research.js') : window.LitResearch;
  const nativeIdFields = Object.values(research.chineseIdFields);
  const sourceNames = Object.freeze(Object.keys(labels));
  const documentTypes = Object.freeze(['journal', 'master', 'doctoral']);
  const toolBudget = 11500;

  /** 按查询语言选默认源，显式选源保序去重。 */
  function selectSources(sources, query) {
    if (sources === undefined) return /\p{Script=Han}/u.test(query || '') ? [...internationalSources, 'cnki', 'wanfang'] : internationalSources.slice();
    if (!Array.isArray(sources) || !sources.length || !Array.from(sources).every(name => sourceNames.includes(name))) {
      throw new Error('sources 需为非空数组，允许的来源有 ' + sourceNames.join(', '));
    }
    return [...new Set(sources)];
  }

  /** 按 JSON 转义后的长度取完整字符前缀。 */
  function textPrefix(text, budget, charLimit = text.length) {
    let low = 0, high = Math.min(charLimit, text.length, Math.max(0, budget));
    if (JSON.stringify(text.slice(0, high)).length - 2 <= budget) low = high;
    while (low < high) {
      const mid = Math.ceil((low + high) / 2);
      if (JSON.stringify(text.slice(0, mid)).length - 2 <= budget) low = mid;
      else high = mid - 1;
    }
    if (low < text.length && /[\uD800-\uDBFF]/.test(text.charAt(low - 1)) && /[\uDC00-\uDFFF]/.test(text.charAt(low))) low--;
    return text.slice(0, low);
  }

  /** 为缩短的说明文字标记省略。 */
  function shortText(value, budget) {
    const text = String(value ?? '');
    const prefix = textPrefix(text, budget);
    return prefix.length === text.length ? text : prefix + '…';
  }

  /** 交替读取各组的同一名次。 */
  function interleave(groups) {
    const rows = [];
    const depth = Math.max(0, ...groups.map(group => group.length));
    for (let rank = 0; rank < depth; rank++) {
      for (const group of groups) if (rank < group.length) rows.push(group[rank]);
    }
    return rows;
  }

  /** 计入数组内条目及分隔符的开销。 */
  function rowSize(row) { return JSON.stringify(row).length + 1; }

  /** 给每组代表预留空间，再按排名补齐。 */
  function budgetRows(ranked, reserved, room, compact) {
    const selected = new Map();
    function keep(row, allowance, first) {
      const value = rowSize(row) <= allowance ? row : compact(row, allowance, first);
      if (!value || rowSize(value) > allowance) return;
      selected.set(row, value);
      room -= rowSize(value);
    }
    const first = [...new Set(reserved.filter(Boolean))].sort((a, b) => rowSize(a) - rowSize(b));
    first.forEach((row, index) => keep(row, Math.floor(room / (first.length - index)), true));
    for (const row of ranked) if (!selected.has(row)) keep(row, room, false);
    return selected;
  }

  /** 保留来源片段的原文、类型和提供方。 */
  function snippetView(value, provider, budget) {
    const original = String(value);
    const text = textPrefix(original, budget);
    return { source: 'snippet', provider: provider ? shortText(provider, 80) : null, text,
      textOmittedChars: text.length < original.length ? original.length - text.length : undefined };
  }

  /** 只按 IPC 返回的最终身份合并元数据。 */
  function mergeWork(byId, work, source, rank) {
    let row = byId.get(work.id);
    if (!row) {
      row = { workId: work.id, ranks: {}, typesBySource: {} };
      byId.set(work.id, row);
    }
    row.ranks[source] ??= rank;
    const type = work.type ? shortText(work.type, 80) : null;
    if (type) row.typesBySource[source] = type;
    row.type ||= type;
    row.title ||= shortText(work.title, 300);
    row.year ??= work.year ?? null;
    row.doi ||= work.doi || '';
    row.source ||= shortText(work.sourceName, 160);
    row.citedBy ??= work.citedBy ?? null;
    row.hasAbstract ||= !!work.hasAbstract;
    if (work.snippet && !row.snippet) row.snippet = snippetView(work.snippet, source, 320);
    row.alreadyInResearch ||= !!work.existed;
    row.alreadyInLibrary ||= !!work.inLibrary;
    if (work.pageUrl) row.pageUrl ||= work.pageUrl;
    if (work.oaUrl) row.oaUrl ||= work.oaUrl;
    return row;
  }

  /** 保留源内原始名次和跨源实际命中。 */
  function rankedGroups(routes) {
    const byId = new Map(), groups = new Map();
    for (const source of sourceNames) {
      const route = routes.find(item => item.source === source);
      if (!route?.works?.length) continue;
      const rows = new Set();
      route.works.forEach((work, index) => {
        if (work?.id) rows.add(mergeWork(byId, work, source, index + 1));
      });
      groups.set(source, [...rows]);
    }
    for (const row of byId.values()) {
      row.foundIn = Object.keys(row.ranks).join('+');
      if (new Set(Object.values(row.typesBySource)).size < 2) delete row.typesBySource;
    }
    return routes.map(route => groups.get(route.source) || []);
  }

  /** 缩减展示元数据，始终保留可用的身份。 */
  function compactWork(row, allowance) {
    const brief = { ...row, metadataTruncated: true };
    delete brief.pageUrl;
    delete brief.oaUrl;
    if (rowSize(brief) > allowance) {
      brief.title = shortText(brief.title, 100);
      brief.source = shortText(brief.source, 60);
    }
    if (rowSize(brief) > allowance) delete brief.doi;
    if (rowSize(brief) > allowance) delete brief.snippet;
    return brief;
  }

  /** 仅展示来源实际报告的非负整数。 */
  function knownCount(value) { return Number.isSafeInteger(value) && value >= 0 ? value : null; }

  /** 保留扫描计数，未知值与零分开。 */
  function scanCoverage(coverage = {}) {
    return { pagesScanned: knownCount(coverage.pagesScanned), recordsScanned: knownCount(coverage.recordsScanned),
      upstreamTotal: knownCount(coverage.upstreamTotal), exhausted: typeof coverage.exhausted === 'boolean' ? coverage.exhausted : null };
  }

  /** 汇总各路扫描范围和可展示的命中。 */
  function routeSummary(route, unique) {
    const { source } = route;
    const coverage = domesticSources.includes(source) || route.coverage ? scanCoverage(route.coverage || {}) : undefined;
    const received = route.ok || unique > 0 || route.status === 'scan_limit';
    const returned = received ? route.works?.length ?? 0 : null;
    const status = route.status || (!route.ok ? 'upstream_error' : returned ? 'ok' : coverage?.exhausted === false ? 'scan_limit' : 'empty');
    // shown、omitted 和 truncated 先按最长可能值预留空间。
    return { source, ok: !!route.ok, status: shortText(status, 64), coverage,
      count: route.ok ? knownCount(route.count) : null, stored: received ? knownCount(route.stored) : null,
      returned, shown: received ? unique : null, omitted: received ? unique : null, truncated: received ? false : null,
      error: route.error || !route.ok ? shortText(route.error || '未收到该来源的检索结果', 320) : undefined };
  }

  /** 汇总实际执行模式和兼容统计字段。 */
  function searchHeader(input, response, stats, yearNote, error) {
    const oa = stats.find(route => route.source === 'openalex');
    const cr = stats.find(route => route.source === 'crossref');
    const available = stats.filter(route => route.ok || route.returned > 0);
    const mode = available.length ? (oa?.ok && response?.mode === 'semantic' ? 'semantic' : 'keyword') : null;
    const method = mode === 'semantic' ? 'OpenAlex 语义检索' + (available.length > 1 ? '，其余来源按关键词检索' : '') : '关键词检索';
    const query = shortText(input.query, 640);
    const scanNote = stats.some(route => route.coverage) && 'coverage 记录已扫页数和记录数，upstreamTotal 为来源报告的结果数，可能包含筛除项。仅 exhausted=true 表示该查询已扫尽。scan_limit 表示已扫范围内无合格记录。遇到 verification_required，可指定该来源重试并在弹窗中完成人工验证';
    return {
      source: stats.map(route => labels[route.source]).join(' + ') + '（' + (mode ? method : '未取得检索结果') + '）',
      ok: available.length > 0, partial: available.length > 0 && stats.some(route => !route.ok),
      query, queryTruncated: query !== input.query || undefined, mode, requestedMode: mode !== input.mode ? input.mode : undefined,
      yearFrom: input.yearFrom, yearTo: input.yearTo, documentType: input.documentType,
      openalexTotal: oa?.count ?? null, crossrefTotal: cr?.count ?? null, crossrefOnly: cr?.returned ?? null,
      stored: available.length && available.every(route => route.stored != null) ? available.reduce((sum, route) => sum + route.stored, 0) : null,
      routes: stats, retrySources: stats.filter(route => !route.ok).map(route => route.source),
      omitted: stats.reduce((sum, route) => sum + (route.omitted || 0), 0), works: [],
      note: [yearNote, scanNote, 'foundIn 为本次命中渠道，ranks 为各源原始名次。snippet.text 为来源片段，摘要见 get_research_work.abstract。count 为已知总量，returned 为取回条数，shown 为展示条数，omitted 为取回去重后省略的条数。truncated 表示扫描、取回或展示有省略，null 为未知。crossrefOnly 为展示中仅 Crossref 命中的文献数。'].filter(Boolean).join('。'),
      error: error ? shortText(error, 480) : undefined
    };
  }

  /** 按真实展示数量更新各源截断状态。 */
  function finishSearch(out, groups, ranked, selected) {
    out.works = ranked.filter(row => selected.has(row)).map(row => selected.get(row));
    out.omitted = ranked.length - out.works.length;
    if (out.crossrefOnly != null) out.crossrefOnly = out.works.filter(row => row.foundIn === 'crossref').length;
    out.routes.forEach((route, index) => {
      if (route.returned == null) return;
      route.shown = groups[index].filter(row => selected.has(row)).length;
      route.omitted -= route.shown;
      const exhausted = route.coverage?.exhausted;
      const incomplete = exhausted === false || route.status === 'scan_limit' || (route.count != null && route.count > route.returned);
      route.truncated = route.omitted > 0 || incomplete ? true : exhausted === true || route.count != null ? false : null;
    });
    return JSON.stringify(out);
  }

  /** 为每个有独有候选的来源保留一个展示位。 */
  function searchResult(input, sources, response, yearNote, error) {
    const routes = sources.map(source => response?.routes?.find(route => route.source === source) || { source, ok: false, status: 'unavailable' });
    const groups = rankedGroups(routes);
    const ranked = [...new Set(interleave(groups))];
    const stats = routes.map((route, index) => routeSummary(route, groups[index].length));
    const out = searchHeader(input, response, stats, yearNote, error || response?.error);
    const reserved = groups.map((group, index) => group.find(row => row.foundIn === routes[index].source));
    const selected = budgetRows(ranked, reserved, toolBudget - JSON.stringify(out).length, compactWork);
    return finishSearch(out, groups, ranked, selected);
  }

  /** 缩减详情，整项省略放不下的链接或编号。 */
  function compactDetails(row) {
    row.title = shortText(row.title, 600);
    row.source = shortText(row.source, 200);
    row.type = shortText(row.type, 80);
    row.authors = row.authors.map(name => shortText(name, 100));
    row.keywords = row.keywords.map(word => shortText(word, 100));
    const fields = ['pageUrl', 'oaUrl', 'doi', ...nativeIdFields].filter(key => row[key]);
    fields.sort((a, b) => JSON.stringify(row[b]).length - JSON.stringify(row[a]).length);
    for (const key of fields) {
      if (JSON.stringify(row).length <= toolBudget) break;
      (row.omittedFields ||= []).push(key);
      if (nativeIdFields.includes(key)) delete row[key];
      else row[key] = '';
    }
  }

  /** 按预算分别展示来源摘要和检索片段。 */
  function workDetails(work, abstractLimit) {
    const text = String(work.abstract || '');
    const row = { workId: work.id, title: work.title, year: work.year, doi: work.doi || '',
      source: work.sourceName, type: work.type, citedBy: work.citedBy, pageUrl: work.pageUrl || '', oaUrl: work.oaUrl || '',
      authors: (work.authors || []).slice(0, 10).map(author => author.name), keywords: (work.keywords || []).slice(0, 10),
      abstract: '', abstractOmittedChars: text.length };
    for (const key of nativeIdFields) if (work[key]) row[key] = work[key];
    if (text && work.evidenceProviders?.abstract) row.abstractProvider = shortText(work.evidenceProviders.abstract, 80);
    if (work.snippet) row.snippet = snippetView(work.snippet, work.evidenceProviders?.snippet, 600);
    if (JSON.stringify(row).length > toolBudget) compactDetails(row);
    row.abstract = textPrefix(text, toolBudget - JSON.stringify(row).length, abstractLimit);
    row.abstractOmittedChars -= row.abstract.length;
    if (!row.abstractOmittedChars) delete row.abstractOmittedChars;
    return JSON.stringify(row);
  }

  const api = { sourceNames, domesticSources, internationalSources, documentTypes, selectSources, searchResult, workDetails,
    textPrefix, shortText, interleave, toolBudget, rowSize, budgetRows, scanCoverage };
  if (typeof module === 'object' && module.exports) module.exports = api;
  else window.LitAgentDiscovery = api;
}

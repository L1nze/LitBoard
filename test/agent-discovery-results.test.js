/* """通过真实工具注册与执行入口验证多源检索、结果归属和 JSON 预算。""" */
'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const { createTools } = require('../js/agenttools.js');
const { truncateOutput } = require('../js/agentcore.js');
const { selectSources, domesticSources, internationalSources } = require('../js/agentdiscovery.js');
const international = ['openalex', 'crossref', 'arxiv', 'pubmed', 'preprints'];
const domestic = ['cnki', 'wanfang', 'cqvip', 'pubscholar'];
const sources = [...international, ...domestic];
const context = { sessionId: 'session', turnId: 'turn' };
const escaped = '\u0000"\\\n𠮷';

/** 建立成功的单个来源回包。 */
function route(source, works = [], count = works.length) {
  return { source, ok: true, count, stored: works.length, works };
}

/** 解析经过核心输出上限的真实工具结果。 */
async function execute(tools, name, args) {
  const raw = await tools.execute(name, args, context);
  assert.ok(raw.length <= 11500, '完整序列化长度为 ' + raw.length);
  return JSON.parse(truncateOutput(raw));
}

/** 装配只提供聚合桥的测试工具。 */
function searchTools(routes, mode = 'keyword') {
  return createTools({ desktop: { researchSearchPapers: async () => ({ routes, mode }) } });
}

test('九源和文献类型进入模型 schema，摘要、片段及验证说明可见', () => {
  const definitions = Object.fromEntries(createTools({ desktop: {} }).tools.map(tool => [tool.function.name, tool.function]));
  const search = definitions.search_papers, find = definitions.find_literature, read = definitions.get_research_work;
  assert.deepEqual(domesticSources, domestic);
  assert.deepEqual(internationalSources, international);
  assert.deepEqual(search.parameters.properties.sources.items.enum, sources);
  assert.deepEqual(search.parameters.properties.documentType.enum, ['journal', 'master', 'doctoral']);
  assert.match(search.parameters.properties.documentType.description, /期刊.*硕士.*博士/);
  assert.equal(search.parameters.properties.sources.minItems, 1);
  assert.deepEqual(search.parameters.properties.mode.enum, ['keyword', 'semantic']);
  assert.deepEqual(search.parameters.required, ['query']);
  assert.match(search.description, /Europe PMC.*汉字.*知网.*万方.*coverage.*人工验证/);
  assert.match(read.description, /abstract.*snippet/);
  assert.match(find.description, /预印本.*知网.*万方/);
  assert.equal(find.parameters.properties.sources, undefined);
  assert.match(read.parameters.properties.workId.description, /W.*local:/);
  for (const definition of [search, find]) {
    assert.equal(definition.parameters.properties.sessionId, undefined);
    assert.equal(definition.parameters.properties.turnId, undefined);
  }
});

test('含汉字默认加知网和万方，显式来源保序去重并带上实际轮次', async () => {
  const calls = [];
  const desktop = { researchSearchPapers: async input => {
    calls.push(input);
    return { mode: input.mode, routes: selectSources(input.sources, input.query).map(source => route(source)) };
  } };
  const tools = createTools({ desktop });
  for (const [query, expected] of [['q', international], ['。かな', international], ['x'.repeat(2001) + '𠮷', [...international, 'cnki', 'wanfang']]]) {
    const out = await execute(tools, 'search_papers', { query, sessionId: 'spoof' });
    assert.deepEqual(out.routes.map(item => item.source), expected);
    assert.deepEqual(calls.at(-1), { ...context, query, mode: 'keyword', limit: 20, yearFrom: 2022, yearTo: null });
  }
  const selected = ['pubscholar', 'pubmed', 'cqvip'];
  const args = { query: '电池', sources: [...selected, 'pubmed'], documentType: 'master', yearFrom: 0, yearTo: 2025, mode: 'semantic', limit: 8 };
  const out = await execute(tools, 'search_papers', args);
  assert.deepEqual(calls.at(-1), { ...context, ...args, sources: selected, yearFrom: null });
  assert.equal(out.documentType, 'master');
  assert.deepEqual(out.routes.map(item => item.source), selected);
  assert.equal(out.mode, 'keyword');
  assert.equal(out.openalexTotal, null);
  assert.equal(out.crossrefTotal, null);
  assert.equal(out.crossrefOnly, null);
  assert.doesNotMatch(out.source, /语义检索/);
});

test('无效来源或文献类型在联网前返回可解析错误', async () => {
  let calls = 0;
  const tools = createTools({ desktop: { researchSearchPapers: async () => { calls++; } } });
  for (const invalid of [null, [], 'pubmed', {}, [null], ['arxiv', 'other'], ['PubMed'], [escaped.repeat(10000)]]) {
    const out = await execute(tools, 'search_papers', { query: 'q', sources: invalid });
    assert.match(out.error, /sources/);
  }
  for (const documentType of [null, '', 'thesis', ['journal'], escaped.repeat(10000)]) {
    const out = await execute(tools, 'search_papers', { query: 'q', documentType });
    assert.match(out.error, /documentType/);
  }
  assert.equal(calls, 0);
});

test('跨源合并以最终 workId 为准，保留各源名次、类型和实际命中', async () => {
  const article = { id: 'local:shared', title: 'Same title', doi: '10.1234/a', type: 'article' };
  const other = { id: 'local:other', title: article.title, doi: '10.1234/b', type: 'preprint' };
  const routes = [route('openalex', [article, article]), route('crossref', [other, { ...article, hasAbstract: true }]),
    route('arxiv', [other, { ...article, type: 'preprint', pageUrl: 'https://arxiv.org/abs/1234', snippet: 'List excerpt' }]),
    route('pubmed', [{ ...article, inLibrary: true }]), route('preprints', [other])];
  const out = await execute(searchTools(routes), 'search_papers', { query: 'x' });
  assert.deepEqual(out.works.map(row => row.workId), [article.id, other.id]);
  const [first, second] = out.works;
  assert.equal(first.foundIn, 'openalex+crossref+arxiv+pubmed');
  assert.deepEqual(first.ranks, { openalex: 1, crossref: 2, arxiv: 2, pubmed: 1 });
  assert.equal(first.hasAbstract, true);
  assert.deepEqual(first.snippet, { source: 'snippet', provider: 'arxiv', text: 'List excerpt' });
  assert.equal(first.alreadyInLibrary, true);
  assert.equal(first.pageUrl, 'https://arxiv.org/abs/1234');
  assert.equal(first.type, 'article');
  assert.equal(first.typesBySource.arxiv, 'preprint');
  assert.equal(second.foundIn, 'crossref+arxiv+preprints');
  assert.equal(second.type, 'preprint');
  assert.deepEqual([out.routes[0].returned, out.routes[0].shown, out.routes[0].omitted], [2, 1, 0]);
});

test('零命中、未知总量、失败和上游截断逐源可辨', async () => {
  const failure = { source: 'openalex', ok: false, count: 0, works: [], error: 'HTTP 429' };
  const routes = [failure, route('crossref'), route('arxiv', [], null), route('pubmed', [{ id: 'W1' }], 500)];
  const out = await execute(searchTools(routes, 'semantic'), 'search_papers', { query: 'X', mode: 'semantic' });
  assert.equal(out.ok, true);
  assert.equal(out.partial, true);
  assert.equal(out.openalexTotal, null);
  assert.equal(out.crossrefTotal, 0);
  assert.deepEqual(out.routes.map(row => row.ok), [false, true, true, true, false]);
  assert.deepEqual(out.routes.map(row => row.count), [null, 0, null, 500, null]);
  assert.deepEqual(out.routes.map(row => row.truncated), [null, false, null, true, null]);
  assert.deepEqual(out.routes.map(row => row.returned), [null, 0, 0, 1, null]);
  assert.equal(out.routes[0].error, 'HTTP 429');
  assert.equal(out.works[0].foundIn, 'pubmed');
  assert.equal(out.requestedMode, 'semantic');
  assert.equal(out.mode, 'keyword');
});

/** 构造各源独有工作只排在末位的结果。 */
function crowdedRoute(source) {
  const works = Array.from({ length: 20 }, (_, index) => ({
    id: index === 19 ? 'local:' + source : 'W' + index, title: 'Title ' + index + escaped.repeat(120),
    sourceName: source + escaped.repeat(40), type: source === 'preprints' || source === 'arxiv' ? 'preprint' : 'article',
    snippet: escaped.repeat(200), pageUrl: 'https://example.org/' + 'a'.repeat(600), oaUrl: 'https://example.org/' + 'b'.repeat(700)
  }));
  const coverage = { pagesScanned: 2, recordsScanned: 40, upstreamTotal: 1000, exhausted: false };
  return { ...route(source, works, 1000), coverage: domestic.includes(source) ? coverage : undefined };
}

test('11500 字符内展示九路末位独有候选，并准确报告各源及全局省略数', async () => {
  const tools = searchTools(sources.map(crowdedRoute));
  const out = await execute(tools, 'search_papers', { query: escaped.repeat(10000), sources });
  assert.equal(out.routes.length, 9);
  assert.ok(out.works.length < 28);
  assert.equal(out.omitted, 28 - out.works.length);
  assert.equal(out.queryTruncated, true);
  for (const item of out.routes) {
    const visible = out.works.filter(row => Object.hasOwn(row.ranks, item.source));
    assert.ok(visible.some(row => row.foundIn === item.source && row.ranks[item.source] === 20));
    assert.deepEqual(visible.map(row => row.ranks[item.source]), visible.map(row => row.ranks[item.source]).sort((a, b) => a - b));
    assert.equal(item.shown, visible.length);
    assert.equal(item.omitted, 20 - item.shown);
    assert.equal(item.truncated, true);
  }
});

test('长查询、逐源超长错误和整次 IPC 拒绝均保留合法 JSON 与已知原因', async () => {
  const query = 'query ' + escaped.repeat(16000), error = 'HTTP 503 ' + escaped.repeat(16000);
  const coverage = { pagesScanned: 1, recordsScanned: 20, upstreamTotal: null, exhausted: false, upstreamMessage: error };
  const statuses = ['verification_required', 'closed', 'timeout', 'upstream_error'];
  const routes = sources.map(source => ({ source, ok: false, works: [], error, status: statuses[domestic.indexOf(source)], coverage }));
  const tools = createTools({ desktop: { researchSearchPapers: async input => {
    assert.equal(input.query, query);
    if (input.sources?.length === 1) throw new Error(error);
    return { routes, mode: 'keyword' };
  } } });
  const failed = await execute(tools, 'search_papers', { query, sources });
  assert.equal(failed.ok, false);
  assert.equal(failed.routes.length, 9);
  assert.deepEqual(failed.routes.slice(5).map(row => row.status), statuses);
  assert.deepEqual(failed.routes[5].coverage, { pagesScanned: 1, recordsScanned: 20, upstreamTotal: null, exhausted: false });
  assert.ok(failed.routes.every(row => row.count === null && row.error.startsWith('HTTP 503')));
  assert.equal(failed.queryTruncated, true);
  assert.ok(query.startsWith(failed.query.slice(0, -1)));
  const rejected = await execute(tools, 'search_papers', { query, sources: ['arxiv'] });
  assert.match(rejected.error, /^HTTP 503/);
  assert.equal(rejected.routes[0].count, null);
  assert.equal(rejected.routes[0].status, 'unavailable');
  assert.equal(rejected.mode, null);
});

/** 构造保留片段原文与提供方的真实候选形状。 */
function evidenceCandidate(index, rank, text) {
  return { workId: 'local:' + index + '-' + rank, title: 'Evidence ' + rank, type: 'preprint',
    sources: ['library', 'preprints'], venue: 'Repository', pageUrl: 'https://example.org/' + 'x'.repeat(300),
    evidence: { verdict: 'partial', source: 'snippet', provider: 'preprints', polarityMismatch: true, note: '', text } };
}

/** 准备十二个论点，每条有十篇候选。 */
function evidenceFixture(quote, label) {
  const claims = Array.from({ length: 12 }, (_, i) => ({ claim: label(i), summary: { status: 'partial' },
    candidates: Array.from({ length: 10 }, (_, rank) => evidenceCandidate(i, rank, quote)) }));
  return { claims, providerStats: { preprints: true }, remoteClaimsCovered: 4, remoteClaimsSkipped: 8,
    candidateTotal: 120, routeFailures: [], notes: [] };
}

test('find_literature 保留每条论点、优先证据原文、真实渠道和省略数，并透传轮次', async () => {
  const quote = '“Original excerpt.”\n'.repeat(8), result = evidenceFixture(quote, i => 'Claim ' + i);
  let request;
  const tools = createTools({ desktop: { researchFindLiterature: async input => { request = input; return result; } } });
  const claims = result.claims.map(row => row.claim);
  const out = await execute(tools, 'find_literature', { claims, sessionId: 'spoof', sources: ['arxiv'] });
  assert.equal(request.sessionId, context.sessionId);
  assert.equal(request.turnId, context.turnId);
  assert.equal(request.sources, undefined);
  assert.equal(request.yearFrom, null);
  assert.deepEqual(out.claims.map(row => row.claim), claims);
  assert.ok(out.omittedCandidates > 0);
  assert.equal(out.omittedCandidates, out.claims.reduce((sum, row) => sum + row.omittedCandidates, 0));
  out.claims.forEach((row, index) => {
    const first = row.candidates[0];
    assert.equal(first.workId, 'local:' + index + '-0');
    assert.equal(first.type, 'preprint');
    assert.deepEqual(first.foundIn, ['library', 'preprints']);
    assert.deepEqual(first.evidence, result.claims[index].candidates[0].evidence);
    assert.equal(row.omittedCandidates + row.candidates.length, 10);
  });
});

test('超长论点、故障和证据按序列化长度缩减，节选只含原文且可核对省略字符', async () => {
  const quote = 'Verbatim\n' + escaped.repeat(1200), result = evidenceFixture(quote, i => 'Claim ' + i + ' ' + escaped.repeat(1500));
  const channels = ['openalex-semantic', 'openalex-keyword', 'arxiv', 'crossref', 'preprints', 'pubmed', 'cnki', 'wanfang', 'library', 'library-vector', 'semanticscholar', 'web'];
  for (const claim of result.claims) {
    claim.summary.note = quote;
    for (const row of claim.candidates) { row.title = quote; row.sources = channels; row.evidence.note = quote; }
  }
  result.routeFailures = Array.from({ length: 24 }, (_, i) => ({ route: 'arxiv', claim: result.claims[i % 12].claim, error: quote }));
  result.notes = Array.from({ length: 10 }, () => quote);
  const tools = createTools({ desktop: { researchFindLiterature: async () => result } });
  const out = await execute(tools, 'find_literature', { text: 'claims' });
  assert.equal(out.claims.length, 12);
  assert.equal(out.routeFailures.length + out.omittedRouteFailures, 24);
  assert.equal(out.notes.length + out.omittedNotes, 10);
  assert.equal(out.remoteClaimsSkipped, 8);
  out.claims.forEach((row, i) => {
    assert.ok(result.claims[i].claim.startsWith(row.claim));
    assert.equal(row.claimOmittedChars + row.claim.length, result.claims[i].claim.length);
    assert.deepEqual(row.candidates[0].foundIn, channels);
    const e = row.candidates[0].evidence;
    assert.ok(e.text.length > 0 && quote.startsWith(e.text));
    assert.equal(e.text.length + e.textOmittedChars, quote.length);
    assert.deepEqual([e.provider, e.source, e.verdict], ['preprints', 'snippet', 'partial']);
  });
});

test('find_literature 在整次检索报错时也能完整解析错误原因', async () => {
  const error = '检索失败 ' + escaped.repeat(9000);
  for (const bridge of [async () => { throw new Error(error); }, async () => ({ error })]) {
    const tools = createTools({ desktop: { researchFindLiterature: bridge } });
    const out = await execute(tools, 'find_literature', { claims: ['Claim'] });
    assert.match(out.error, /^检索失败/);
  }
});

test('详情保留四种原生编号，超预算编号整项省略', async () => {
  const ids = { cnkiId: 'CMFD.1024012345', wanfangId: 'thesis_D01234567', cqvipId: '7123456789', pubscholarId: 'aB09Qw' };
  const work = { id: 'local:native', ...ids };
  const tools = createTools({ desktop: { researchGetWorks: async () => [work] } });
  const read = () => execute(tools, 'get_research_work', { workId: work.id });
  const normal = await read();
  for (const [key, id] of Object.entries(ids)) assert.equal(normal[key], id);
  work.wanfangId = escaped.repeat(4000);
  const bounded = await read();
  assert.deepEqual(bounded.omittedFields, ['wanfangId']);
  assert.equal(bounded.wanfangId, undefined);
  assert.equal(bounded.pubscholarId, ids.pubscholarId);
});

test('get_research_work 支持两种身份并按预算输出可用链接、摘要及读取错误', async () => {
  const paper = { abstract: '\u0000'.repeat(5000), snippet: escaped.repeat(3000), pageUrl: 'https://example.org/article', oaUrl: 'https://example.org/paper.pdf' };
  const tools = createTools({ desktop: { researchGetWorks: async ([id]) => {
    if (id === 'missing') return [];
    if (id === 'failure') throw new Error(escaped.repeat(14000));
    return [{ ...paper, id }];
  } } });
  for (const workId of ['W123', 'local:abc']) {
    const out = await execute(tools, 'get_research_work', { workId });
    assert.equal(out.workId, workId);
    assert.equal(out.pageUrl, paper.pageUrl);
    assert.equal(out.oaUrl, paper.oaUrl);
    assert.ok(out.abstract.length > 0 && out.abstract.length <= 2000);
    assert.equal(out.abstract.length + out.abstractOmittedChars, paper.abstract.length);
    assert.equal(out.snippet.source, 'snippet');
    assert.equal(out.snippet.provider, null);
    assert.ok(out.snippet.text && paper.snippet.startsWith(out.snippet.text));
    assert.equal(out.snippet.text.length + out.snippet.textOmittedChars, paper.snippet.length);
  }
  paper.abstract = '';
  paper.oaUrl += 'a'.repeat(20000);
  const out = await execute(tools, 'get_research_work', { workId: 'W123' });
  assert.deepEqual(out.omittedFields, ['oaUrl']);
  assert.equal(out.pageUrl, paper.pageUrl);
  assert.equal(out.abstract, '');
  assert.ok((await execute(tools, 'get_research_work', { workId: 'missing' })).error);
  assert.ok((await execute(tools, 'get_research_work', { workId: 'failure' })).error);
});

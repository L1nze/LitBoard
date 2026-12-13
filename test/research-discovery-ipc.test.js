/* """用固定 HTTP 响应和临时数据库验证助手发现论文、核对证据与正式收藏。""" */
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const path = require('node:path');
const os = require('node:os');
const vm = require('node:vm');
const Module = require('node:module');
const { createTools } = require('../js/agenttools.js');
const { createResearchNet } = require('../electron/research-net.js');
const { createLibraryDb } = require('../electron/db.js');
const { createResearchDb } = require('../electron/research-db.js');
const operations = require('../electron/agent-operations.js');
const handlers = new Map(), sender = {};
const doi = '10.5555/sleep-duration';
const title = 'A cohort study of sleep duration and alertness';
const quote = 'Longer sleep duration improves daytime alertness in this cohort.';
const methods = ['newPaper', 'remapAnnotationAttachments', 'pdfRenameTargets', 'addPapers', 'getById', 'validFolderId',
  'collectionFolderId', 'workToDraft', 'applyResearchIds', 'collectConfirmedWorks', 'collectWorks'];

/** 装配可信窗口发起的真实 IPC 处理函数。 */
function registerIpc() {
  const load = Module._load;
  Module._load = function (request) {
    if (request === 'electron') return { app: {}, ipcMain: { handle: (ch, fn) => handlers.set(ch, fn) } };
    return load.apply(this, arguments);
  };
  try {
    const ctx = require('../electron/ipc/context.js');
    ctx.mainWindow = { isDestroyed: () => false, webContents: sender };
    ctx.startupLog = () => {};
    require('../electron/ipc/research.js').register();
    return ctx;
  } finally { Module._load = load; }
}
const ctx = registerIpc();
/** 模拟渲染层通过 preload 发起的调用。 */
async function invoke(channel, input) { return handlers.get('research:' + channel)({ sender, senderFrame: null }, input); }

/** 构造 PubMed 的文章级响应。 */
function pubmedXml() {
  return `<PubmedArticleSet><PubmedArticle><MedlineCitation><PMID>44123456</PMID><Article>
    <Journal><JournalIssue><PubDate><Year>2024</Year></PubDate></JournalIssue><Title>Sleep Journal</Title></Journal>
    <ArticleTitle>${title}</ArticleTitle><Abstract><AbstractText Label="RESULTS">${quote}</AbstractText></Abstract>
    <AuthorList><Author><CollectiveName>Sleep Study Group</CollectiveName></Author></AuthorList><Language>eng</Language>
    </Article></MedlineCitation><PubmedData><ArticleIdList><ArticleId IdType="doi">${doi}</ArticleId>
    </ArticleIdList></PubmedData></PubmedArticle></PubmedArticleSet>`;
}

/** 构造含版本号的 arXiv Atom 条目。 */
function arxivFeed() {
  return `<feed xmlns="http://www.w3.org/2005/Atom" xmlns:opensearch="http://a9.com/-/spec/opensearch/1.1/">
    <opensearch:totalResults>1</opensearch:totalResults><entry><id>http://arxiv.org/abs/2402.01001v2</id>
    <title>Sleep measurements with wearable sensors</title><published>2024-02-02T12:00:00Z</published>
    <summary>Wearable sensors measured night-time activity.</summary><author><name>A Researcher</name></author>
    <link rel="alternate" href="https://arxiv.org/abs/2402.01001v2"/>
    <link title="pdf" type="application/pdf" href="https://arxiv.org/pdf/2402.01001v2"/></entry></feed>`;
}

/** 响应各学术来源的固定公开接口形态。 */
function upstream(url) {
  const { hostname, pathname } = new URL(url);
  if (hostname === 'export.arxiv.org') return new Response(arxivFeed());
  if (pathname.includes('esearch.fcgi')) return Response.json({ esearchresult: { idlist: ['44123456'], count: '1' } });
  if (pathname.includes('efetch.fcgi')) return new Response(pubmedXml());
  if (hostname === 'api.openalex.org') return Response.json({ meta: { count: 1 }, results: [
    { id: 'https://openalex.org/W41234', doi, title, publication_year: 2024, type: 'article' }] });
  if (hostname === 'api.crossref.org') return Response.json({ message: { 'total-results': 1, items: [
    { DOI: doi, title: [title], type: 'journal-article', published: { 'date-parts': [[2024]] } }] } });
  if (hostname === 'api.semanticscholar.org') return Response.json({ total: 0, data: [] });
  if (hostname === 'www.ebi.ac.uk') return Response.json({ hitCount: 1, resultList: { result: [
    { source: 'PPR', id: 'PPR101234', title: 'A sleep diary for shift workers', pubYear: '2024',
      firstPublicationDate: '2024-02-03', bookOrReportDetails: { publisher: 'medRxiv' }, abstractText: 'We studied shift schedules.' }] } });
  throw new Error('测试未声明的请求 ' + url);
}

/** 将正式库收藏函数接到临时库。 */
async function collectBridge(desktop, db) {
  const source = await fs.readFile(path.join(__dirname, '../js/app.js'), 'utf8');
  const code = methods.map(name => source.match(new RegExp('^  (?:async )?function ' + name + '\\([^\\n]*\\) \\{[\\s\\S]*?^  \\}', 'm'))[0]);
  const state = await db.loadState();
  state.folders = [{ id: 'research', name: '调研' }];
  let id = 0;
  const renderer = { desktop, state, uid: () => 'p' + ++id, T: text => text, renderAll() {},
    window: { LitModel: require('../js/model.js'), LitDedupe: require('../js/dedupe.js') },
    save() { db.saveState(state); ctx.lastLibraryWriteAt++; }, waitForLocalSave: async () => true, dlgConfirm: async () => true };
  vm.runInNewContext(code.join('\n'), renderer);
  return renderer.collectWorks;
}

/** 为每个用例建立独立正式库与调研库。 */
async function fixture(t, handler = upstream, browserSearch) {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'lb-discovery-'));
  const db = createResearchDb({ dir: path.join(dir, 'research') });
  const library = createLibraryDb(path.join(dir, 'library'));
  await Promise.all([db.open(), library.open()]);
  t.after(async () => { db.close(); await library.close(); await fs.rm(dir, { recursive: true, force: true }); });
  let now = 0;
  const calls = [];
  const net = createResearchNet({ browserSearch, getConfig: async () => ({}), now: () => now, sleep: async ms => { now += ms; },
    fetch: async (url, init) => { calls.push(new URL(url)); return handler(url, init); } });
  Object.assign(ctx, { researchDb: db, researchNet: net, libraryDb: library, researchEmbedder: null,
    embedService: { resolveTarget: async () => ({ ok: false }) }, lastLibraryWriteAt: ctx.lastLibraryWriteAt + 1 });
  const desktop = { researchSearchPapers: args => invoke('search-papers', args), researchGetWorks: ids => invoke('get-works', ids),
    researchFindLiterature: args => invoke('find-literature', args) };
  const tools = createTools({ desktop, includeWrite: true, collectWorks: await collectBridge(desktop, library) });
  const run = async (name, args) => JSON.parse(await tools.execute(name, args, { sessionId: 'test', turnId: 't' }));
  return { run, db, library, calls };
}

test('指定来源走真实 PubMed 两步请求，五源重复结果使用可读回、可收藏的身份', async t => {
  const { run, db, library, calls } = await fixture(t);
  const args = { query: 'sleep duration' };
  const single = await run('search_papers', { ...args, sources: ['pubmed'] });
  assert.deepEqual(calls.map(url => url.pathname.split('/').pop()), ['esearch.fcgi', 'efetch.fcgi']);
  const first = single.works[0];
  assert.match(first.workId, /^local:/);
  assert.equal(first.alreadyInResearch, false);
  const initial = await run('get_research_work', { workId: first.workId });
  assert.ok(initial.abstract.includes(quote));
  assert.equal(initial.abstractProvider, 'pubmed');
  const found = await run('search_papers', args);
  assert.equal(found.routes.length, 5);
  assert.equal(found.works.length, 3);
  const shared = found.works.find(row => row.workId === first.workId);
  assert.equal(shared.foundIn, 'openalex+crossref+pubmed');
  assert.equal(shared.alreadyInResearch, true);
  assert.equal(shared.alreadyInLibrary, false);
  assert.equal(db.findByExtId('openalex', 'W41234'), first.workId);
  const ids = found.works.map(row => row.workId);
  const collection = await run('collect_papers', { workIds: ids, folderId: 'research' });
  assert.equal(collection.added, 3);
  const papers = (await library.loadState()).papers;
  assert.deepEqual(new Set(papers.flatMap(paper => paper.researchIds)), new Set(ids));
  assert.equal(papers.filter(paper => paper.entryType === 'preprint' && paper.url).length, 2);
  const again = await run('search_papers', args);
  assert.ok(again.works.every(row => row.alreadyInResearch && row.alreadyInLibrary));
  assert.equal((await run('collect_papers', { workIds: ids, folderId: 'research' })).added, 0);
});

test('论点预算、跨论点多源归属、预印本及单源失败保留到模型输出', async t => {
  const { run, calls } = await fixture(t, url => new URL(url).hostname === 'api.crossref.org' ? new Response('', { status: 400 }) : upstream(url));
  const result = await run('find_literature', { claims: ['Sleep duration improves daytime alertness', 'How were the measurements taken?'],
    perClaim: 5, remoteClaimBudget: 1 });
  assert.equal(result.remoteClaimsCovered, 1);
  assert.equal(result.remoteClaimsSkipped, 1);
  assert.equal(calls.filter(url => url.pathname.includes('esearch.fcgi')).length, 1);
  const study = result.claims[0].candidates.find(row => row.doi === doi);
  assert.equal(study.evidence.verdict, 'supports');
  assert.equal(study.evidence.source, 'abstract');
  assert.equal(study.evidence.provider, 'pubmed');
  assert.ok(study.evidence.text.includes(quote));
  assert.ok(study.foundIn.includes('pubmed') && study.foundIn.includes('openalex-keyword'));
  assert.ok(!study.foundIn.includes('all'));
  assert.ok(result.claims[0].candidates.some(row => row.type === 'preprint'));
  assert.ok(result.routeFailures.some(row => row.route === 'crossref'));
});

const gardens = '城市绿地与夏季地表温度';
const domesticRows = {
  cnki: { cnkiId: 'CMFD.1024012345', type: 'master-thesis', pageUrl: 'https://kns.cnki.net/kcms/detail/detail.aspx?dbcode=CMFD&filename=1024012345' },
  wanfang: { wanfangId: 'thesis_D01234567', type: 'master-thesis', pageUrl: 'https://d.wanfangdata.com.cn/thesis/D01234567' },
  cqvip: { cqvipId: '7123456789', type: 'journal-article', pageUrl: 'https://qikan.cqvip.com/Qikan/Article/Detail?id=7123456789' },
  pubscholar: { pubscholarId: '0123456789abcdef'.repeat(4), type: 'journal-article', pageUrl: 'https://pubscholar.cn/articles/' + '0123456789abcdef'.repeat(4) }
};

/** 记录各站点请求，只提供正式题录和可核实的摘要。 */
function domesticBrowser(log) {
  return async (source, params) => {
    log.push({ source, params });
    const row = { ...domesticRows[source], title: gardens, year: 2024, sourceName: '城市环境学报',
      abstract: '城市绿地显著降低夏季地表温度。', snippet: '城市绿地影响…', authors: [{ name: '王宁' }] };
    const coverage = { pagesScanned: 1, recordsScanned: 1, upstreamTotal: 1, exhausted: true };
    return { count: 1, coverage, results: [row] };
  };
}

test('中文默认渠道与显式选源可读回，硕士论文无 DOI 仍可准确收藏', async t => {
  const log = [];
  const { run, calls, library } = await fixture(t, upstream, domesticBrowser(log));
  for (const source of Object.keys(domesticRows)) {
    const out = await run('search_papers', { query: gardens, sources: [source], limit: 2 });
    assert.deepEqual(out.routes.map(route => [route.source, route.status]), [[source, 'ok']]);
    assert.equal(out.routes[0].coverage.recordsScanned, 1);
    const detail = await run('get_research_work', { workId: out.works[0].workId });
    assert.equal(detail.abstract, '城市绿地显著降低夏季地表温度。');
    assert.deepEqual(out.works[0].snippet, { source: 'snippet', provider: source, text: '城市绿地影响…' });
    assert.deepEqual(detail.snippet, out.works[0].snippet);
    assert.ok(detail.pageUrl);
    assert.equal(detail.abstractProvider, source);
  }
  const masters = await run('search_papers', { query: gardens, sources: ['cnki'], yearFrom: 2023, documentType: 'master' });
  assert.equal(log.at(-1).params.documentType, 'master');
  assert.equal(log.at(-1).params.allowInteraction, true);
  assert.equal((await run('collect_papers', { workIds: [masters.works[0].workId], folderId: 'research' })).added, 1);
  assert.equal((await library.loadState()).papers[0].entryType, 'mastersthesis');
  assert.equal(calls.length, 0);
  const all = await run('search_papers', { query: gardens });
  assert.deepEqual(log.slice(-2).map(hit => [hit.source, hit.params.allowInteraction]), [['cnki', false], ['wanfang', false]]);
  assert.equal(all.routes.length, 7);
});

test('待验证与扫描未命中分别报告，错误不阻塞其他中文渠道', async t => {
  const browser = async source => {
    if (source === 'pubscholar') throw Object.assign(new Error('请在 PubScholar 完成验证'), { code: 'verification_required' });
    if (source === 'cnki') return { count: null, results: [], coverage: { pagesScanned: 1, recordsScanned: 2, upstreamTotal: 2, exhausted: true } };
    return { count: null, results: [], coverage: { pagesScanned: 3, recordsScanned: 60, upstreamTotal: 500, exhausted: false } };
  };
  const { run, calls, db } = await fixture(t, upstream, browser);
  const out = await run('search_papers', { query: gardens, sources: ['pubscholar', 'wanfang', 'cnki'], documentType: 'doctoral' });
  assert.deepEqual(out.routes.map(item => item.status), ['verification_required', 'scan_limit', 'scan_limit']);
  assert.deepEqual(out.retrySources, ['pubscholar']);
  assert.equal(out.routes[2].coverage.exhausted, true);
  assert.equal(out.routes[2].count, null);
  assert.equal(out.routes[1].coverage.upstreamTotal, 500);
  assert.equal(out.routes[1].count, null);
  assert.equal(out.partial, true);
  assert.deepEqual([db.stats().total, calls.length], [0, 0]);
});

test('中文论点保留知网验证状态和万方实际扫描范围', async t => {
  const coverage = { pagesScanned: 3, recordsScanned: 60, upstreamTotal: 500, exhausted: false };
  const browser = async source => {
    if (source === 'cnki') throw Object.assign(new Error('请在知网完成验证'), { code: 'verification_required' });
    return { count: null, results: [], coverage };
  };
  await fixture(t, upstream, browser);
  const out = await invoke('find-literature', { claims: [gardens], sessionId: 'claim-coverage', turnId: 'once' });
  const routes = out.claims[0].routes.filter(route => ['cnki', 'wanfang'].includes(route.id));
  assert.deepEqual(routes.map(route => route.status), ['verification_required', 'scan_limit']);
  assert.deepEqual(routes[1].coverage, coverage);
});

test('中文论点同时有英文译文时，国内来源只查询原论点并保留证据来源', async t => {
  const log = [];
  const { run } = await fixture(t, upstream, domesticBrowser(log));
  const claim = '城市绿地显著降低夏季地表温度';
  const out = await run('find_literature', { claims: [claim, '另一个待查的论点'], claimsEn: ['Urban greenery cools surfaces'], remoteClaimBudget: 1 });
  assert.deepEqual(log.map(hit => [hit.source, hit.params.query]), [['cnki', claim], ['wanfang', claim]]);
  assert.ok(log.every(hit => !hit.params.allowInteraction));
  assert.equal(out.remoteClaimsSkipped, 1);
  assert.ok(out.claims[0].candidates.some(row => row.foundIn.includes('cnki') && row.evidence.provider === 'cnki'));
});

test('跨站后补同一 DOI 时保留旧收藏状态，重复收藏仍是原条目', async t => {
  const sharedDoi = '10.5555/gardens-thesis';
  let wanfangDoi = '';
  const browser = async source => ({ count: 1, results: [{ ...domesticRows[source], title: gardens,
    doi: source === 'cnki' ? sharedDoi : wanfangDoi, year: 2024 }] });
  const { run, library } = await fixture(t, upstream, browser);
  const search = async source => (await run('search_papers', { query: gardens, sources: [source] })).works[0];
  const prior = await search('wanfang');
  const collected = await run('collect_papers', { workIds: [prior.workId], folderId: 'research' });
  const owner = await search('cnki');
  assert.notEqual(owner.workId, prior.workId);
  wanfangDoi = sharedDoi;
  const merged = await search('wanfang');
  assert.equal(merged.workId, owner.workId);
  assert.equal(merged.alreadyInLibrary, true);
  const again = await run('collect_papers', { workIds: [merged.workId], folderId: 'research' });
  assert.equal(again.added, 0);
  assert.equal(again.items[0].paperId, collected.items[0].paperId);
  assert.equal((await library.loadState()).papers.length, 1);
});

test('较晚到达的后台回填保留新来源已取得的完整摘要', async t => {
  const { run, db } = await fixture(t);
  let finish;
  const row = { id: 'W12345', doi, title, year: 2024 };
  const empty = async () => ({ count: 0, results: [] });
  Object.assign(ctx.researchNet, { searchOpenAlex: async () => ({ count: 1, results: [row] }),
    searchCrossref: empty, searchArxiv: empty, searchPubmed: empty, searchPreprints: empty,
    backfillAbstracts: () => new Promise(resolve => { finish = resolve; }) });
  await run('search_papers', { query: 'sleep' });
  ctx.researchNet.searchPubmed = async () => ({ count: 1, results: [{ doi, title, pmid: '44123456', abstract: quote }] });
  await run('search_papers', { query: 'sleep', sources: ['pubmed'] });
  finish({ results: [{ id: row.id, abstract: 'Earlier preview', source: 'crossref' }] });
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(db.getWorks([row.id])[0].abstract, quote);
});

for (const [id, method] of Object.entries({ papers:'searchPubmed', openalex:'searchOpenAlex',
  semanticscholar:'searchSemanticScholar', crossref:'searchCrossref', scopus:'searchScopus' })) {
  test('停止检索后不写入返回过晚的候选 ' + id, async t => {
    const { db } = await fixture(t);
    const started = Promise.withResolvers(), delayed = Promise.withResolvers();
    ctx.researchNet[method] = ({signal}) => { started.resolve(signal); return delayed.promise; };
    const work = invoke('search-' + id, {query:'sleep', sources:['pubmed'], sessionId:'stop', turnId:id});
    const signal = await started.promise;
    operations.cancel('stop', id);
    await assert.rejects(work, { name: 'AbortError' });
    assert.ok(signal.aborted);
    delayed.resolve({count:1, hits:[{title}], results:[{pmid:'44123456', title, abstract:quote}]});
    await new Promise(resolve => setImmediate(resolve));
    assert.equal(db.queryWorks({q:'', limit:4}).works.length, 0);
  });
}

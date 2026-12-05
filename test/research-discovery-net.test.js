/* """用固定 fetch 响应验证学术来源的查询、元数据、错误分类、节流与取消。""" */
'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const { createResearchNet } = require('../electron/research-net.js');
const req = { query: 'thermal sensors' };
const emptyRows = { count: 0, results: [] };
const methods = ['searchArxiv', 'searchPubmed', 'searchPreprints', 'searchCrossref', 'searchSemanticScholar', 'searchOpenAlex'];

/** 用可观测时钟依次返回本地固定响应。 */
function fixture(responses, options = {}) {
  const calls = [];
  let now = 0;
  const net = createResearchNet({
    now: () => now, sleep: async ms => { now += ms; }, ...options,
    fetch: (url, init) => {
      const response = responses[calls.length];
      calls.push({ url: new URL(url), at: now, signal: init.signal });
      if (!response) throw new Error('未声明的夹具请求 ' + url);
      return response;
    }
  });
  return { net, calls };
}

/** 生成支持任意命名空间前缀的 Atom feed。 */
function feed(entries = '', count = 0) {
  return `<a:feed xmlns:a="http://www.w3.org/2005/Atom" xmlns:o="http://a9.com/-/spec/opensearch/1.1/" xmlns:x="http://arxiv.org/schemas/atom"><o:totalResults>${count}</o:totalResults>${entries}</a:feed>`;
}

/** 生成更新日期与首发日期不同的旧式或新式条目。 */
function entry(id, date) {
  return `<a:entry xml:lang="en"><a:id>http://arxiv.org/abs/${id}</a:id><a:title>Heat &amp; light</a:title>
    <a:published>${date}T12:00:00Z</a:published><a:updated>2026-12-01T00:00:00Z</a:updated>
    <a:summary><![CDATA[Two sensors]]> measured &#945;.</a:summary><a:author><a:name>J. Doe</a:name></a:author>
    <x:doi>https://doi.org/10.1234/HEAT</x:doi><x:journal_ref>Later issue 9</x:journal_ref>
    <a:link type="application/pdf" href="https://foreign.example/wrong.pdf"/>
    <a:link title="pdf" href="http://arxiv.org/pdf/${id}.pdf"/></a:entry>`;
}

/** 生成 PubMed 文章及只属于参考文献的元数据。 */
function article(id, issue, electronic = '', type = 'Journal Article') {
  return `<PubmedArticle><MedlineCitation><PMID>${id}</PMID><DateCompleted><Year>2020</Year></DateCompleted><Article>
    <Journal><JournalIssue><PubDate>${issue}</PubDate></JournalIssue><Title>Sensor Journal</Title></Journal>
    <ArticleTitle>Measuring <i>heat</i> transfer</ArticleTitle><ELocationID EIdType="doi">10.1234/EL${id}</ELocationID>
    <Abstract><AbstractText Label="METHODS">Two <b>thin</b> films.</AbstractText><AbstractText Label="RESULTS">CO<sub>2</sub> &amp; air.</AbstractText>
    <CopyrightInformation>Excluded notice.</CopyrightInformation></Abstract><Language>eng</Language>${electronic}
    <AuthorList><Author><LastName>Chen</LastName><ForeName>Yun</ForeName><Identifier Source="ORCID">https://orcid.org/0000-0001-1234-5678</Identifier></Author>
    <Author><CollectiveName>Lab Team</CollectiveName></Author></AuthorList><PublicationTypeList><PublicationType>${type}</PublicationType></PublicationTypeList>
    </Article></MedlineCitation><PubmedData><ReferenceList><Reference><ArticleIdList><ArticleId IdType="doi">10.1234/WRONG</ArticleId></ArticleIdList></Reference></ReferenceList>
    <ArticleIdList><ArticleId IdType="doi">10.1234/Record${id}</ArticleId></ArticleIdList></PubmedData></PubmedArticle>`;
}

/** 生成 ESearch PMID 集合。 */
function searchIds(ids, count = ids.length) {
  return Response.json({ esearchresult: { idlist: ids, count: String(count) } });
}

/** 生成 EFetch 的正式 DTD 声明及文献集。 */
function medSet(articles) {
  return new Response(`<?xml version="1.0"?><!DOCTYPE PubmedArticleSet PUBLIC "-//NLM//DTD PubMedArticle//EN" "https://dtd.nlm.nih.gov/ncbi/pubmed/out/pubmed.dtd"><PubmedArticleSet>${articles}</PubmedArticleSet>`);
}

/** 生成 Europe PMC 的核心结果包装。 */
function pprList(items, count = items.length) {
  return Response.json({ hitCount: count, resultList: { result: items } });
}

/** 保持挂起的响应体不依赖真实网络。 */
function stalled(format, started) {
  return { ok: true, status: 200, [format]() { started.resolve(); return new Promise(() => {}); } };
}

/** 为不持有套接字的截止时间测试保持事件循环。 */
function keepAlive(t) {
  const timer = setTimeout(() => {}, 2000);
  t.after(() => clearTimeout(timer));
}

test('arXiv 使用首发年份和来源间隔，保留旧式学科编号与对应版本 PDF', async () => {
  const xml = feed(entry('hep-th/9901001v3', '1999-12-31') + entry('2401.12345v2', '2024-01-01'), 17);
  const { net, calls } = fixture([new Response(xml), new Response(xml)]);
  const first = await net.searchArxiv({ ...req, yearFrom: 1999, yearTo: 1999, limit: 3 });
  const url = calls[0].url, params = url.searchParams;
  assert.equal(url.origin + url.pathname, 'https://export.arxiv.org/api/query');
  assert.equal(params.get('search_query'), '(all:thermal AND all:sensors) AND submittedDate:[199901010000 TO 199912312359]');
  assert.deepEqual([params.get('sortBy'), params.get('max_results'), params.get('start')], ['relevance', '3', '0']);
  assert.equal(first.count, 17);
  assert.deepEqual(first.results, [{ id: '', arxivId: 'hep-th/9901001', doi: '10.1234/heat', pubdate: '1999-12-31', year: 1999,
    title: 'Heat & light', abstract: 'Two sensors measured α.', type: 'preprint', sourceId: '', sourceName: 'arXiv',
    pageUrl: 'https://arxiv.org/abs/hep-th/9901001', isOa: true, oaUrl: 'https://arxiv.org/pdf/hep-th/9901001v3.pdf',
    lang: 'en', citedBy: 0, authors: [{ name: 'J. Doe' }], refs: [], concepts: [], keywords: [] }]);
  const next = await net.searchArxiv({ query: 'ti:"thermal sensors"', yearFrom: 2024 });
  assert.equal(next.results[0].arxivId, '2401.12345');
  assert.match(calls[1].url.searchParams.get('search_query'), /\(ti:"thermal sensors"\) AND submittedDate:\[202401010000 TO \d{8}2359\]/);
  assert.ok(calls[1].at - calls[0].at >= 3000);
});

test('PubMed 按 pdat 检索，EFetch 按 PMID 排序并提取电子日期、刊期、结构化摘要和文章 DOI', async () => {
  const ep = '<ArticleDate DateType="Electronic"><Year>2020</Year><Month>Dec</Month><Day>3</Day></ArticleDate>';
  const xml = article(7, '<Year>2021</Year>', ep) + article(8, '<MedlineDate>2020 Jan-Feb</MedlineDate>', '', 'Preprint') + article(9, '<Year>1998</Year>');
  const { net, calls } = fixture([searchIds(['8', '7', '9'], 37), medSet(xml)]);
  const result = await net.searchPubmed({ ...req, yearFrom: 2020, yearTo: 2020, limit: 3 });
  const search = calls[0].url, fetch = calls[1].url;
  assert.equal(search.origin + search.pathname, 'https://eutils.ncbi.nlm.nih.gov/entrez/eutils/esearch.fcgi');
  assert.deepEqual(Object.fromEntries(search.searchParams), { db: 'pubmed', tool: 'LitBoard', retmode: 'json', retmax: '3', sort: 'relevance',
    term: 'thermal[tiab] AND sensors[tiab]', datetype: 'pdat', mindate: '2020/01/01', maxdate: '2020/12/31' });
  assert.equal(fetch.pathname, '/entrez/eutils/efetch.fcgi');
  assert.deepEqual(Object.fromEntries(fetch.searchParams), { db: 'pubmed', tool: 'LitBoard', retmode: 'xml', id: '8,7,9' });
  assert.equal(calls[0].signal, calls[1].signal);
  assert.ok(calls[1].at - calls[0].at >= 400);
  assert.equal(result.count, 37);
  assert.deepEqual(result.results.map(row => [row.id, row.pmid, row.pubdate, row.type]), [['', '8', '2020', 'preprint'], ['', '7', '2020-12-03', 'article']]);
  const row = result.results[1];
  assert.deepEqual([row.title, row.sourceName, row.doi, row.year], ['Measuring heat transfer', 'Sensor Journal', '10.1234/record7', 2020]);
  assert.equal(row.abstract, 'METHODS: Two thin films.\nRESULTS: CO2 & air.');
  assert.deepEqual(row.authors, [{ name: 'Yun Chen', orcid: '0000-0001-1234-5678' }, { name: 'Lab Team' }]);
  assert.deepEqual([row.pageUrl, row.oaUrl, row.isOa], ['https://pubmed.ncbi.nlm.nih.gov/7/', '', false]);
});

test('Europe PMC 限定 PPR 和首次公开日期，安全公开 PDF 与出版平台独立取值', async () => {
  const links = [{ documentStyle: 'pdf', availability: 'Open access', url: 'https://127.0.0.1/file.pdf' },
    { documentStyle: 'pdf', availabilityCode: 'S', url: 'https://journal.example/paid.pdf' },
    { documentStyle: 'pdf', availability: 'Open access', url: 'https://x:y@archive.example/file.pdf' },
    { documentStyle: 'html', url: 'https://www.medrxiv.org/content/example' },
    { documentStyle: 'pdf', availabilityCode: 'OA', url: 'https://europepmc.org/example?pdf=render' }];
  const item = { source: 'PPR', id: 'PPR42', title: 'Gas <i>sensors</i>', firstPublicationDate: '2024-01-01', pubYear: '2025', doi: '10.1234/GAS',
    abstractText: '<h4>Results</h4><p>CO<sub>2</sub> &amp; water.</p>', authorList: { author: [{ fullName: 'Y. Chen' }] },
    bookOrReportDetails: { publisher: 'Cold Spring Harbor Laboratory' }, fullTextUrlList: { fullTextUrl: links }, citedByCount: 5 };
  const { net, calls } = fixture([pprList([item, { ...item, source: 'MED' }, { ...item, firstPublicationDate: '2025-01-01' }], 9)]);
  const result = await net.searchPreprints({ ...req, yearTo: 2024, limit: 4 });
  const params = calls[0].url.searchParams, [row] = result.results;
  assert.equal(calls[0].url.origin + calls[0].url.pathname, 'https://www.ebi.ac.uk/europepmc/webservices/rest/search');
  assert.match(params.get('query'), /^\(TITLE_ABS:\("thermal" AND "sensors"\)\) AND SRC:PPR AND FIRST_PDATE:\[\d{4}-01-01 TO 2024-12-31\]$/);
  assert.deepEqual([params.get('resultType'), params.get('format'), params.get('pageSize')], ['core', 'json', '4']);
  assert.equal(result.results.length, 1);
  assert.deepEqual([result.count, row.id, row.pprId, row.sourceName, row.year, row.type, row.citedBy], [9, '', 'PPR42', 'medRxiv', 2024, 'preprint', 5]);
  assert.deepEqual([row.title, row.abstract, row.doi, row.authors[0].name], ['Gas sensors', 'Results CO2 & water.', '10.1234/gas', 'Y. Chen']);
  assert.deepEqual([row.pageUrl, row.oaUrl, row.isOa], [links[3].url, links[4].url, true]);
});

test('PPR 缺 PDF 或只有收费和内网链接时，保留原始出版商与可用落地页', async () => {
  const item = { id: 'PPR1', source: 'PPR', title: 'A record', pubYear: '2024', bookOrReportDetails: { publisher: 'Research Square' }, fullTextUrlList: { fullTextUrl: [
    { documentStyle: 'html', url: 'javascript:alert(0)' }, { documentStyle: 'pdf', availabilityCode: 'S', url: 'https://press.example/pay' },
    { documentStyle: 'pdf', availability: 'Free', url: 'https://localhost./secret' }] } };
  const { net } = fixture([pprList([item])]);
  const { results: [row] } = await net.searchPreprints(req);
  assert.deepEqual([row.pageUrl, row.oaUrl, row.abstract, row.isOa, row.sourceName], ['https://europepmc.org/article/PPR/PPR1', '', '', false, 'Research Square']);
});

test('三源空结果成功返回，PubMed 空页跳过 EFetch，空查询和倒序年份不发网络请求', async () => {
  const { net, calls } = fixture([new Response(feed()), searchIds([]), pprList([])]);
  for (const method of methods.slice(0, 3)) {
    assert.deepEqual(await net[method](req), emptyRows);
    await assert.rejects(net[method]({ query: '  ' }), /检索词为空/);
    await assert.rejects(net[method]({ ...req, yearFrom: 2025, yearTo: 2024 }), /年份/);
  }
  assert.equal(calls.length, 3);
});

test('缺总数时保留命中和未知状态，旧索引明确标注页长回退', async () => {
  const atom = feed(entry('2401.12345v2', '2024-01-01')).replace(/<o:totalResults>.*?<\/o:totalResults>/, '');
  const { net } = fixture([new Response(atom), Response.json({ esearchresult: { idlist: ['7'] } }), medSet(article(7, '<Year>2024</Year>')),
    Response.json({ resultList: { result: [{ id: 'PPR7', title: 'Gas sensors' }] } }),
    Response.json({ results: [{ id: 'W7', title: 'Gas sensors' }] }), Response.json({ message: { items: [{ title: ['Gas sensors'] }] } }),
    Response.json({ data: [{ title: 'Gas sensors' }] })]);
  for (const method of methods.slice(0, 3)) {
    const result = await net[method](req);
    assert.equal(result.count, null);
    assert.equal(result.results.length, 1);
  }
  for (const method of ['searchOpenAlex', 'searchCrossref', 'searchSemanticScholar']) {
    const result = await net[method](req);
    assert.equal(result.count ?? result.total, 1);
    assert.equal(result.countIsExact, false);
  }
});

test('PubMed 未索引词正常报零，错误检索字段仍报错', async () => {
  const empty = { count: '0', idlist: [], errorlist: { phrasesnotfound: ['xyzzzz'], fieldsnotfound: [] } };
  const invalid = { ...empty, errorlist: { ...empty.errorlist, fieldsnotfound: ['invalid-field'] } };
  const { net, calls } = fixture([Response.json({ esearchresult: empty }), Response.json({ esearchresult: invalid })]);
  assert.deepEqual(await net.searchPubmed(req), emptyRows);
  await assert.rejects(net.searchPubmed(req), /invalid-field/);
  assert.equal(calls.length, 2);
});

test('HTTP 429 遵从 Retry-After 并按主机重试，配额冷却不拖累其他来源', async () => {
  const { net, calls } = fixture([new Response('', { status: 429, headers: { 'Retry-After': '4' } }), new Response(feed()),
    new Response('', { status: 429, headers: { 'Retry-After': '300' } }), searchIds([])]);
  assert.deepEqual(await net.searchArxiv(req), emptyRows);
  assert.ok(calls[1].at - calls[0].at >= 4000);
  for (let i = 0; i < 2; i++) await assert.rejects(net.searchPreprints(req), { status: 429, retryAfterSeconds: 300 });
  assert.deepEqual(await net.searchPubmed(req), emptyRows);
  assert.equal(calls.length, 4);
});

test('软限流、错误 feed、畸形 XML 和 200 错误 JSON 均与零命中区分', async () => {
  const cases = [
    ['searchArxiv', [new Response('Rate exceeded.')], { status: 429 }],
    ['searchArxiv', [new Response(feed('<a:entry><a:id>https://arxiv.org/api/errors#bad_query</a:id><a:title>Error</a:title><a:summary>Incorrect query</a:summary></a:entry>', 1))], /Incorrect query/],
    ['searchArxiv', [new Response('<feed><entry></feed>')], /XML/],
    ['searchArxiv', [new Response('<html/>')], /Atom feed/],
    ['searchPubmed', [Response.json({ error: 'API rate limit exceeded' })], { status: 429 }],
    ['searchPubmed', [Response.json({ esearchresult: { count: 2, idlist: [] } })], /PMID/],
    ['searchPubmed', [searchIds(['8']), new Response('<PubmedArticleSet><PubmedArticle>')], /XML/],
    ['searchPubmed', [searchIds(['8']), new Response('<ERROR>Invalid uid</ERROR>')], /Invalid uid/],
    ['searchPreprints', [Response.json({ error: 'invalid query' })], /invalid query/],
    ['searchPreprints', [Response.json({ hitCount: 12 })], /列表/]
  ];
  for (const [method, responses, error] of cases) await assert.rejects(fixture(responses).net[method](req), error);
});

test('单源总预算覆盖 PubMed 的第二步读取，即使模拟正文忽略 signal 也会退出', async t => {
  keepAlive(t);
  const started = Promise.withResolvers();
  const { net, calls } = fixture([searchIds(['7']), stalled('text', started)], { timeoutMs: 40 });
  const search = net.searchPubmed(req);
  await started.promise;
  await assert.rejects(search, { name: 'TimeoutError' });
  assert.equal(calls.length, 2);
  assert.equal(calls[0].signal, calls[1].signal);
  assert.equal(calls[0].signal.aborted, true);
});

test('单源总预算覆盖间隔排队，队列超时后不补发请求', async t => {
  keepAlive(t);
  const { net, calls } = fixture([new Response(feed())], { timeoutMs: 35, sleep: () => new Promise(() => {}) });
  await net.searchArxiv(req);
  await assert.rejects(net.searchArxiv(req), { name: 'TimeoutError' });
  assert.equal(calls.length, 1);
});

test('退避中的总预算超时或外部取消不再重试', async t => {
  keepAlive(t);
  for (const cancel of [false, true]) {
    const started = Promise.withResolvers(), controller = new AbortController();
    const { net, calls } = fixture([new Response('', { status: 503 })], { timeoutMs: cancel ? 1000 : 30,
      sleep() { started.resolve(); return new Promise(() => {}); } });
    const search = net.searchPreprints({ ...req, signal: controller.signal });
    await started.promise;
    if (cancel) controller.abort();
    await assert.rejects(search, { name: cancel ? 'AbortError' : 'TimeoutError' });
    assert.equal(calls.length, 1);
  }
});

test('调用方取消等待槽位和正在读的正文，后续请求仍可正常获取槽位', async () => {
  const started = Promise.withResolvers(), a = new AbortController(), b = new AbortController();
  const { net, calls } = fixture([stalled('text', started), new Response(feed())]);
  const first = net.searchArxiv({ ...req, signal: a.signal });
  await started.promise;
  const waiting = net.searchArxiv({ ...req, signal: b.signal });
  b.abort();
  await assert.rejects(waiting, { name: 'AbortError' });
  a.abort();
  await assert.rejects(first, { name: 'AbortError' });
  assert.deepEqual(await net.searchArxiv(req), emptyRows);
  assert.equal(calls.length, 2);
});

test('所有入口在预取消时不出网，三个旧入口在读取响应时保留并响应传入的信号', async () => {
  const aborted = AbortSignal.abort(), untouched = fixture([]);
  for (const method of methods) await assert.rejects(untouched.net[method]({ ...req, signal: aborted }), { name: 'AbortError' });
  assert.equal(untouched.calls.length, 0);
  for (const method of methods.slice(3)) {
    const controller = new AbortController(), started = Promise.withResolvers();
    const { net, calls } = fixture([stalled('json', started)]);
    const result = net[method]({ ...req, signal: controller.signal });
    await started.promise;
    controller.abort();
    await assert.rejects(result, { name: 'AbortError' });
    assert.equal(calls[0].signal, controller.signal);
    assert.equal(calls.length, 1);
  }
});

/* """用隔离 SQLite 验证跨源归并、批前身份、原生别名与逐条证据。""" */
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const { DatabaseSync } = require('node:sqlite');
const research = require('../js/research.js');
const { createTools } = require('../js/agenttools.js');
const { searchPapers } = require('../electron/research-discovery.js');
const { createResearchDb } = require('../electron/research-db.js');
const { ingestCandidates } = require('../electron/research-ingest.js');

/** 为单一用例创建并回收真实数据库。 */
async function openFixture(t) {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'litboard-discovery-identity-'));
  const db = createResearchDb({ dir });
  t.after(async () => { db.close(); await fs.rm(dir, { recursive: true, force: true }); });
  await db.open();
  return { db, file: path.join(dir, 'research.db') };
}

/** 将固定来源接入实际检索、入库和详情工具。 */
function snippetTools(db, rows) {
  const ctx = { researchDb: db, researchNet: { searchChinese: async source => ({ count: 1, results: [rows[source]] }) } };
  const tools = createTools({ desktop: { researchGetWorks: ids => db.getWorks(ids),
    researchSearchPapers: args => searchPapers(args, ctx, async () => new Set(), () => {}, new AbortController().signal) } });
  return async (name, args) => JSON.parse(await tools.execute(name, args, {}));
}

/** 用原始 SQLite 写入 v5 旧库现场并重新打开。 */
async function reopenVersionFive(db, file, seed) {
  db.close();
  const raw = new DatabaseSync(file);
  try {
    seed(raw);
    raw.exec('PRAGMA user_version = 5');
  } finally { raw.close(); }
  await db.open();
}

const doi = '10.1055/example';
const journal = {
  id: 'W420', doi: 'HTTPS://DX.DOI.ORG/10.1055/EXAMPLE', title: 'A published review', type: 'review',
  sourceName: 'Journal of Cell Biology', sourceId: 'S27', year: 2025, abstract: 'complete abstract '.repeat(250),
  pubdate: '2025-08-01', pageUrl: 'https://doi.org/' + doi, oaUrl: 'https://example.org/journal.pdf'
};
const pubmed = {
  pmid: '9262', doi: 'DOI: 10.1055/Example', title: 'Indexed under a different title', type: 'article',
  sourceName: 'PubMed', year: 2025, abstract: 'Indexed abstract.', snippet: 'An indexing note.',
  authors: [{ name: 'Chen Li' }], pageUrl: 'https://pubmed.ncbi.nlm.nih.gov/9262/'
};

for (const first of ['W', 'native']) {
  test('W 与原生号按任一顺序均指向可读行，保留各自证据：' + first, async t => {
    const { db } = await openFixture(t);
    const inputs = first === 'W' ? [journal, pubmed] : [pubmed, journal];
    const hits = ingestCandidates(db, inputs);
    const id = hits[0].workId;
    assert.match(id, first === 'W' ? /^W420$/ : /^local:/);
    assert.deepEqual(hits.map(hit => [hit.id, hit.workId, hit.existed]), [[id, id, false], [id, id, false]]);
    for (const [i, hit] of hits.entries()) {
      assert.equal(hit.abstract, inputs[i].abstract);
      assert.equal(hit.snippet, inputs[i].snippet || '');
      assert.equal(hit.pageUrl, inputs[i].pageUrl);
      assert.equal(hit.oaUrl, inputs[i].oaUrl || '');
      assert.deepEqual(hit.authors, inputs[i].authors || []);
      assert.equal(hit.venue, inputs[i].sourceName);
    }
    const [stored] = db.getWorks([id]);
    assert.equal(stored.abstract, journal.abstract);
    assert.equal(stored.sourceName, journal.sourceName);
    assert.equal(stored.type, journal.type);
    assert.equal(stored.pmid, '9262');
    assert.equal(db.getWorks(['W420'])[0].id, id);
    assert.equal(db.findByExtId('doi', doi), id);
    assert.deepEqual(ingestCandidates(db, inputs).map(hit => hit.existed), [true, true]);
    assert.equal(db.stats().total, 1);
  });
}

test('同批重复及稀疏下标保留批前状态，命中旧行可混在新行之间', async t => {
  const { db } = await openFixture(t);
  db.upsertWorks([{ id: 'W1', title: 'Original PubMed title', pmid: '123' }]);
  const rows = new Array(7);
  rows[0] = { title: 'Fresh paper', pprId: 'PPR60' };
  rows[2] = { title: 'Changed PubMed title', pmid: 'PMID:123', snippet: 'own snippet' };
  rows[3] = { title: 'Changed preprint title', pprId: 'ppr60' };
  rows[4] = { title: '   ' };
  rows[5] = null;
  const hits = ingestCandidates(db, rows);
  assert.deepEqual(hits.map(hit => hit && hit.existed), [false, null, true, false, null, null, null]);
  assert.equal(hits[2].workId, 'W1');
  assert.equal(hits[2].abstract, '');
  assert.equal(hits[0].workId, hits[3].workId);
  assert.deepEqual(ingestCandidates(db, []), []);
  assert.equal(db.stats().total, 2);
});

for (const arxiv of ['hep-th/9901001', '2501.12345']) {
  test('无 DOI 的 arXiv 改题、跨版本及 PDF 链接归一：' + arxiv, async t => {
    const { db } = await openFixture(t);
    const [initial] = ingestCandidates(db, [{ id: 'arxiv:' + arxiv + 'v1', title: 'Original manuscript' }]);
    const hit = ingestCandidates(db, [{ title: 'Completely revised manuscript',
      arxivId: 'https://arxiv.org/pdf/' + arxiv + 'v3.pdf?download=1' }])[0];
    assert.equal(hit.workId, initial.workId);
    assert.equal(hit.existed, true);
    assert.equal(hit.arxivId, arxiv);
    assert.equal(db.findByExtId('arxiv', arxiv + 'v4'), initial.workId);
    assert.equal(db.getWorks([initial.workId])[0].title, 'Completely revised manuscript');
    assert.deepEqual(db.exportIdentityCore().extIds.map(ext => ext.kind), ['arxiv']);
  });
}

test('OpenAlex 与 S2 提取官方别名，拒绝相似域名、PMCID 和外部原生号冒充 W', async t => {
  const { db } = await openFixture(t);
  const oa = research.normalizeOpenAlexWork({ id: 'https://openalex.org/W99', title: 'OA catalogue title',
    ids: { pmid: 'https://pubmed.ncbi.nlm.nih.gov/1123/' }, primary_location: { landing_page_url: 'https://journal.org/paper' },
    locations: [{ pdf_url: 'https://arxiv.org/pdf/math.GT/0309001v4.pdf' }] });
  const s2 = research.normalizeSemanticScholarPaper({ paperId: 's2-id', title: 'S2 catalogue title',
    externalIds: { ArXiv: 'math.GT/0309001v1', PubMed: '1123' },
    url: 'https://europepmc.org/article/PPR/PPR124', tldr: { text: 'Index summary.' } });
  db.upsertWorks([oa]);
  const [hit] = ingestCandidates(db, [s2]);
  assert.equal(hit.id, 'W99');
  assert.equal(hit.existed, true);
  assert.deepEqual([hit.arxivId, hit.pmid, hit.pprId], ['math.gt/0309001', '1123', 'PPR124']);
  assert.equal(db.findByExtId('s2', 's2-id'), 'W99');
  assert.deepEqual([hit.abstract, hit.snippet], ['', 'Index summary.']);
  assert.equal(db.getWorks([hit.id])[0].evidenceProviders.snippet, 'semanticscholar');
  const fake = research.normalizeOpenAlexWork({ id: 'https://foreign.org/W20', ids: { pmid: 'PMC222' },
    locations: [{ landing_page_url: 'https://arxiv.org.foreign.org/abs/2501.12345' }] });
  assert.deepEqual([fake.id, fake.arxivId, fake.pmid], ['', '', '']);
  assert.equal(research.normalizeSemanticScholarPaper({ externalIds: { PubMedCentral: '123' } }).pmid, '');
  for (const id of ['pmid:123', 'ppr:PPR444', 'arxiv:2501.12345', 'S123', 'https://foreign.org/W20']) {
    assert.ok(!research.extIdsForRow({ id }).some(ext => ext.kind === 'openalex'));
  }
});

test('同题不同 DOI 或同类编号分开，标题歧义不认领首行', async t => {
  const { db } = await openFixture(t);
  const title = 'Shared title of separate papers';
  const rows = [
    { title, doi: '10.1000/a', pmid: '1001' }, { title, doi: '10.1000/b', pmid: '1002' },
    { title, pmid: '1003' }, { title }, { title, doi: 'https://doi.org/10.1000/A' }
  ];
  const hits = ingestCandidates(db, rows);
  assert.equal(new Set(hits.slice(0, 4).map(hit => hit.id)).size, 4);
  assert.equal(hits[4].id, hits[0].id);
  assert.equal(db.findIdByNormalizedTitle(title), null);
  assert.equal(db.stats().total, 4);
  const other = 'A separate ambiguous manuscript';
  const ids = ingestCandidates(db, [{ title: other, arxivId: '2501.10001' },
    { title: other, arxivId: '2501.10002' }]).map(hit => hit.id);
  assert.notEqual(ids[0], ids[1]);
});

test('仅标题相同的预印本和正式版分开，明确相同 DOI 时保留正式版书目', async t => {
  const { db } = await openFixture(t);
  const title = 'Different editions sharing a title';
  const preprint = { title, pprId: 'PPR345', type: 'preprint', sourceName: 'bioRxiv', year: 2024 };
  const article = { title, id: 'W345', type: 'article', sourceName: 'Cell', year: 2025 };
  const hits = ingestCandidates(db, [preprint, article]);
  assert.notEqual(hits[0].id, hits[1].id);
  const other = ingestCandidates(db, [journal, { ...preprint, pprId: 'PPR900', title: 'Older preprint', doi }]);
  assert.equal(other[0].id, other[1].id);
  const [stored] = db.getWorks([other[0].id]);
  assert.deepEqual([stored.title, stored.type, stored.sourceName, stored.year], [journal.title, 'review', journal.sourceName, 2025]);
  assert.deepEqual([other[1].title, other[1].type, other[1].abstract], ['Older preprint', 'preprint', '']);
});

test('无 DOI 时 W 也可按唯一标题认领旧行；原生号随后支持改题找回', async t => {
  const { db } = await openFixture(t);
  const title = 'A distinctive title shared across catalogues';
  const [native] = ingestCandidates(db, [{ title, pmid: '345' }]);
  const [oa] = ingestCandidates(db, [{ id: 'W345', title: title.toUpperCase() }]);
  assert.equal(oa.id, native.id);
  assert.equal(oa.existed, true);
  assert.equal(db.findByExtId('openalex', 'W345'), native.id);
  const [again] = ingestCandidates(db, [{ title: 'Renamed after indexing', pmid: '345' }]);
  assert.equal(again.id, native.id);
  assert.equal(db.stats().total, 1);
});

test('旧库 URL 形式的本地 DOI 迁移后仍抑制，W 到达再归并', async t => {
  const { db, file } = await openFixture(t);
  const [local] = ingestCandidates(db, [{ title: 'Prior suppressed local DOI', doi }]);
  await reopenVersionFive(db, file, raw => {
    raw.prepare('UPDATE works SET doi = ? WHERE id = ?').run('HTTP://DX.DOI.ORG/10.1055%2FExample', local.id);
  });
  assert.equal(db.getWorks([local.id])[0].doi, doi);
  assert.equal(db.findByExtId('doi', doi), null);
  const [again] = ingestCandidates(db, [{ title: 'Indexed under new title', doi: 'doi: ' + doi }]);
  assert.equal(again.id, local.id);
  assert.equal(again.existed, true);
  assert.equal(db.findByExtId('doi', doi), null);
  const result = db.upsertWorks([journal]);
  assert.equal(result.redirects.W420, local.id);
  assert.equal(db.findByExtId('doi', doi), local.id);
  assert.equal(db.getWorks(['W420'])[0].abstract, journal.abstract);
});

test('v5 同 DOI 别写合流时保留完整摘要、重建检索并失效旧向量', async t => {
  const { db, file } = await openFixture(t);
  const full = 'Cells adapted to the treatment. The followupkeyword persisted.';
  db.upsertWorks([{ id: 'local:older', title: 'Short record', abstract: 'Cells adapted…' },
    { id: 'W709', title: 'Complete record', abstract: full }]);
  const items = db.pendingEmbeddings({ model: 'old', recipe: 2, limit: 2 });
  db.vecPut(items.map(item => ({ workId: item.work.id, model: 'old', dim: 1, recipe: 2,
    hash: item.hash, vec: Buffer.from(new Float32Array([1]).buffer) })));
  await reopenVersionFive(db, file, raw => {
    raw.prepare('UPDATE works SET doi = ? WHERE id = ?').run('doi: 10.1055/Example', 'local:older');
    raw.prepare('UPDATE works SET doi = ?, page_url = ? WHERE id = ?').run(doi, 'https://arxiv.org/abs/hep-th/9901111v1', 'W709');
    raw.prepare('INSERT INTO ext_ids(work_id, kind, value) VALUES(?, ?, ?)').run('local:older', 'doi', 'doi: 10.1055/Example');
  });
  assert.equal(db.stats().total, 1);
  assert.equal(db.stats().vectors, 0);
  assert.equal(db.getWorks(['W709'])[0].abstract, full);
  assert.equal(db.queryWorks({ q: 'followupkeyword' }).works[0].id, 'local:older');
  assert.equal(db.findByExtId('arxiv', 'hep-th/9901111'), 'local:older');
  assert.equal(db.pendingEmbeddings({ model: 'old', recipe: 2, limit: 2 })[0].work.id, 'local:older');
});

test('v5 首次新版检索凭旧官方落地页或 PDF 改题复认，保留已有别名归属', async t => {
  const { db, file } = await openFixture(t);
  const websites = [
    ['W1', '', 'http://arxiv.org/pdf/astro-ph/0401001v2.pdf'],
    ['W2', 'https://pubmed.ncbi.nlm.nih.gov/34321/', ''],
    ['W3', 'https://europepmc.org/article/PPR/PPR564', ''],
    ['W4', 'https://pubmed.ncbi.nlm.nih.gov.foreign.org/888/', 'https://other.org/pdf/2501.10000v2.pdf'],
    ['W5', 'https://pubmed.ncbi.nlm.nih.gov/4555/', '']
  ];
  db.upsertWorks(websites.map(([id]) => ({ id, title: 'Old catalogue entry ' + id })));
  await reopenVersionFive(db, file, raw => {
    const update = raw.prepare('UPDATE works SET page_url = ?, oa_url = ? WHERE id = ?');
    for (const [id, page, pdf] of websites) update.run(page, pdf, id);
    raw.exec("INSERT INTO ext_ids(work_id, kind, value) VALUES('W4','pmid','4555')");
  });
  const hits = ingestCandidates(db, [{ title: 'Changed archive title', arxivId: 'astro-ph/0401001v4' },
    { title: 'Changed clinical title', pmid: '34321' }, { title: 'Changed preprint title', pprId: 'PPR564' }]);
  assert.deepEqual(hits.map(hit => [hit.workId, hit.existed]), [['W1', true], ['W2', true], ['W3', true]]);
  assert.equal(db.findByExtId('pmid', '4555'), 'W4');
  assert.equal(db.findByExtId('pmid', '888'), null);
  assert.equal(db.findByExtId('arxiv', '2501.10000'), null);
  assert.equal(db.stats().total, websites.length);
});

for (const vipText of ['维普的列表片段', '']) {
  test('后补 DOI 合并并重开时，详情署名随保留的片段：' + (vipText ? '维普' : '万方'), async t => {
    const { db } = await openFixture(t);
    const cqvip = { cqvipId: '7123456789', title: '维普题录', year: 2024, doi, snippet: vipText };
    const wanfang = { wanfangId: 'periodical_WF123', title: '万方题录', year: 2024, snippet: '万方的列表片段' };
    const run = snippetTools(db, { cqvip, wanfang });
    const search = async (...sources) => (await run('search_papers', { query: '题录', sources })).works[0];
    const read = async workId => (await run('get_research_work', { workId })).snippet;
    const first = await search('cqvip'), second = await search('wanfang');
    assert.notEqual(first.workId, second.workId);
    const kept = vipText ? first.snippet : second.snippet;
    assert.equal(kept.provider, vipText ? 'cqvip' : 'wanfang');
    Object.assign(wanfang, { doi, snippet: '' });
    assert.equal((await search('wanfang')).workId, first.workId);
    db.close(); await db.open();
    assert.deepEqual(await read(second.workId), kept);
    cqvip.snippet = '维普复查片段';
    wanfang.snippet = '万方复查片段';
    const both = await search('wanfang', 'cqvip');
    assert.deepEqual(new Set(both.foundIn.split('+')), new Set(['wanfang', 'cqvip']));
    assert.deepEqual(both.snippet, { source: 'snippet', provider: 'wanfang', text: wanfang.snippet });
    db.upsertWorks([{ id: first.workId, snippet: cqvip.snippet }]);
    assert.deepEqual(await read(first.workId), { source: 'snippet', provider: 'cqvip', text: cqvip.snippet });
    db.upsertWorks([{ id: first.workId, snippet: '出处待核的替换文本' }]);
    assert.deepEqual(await read(second.workId), { source: 'snippet', provider: null, text: '出处待核的替换文本' });
  });
}

test('中途别名写入失败整批回滚，重试结果仍以批前为准', async t => {
  const { db, file } = await openFixture(t);
  const raw = new DatabaseSync(file);
  const rows = [{ title: 'First fresh row', pmid: '100' }, { title: 'Second fresh row', pmid: '200' }];
  try {
    raw.exec(`CREATE TRIGGER rejectPmid BEFORE INSERT ON ext_ids WHEN NEW.kind='pmid' AND NEW.value='200'
      BEGIN SELECT RAISE(ABORT, 'test failure'); END`);
    assert.throws(() => ingestCandidates(db, rows), /test failure/);
    assert.equal(db.stats().total, 0);
    assert.equal(db.findByExtId('pmid', '100'), null);
    raw.exec('DROP TRIGGER rejectPmid');
    assert.deepEqual(ingestCandidates(db, rows).map(hit => hit.existed), [false, false]);
  } finally { raw.close(); }
});

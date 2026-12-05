/* """用临时调研库和正式库验证中文来源编号、去重、学位和收藏回读。""" */
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const vm = require('node:vm');
const { DatabaseSync } = require('node:sqlite');
const research = require('../js/research.js');
const { createResearchDb } = require('../electron/research-db.js');
const { ingestCandidates } = require('../electron/research-ingest.js');
const { createLibraryDb } = require('../electron/db.js');

/** 为单个测试建立临时存储。 */
async function fixture(t) {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'lb-zh-identity-'));
  const db = createResearchDb({ dir });
  t.after(async () => { db.close(); await fs.rm(dir, { recursive: true, force: true }); });
  await db.open();
  return { db, dir };
}

const cnki = 'https://kns.cnki.net';
const wanfang = 'https://d.wanfangdata.com.cn';
const cqvip = 'https://qikan.cqvip.com';
const pubscholar = 'https://pubscholar.cn';
const examples = [
  ['cnki', 'CJFQ.KXTB201234003', 'cnki:cjfd.kxtb201234003', cnki + '/KCMS/detail/detail.aspx?FileName=kxtb201234003&DBCode=CJFD'],
  ['cnki', 'CMFD.1017045605', 'CMFD.1017045605.nh', cnki + '/kcms2/article/abstract?dbcode=CMFD&filename=1017045605.nh'],
  ['cnki', 'CDFD.1012034749', 'CDFD.1012034749', cnki + '/kcms/detail/detail.aspx?dbname=CDFD1214&filename=1012034749.nh'],
  ['wanfang', 'periodical_hgxb2019z1002', 'Periodical_hgxb2019z1002', wanfang + '/periodical/hgxb2019z1002?from=search'],
  ['wanfang', 'thesis_D01698671', 'wanfang:Thesis_D01698671', wanfang + '/thesis/D01698671'],
  ['wanfang', 'conference_9534067', 'conference_9534067', wanfang + '/conference/9534067'],
  ['wanfang', 'patent_CN201880013080.0', 'patent_CN201880013080.0', wanfang + '/patent/CN201880013080.0'],
  ['cqvip', '7109808542', 'cqvip:7109808542', cqvip + '/Qikan/Article/Detail?from=Qikan_Search_Index&id=7109808542'],
  ['pubscholar', 'Xa9_0-b', 'pubscholar:Xa9_0-b', pubscholar + '/articles/Xa9_0-b?from=search'],
  ['pubscholar', 'Ax+7%2FB=', 'Ax%2b7%2fB%3d', pubscholar + '/articles/v2/Ax+7%2FB%3D']
];

for (const [kind, expected, supplied, pageUrl] of examples) {
  test('v6 依据落地页认回改题作品，保留来源证据 ' + expected, async t => {
    const { db } = await fixture(t);
    const field = research.chineseIdFields[kind];
    const [first] = ingestCandidates(db, [{ title: '先发表的题名', pageUrl }]);
    assert.equal(first[field], expected);
    assert.equal(first.pageUrl, pageUrl);
    assert.equal(db.findByExtId('url', pageUrl), first.id);
    db.close();
    await db.open();
    const [renamed] = ingestCandidates(db, [{ title: '正式出版时更改的题名', [field]: supplied }]);
    assert.deepEqual([renamed.id, renamed[field], renamed.existed], [first.id, expected, true]);
    assert.equal(db.findByExtId(kind, pageUrl), first.id);
    assert.equal(db.findByExtId(kind, supplied), first.id);
    const [stored] = db.getWorks([first.id]);
    assert.deepEqual([stored[field], stored.title, stored.pageUrl], [expected, renamed.title, pageUrl]);
    assert.equal(db.stats().total, 1);
  });
}

test('真实旧地址和同站不同资源命名空间', () => {
  assert.equal(research.normalizeChineseId('cnki', 'http://www.cnki.com.cn/Article/CJFDTotal-KXTB201234003.htm'), 'CJFQ.KXTB201234003');
  assert.equal(research.normalizeChineseId('wanfang', wanfang + '/Periodical_xdqb200902027.aspx'), 'periodical_xdqb200902027');
  for (const host of ['lib', 'cstj']) {
    assert.equal(research.normalizeChineseId('cqvip', `https://${host}.cqvip.com/Qikan/Article/Detail?id=A791`), 'A791');
  }
  assert.notEqual(research.normalizeChineseId('pubscholar', 'Xa9'), research.normalizeChineseId('pubscholar', 'xa9'));
  assert.notEqual(research.normalizeChineseId('wanfang', 'thesis_X13'), research.normalizeChineseId('wanfang', 'periodical_X13'));
});

test('查询日期、模仿域名、无效编号及冲突参数不产生原生别名', async t => {
  const { db } = await fixture(t);
  const invalid = [
    ['cnki', cnki + '/kns8s/defaultresult/index?date=2026&dbcode=CJFD&filename=SAME'],
    ['wanfang', 'https://s.wanfangdata.com.cn/paper?q=Date%3A2024'],
    ['cqvip', cqvip + '/Qikan/Search/Index?id=2024'], ['pubscholar', pubscholar + '/search?q=2024'],
    ['cnki', 'CJFQ.'], ['cnki', '2024.2025'], ['wanfang', 'date_2024'], ['cqvip', '2026-01-01'],
    ['pubscholar', 'a/b'], ['cnki', cnki + '/kcms/detail/detail.aspx?dbcode=CJFD&filename=A&FileName=B'],
    ['cqvip', 'https://qikan.cqvip.com.evil.test/Qikan/Article/Detail?id=123'],
    ['wanfang', 'https://evil.test@d.wanfangdata.com.cn/periodical/x'],
    ['pubscholar', 'https://pubscholar.cn:444/articles/123'], ['pubscholar', pubscholar + '/articles/a%2F..%2Fb']
  ];
  for (const [kind, value] of invalid) {
    assert.equal(research.normalizeChineseId(kind, value), '', value);
    assert.ok(!research.extIdsForRow({ pageUrl: value }).some(ext => ext.kind === kind), value);
  }
  for (const [, pageUrl] of invalid.slice(0, 4)) {
    const hits = ingestCandidates(db, [{ title: '旧', pageUrl }, { title: '新', pageUrl }]);
    assert.notEqual(hits[0].id, hits[1].id);
    assert.equal(db.findByExtId('url', pageUrl), null);
  }
  const generic = 'https://university.example/papers/2024';
  const pair = ingestCandidates(db, [{ title: '题甲', pageUrl: generic }, { title: '题乙', pageUrl: generic }]);
  assert.equal(pair[0].id, pair[1].id);
});

test('相同题名和相似编号不跨分库或平台，同 DOI 才认领另一来源', async t => {
  const { db } = await fixture(t);
  const title = '数据驱动的交通信号控制与优化研究';
  const rows = [{ cnkiId: 'CMFD.10101' }, { cnkiId: 'CDFD.10101' }, { wanfangId: 'thesis_10101' },
    { wanfangId: 'periodical_10101' }, { cqvipId: '10101' }, { pubscholarId: '10101' }, { pmid: '10101' }];
  const hits = ingestCandidates(db, rows.map(row => ({ ...row, title })));
  assert.equal(new Set(hits.map(hit => hit.id)).size, rows.length);
  assert.deepEqual(ingestCandidates(db, rows.map(row => ({ ...row, title: '改题' }))).map(hit => hit.id), hits.map(hit => hit.id));
  const doi = '10.1234/t.18';
  const shared = ingestCandidates(db, [{ title: '甲', doi, cnkiId: 'CJFQ.X2' },
    { title: '乙', doi: 'https://doi.org/10.1234/T.18', pubscholarId: 'Ab3' }]);
  assert.equal(shared[0].id, shared[1].id);
  const [stored] = db.getWorks([shared[0].id]);
  assert.deepEqual([stored.cnkiId, stored.pubscholarId, stored.doi], ['CJFQ.X2', 'Ab3', doi]);
  const pageUrl = 'https://repository.example/records/42';
  const byUrl = ingestCandidates(db, [{ title: '出版社题名', wanfangId: 'periodical_X3', pageUrl },
    { title: '题录新名', pubscholarId: 'X3', pageUrl }]);
  assert.equal(byUrl[1].id, byUrl[0].id);
});

test('两个旧的无 DOI 站点身份后补同一 DOI，旧引用和再次改题均认回', async t => {
  const { db } = await fixture(t);
  const a = { title: '甲站旧题', cnkiId: 'CJFQ.A1' }, b = { title: '乙站旧题', pubscholarId: 'B2' };
  const [first, second] = ingestCandidates(db, [a, b]);
  assert.notEqual(first.id, second.id);
  db.upsertFulltext(second.id, '保留此前已经存入的文献正文');
  const doi = '10.1234/late';
  const hits = ingestCandidates(db, [{ ...a, doi }, { ...b, doi }, { ...b, title: '后来的题目' }]);
  assert.deepEqual(hits.map(hit => hit.id), [first.id, first.id, first.id]);
  const [stored] = db.getWorks([second.id]);
  assert.deepEqual([stored.id, stored.cnkiId, stored.pubscholarId], [first.id, a.cnkiId, b.pubscholarId]);
  assert.equal(db.getFulltextWindow(first.id).text, '保留此前已经存入的文献正文');
  assert.equal(db.stats().total, 1);
});

for (const existing of ['none', 'doi', 'native']) {
  test('后补 DOI 时本批此前命中只返回存活身份及批前状态 ' + existing, async t => {
    const { db } = await fixture(t);
    const a = { title: '甲方题目', cnkiId: 'CJFQ.A1', doi: '10.1234/batch' };
    const b = { title: '乙方题目', cqvipId: 'B2' };
    const prior = existing === 'none' ? null : ingestCandidates(db, [existing === 'doi' ? a : b])[0];
    const hits = ingestCandidates(db, [b, a, { ...b, doi: a.doi }]);
    const id = prior?.id || hits[0].id;
    assert.deepEqual(hits.map(hit => [hit.id, hit.existed]), hits.map(() => [id, !!prior]));
    const [stored] = db.getWorks([id]);
    assert.deepEqual([stored.id, stored.cnkiId, stored.cqvipId], [id, a.cnkiId, b.cqvipId]);
    assert.equal(db.getWorks(stored.previousIds)[0].id, id);
    assert.equal(db.stats().total, 1);
  });
}

test('同一来源号碰上不同 DOI 时保持原归属与两个可读作品', async t => {
  const { db } = await fixture(t);
  const row = { title: '材料力学与工艺性能分析', cnkiId: 'CJFQ.PAPER8', type: 'journal-article' };
  const hits = ingestCandidates(db, [{ ...row, doi: '10.1234/x' }, { ...row, doi: '10.1234/y' }]);
  assert.notEqual(hits[0].id, hits[1].id);
  assert.equal(db.findByExtId('cnki', row.cnkiId), hits[0].id);
  for (const hit of hits) assert.equal(db.getWorks([hit.id])[0].doi, hit.doi);
  assert.equal(ingestCandidates(db, [{ ...row, title: '改题' }])[0].id, hits[0].id);
  assert.equal(ingestCandidates(db, [{ ...row, doi: hits[1].doi }])[0].id, hits[1].id);
  const [replayed] = ingestCandidates(db, [{ ...hits[0], doi: '10.1234/z' }]);
  assert.notEqual(replayed.id, hits[0].id);
  assert.equal(db.getWorks([hits[0].id])[0].doi, '10.1234/x');
  const pageUrl = cnki + '/kcms/detail/detail.aspx?dbcode=CJFD&filename=PAPER8';
  const [other] = ingestCandidates(db, [{ ...row, cnkiId: 'CJFQ.PAPER9', pageUrl }]);
  const [fromUrl] = ingestCandidates(db, [{ title: '另一题名', pageUrl }]);
  assert.notEqual(other.id, fromUrl.id);
  assert.equal(db.getWorks([other.id])[0].pageUrl, '');
  assert.equal(fromUrl.id, hits[0].id);
});

test('同题无 DOI 的期刊与不同学位层次各保留一个身份', async t => {
  const { db } = await fixture(t);
  const title = '基于大数据的城市出行规律研究';
  const types = ['master-thesis', 'journal-article', 'doctoral-thesis', 'dissertation'];
  const hits = ingestCandidates(db, types.map(type => ({ title, type })));
  assert.equal(new Set(hits.map(hit => hit.id)).size, 4);
  assert.deepEqual(hits.map(hit => db.getWorks([hit.id])[0].type), types);
  assert.deepEqual(ingestCandidates(db, types.map(type => ({ title, type }))).map(hit => hit.id), hits.map(hit => hit.id));
});

/** 接入正式收藏入口和临时正式库。 */
async function collector(db, library) {
  const source = await fs.readFile(path.join(__dirname, '../js/app.js'), 'utf8');
  const names = ['newPaper', 'remapAnnotationAttachments', 'pdfRenameTargets', 'addPapers', 'getById', 'validFolderId',
    'collectionFolderId', 'workToDraft', 'applyResearchIds', 'collectConfirmedWorks', 'collectWorks'];
  const code = names.map(name => source.match(new RegExp('^  (?:async )?function ' + name + '\\([^\\n]*\\) \\{[\\s\\S]*?^  \\}', 'm'))[0]);
  const state = await library.loadState();
  let serial = 0;
  const renderer = { desktop: { researchGetWorks: ids => Promise.resolve(db.getWorks(ids)) }, state, uid: () => 'p' + ++serial,
    window: { LitModel: require('../js/model.js'), LitDedupe: require('../js/dedupe.js') },
    T: value => value, renderAll() {}, save: () => library.saveState(state), waitForLocalSave: async () => true };
  vm.runInNewContext(code.join('\n'), renderer);
  return ids => renderer.collectWorks(ids, '', { approvalHandled: true });
}

/** 在临时正式库执行收藏并确保关闭连接。 */
async function withCollector(db, dir, run) {
  const library = createLibraryDb(path.join(dir, 'formal'));
  await library.open();
  try { await run(await collector(db, library), library); }
  finally { await library.close(); }
}

test('正式收藏保存学位、落地页和来源号，再次收藏补充已核实的学位', async t => {
  const { db, dir } = await fixture(t);
  await withCollector(db, dir, async (collect, library) => {
    const types = ['journal-article', 'master-thesis', 'doctoral-thesis', 'dissertation'];
    const rows = types.map((type, i) => ({ title: '同一篇中文题名', type, pageUrl: pubscholar + '/articles/rec-' + i }));
    const hits = ingestCandidates(db, rows), ids = hits.map(hit => hit.id);
    const saved = await collect(ids);
    assert.deepEqual([saved.added, saved.merged], [4, 0]);
    const papers = (await library.loadState()).papers;
    for (const [i, hit] of hits.entries()) {
      const paper = papers.find(item => item.researchIds.includes(hit.id));
      assert.deepEqual([paper.originalType, paper.entryType, paper.sourceMeta.pubscholarId, paper.url],
        [types[i], ['article', 'mastersthesis', 'phdthesis', 'misc'][i], 'rec-' + i, rows[i].pageUrl]);
    }
    ingestCandidates(db, [{ ...rows[3], type: 'master-thesis', wanfangId: 'thesis_D7788' }, rows[3]]);
    db.upsertWorks([{ id: ids[3], type: 'dissertation' }]);
    assert.equal(db.getWorks([ids[3]])[0].type, 'master-thesis');
    const again = await collect(ids);
    assert.deepEqual([again.added, again.merged], [0, 4]);
    const degree = (await library.loadState()).papers.find(p => p.researchIds.includes(ids[3]));
    assert.deepEqual([degree.entryType, degree.originalType, degree.sourceMeta.wanfangId], ['mastersthesis', 'master-thesis', 'thesis_D7788']);
  });
});

for (const split of [false, true]) {
  test('同站同题同年同作者的两篇学位论文保留独立收藏 ' + (split ? '分次' : '同批'), async t => {
    const { db, dir } = await fixture(t);
    const common = { title: '城市轨道交通网络优化研究', type: 'master-thesis', year: 2025, authors: [{ name: '李明' }] };
    const ids = ingestCandidates(db, ['A', 'B'].map(s => ({ ...common, cnkiId: 'CMFD.' + s + '101' }))).map(hit => hit.id);
    assert.notEqual(ids[0], ids[1]);
    await withCollector(db, dir, async (collect, library) => {
      for (const group of split ? ids.map(id => [id]) : [ids]) assert.equal((await collect(group)).added, group.length);
      const papers = (await library.loadState()).papers;
      assert.deepEqual(new Set(papers.map(p => p.sourceMeta.cnkiId)), new Set(['CMFD.A101', 'CMFD.B101']));
      assert.equal(papers.length, 2);
      assert.ok(papers.every(p => p.entryType === 'mastersthesis' && p.researchIds.length === 1));
      assert.equal((await collect(ids)).added, 0);
    });
  });
}

test('后补 DOI 归并后的再次收藏找到旧正式条目', async t => {
  const { db, dir } = await fixture(t);
  const a = { title: '旧名甲', cqvipId: 'A123' }, b = { title: '旧名乙', pubscholarId: 'B123' };
  const [first, second] = ingestCandidates(db, [a, b]);
  await withCollector(db, dir, async (collect, library) => {
    const oldPaper = (await collect([second.id])).items[0].paperId;
    const doi = '10.1234/together';
    const [merged] = ingestCandidates(db, [{ ...a, doi }, { ...b, doi }]);
    assert.equal(merged.id, first.id);
    const saved = await collect([first.id]);
    assert.deepEqual([saved.added, saved.items[0].paperId], [0, oldPaper]);
    const [paper] = (await library.loadState()).papers;
    assert.deepEqual(new Set(paper.researchIds), new Set([first.id, second.id]));
    assert.deepEqual([paper.doi, paper.sourceMeta.cqvipId, paper.sourceMeta.pubscholarId], [doi, a.cqvipId, b.pubscholarId]);
  });
});

test('后补 DOI 的别名写入失败时恢复原身份和向量，重试一次合流', async t => {
  const { db, dir } = await fixture(t);
  const doi = '10.1001/group';
  const [a, b] = ingestCandidates(db, [{ title: '收录甲', cnkiId: 'CJFQ.A1', doi }, { title: '收录乙', pubscholarId: 'B2' }]);
  const pending = db.pendingEmbeddings({ model: 'test', recipe: 2 }).find(item => item.work.id === b.id);
  db.vecPut([{ workId: b.id, model: 'test', recipe: 2, dim: 1, hash: pending.hash, vec: Buffer.from(new Float32Array([1]).buffer) }]);
  const raw = new DatabaseSync(path.join(dir, 'research.db'));
  const row = { title: '新题', doi, pubscholarId: 'B2', cqvipId: 'C3' };
  try {
    raw.exec("CREATE TRIGGER stopMerge BEFORE INSERT ON ext_ids WHEN NEW.kind='cqvip' BEGIN SELECT RAISE(ABORT,'stop'); END");
    assert.throws(() => ingestCandidates(db, [row]), /stop/);
    assert.deepEqual([db.getWorks([b.id])[0].id, db.findByExtId('pubscholar', 'B2'), db.stats().vectors], [b.id, b.id, 1]);
    raw.exec('DROP TRIGGER stopMerge');
    assert.equal(ingestCandidates(db, [row])[0].id, a.id);
    assert.deepEqual([db.getWorks([b.id])[0].id, db.findByExtId('pubscholar', 'B2'), db.stats().vectors], [a.id, a.id, 0]);
  } finally { raw.close(); }
});

test('既有 v6 仅存通用链接时可用原生编号认回，版本保持 6', async t => {
  const { db, dir } = await fixture(t);
  const pageUrl = cqvip + '/Qikan/Article/Detail?id=712345678';
  db.upsertWorks([{ id: 'local:legacy', title: '旧题', pageUrl, snippet: '旧库中的片段' }]);
  db.close();
  const raw = new DatabaseSync(path.join(dir, 'research.db'));
  try {
    assert.equal(raw.prepare('PRAGMA user_version').get().user_version, 6);
    raw.exec("DELETE FROM ext_ids WHERE kind='cqvip'");
  } finally { raw.close(); }
  await db.open();
  const [legacy] = db.getWorks(['local:legacy']);
  assert.deepEqual([legacy.cqvipId, legacy.snippet, legacy.evidenceProviders?.snippet ?? null], ['712345678', '旧库中的片段', null]);
  const [hit] = ingestCandidates(db, [{ title: '新题', cqvipId: '712345678' }]);
  assert.deepEqual([hit.id, hit.existed], ['local:legacy', true]);
  assert.equal(db.findByExtId('cqvip', '712345678'), 'local:legacy');
});

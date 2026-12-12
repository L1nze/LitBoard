/* """用临时调研库验证跨论点身份、收藏状态和双语查询。""" */
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const path = require('node:path');
const os = require('node:os');
const { createResearchDb } = require('../electron/research-db.js');
const { ingestCandidates } = require('../electron/research-ingest.js');
const { findLiterature } = require('../electron/research-find.js');
const { searchPapers } = require('../electron/research-discovery.js');
const { createTools } = require('../js/agenttools.js');

/** 构造无网络的真实查证流程。 */
async function fixture(t) {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'lb-find-'));
  const db = createResearchDb({ dir });
  t.after(async () => { db.close(); await fs.rm(dir, { recursive: true, force: true }); });
  await db.open();
  const library = new Set(), queries = [];
  const empty = async () => ({ count: 0, results: [] });
  const net = { searchChinese: empty, searchArxiv: empty, searchPubmed: empty, searchPreprints: empty,
    searchSemanticScholar: empty, searchOpenAlex: empty, searchCrossref: input => { queries.push(input.query); return empty(); } };
  const ctx = { T: value => value, researchDb: db, researchNet: net, embedService: { resolveTarget: () => ({ ok: false }) } };
  const find = input => findLiterature(input, ctx, () => library, () => false, new AbortController().signal);
  const tools = createTools({ desktop: { researchFindLiterature: find } });
  const run = async input => JSON.parse(await tools.execute('find_literature', input, {}));
  return { db, library, net, queries, run, find };
}

test('空白论点不使后续英文查询错位', async t => {
  const { queries, run, find } = await fixture(t);
  const input = { claims: [...Array(12).fill(' '), '城市绿地'], claimsEn: [...Array(12).fill('unrelated'), 'urban greenery'] };
  for (const search of [run, find]) {
    await search(input);
    assert.deepEqual(queries.splice(0), ['城市绿地', 'urban greenery']);
  }
});

test('查证年份倒置时在任何远程请求前报错', async t => {
  const { queries, run } = await fixture(t);
  const result = await run({ claims: ['城市绿地'], yearFrom: 2025, yearTo: 2020 });
  assert.deepEqual(queries, []);
  assert.match(result.error, /年份/);
});

test('翻页中断时检索和查证均保留已核实文献和失败原因', async t => {
  const { db, net, run } = await fixture(t);
  const query = '城市绿地', row = { title: query, year: 2025, cnkiId: 'CJFQ.TEST102' };
  const coverage = { pagesScanned: 1, recordsScanned: 20, upstreamTotal: 63, exhausted: false };
  net.searchChinese = async source => source === 'cnki'
    ? { results: [row], interrupted: 'verification_required', coverage } : { results: [], count: 0 };
  const ctx = { researchDb: db, researchNet: net };
  const researchSearchPapers = input => searchPapers(input, ctx, () => new Set(), () => {}, new AbortController().signal);
  const tools = createTools({ desktop: { researchSearchPapers } });
  const out = JSON.parse(await tools.execute('search_papers', { query, sources: ['cnki'] }, {}));
  assert.deepEqual([out.ok, out.partial, out.works.length], [true, true, 1]);
  assert.equal(out.routes[0].status, 'verification_required');
  assert.equal(out.routes[0].truncated, true);
  assert.deepEqual(out.routes[0].coverage, coverage);
  const evidence = await run({ claims: [query] });
  assert.equal(evidence.claims[0].candidates[0].workId, out.works[0].workId);
  assert.ok(evidence.routeFailures.some(failure => failure.route === 'cnki' && /验证/.test(failure.error)));
});

test('后续论点补齐 DOI 后只展示存活身份，保留旧收藏和全部来源', async t => {
  const { db, library, net, run } = await fixture(t);
  const title = '城市绿地与夏季地表温度';
  const prior = { title, wanfangId: 'thesis_D01234567' };
  const owner = { title, cnkiId: 'CMFD.1024012345', doi: '10.5555/gardens' };
  const [a, b] = ingestCandidates(db, [prior, owner]);
  assert.notEqual(a.id, b.id);
  library.add(a.id);
  net.searchChinese = async (source, { query }) => {
    const row = source === 'cnki' ? owner : { ...prior, doi: query === '夏季地表温度' ? owner.doi : '' };
    return { count: 1, results: [row] };
  };
  const out = await run({ claims: ['城市绿地', '夏季地表温度'] });
  assert.equal(db.stats().total, 1);
  assert.equal(out.candidateTotal, 1);
  for (const { candidates } of out.claims) {
    assert.deepEqual(candidates.map(row => [row.workId, row.inLibrary]), [[b.id, true]]);
    assert.ok(['cnki', 'wanfang', 'library'].every(id => candidates[0].foundIn.includes(id)));
  }
  const again = await run({ claims: [title] });
  assert.equal(again.claims[0].candidates[0].inLibrary, true);
});

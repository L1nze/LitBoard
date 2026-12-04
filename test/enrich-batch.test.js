'use strict';

const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

const root = path.join(__dirname, '..');

function loadEnrichModule(respond) {
  const calls = [];
  const context = {
    URL,
    setTimeout,
    Promise,
    localStorage: { getItem: function () { return ''; } },
    window: {
      LitModel: require('../js/model'),
      litboardDesktop: {
        fetchJson: function (url) {
          calls.push(url);
          if (respond) return respond(url);
          // 一律命中 OpenAlex：每篇一次请求、立即返回最小 work 对象
          if (String(url).indexOf('api.openalex.org') !== -1) {
            return Promise.resolve({ status: 200, ok: true, data: { id: 'W1', cited_by_count: 3 } });
          }
          return Promise.resolve({ status: 404, ok: false, data: null });
        }
      }
    }
  };
  context.window.window = context.window;
  vm.runInNewContext(fs.readFileSync(path.join(root, 'js', 'enrich.js'), 'utf8'), context);
  return { enrich: context.window.LitEnrich, calls: calls };
}

function makePapers(n) {
  const papers = [];
  for (let i = 0; i < n; i++) papers.push({ id: 'p' + i, doi: '10.1000/x' + i, title: 'Paper ' + i });
  return papers;
}

function sleep(ms) { return new Promise(function (resolve) { setTimeout(resolve, ms); }); }

test('enrichBatch 不带 ctl 时行为不变：全部完成', async function () {
  const { enrich } = loadEnrichModule();
  const papers = makePapers(4);
  const seen = [];
  const results = await enrich.enrichBatch(papers, function (done) { seen.push(done); });
  assert.equal(results.length, 4);
  assert.deepEqual(seen, [1, 2, 3, 4]);
  assert.equal(results[0].patch.citations, 3);
});

test('enrichBatch 支持中断：保留已完成部分，之后不再推进', async function () {
  const { enrich } = loadEnrichModule();
  const papers = makePapers(8);
  const seen = [];
  const ctl = { paused: false, aborted: false };
  const promise = enrich.enrichBatch(papers, function (done) { seen.push(done); }, ctl);
  await sleep(120);            // 首轮 3 个 worker 已完成各自动作
  assert.equal(seen.length, 3);
  ctl.aborted = true;
  ctl.wake();
  const results = await promise;
  assert.ok(results.length < 8, '中断后不应跑完全部');
  assert.equal(seen.length, results.length);
  const frozen = seen.length;
  await sleep(600);
  assert.equal(seen.length, frozen, '中断后不应再有新进度');
});

test('enrichBatch 支持暂停与继续：暂停期间零推进', async function () {
  const { enrich } = loadEnrichModule();
  const papers = makePapers(6);
  const seen = [];
  const ctl = { paused: false, aborted: false };
  const promise = enrich.enrichBatch(papers, function (done) { seen.push(done); }, ctl);
  await sleep(120);
  ctl.paused = true;           // 在飞的做完、间隔走完后撞上暂停门
  await sleep(500);
  const frozen = seen.length;
  assert.ok(frozen > 0 && frozen < 6, '暂停前应已完成一部分');
  await sleep(400);
  assert.equal(seen.length, frozen, '暂停期间不应推进');
  ctl.paused = false;
  ctl.wake();
  const results = await promise;
  assert.equal(results.length, 6, '继续后应跑完全部');
});

test('enrichBatch 暂停中也能中断：wake 释放暂停门后按 aborted 退出', async function () {
  const { enrich } = loadEnrichModule();
  const papers = makePapers(6);
  const seen = [];
  const ctl = { paused: false, aborted: false };
  const promise = enrich.enrichBatch(papers, function (done) { seen.push(done); }, ctl);
  await sleep(120);
  ctl.paused = true;
  await sleep(500);            // worker 已堵在暂停门上
  ctl.aborted = true;
  ctl.wake();                  // 不唤醒会永远挂起——这条测试同时是挂起回归
  const results = await promise;
  assert.ok(results.length > 0 && results.length < 6);
});

/** 运行真实手动入口及其异步写回，网络由夹具提供。 */
function manualView(papers, respond) {
  const model = require('../js/model');
  const { enrich, calls } = loadEnrichModule(respond);
  const state = { papers: papers.map(p => model.normalizePaper(p)) };
  const source = fs.readFileSync(path.join(root, 'js/app.js'), 'utf8');
  let finish;
  const finished = new Promise(resolve => { finish = resolve; });
  const context = vm.createContext({ state, window: { LitModel: model, LitEnrich: enrich }, uid: () => 'new',
    localStorage: {}, T: s => s, $: () => null, save() {}, renderAll() {}, openDrawer() {},
    getById: id => state.papers.find(p => p.id === id), drawerId: '', drawerEnriching: false,
    toast(s) { if (/完成|已补全|已完整/.test(s)) finish(); } });
  vm.runInContext(source.slice(source.indexOf('  var enrichLedger'), source.indexOf('  // ---------- 导出 ----------')), context);
  vm.runInContext(source.slice(source.indexOf('    function enrichDrawerPaper('), source.indexOf("    $('#d-fetch-pdf').addEventListener")), context);
  return { context, finished, calls, state };
}

test('手动批量按 DOI 补缺作者和预览，不查询完整条目或错用标题命中', async () => {
  const base = { title: 'Paper title', citations: 0, venue: 'Journal', abstract: 'Complete local abstract.' };
  const partial = { ...base, id: 'p1', doi: '10.1234/one', creators: [{ creatorType: 'editor', name: 'Editor' }] };
  const old = { ...base, id: 'p2', doi: '10.1234/two', authors: ['Local'], abstract: 'A label teaser…',
    sourceMeta: { abstractPreview: 'A label teaser…', importKey: 57 } };
  const complete = { ...base, id: 'p3', doi: '10.1234/done', authors: ['Local'] };
  const api = async url => {
    if (url.includes('?filter=doi:')) return { ok: true, status: 200, data: { results: [partial, old].map(p => ({
      doi: p.doi, title: p.title, biblio: { volume: '4' }, cited_by_count: 10 })) } };
    if (url.includes('crossref')) return { ok: true, status: 200, data: { message: { DOI: decodeURIComponent(url.split('/works/')[1]),
      author: [{ given: 'First', family: 'Author' }], abstract: '<jats:p>A full registry abstract.</jats:p>' } } };
    return { ok: false, status: 404 };
  };
  const { context, finished, calls, state } = manualView([partial, old, complete], api);
  context.enrichAll();
  await finished;
  assert.deepEqual(state.papers[0].creators.map(c => c.creatorType), ['editor', 'author']);
  assert.deepEqual(state.papers[0].authors, ['Author, First']);
  assert.equal(state.papers[0].abstract, base.abstract);
  assert.equal(state.papers[0].citations, 0);
  assert.equal(state.papers[0].volume, '4');
  assert.equal(state.papers[1].abstract, 'A full registry abstract.');
  assert.deepEqual(state.papers[1].sourceMeta, { importKey: 57 });
  assert.ok(calls.every(url => !/title\.search|query=|bibliographic|done|\/works\/https:/.test(url)));
});

test('手动单篇写回尊重在途编辑和旧前缀，完整条目零调用', async () => {
  const doi = '10.1234/manual', base = { id: 'p', doi, title: 'Paper title', citations: 9, venue: 'Journal', authors: ['Local'] };
  let release;
  const gate = new Promise(resolve => { release = resolve; });
  const view = manualView([{ ...base, abstract: 'A clipped introduction…' }], async () => {
    await gate;
    return { ok: true, status: 200, data: { doi, abstract: 'A clipped introduction with full results.', biblio: { volume: '8' } } };
  });
  view.context.drawerId = 'p';
  view.context.enrichDrawerPaper();
  view.state.papers[0] = { ...view.state.papers[0], abstract: 'A clipped…', venue: 'Edited journal' };
  release();
  await view.finished;
  assert.equal(view.state.papers[0].abstract, 'A clipped…');
  assert.equal(view.state.papers[0].venue, 'Edited journal');
  assert.equal(view.state.papers[0].volume, '8');
  assert.equal(view.calls.length, 1);
  const full = manualView([{ ...base, abstract: 'Finished.' }], async () => { throw new Error('unexpected lookup'); });
  full.context.drawerId = 'p';
  full.context.enrichDrawerPaper();
  await full.finished;
  assert.deepEqual(full.calls, []);
});

test('旧摘要需候选实际延续，摘要原文标记只对精确值有效', () => {
  const model = require('../js/model');
  const old = { abstract: 'A clipped sentence...', sourceMeta: {} };
  assert.equal(model.abstractPreviewStatus(old), 'suspected');
  assert.equal(model.canCompleteAbstract(old, 'A clipped sentence continues here.'), true);
  assert.equal(model.canCompleteAbstract(old, 'Different and much longer complete text.'), false);
  assert.equal(model.canCompleteAbstract(old, 'A clipped sentence continues…'), false);
  old.sourceMeta.abstractPreview = old.abstract;
  assert.equal(model.abstractPreviewStatus(old), 'known');
  assert.equal(model.canCompleteAbstract(old, 'Registry wording.'), true);
  old.abstract = 'Edited.';
  assert.equal(model.abstractPreviewStatus(old), '');
  assert.equal(model.canCompleteAbstract(old, 'Registry wording.'), false);
});

test('createAttemptLedger：TTL 内算查过、过期自动修剪、可清除、写回 store', function () {
  const { enrich } = loadEnrichModule();
  let saved = null;
  let nowMs = 1000000;
  const ledger = enrich.createAttemptLedger(
    { get: function () { return saved; }, set: function (m) { saved = m; } },
    { ttlMs: 1000, now: function () { return nowMs; } }
  );
  ledger.mark('a');
  assert.equal(ledger.isRecent('a'), true);
  assert.deepEqual(Object.keys(saved), ['a'], 'mark 要写回 store');
  assert.equal(saved.a, 1000000);
  nowMs += 999;
  assert.equal(ledger.isRecent('a'), true);
  nowMs += 2;
  assert.equal(ledger.isRecent('a'), false, '超过 TTL 不算查过');
  ledger.clear('a');
  assert.equal(ledger.isRecent('a'), false);
  assert.deepEqual(Object.keys(saved), []);

  // 预存的过期台账在创建时即被修剪，不会把老记录当「查过」跳过
  saved = { stale: nowMs - 5000, fresh: nowMs };
  const ledger2 = enrich.createAttemptLedger(
    { get: function () { return saved; }, set: function (m) { saved = m; } },
    { ttlMs: 1000, now: function () { return nowMs; } }
  );
  assert.equal(ledger2.isRecent('stale'), false);
  assert.equal(ledger2.isRecent('fresh'), true);

  // store 抛错/返回垃圾时不炸，退化为空台账
  const ledger3 = enrich.createAttemptLedger(
    { get: function () { throw new Error('boom'); }, set: function () { throw new Error('boom'); } },
    { ttlMs: 1000, now: function () { return nowMs; } }
  );
  ledger3.mark('x');
  assert.equal(ledger3.isRecent('x'), true);
  assert.equal(ledger3.count(), 1);
});

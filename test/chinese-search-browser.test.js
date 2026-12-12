/* """以隔离窗口和命名站点函数验证中文检索、人工验证、取消、详情、分页及导航边界。""" */
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');
const { EventEmitter } = require('node:events');
const { createChineseBrowserSearch } = require('../electron/chinese-search-browser.js');
const home = 'https://scholar.example/';

/** 观察传入隔离世界的查询。 */
function queryText(params) { return params.query; }
/** 在 fixture 文档读取当前状态。 */
function inspect(params) { return globalThis.fixture.inspect(params, queryText(params)); }
/** 在 fixture 文档提交表单。 */
function submit(params) { return globalThis.fixture.submit(params); }
/** 在 fixture 文档翻页。 */
function next(params) { return globalThis.fixture.next(params); }
/** 在 fixture 文档读取详情。 */
function detail(params) { return globalThis.fixture.detail(params); }
/** 点击有序的临时结果。 */
function openRow({ row }) { return globalThis.fixture.openRow(row); }

/** 提供独立会话并记录所有安全设置。 */
function fixtureSession() {
  return Object.assign(new EventEmitter(), {
    setPermissionRequestHandler(fn) { this.request = fn; }, setPermissionCheckHandler(fn) { this.check = fn; },
    setDevicePermissionHandler(fn) { this.device = fn; }, setDisplayMediaRequestHandler(fn) { this.display = fn; },
    webRequest: { onBeforeRequest(filter, fn) { this.filter = filter; this.handler = fn; } },
    async clearData() { this.cleared = true; }
  });
}

class FixtureWindow extends EventEmitter {
  /** 接入可编程的隔离页面和一次性会话。 */
  constructor(options, io) {
    super();
    this.options = options;
    this.io = io;
    this.visits = [];
    this.visibility = [];
    const contents = this.webContents = new EventEmitter();
    contents.session = fixtureSession();
    contents.isLoadingMainFrame = () => false;
    contents.getURL = () => this.href || '';
    contents.setWindowOpenHandler = fn => { contents.open = fn; };
    contents.executeJavaScriptInIsolatedWorld = (id, scripts) => this.runScript(id, scripts);
  }
  /** 仅允许在独立 world 中执行适配器。 */
  async runScript(id, scripts) {
    assert.ok(id > 999);
    assert.equal(scripts.length, 1);
    const world = { location: new URL(this.href), fixture: this.io };
    const result = await vm.runInNewContext(scripts[0].code, world);
    assert.equal(world.injected, undefined);
    return structuredClone(result);
  }
  /** 记录实际导航地址和表单状态。 */
  async loadURL(url, options) {
    this.href = url;
    this.visits.push({ url, options });
    this.webContents.emit('did-start-navigation', { isMainFrame: true });
    await this.io.load?.(url);
  }
  /** 记录窗口菜单。 */
  setMenu(menu) { this.menu = menu; }
  /** 记录验证窗展示。 */
  show() { this.visibility.push('show'); this.io.shown?.resolve(); }
  /** 记录验证窗隐藏。 */
  hide() { this.visibility.push('hide'); }
  /** 查询窗口销毁状态。 */
  isDestroyed() { return !!this.destroyed; }
  /** 发出原生关闭事件。 */
  destroy() { this.destroyed = true; this.emit('closed'); }
}

/** 组合站点模块、隔离父窗和可控期限。 */
function fixture(io, options = {}) {
  const parent = Object.assign(new EventEmitter(), { isDestroyed: () => false });
  const windows = [];
  const site = { hosts: io.hosts || ['scholar.example'], helpers: [queryText], inspect,
    startUrl(query, params) { io.entry = { query, params }; return home; } };
  for (const [name, fn] of Object.entries({ submit, next, detail, openRow })) if (io[name]) site[name] = fn;
  if (io.resolveRow) site.resolveRow = io.resolveRow;
  class BrowserWindow extends FixtureWindow {
    constructor(settings) { super(settings, io); windows.push(this); io.win = this; }
  }
  const search = createChineseBrowserSearch({ BrowserWindow, getParent: () => parent, loadSite: () => site,
    pollMs: 3, pageTimeoutMs: 5000, ...options });
  const run = (params = {}, source = 'cnki') => search(source, { query: '题名', limit: 5, ...params });
  return { io, run, parent, windows };
}

/** 构造有来源链接的记录。 */
function paper(title, path, fields = {}) {
  return { title, pageUrl: home + path, type: 'journal-article', year: 2024, ...fields };
}

/** 构造已识别的结果页。 */
function results(rows, extra = {}) { return { state: 'results', rows, hasNext: false, ...extra }; }

/** 核对文档导航、下载和权限边界。 */
function checkGuards(win) {
  const wc = win.webContents;
  const session = wc.session;
  const prefs = win.options.webPreferences;
  assert.deepEqual([prefs.sandbox, prefs.contextIsolation, prefs.nodeIntegration, prefs.webviewTag, prefs.preload], [true, true, false, false, undefined]);
  assert.equal(win.options.show, false);
  assert.doesNotMatch(prefs.partition, /^persist:/);
  assert.equal(session.check(), false);
  assert.equal(session.device(), false);
  session.request(wc, 'camera', granted => assert.equal(granted, false));
  session.display({}, streams => assert.deepEqual(streams, {}));
  for (const [name, url] of [['will-navigate', 'https://scholar.example.evil.invalid/'], ['will-frame-navigate', 'file:///a'], ['will-redirect', 'https://user@scholar.example/']]) {
    let blocked = false;
    wc.emit(name, { url, preventDefault() { blocked = true; } });
    assert.equal(blocked, true);
  }
  session.webRequest.handler({ url: 'https://scholar.example:444/' }, response => assert.equal(response.cancel, true));
  let download = false;
  session.emit('will-download', { preventDefault() { download = true; } });
  assert.ok(download);
}

test('表单新页保留真实同站 URL、POST 和来源，脚本参数隔离且默认隐藏', async () => {
  const query = '"); globalThis.injected = 1; // </script> 中文';
  const referrer = { url: home, policy: 'same-origin' };
  const data = [{ type: 'rawData', bytes: Buffer.from('term=fixture') }];
  const io = { inspect(params, value) {
    assert.equal(value, query); assert.equal(params.signal, undefined); assert.equal(params.password, undefined);
    return io.win.href === home ? { state: 'form' } : results([paper('甲', 'a')], { count: 1 });
  }, submit() {
    checkGuards(io.win);
    const open = io.win.webContents.open;
    for (const url of ['https://other.example/', 'javascript:alert(1)', 'https://user@scholar.example/']) {
      assert.deepEqual(open({ url, disposition: 'foreground-tab' }), { action: 'deny' });
    }
    open({ url: home + 'bad', disposition: 'other' });
    open({ url: home + 'bad', disposition: 'foreground-tab', postBody: { data: [{ type: 'file' }] } });
    open({ url: home + 'results?query=real', disposition: 'background-tab', referrer, postBody: { contentType: 'application/x-www-form-urlencoded', data } });
    return true;
  } };
  const f = fixture(io);
  const out = await f.run({ query, documentType: 'journal', password: 'ignored' });
  assert.equal(io.entry.params.documentType, 'journal'); assert.equal(out.count, 1);
  assert.deepEqual(io.win.visits[1], { url: home + 'results?query=real', options: { httpReferrer: referrer, postData: data, extraHeaders: 'Content-Type: application/x-www-form-urlencoded' } });
  assert.equal(io.win.visits.length, 2); assert.deepEqual(io.win.visibility, []);
  assert.ok(io.win.isDestroyed() && io.win.webContents.session.cleared);
  assert.equal(io.win.webContents.session.listenerCount('will-download'), 0); assert.equal(f.parent.listenerCount('closed'), 0);
});

test('最多扫描三页，核对类型和未知年份，重复行及暂留旧页不重复计数', async () => {
  const a = paper('甲', 'a', { type: '期刊', abstract: '列表片段…' });
  const pages = [[a, paper('未知年', 'u', { year: null })], [a, paper('博士', 'd', { type: 'doctoral-thesis' })], [paper('乙', 'b')], [paper('第四页', 'x')]];
  let index = 0, stale = false;
  const f = fixture({ inspect() {
    const n = stale ? index - 1 : index; stale = false;
    return results(pages[n], { pageKey: String(n), hasNext: true, count: 200 });
  }, next() { index++; stale = true; return true; } });
  const out = await f.run({ documentType: 'journal', yearTo: 2025 });
  assert.equal(index, 2); assert.deepEqual(out.results.map(row => row.title), ['甲', '乙']);
  assert.equal(out.results[0].type, 'journal-article'); assert.equal(out.results[0].abstract, '');
  assert.equal(out.results[0].snippet, '列表片段…'); assert.equal(out.count, null);
  assert.deepEqual(out.coverage, { pagesScanned: 3, recordsScanned: 5, upstreamTotal: 200, exhausted: false });
  index = 0;
  f.io.next = () => { throw Error('翻页失败'); };
  const partial = await f.run({ documentType: 'journal', yearTo: 2025 });
  assert.deepEqual([partial.results[0].title, partial.interrupted, partial.coverage.exhausted], ['甲', 'upstream_error', false]);
});

test('单篇详情失败保留列表，后续同站详情可补硕士类型、年份、DOI 和摘要', async () => {
  const list = [paper('甲', 'bad', { type: 'master-thesis' }), paper('乙', 'good?token=test', { year: null, type: 'dissertation' }),
    paper('博士', 'doctor', { type: 'doctoral-thesis' })];
  const io = { inspect: () => results(list, { count: 3 }), load(url) { if (url.endsWith('/bad')) throw Error('single failure'); },
    detail({ row }) { assert.equal(row.title, '乙'); return { title: '乙', type: '硕士', year: 2023, doi: '10.1010/ABC', abstract: '本文的完整摘要。', cookie: 'secret' }; } };
  const out = await fixture(io).run({ documentType: 'master', yearFrom: 2020 });
  assert.equal(out.count, 2); assert.equal(out.coverage.exhausted, true);
  assert.deepEqual(out.results.map(row => [row.title, row.type, row.abstract]), [['甲', 'master-thesis', ''], ['乙', 'master-thesis', '本文的完整摘要。']]);
  assert.equal(out.results[1].doi, '10.1010/abc'); assert.equal(out.results[1].pageUrl, home + 'good');
  assert.equal(out.results[1].cookie, undefined); assert.equal(io.win.visits.at(-1).url, home + 'good?token=test');
});

test('显式验证只展示一次原窗并允许人工完成，自动路由直接报告验证', async () => {
  let verified = false;
  const io = { shown: Promise.withResolvers(), inspect: () => verified ? { state: 'empty', count: 0 } : { state: 'verify' } };
  const f = fixture(io);
  await assert.rejects(f.run(), { code: 'verification_required' }); assert.deepEqual(f.windows[0].visibility, []);
  const waiting = f.run({ allowInteraction: true }); await io.shown.promise;
  assert.equal(f.windows.length, 2); assert.notEqual(f.windows[0].options.webPreferences.partition, io.win.options.webPreferences.partition);
  verified = true;
  const out = await waiting;
  assert.deepEqual(io.win.visibility, ['show', 'hide']); assert.equal(out.count, 0);
  assert.deepEqual(out.coverage, { pagesScanned: 1, recordsScanned: 0, upstreamTotal: 0, exhausted: true });
});

test('关闭验证窗、并发冲突和父级取消各自清理并释放来源', async () => {
  const io = { shown: Promise.withResolvers(), inspect: () => ({ state: 'verify' }) };
  const f = fixture(io);
  const first = f.run({ allowInteraction: true }); await io.shown.promise;
  await assert.rejects(f.run(), { code: 'busy' }); assert.equal(f.windows.length, 1);
  io.win.destroy(); await assert.rejects(first, { code: 'closed' }); assert.equal(f.parent.listenerCount('closed'), 0);
  const ctrl = new AbortController(), reason = Error('用户停止'), started = Promise.withResolvers();
  io.load = () => { started.resolve(); return new Promise(() => {}); };
  const second = f.run({ signal: ctrl.signal }); await started.promise; ctrl.abort(reason);
  await assert.rejects(second, error => error === reason); assert.ok(io.win.isDestroyed() && io.win.webContents.session.cleared);
  await assert.rejects(f.run({ signal: ctrl.signal }), error => error === reason); assert.equal(f.windows.length, 2);
});

test('文档加载和人工验证独立超时，远端错误携带稳定代码', async () => {
  let state = 'loading';
  const io = { inspect: () => ({ state }) };
  const f = fixture(io, { pageTimeoutMs: 50, verificationTimeoutMs: 30 });
  await assert.rejects(f.run(), { code: 'timeout' }); state = 'verify';
  await assert.rejects(f.run({ allowInteraction: true }), { code: 'verification_required' });
  assert.deepEqual(io.win.visibility, ['show']); state = 'error'; await assert.rejects(f.run(), { code: 'upstream_error' });
});

test('临时行只认领允许的详情地址，前后台标签均不改变原列表', async () => {
  const rows = [{ title: '跳过', clickIndex: 0 }, { title: '甲', clickIndex: 1 }, { title: '乙', clickIndex: 2 }];
  const io = { inspect: () => results(rows), openRow(row) {
    if (!row.clickIndex) return false;
    const disposition = row.clickIndex === 1 ? 'foreground-tab' : 'background-tab';
    for (const url of ['https://scholar.example.bad/articles/no', home + 'irrelevant', home + 'articles/id' + row.clickIndex]) {
      assert.deepEqual(io.win.webContents.open({ url, disposition }), { action: 'deny' });
    }
    return true;
  }, resolveRow(row, url) {
    const id = new URL(url).pathname.match(/^\/articles\/(id\d+)$/)?.[1];
    return id ? { ...row, pageUrl: url, pubscholarId: id } : null;
  } };
  const f = fixture(io);
  const out = await f.run({}, 'pubscholar'); assert.deepEqual(out.results.map(row => row.pubscholarId), ['id1', 'id2']);
  assert.equal(io.win.visits.length, 1); assert.equal(out.count, null);
  io.openRow = () => false; await assert.rejects(f.run({}, 'pubscholar'), { code: 'upstream_error' });
});

test('同站编号相同但 DOI 冲突、同题且编号冲突时保留独立作品', async () => {
  const a = paper('同一期刊文章', 'same', { cnkiId: 'CJFD.ABC1', doi: '10.1000/a', sourceName: '期刊' });
  const rows = [a, { ...a, cnkiId: 'CJFQ.ABC1', doi: '10.1000/b' }, { ...a, cnkiId: 'CJFQ.ABC2' }, { ...a }];
  const out = await fixture({ inspect: () => results(rows) }).run();
  assert.deepEqual(out.results.map(row => [row.cnkiId, row.doi]), [
    ['CJFQ.ABC1', '10.1000/a'], ['CJFQ.ABC1', '10.1000/b'], ['CJFQ.ABC2', '10.1000/a']]);
});

test('仅以知网正文确认的同一编号将临时 v 地址换为固定详情链接', async () => {
  const base = 'https://kns.cnki.net', temporary = base + '/kcms2/article/abstract?v=opaque';
  const fixed = base + '/kcms/detail/detail.aspx?dbcode=CJFQ&filename=STUDY1';
  const io = { hosts: ['scholar.example', 'kns.cnki.net'], inspect: () => results([paper('研究', 'a', { pageUrl: temporary })]),
    detail: () => ({ title: '研究', cnkiId: 'CJFQ.STUDY1', pageUrl: fixed, doi: '10.1000/paper', abstract: '本文摘要。' }) };
  const f = fixture(io, { detailTimeoutMs: 35 });
  const hit = (await f.run()).results[0]; assert.equal(hit.cnkiId, 'CJFQ.STUDY1'); assert.equal(hit.pageUrl, fixed);
  io.detail = () => ({ cnkiId: 'CJFQ.OTHER', pageUrl: fixed, doi: '10.1000/wrong' });
  const conflict = (await f.run()).results[0]; assert.equal(conflict.cnkiId, ''); assert.equal(conflict.doi, ''); assert.equal(conflict.pageUrl, temporary);
});

test('泛称 article 需核实期刊身份，同题的其他原生编号不能回填 DOI', async () => {
  const rows = [paper('题名', 'a', { cnkiId: 'CJFQ.ABC1' }), paper('类型未知', 'b', { type: 'article' })];
  const io = { inspect: () => results(rows), detail: ({ row }) => row.cnkiId ?
    { title: row.title, cnkiId: 'CJFQ.ABC2', doi: '10.1000/conflict', abstract: '另一条正文。' } : { type: 'article' } };
  const out = await fixture(io, { detailTimeoutMs: 30 }).run({ documentType: 'journal' });
  assert.deepEqual(out.results.map(row => [row.title, row.doi, row.abstract]), [['题名', '', '']]);
  assert.equal(out.count, null); assert.equal(out.coverage.exhausted, true);
});

test('点击超时放弃未确认身份，停止能打断正在等候的弹窗', async () => {
  const io = { inspect: () => results([{ title: '甲', clickIndex: 0 }]), openRow: () => true,
    resolveRow: () => { throw Error('不应执行'); } };
  const f = fixture(io, { clickTimeoutMs: 25 });
  await assert.rejects(f.run({}, 'pubscholar'), { code: 'upstream_error' });
  assert.equal(io.win.visits.length, 1);
  const ctrl = new AbortController(), reason = Error('停止点击'), clicked = Promise.withResolvers();
  io.openRow = () => { clicked.resolve(); return true; };
  const work = f.run({ signal: ctrl.signal }, 'pubscholar'); await clicked.promise; ctrl.abort(reason);
  await assert.rejects(work, error => error === reason); assert.ok(io.win.webContents.session.cleared);
});

test('维普经过双阶段加载和正文展开后取得完整摘要，详情总期限也能终止等待', async () => {
  let reads = 0;
  const list = results([paper('维普题名', 'detail')]);
  const io = { inspect: () => list, load: url => url === home ? undefined : new Promise(done => setTimeout(done, 5100)),
    detail() { reads++; return reads === 3 ? { state: 'loading' } : { title: '维普题名', type: 'journal-article',
      doi: '10.1234/vip', abstract: reads >= 4 ? '展开后的完整正文摘要。' : '' }; } };
  const out = await fixture(io).run({}, 'cqvip');
  assert.equal(reads, 4); assert.equal(out.results[0].abstract, '展开后的完整正文摘要。');
  const slow = fixture({ inspect: () => list, detail: () => new Promise(() => {}) }, { detailBudgetMs: 20 });
  const limited = await slow.run({}, 'cqvip'); assert.equal(limited.results.length, 1); assert.ok(slow.io.win.isDestroyed());
});

test('详情验证码保留已取列表，详情读取时停止或关窗仍终止任务', async () => {
  const io = { inspect: () => results([paper('甲', 'a'), paper('乙', 'b')]), detail: () => ({ state: 'verify' }) };
  const f = fixture(io);
  const out = await f.run(); assert.equal(out.results.length, 2); assert.equal(io.win.visits.length, 2);
  const started = Promise.withResolvers(), ctrl = new AbortController(), reason = Error('停止详情');
  io.detail = () => { started.resolve(); return new Promise(() => {}); };
  const pending = f.run({ signal: ctrl.signal }); await started.promise; ctrl.abort(reason);
  await assert.rejects(pending, error => error === reason);
  io.detail = () => ({ state: 'verify' }); io.shown = Promise.withResolvers();
  const closing = f.run({ allowInteraction: true }); await io.shown.promise; io.win.destroy();
  await assert.rejects(closing, { code: 'closed' });
});

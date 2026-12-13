/* """从 LitBoard 根目录运行 node --test 本文件。仅用临时库验证导入、保存和助手状态，失败表示未达预期。""" */
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const vm = require('node:vm');
const Module = require('node:module');
const { DatabaseSync } = require('node:sqlite');
const project = Module.createRequire(path.resolve(__dirname, '../package.json'));
assert.equal(project('./package.json').name, 'litboard', '请从 LitBoard 仓库根目录运行');
const { createLibraryDb } = project('./electron/db.js');
const { createResearchDb } = project('./electron/research-db.js');
const { buildSyntheticWorkspace } = project('./scripts/gen-synthetic-lib.js');
const { create } = project('./js/app/workspace-store.js');
const model = project('./js/model.js');
const csl = project('./js/csljson.js');

/** 新建独立的 SQLite 库并在测试后回收。 */
async function fixture(t, count = 2) {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'litboard-review-'));
  const db = createLibraryDb(dir);
  t.after(async () => {
    await db.close();
    await fs.rm(dir, {recursive: true, force: true, maxRetries: 3});
  });
  await db.open();
  const ws = buildSyntheticWorkspace(count);
  ws.papers[0].abstract = '';
  db.replaceState(ws);
  return {db, dir};
}

/** 接入真实工作区队列与数据库，模拟桌面传输。 */
async function connect(db) {
  const state = {}, log = {};
  const desktop = {
    loadLibrary: async () => db.loadState(),
    replaceLibrary: async workspace => db.replaceState(workspace),
    saveLibrary: async (workspace, baseSignatures) => {
      log.request = {workspace, baseSignatures};
      log.reply = db.saveState({...workspace, baseSignatures});
      return log.reply;
    }
  };
  const store = create({
    state, model, uid: () => 'generated', desktop: () => desktop,
    T: msg => msg, toast: msg => { log.message = msg; },
    onLoad: ok => assert.ok(ok), scheduleSync() {}, resolveConflicts: async () => false
  });
  await store.load();
  return {store, state, log, desktop};
}

/** 提取当前版本的界面分派代码，保持项目文件不变。 */
async function appFragment(pattern) {
  const src = await fs.readFile(path.resolve(__dirname, '../js/app.js'), 'utf8');
  const match = src.match(pattern);
  assert.ok(match, '界面结构已变更，请改用对应模块的正式入口');
  return match[0];
}

/** 捕获扩展通知的真实回调，替代渲染和下载。 */
async function listen(store) {
  const fragment = await appFragment(/^ {8}desktop\.onLibraryUpdated\(function[\s\S]*?^ {8}\}\);/m);
  let reload, callback;
  const desktop = {onLibraryUpdated(fn) { callback = fn; }};
  vm.runInNewContext(fragment, {
    desktop, load() { reload = store.load(); return reload; },
    renderAll() {}, toast() {}, T: msg => msg, autoFetchPdfAfterBridgeSave() {}
  });
  return async info => { callback(info); await reload; };
}

/** 比较通知是否进入保存防抖窗口。 */
async function pendingEdit(t, early) {
  const {db} = await fixture(t);
  const {state, store, log} = await connect(db);
  const notify = await listen(store);
  const item = state.papers[0];
  item.title = 'Edited locally';
  const pending = store.save(true);
  if (!early) await store.waitForIdle();
  const {paper} = db.bridgeUpsertPaper({title: 'From extension', doi: '10.1234/example'});
  await notify({paperId: paper.id, title: paper.title});
  const idle = await store.waitForIdle();
  const result = await pending;
  assert.ok(db.getPaper(paper.id));
  t.diagnostic(JSON.stringify({result, idle, papersWritten: log.reply.papersWritten}));
  assert.equal(db.getPaper(item.id).title, 'Edited locally');
}

test('对照组 · 保存完成后收到扩展通知，编辑仍在', t => pendingEdit(t, false));
test('扩展通知早于防抖提交时应保留待保存的标题', t => pendingEdit(t, true));

test('扩展补摘要且通知延迟，另篇连续保存不得覆盖摘要', async t => {
  const {db} = await fixture(t);
  const {state, store, log} = await connect(db);
  const first = state.papers.find(p => p.id === 'syn-000001');
  const second = state.papers.find(p => p !== first);
  const result = db.bridgeUpsertPaper({doi: first.doi, abstract: 'From extension'});
  assert.equal(result.changed, true);
  for (let i = 1; i <= 2; i++) {
    second.title = 'Edit ' + i;
    const saved = store.save(true);
    await store.waitForIdle();
    t.diagnostic(JSON.stringify({saved: await saved, writes: log.reply.papersWritten, abstract: db.getPaper(first.id).abstract}));
  }
  assert.equal(db.getPaper(first.id).abstract, 'From extension');
});

test('本项目导出的 CSL 数组应走追加入口，保留原条目', async t => {
  const {db} = await fixture(t);
  const {store, state} = await connect(db);
  const fragment = await appFragment(/^ {2}function importJsonText\(text\) \{[\s\S]*?^ {2}\}/m);
  const data = csl.exportCslJson([{key: 'newRecord', title: 'New work', doi: '10.1111/example', entryType: 'article'}]);
  assert.equal(csl.looksLikeCslJson(data), true);
  let mode, write;
  const ui = {
    state, uid: () => 'newId', window: {LitModel: model, LitCslJson: csl},
    T: msg => msg, toast() {}, renderAll() {}, currentImportFolderId() {}, importFolderLabel() { return ''; },
    dlgConfirm: async title => { t.diagnostic('模拟确认弹窗 ' + title); return true; },
    restoreJsonWorkspace(workspace) { mode = 'replace'; write = store.replace(workspace); },
    addPapers(rows) { mode = 'append'; return {added: rows.length}; }
  };
  vm.runInNewContext(fragment, ui);
  ui.importJsonText(JSON.stringify(data));
  await new Promise(resolve => setImmediate(resolve));
  await write;
  assert.deepEqual({mode, prior: !!db.getPaper('syn-000001')}, {mode: 'append', prior: true});
});

test('SQLite 回滚后内存仍应为原库，下一笔编辑不应混入新库', async t => {
  const {db} = await fixture(t);
  const {store, state} = await connect(db);
  const raw = new DatabaseSync(db.paths.file);
  try {
    raw.exec("CREATE TRIGGER simulatedFailure BEFORE INSERT ON papers BEGIN SELECT RAISE(ABORT,'fixture rollback'); END");
    await assert.rejects(store.replace({papers: [{id: 'replacement', title: 'Restore'}]}), /fixture rollback/);
    raw.exec('DROP TRIGGER simulatedFailure');
  } finally { raw.close(); }
  const visible = state.papers.map(p => p.id).sort();
  const prior = db.loadState().papers.map(p => p.id).sort();
  assert.equal(prior.length, 2);
  state.papers[0].rating = 3;
  const saved = store.save(true);
  await store.waitForIdle();
  assert.ok(await saved);
  const after = db.loadState().papers.map(p => p.id).sort();
  assert.deepEqual({visible, after}, {visible: prior, after: prior});
});

/** 使用真实 IPC 处理函数，替换 Electron 和远端站点。 */
function register(db, researchDb, paper) {
  const handlers = new Map(), sender = {}, original = Module._load;
  Module._load = function (name) {
    if (name === 'electron') return {app: {}, ipcMain: {handle: (name, fn) => handlers.set(name, fn)}};
    return original.apply(this, arguments);
  };
  try {
    const ctx = project('./electron/ipc/context.js');
    ctx.mainWindow = {isDestroyed: () => false, webContents: sender};
    ctx.libraryDb = db;
    ctx.researchDb = researchDb;
    ctx.researchNet = {searchChinese: async () => ({count: 1, results: [paper]})};
    project('./electron/ipc/library.js').register();
    project('./electron/ipc/research.js').register();
    return (name, input) => handlers.get(name)({sender, senderFrame: null}, input);
  } finally { Module._load = original; }
}

test('扩展补录与整库替换后，查证工具应立即识别收藏状态', async t => {
  const {db, dir} = await fixture(t);
  const researchDb = createResearchDb({dir: path.join(dir, 'research')});
  await researchDb.open();
  try { await checkCollection(db, researchDb); }
  finally { researchDb.close(); }
});

/** 在索引缓存有效期内依次验证三条写入路径。 */
async function checkCollection(db, researchDb) {
  const paper = {title: '城市绿地研究', doi: '10.1111/example', cnkiId: 'CJFQ.TEST0001', year: 2025};
  const call = register(db, researchDb, paper);
  const seen = async () => {
    const out = await call('research:search-papers', {query: '城市绿地', sources: ['cnki']});
    return out.routes[0].works[0].inLibrary;
  };
  const flags = [await seen()];
  const {paper: saved} = db.bridgeUpsertPaper(paper);
  assert.ok(db.getPaper(saved.id));
  flags.push(await seen());
  await call('library:save', {workspace: db.loadState()});
  flags.push(await seen());
  await call('library:replace', {papers: []});
  assert.equal(db.loadState().papers.length, 0);
  flags.push(await seen());
  assert.deepEqual(flags, [false, true, true, false]);
}

test('刷新读取途中再次编辑，旧读取结果不覆盖后来的修改', async t => {
  const {db} = await fixture(t);
  const {state, store, desktop} = await connect(db);
  const started = Promise.withResolvers(), delayed = Promise.withResolvers();
  const load = desktop.loadLibrary;
  desktop.loadLibrary = async () => {
    const stale = await load();
    desktop.loadLibrary = load;
    started.resolve();
    await delayed.promise;
    return stale;
  };
  const refreshing = store.load();
  await started.promise;
  state.papers[0].title = 'changed during load';
  const saved = store.save(true);
  delayed.resolve();
  await refreshing;
  assert.ok(await saved);
  assert.equal(state.papers[0].title, 'changed during load');
  assert.equal(db.getPaper(state.papers[0].id).title, 'changed during load');
});

test('保存失败时扩展通知不能覆盖内存，重试后可以正常刷新', async t => {
  const {db} = await fixture(t);
  const {state, store, desktop} = await connect(db);
  const save = desktop.saveLibrary;
  desktop.saveLibrary = async () => { throw Error('disk full'); };
  state.papers[0].title = 'pending';
  const pending = store.save(true);
  assert.equal(await store.load(), false);
  assert.equal(await pending, false);
  assert.equal(state.papers[0].title, 'pending');
  desktop.saveLibrary = save;
  assert.equal(await store.saveNow(true), true);
  assert.equal(await store.load(), true);
  assert.equal(state.papers[0].title, 'pending');
});

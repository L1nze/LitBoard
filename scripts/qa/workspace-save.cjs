/* """以万篇临时库连续测量单篇保存，含工作区与 SQLite，不计防抖或 Electron 传输。""" */
'use strict';
const fs = require('node:fs/promises');
const path = require('node:path');
const os = require('node:os');
const {performance} = require('node:perf_hooks');
const {serialize} = require('node:v8');
const assert = require('node:assert/strict');
const {createLibraryDb} = require('../../electron/db');
const {buildSyntheticWorkspace} = require('../gen-synthetic-lib');
const {create} = require('../../js/app/workspace-store');
const model = require('../../js/model');

/** 接入 SQLite 并记录传输对象。 */
function connect(db, state, sample) {
  const desktop = {loadLibrary: async () => db.loadState(), saveLibrary: async (workspace,baseSignatures) => {
    sample.request = {workspace,baseSignatures};
    sample.reply = db.saveState({...workspace,baseSignatures});
    return sample.reply;
  }};
  return create({state, model, desktop:() => desktop, saveDebounceMs:0, onLoad:ok => assert.ok(ok),
    T:text => text, toast:msg => assert.fail(msg), scheduleSync(){}, resolveConflicts:async () => false});
}

/** 预热一次，按最近秩统计二十次保存。 */
async function measure(db) {
  db.replaceState(buildSyntheticWorkspace(10000));
  const state = {}, sample = {}, samples = [];
  const store = connect(db,state,sample);
  await store.load();
  for (let i=0; i<=20; i++) {
    state.papers[11].title = 'Edit ' + i;
    const start = performance.now();
    assert.ok(await store.save(true));
    if (i) samples.push(Math.round(performance.now() - start));
    assert.equal(sample.request.workspace.papers.length,1);
    assert.equal(sample.reply.papersWritten,1);
  }
  assert.equal(db.getPaper(state.papers[11].id).title,'Edit 20');
  samples.sort((a,b) => a-b);
  console.log({p50Ms:samples[9], p95Ms:samples[18], requestBytes:serialize(sample.request).length,
    replyBytes:serialize(sample.reply).length, samples});
}

/** 限定生成和清理在本次新建目录。 */
async function run() {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(),'litboard-save-'));
  const db = createLibraryDb(dir);
  try { await db.open(); await measure(db); }
  finally { await db.close(); await fs.rm(dir,{recursive:true,force:true,maxRetries:3}); }
}
run().catch(error => { console.error(error); process.exitCode = 1; });

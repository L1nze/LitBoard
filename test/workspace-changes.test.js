/* """验证增量保存只打包必要的实体、投影和基线。""" */
'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const model = require('../js/model');
const changes = require('../js/app/workspace-changes');
const {buildSyntheticWorkspace} = require('../scripts/gen-synthetic-lib');

/** 以原始数据构造可变工作区和独立基线。 */
function fixture() {
  const state = buildSyntheticWorkspace(100);
  const paper = state.papers[2];
  state.notes = ['a', 'b'].map((id, i) => model.normalizeNote({id, paperId:paper.id, content:id, createdAt:1+i}));
  state.papers[2].notes = 'a';
  state.notes.push(model.normalizeNote({id:'other', paperId:state.papers[0].id}));
  const base = Object.fromEntries(['papers','notes','folders','tagColorRecords','savedSearches']
    .map(group => [group, Object.fromEntries(state[group].map(row => [row.id, structuredClone(row)]))]));
  const signatures = model.workspaceSignatures(state);
  return {state, paper, batch: () => changes.prepare(model, state, base, signatures)};
}

test('仅带上受影响的文献、笔记、两级目录及各自签名', () => {
  const {paper, batch} = fixture();
  paper.attachments[0].fileName = 'edited.pdf';
  const {snapshot, previous} = batch();
  assert.deepEqual(snapshot.papers.map(row => row.id), [paper.id]);
  assert.deepEqual(snapshot.notes.map(row => row.id), ['a','b']);
  assert.deepEqual(snapshot.folders.map(row => row.id), ['f-root-1','f-sub-1']);
  assert.deepEqual(Object.keys(previous.papers), [paper.id]);
  assert.equal(snapshot.papers[0].notes, 'a');
  paper.attachments[0].fileName = 'later.pdf';
  assert.equal(snapshot.papers[0].attachments[0].fileName, 'edited.pdf');
});

test('首条笔记删除后重算同篇投影，阅读时间不导致额外提交', () => {
  const {state, batch} = fixture();
  state.papers[0].lastReadAt = Date.now();
  state.notes[0].deletedAt = Date.now();
  const {snapshot} = batch();
  assert.equal(snapshot.papers.length, 1);
  assert.equal(snapshot.papers[0].notes, 'b');
});

test('目录墓碑使原有成员在同一批解除归属', () => {
  const {state, batch} = fixture();
  state.folders[2].deletedAt = Date.now();
  const {snapshot} = batch();
  assert.equal(snapshot.papers.length, 33);
  assert.ok(snapshot.papers.every(p => !p.folderIds.length));
});

test('空修改不携带任何文献，标签颜色和智能检索可单独保存', () => {
  const {state, batch} = fixture();
  state.tagColors.example = '#00ff00';
  state.savedSearches.push({id:'s1', name:'example', query:'year:2025'});
  const {snapshot} = batch();
  assert.deepEqual(snapshot.papers, []);
  assert.deepEqual(snapshot.tagColors, {example:'#00ff00'});
  assert.equal(snapshot.savedSearches[0].id, 's1');
});

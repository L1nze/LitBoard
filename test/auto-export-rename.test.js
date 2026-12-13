/* """验证附件改名时序与 BibTeX 保存、退出写入。""" */
'use strict';
const assert = require('node:assert/strict');
const test = require('node:test');
const fs = require('node:fs');
const vm = require('node:vm');
const path = require('node:path');
const model = require('../js/model');
const source = fs.readFileSync(path.join(__dirname, '../js/app.js'), 'utf8');

/** 加载桌面界面的目标函数区段。 */
function loadPart(ctx, first, next) {
  const start = source.indexOf(first);
  const end = source.indexOf(next, start);
  assert.ok(start >= 0 && end > start, first);
  vm.runInContext(source.slice(start, end), ctx);
}

test('导出采用当前表单，远端落库触发同步，退出等待写入', async () => {
  const writes = [], form = { value: 'new.bib' };
  const ctx = vm.createContext({ state: { papers: [] }, window: { LitModel: model,
    LitWorkspaceStore: require('../js/app/workspace-store'), LitBib: require('../js/bibtex') },
    desktop: { loadLibrary: async () => ({}), saveLibrary: async ws => ({ signatures: model.workspaceSignatures(ws) }),
      writeBib: async file => { writes.push(file); return { ok: true }; } },
    integrationConfig: { bibExportPath: 'old.bib' }, libraryLoadFailed: false,
    setTimeout, clearTimeout, $: () => form, toast() {}, T: s => s,
    uid: () => 'x', STORE_KEY: 'k', localStorage: {}, resolveSaveConflicts() {}, scheduleNutstoreSync() {} });
  loadPart(ctx, '  var bibAutoExportTimer', '  function scheduleNutstoreSync');
  loadPart(ctx, '  function initWorkspaceStore', '  function workspacePayload');
  ctx.initWorkspaceStore();
  await ctx.workspaceStore.load();
  await ctx.exportBibToConfiguredPath(true);
  assert.equal(writes[0].filePath, 'new.bib');
  await ctx.workspaceStore.applyIncoming({ papers: [{ id: 'p', title: 'From WebDAV' }] }, true);
  await ctx.flushBibAutoExport();
  assert.equal(writes.at(-1).filePath, 'old.bib');
  assert.match(writes.at(-1).content, /From WebDAV/);
});

test('并发改名按当前附件路径执行，元数据替换后路径仍有效', async () => {
  let paper = model.normalizePaper({ id: 'p', title: 'Paper',
    attachments: [{ id: 'att', kind: 'pdf', path: 'old.pdf', fileName: 'old.pdf' }] });
  const calls = [], releases = [];
  const queue = require('../js/rename').createQueue(() => paper, () => '{year}', async options => {
    calls.push(options);
    await new Promise(resolve => releases.push(resolve));
    return { path: options.baseName + '.pdf', name: options.baseName + '.pdf' };
  }, () => {});
  const first = queue.rename('p', 'att');
  await new Promise(setImmediate);
  paper = model.normalizePaper({ ...paper, year: 2025 });
  const next = queue.rename('p', 'att');
  releases.shift()();
  await first;
  await new Promise(setImmediate);
  assert.equal(calls[1].path, 'nodate.pdf');
  releases.shift()();
  await next;
  assert.equal(paper.pdfPath, '2025.pdf');
  assert.equal(paper.attachments[0].fileName, paper.pdfFileName);
});

test('合并到已有文献只改新挂入的 PDF，保留旧附件', async () => {
  const base = model.normalizePaper({ id: 'p', doi: '10.1234/sample', title: 'Study',
    attachments: [{ id: 'a', kind: 'pdf', fileName: 'keep.pdf', path: 'keep.pdf' }] });
  const calls = [];
  const ctx = vm.createContext({ state: { papers: [base], folders: [] },
    uid: () => 'new', T: s => s, save() {}, renderAll() {}, toast() {}, drawerId: '',
    window: { LitModel: model, LitDedupe: require('../js/dedupe'), LitRename: require('../js/rename') },
    desktop: { async renameFile(options) { calls.push(options.path); return { path: 'Study.pdf', name: 'Study.pdf' }; } },
    integrationConfig: { autoRenameOnImport: true, renameTemplate: '{title}' },
    backfillPdfFingerprints: async () => {}, queueImportedPdfIndex() {}, enrichImportedInBackground() {} });
  loadPart(ctx, '  function newPaper(', '  function getById(');
  ctx.getById = id => ctx.state.papers.find(p => p.id === id);
  loadPart(ctx, '  var renameQueue', '  var relatedPickerPaperId');
  loadPart(ctx, '  async function finishImportedPdfs', '  function finishPdfImport');
  const result = ctx.addPapers([{ doi: base.doi, title: base.title,
    attachments: [{ id: 'b', kind: 'pdf', fileName: 'new.pdf', path: 'new.pdf' }] }], {});
  await ctx.finishImportedPdfs(result);
  assert.deepEqual(calls, ['new.pdf']);
  assert.equal(ctx.state.papers[0].pdfPath, 'keep.pdf');
  assert.equal(ctx.state.papers[0].attachments[1].path, 'Study.pdf');
});

/* """在隔离目录验证审批档位、保存位置、精确替换和 SQLite 附件登记。""" */
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const { createFileAccess } = require('../electron/agent-file-access.js');
const { createLibraryDb } = require('../electron/db.js');
const { createTools } = require('../js/agenttools.js');
const { itemAttachmentDir } = require('../electron/item-storage.js');
const model = require('../js/model.js');
const vm = require('node:vm');
const signal = new AbortController().signal;
const context = { sessionId: 's1', turnId: 'turn1' };

/** 创建隔离的工作区、正式库和授权服务。 */
async function fixture(t) {
  const root = await fs.mkdtemp(path.join(await fs.realpath(os.tmpdir()), 'litboard-file-access-'));
  const workspace = path.join(root, 'workspace'), config = path.join(root, 'config');
  const db = createLibraryDb(config);
  const f = { root, workspace, config, db, mode: 'ask', readRequests: [], allowRead: true };
  await fs.mkdir(workspace);
  await db.open();
  t.after(async () => { await db.close(); await fs.rm(root, { force: true, recursive: true }); });
  db.saveState({ papers: [{ id: 'p1', title: 'First' }, { id: 'p2', title: 'Second' }] });
  f.files = createFileAccess({ db: () => f.db, configDir: () => config, documentsDir: () => workspace,
    sensitiveDirs: () => [config], mode: () => f.mode,
    approveRead: async target => { f.readRequests.push(target.name); return f.allowRead; } });
  f.read = (args, ctx = context) => f.files.read({ ...ctx, ...args }, signal);
  f.preview = (args, ctx = context) => f.files.preview({ ...ctx, ...args }, signal);
  f.decide = (draft, approved = true, ctx = context, abort = signal) => f.files.decide({ ...ctx, token: draft.token, approved }, abort);
  return f;
}

/** 构造工作目录中新建文件的提议。 */
function create(name, value) { return { path: name, operation: 'create', newText: value }; }

test('无需授权目录，拒绝、跨会话确认和凭据重放均不写文件', async t => {
  const f = await fixture(t), file = create('notes.md', '# 笔记\n');
  const draft = await f.preview(file);
  assert.equal(draft.requiresApproval, true);
  assert.match(draft.diff, /\+ # 笔记/);
  assert.deepEqual(await fs.readdir(f.workspace), []);
  await assert.rejects(f.decide(draft, true, { ...context, sessionId: 's2' }), /凭据/);
  await assert.rejects(f.decide(draft, true, { ...context, turnId: 'turn2' }), /凭据/);
  assert.deepEqual(await f.decide(draft, false), { saved: false });
  await assert.rejects(f.decide(draft), /凭据/);
  const pending = await f.preview(file);
  f.files.revoke('s1');
  await assert.rejects(f.decide(pending), /凭据/);
  assert.deepEqual(await fs.readdir(f.workspace), []);
});

test('分页读取、唯一替换及 BOM 和混合换行保真', async t => {
  const f = await fixture(t), file = path.join(f.workspace, 'data.md');
  const original = '\uFEFF# Title\r\nA\r\nB\nend\n' + '字'.repeat(4500);
  await fs.writeFile(file, original);
  const listed = await f.read({ path: '.' });
  assert.deepEqual(listed.entries, [{ name: 'data.md', directory: false }]);
  const first = await f.read({ path: 'data.md' }), next = await f.read({ path: 'data.md', offset: first.nextOffset });
  assert.equal(first.text + next.text, original.slice(1));
  const edit = { path: 'data.md', operation: 'replace', oldText: 'A\nB', newText: 'C\nD' };
  await assert.rejects(f.preview(edit), /先用 read_file/);
  await assert.rejects(f.preview({ ...edit, revision: first.revision, oldText: '字' }), /唯一/);
  const draft = await f.preview({ ...edit, revision: first.revision });
  assert.match(draft.diff, /- A\n- B/);
  await f.decide(draft);
  assert.equal(await fs.readFile(file, 'utf8'), original.replace('A\r\nB', 'C\r\nD'));
  await assert.rejects(f.preview({ ...edit, revision: first.revision }), /版本已失效/);
});

test('批准后复查外部修改、并发创建、取消和目标路径', async t => {
  const f = await fixture(t), file = path.join(f.workspace, 'a.txt');
  const requests = await Promise.all(['first', 'second'].map(body => f.preview(create('a.txt', body))));
  const attempts = await Promise.allSettled(requests.map(r => f.decide(r)));
  assert.equal(attempts.filter(r => r.status === 'fulfilled').length, 1);
  const prior = await f.read({ path: 'a.txt' });
  const edit = { operation: 'replace', path: 'a.txt', revision: prior.revision, oldText: prior.text, newText: 'new' };
  const draft = await f.preview(edit);
  await fs.writeFile(file, 'external change');
  await assert.rejects(f.decide(draft), /已变更/);
  assert.equal(await fs.readFile(file, 'utf8'), 'external change');
  const stopped = new AbortController(); stopped.abort();
  await assert.rejects(f.decide(await f.preview(create('b.txt', 'new')), true, context, stopped.signal), /停止/);
  assert.deepEqual(await fs.readdir(f.workspace), ['a.txt']);
});

test('可填入已读取的空文档，确认期间目录被重定向时丢弃修改', async t => {
  const f = await fixture(t), folder = path.join(f.workspace, 'nested');
  await f.decide(await f.preview(create('empty.txt', '')));
  const empty = await f.read({ path: 'empty.txt' });
  await f.decide(await f.preview({ path: 'empty.txt', operation: 'replace', revision: empty.revision, oldText: '', newText: 'filled' }));
  assert.equal(await fs.readFile(path.join(f.workspace, 'empty.txt'), 'utf8'), 'filled');
  await fs.mkdir(folder);
  const draft = await f.preview(create('nested/unapproved.txt', 'data'));
  await fs.rmdir(folder);
  await fs.symlink(f.root, folder, 'junction');
  await assert.rejects(f.decide(draft), /目标已变更/);
  await assert.rejects(fs.stat(path.join(f.root, 'unapproved.txt')), { code: 'ENOENT' });
});

test('拒绝设备名和二进制，附件身份不能指向条目外的原件', async t => {
  const f = await fixture(t);
  for (const name of ['NUL.md', 'file.md:alt', '\\\\.\\pipe\\local']) {
    await assert.rejects(f.preview(create(name, 'data')), /路径/);
  }
  await fs.writeFile(path.join(f.workspace, 'binary.md'), Buffer.from([0, 1]));
  await assert.rejects(f.read({ path: 'binary.md' }), /UTF-8/);
  await fs.writeFile(path.join(f.root, 'private.md'), 'private');
  await fs.link(path.join(f.root, 'private.md'), path.join(f.workspace, 'link.md'));
  await assert.rejects(f.read({ path: 'link.md' }), /普通文本/);
  const paper = f.db.getPaper('p1');
  paper.attachments.push({ id: 'outside', kind: 'supp', path: path.join(f.root, 'private.md'), fileName: 'private.md' });
  f.db.saveState({ papers: [paper] });
  await assert.rejects(f.read({ paperId: 'p1', attachmentId: 'outside' }), /已登记/);
  assert.equal(await fs.readFile(path.join(f.root, 'private.md'), 'utf8'), 'private');
});

test('论文总结走通用工具，确认后只挂到目标条目，重开可读取', async t => {
  const f = await fixture(t), markdown = '# 论文总结\n\n1. 定义指标\n2. 验证假设\n';
  const dir = itemAttachmentDir(f.config, 'p2');
  const input = { paperId: 'p2', operation: 'create', newText: markdown };
  const draft = await f.preview(input);
  assert.equal(draft.title, 'Second');
  await assert.rejects(fs.stat(dir), { code: 'ENOENT' });
  const saved = await f.decide(draft);
  assert.equal(saved.attachment.path, path.join(dir, '论文总结.md'));
  await f.db.close(); await f.db.open();
  assert.deepEqual(f.db.getPaper('p1').attachments, []);
  assert.deepEqual(f.db.getPaper('p2').attachments, [saved.attachment]);
  const target = { paperId: 'p2', attachmentId: saved.attachment.id };
  const read = await f.read(target);
  assert.equal(read.text, markdown);
  const update = await f.preview({ ...target, operation: 'replace', revision: read.revision, oldText: '定义指标', newText: '定义样本' });
  assert.equal((await f.decide(update)).attachment.id, saved.attachment.id);
  assert.equal((await f.read(target)).text, markdown.replace('定义指标', '定义样本'));
  assert.equal(f.readRequests.length, 0);
  await assert.rejects(f.preview({ ...input, fileName: '论文总结.md' }), /同名/);
  const second = await f.decide(await f.preview(input));
  assert.equal(second.name, '论文总结-2.md');
  assert.equal(await fs.readFile(saved.attachment.path, 'utf8'), markdown.replace('定义指标', '定义样本'));
});

test('条目删除或数据库登记失败不遗留文件', async t => {
  const f = await fixture(t), args = { paperId: 'p1', fileName: 'x.md', operation: 'create', newText: 'one' };
  const draft = await f.preview(args), db = f.db;
  f.db = { getPaper: db.getPaper, attachItemFile() { throw new Error('模拟登记失败'); } };
  await assert.rejects(f.decide(draft), /登记失败/);
  assert.deepEqual(await fs.readdir(itemAttachmentDir(f.config, 'p1')), []);
  f.db = db;
  const pending = await f.preview(args);
  const paper = db.getPaper('p1'); paper.deletedAt = Date.now();
  db.saveState({ papers: [paper] });
  await assert.rejects(f.decide(pending), /未找到/);
  assert.deepEqual(db.getPaper('p1').attachments, []);
});

test('模型参数不能授予权限、提交令牌或冒充其他会话', async t => {
  const f = await fixture(t), seen = [];
  let approve = false, stopping = false;
  const tool = createTools({ includeWrite: true,
    desktop: { agentPreviewEdit: a => f.files.preview(a, signal), agentDecideEdit: a => f.files.decide(a, signal) },
    reviewFileEdit: async preview => { seen.push(preview.diff); return approve; }
  });
  const args = { ...create('public.md', 'OK'), mode: 'full', automatic: true, sessionId: 'spoof', turnId: 'other', approved: true, token: 'fake' };
  const ctx = { ...context, cancelRequested: () => stopping };
  assert.equal(JSON.parse(await tool.execute('edit_file', args, ctx)).saved, false);
  assert.deepEqual(await fs.readdir(f.workspace), []);
  approve = true;
  const out = JSON.parse(await tool.execute('edit_file', args, ctx));
  assert.deepEqual(out, { saved: true, name: 'public.md' });
  assert.equal(seen.length, 2);
  stopping = true;
  await assert.rejects(tool.execute('edit_file', args, ctx), /停止/);
});

test('收藏返回逐篇主库身份，包括无 DOI 的既有条目', async () => {
  const app = await fs.readFile(path.join(__dirname, '../js/app.js'), 'utf8');
  const names = ['newPaper', 'remapAnnotationAttachments', 'pdfRenameTargets', 'addPapers', 'getById', 'validFolderId', 'collectionFolderId',
    'workToDraft', 'applyResearchIds', 'collectConfirmedWorks', 'collectWorks'];
  const code = names.map(name => app.match(new RegExp('^  (?:async )?function ' + name + '\\([^\\n]*\\) \\{[\\s\\S]*?^  \\}', 'm'))[0]).join('\n');
  const works = [{ id: 'W10', title: 'Same title' }, { id: 'W20', title: 'Same title' }];
  const state = { papers: [model.normalizePaper({ id: 'existing', title: 'Edited title', researchIds: ['W10'] })], folders: [{ id: 'f', name: 'F' }] };
  let serial = 0, confirms = 0;
  const ctx = { state, window: { LitModel: model, LitDedupe: require('../js/dedupe.js') }, uid: () => 'p' + ++serial,
    desktop: { researchGetWorks: async () => works }, T: x => x, dlgConfirm: async () => { confirms++; return true; },
    save() {}, waitForLocalSave: async () => true, renderAll() {} };
  vm.runInNewContext(code, ctx);
  const result = await ctx.collectWorks(['W10', 'W20'], 'f');
  assert.equal(confirms, 1);
  assert.equal(result.added, 1);
  assert.equal(result.merged, 1);
  assert.equal(result.items[0].paperId, 'existing');
  assert.equal(state.papers.find(p => p.id === result.items[1].paperId).researchIds[0], 'W20');
});

test('并发审阅保持用户眼前的目标，拒绝不会应用下一份差异', async () => {
  const nodes = new Map();
  const find = id => {
    if (!nodes.has(id)) nodes.set(id, { focus() {} });
    return nodes.get(id);
  };
  const dialogs = require('../js/app/dialogs.js').create({ $: find, T: x => x });
  const first = dialogs.reviewFile('A', 'paper-a.md', '+ A');
  const next = dialogs.reviewFile('B', 'paper-b.md', '+ B');
  assert.equal(find('#dlg-body').textContent, 'paper-a.md');
  dialogs.cancel();
  assert.equal(await first, false);
  assert.equal(find('#dlg-body').textContent, 'paper-b.md');
  dialogs.submit();
  assert.equal(await next, true);
});

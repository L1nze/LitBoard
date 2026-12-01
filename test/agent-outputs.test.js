/* """用隔离会话与 SQLite 验证调研导出、条目挂载以及默认程序打开文件。""" */
'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const path = require('node:path');
const os = require('node:os');
const { createSessions } = require('../electron/sessions.js');
const { createLibraryDb } = require('../electron/db.js');
const { createFileAccess } = require('../electron/agent-file-access.js');
const { createTools } = require('../js/agenttools.js');
const outputs = require('../electron/agent-outputs.js');
const links = require('../js/agentoutputs.js');
const snapshot = require('../js/agentsnapshot.js');
const markdown = require('../js/markdown.js');
const vm = require('node:vm');
const signal = new AbortController().signal;
const report = '# 调研结果\n\n|材料|指标|\n|---|---|\n|甲|42|\n\n来源 [文献](https://example.org/paper)。\n';

/** 创建真实会话、文献库与受控目录选择器。 */
async function fixture(t) {
  const root = await fs.mkdtemp(path.join(await fs.realpath(os.tmpdir()), 'lb-output-'));
  const sessionsDir = path.join(root, 'chats'), config = path.join(root, 'data');
  const f = { root, sessionsDir, picks: 0, choice: { session: true }, sessions: createSessions({ rootDir: sessionsDir }) };
  const db = createLibraryDb(config); await db.open(); f.db = db;
  t.after(async () => { await f.sessions.flushAll(); await db.close(); await fs.rm(root, { force: true, recursive: true }); });
  db.saveState({ papers: [{ id: 'paperA', title: 'A' }, { id: 'paperB', title: 'B' }] });
  const chat = await f.sessions.create({ title: 'Output test' });
  f.context = { sessionId: chat.id, turnId: 'saveTurn', paperId: 'paperB', messages: [
    { role: 'assistant', turnId: 'reportTurn', content: report }, { role: 'user', turnId: 'saveTurn', content: '保存上面的内容' }
  ] };
  await f.sessions.commit(chat.id, { ...chat.data, turnId: 'saveTurn', messages: f.context.messages });
  const service = createFileAccess({ db: () => db, configDir: () => config, mode: () => 'auto', sensitiveDirs: () => [],
    documentsDir: () => root, sessionDir: id => f.sessions.outputDirectory(id),
    chooseDestination: async () => { f.picks++; return f.choice; } });
  const desk = { agentPreviewEdit: args => service.preview(args, signal),
    agentDecideEdit: args => f.sessions.writeOutput(args.sessionId, args.turnId, () => service.decide(args, signal)) };
  const tools = createTools({ desktop: desk, includeWrite: true, flushLocalFiles: async () => true,
    adoptFileAttachment: async () => true, reviewFileEdit: async () => true });
  f.save = async args => JSON.parse(await tools.execute('edit_file', { operation: 'create', contentFrom: 'previous_answer', ...args }, f.context));
  f.open = async url => {
    let opened;
    await outputs.open(url, f.sessions, db, { openPath: async file => { opened = file; return ''; }, showItemInFolder: file => { opened = 'reveal:' + file; } });
    return opened;
  };
  return f;
}

test('综合调研先询问文件夹，默认逐字保存上一份答复，链接直接交给默认程序', async t => {
  const f = await fixture(t);
  const saved = await f.save({ contentFrom: undefined, newText: '模型复述不应覆盖原文', useSessionFolder: true });
  assert.equal(f.picks, 1);
  assert.deepEqual(f.db.getPaper('paperB').attachments, []);
  const dest = path.join(await f.sessions.outputDirectory(f.context.sessionId), '调研报告.md');
  assert.equal(await fs.readFile(dest, 'utf8'), report);
  assert.equal(await f.open(saved.link), dest);
  const call = { name: 'edit_file', callId: 'c1', status: 'ok', result: JSON.stringify(saved) };
  const display = snapshot.convertRun({ id: f.context.sessionId, core: { messages: [{ role: 'assistant', turnId: 'saveTurn', toolCalls: [call] }] } });
  const anchor = markdown.render(display[0].content.find(p => p.type === 'text').text);
  assert.ok(anchor.includes('href="' + saved.link + '"') && anchor.includes('调研报告.md'));
  const bubble = { role: 'assistant', turnId: 'saveTurn', toolCalls: [call] };
  const final = { role: 'assistant', turnId: 'saveTurn', content: '已保存。' };
  const placed = snapshot.convertRun({ id: f.context.sessionId, core: { messages: [bubble, final] } });
  assert.equal(placed[0].content.filter(p => p.type === 'text').length, 0);
  assert.ok(placed[1].content.some(p => p.text?.includes(saved.link)));
  final.content += ' [报告](' + saved.link + ')';
  assert.equal(snapshot.convertRun({ id: f.context.sessionId, core: { messages: [bubble, final] } })[1].content.length, 1);
  assert.equal(links.parse('file:///C:/private.txt'), null);
  await assert.rejects(f.open(saved.link.replace(/o[0-9a-f]{32}$/, 'o' + '0'.repeat(32))), /未登记/);
});

test('指定路径优先，选择其他文件夹、直接选择会话和取消各自生效', async t => {
  const f = await fixture(t), external = path.join(f.root, 'external');
  await fs.mkdir(external);
  const fixed = path.join(external, '指定结果.md');
  const a = await f.save({ path: fixed, paperId: 'paperA' });
  assert.equal(await f.open(a.link), fixed);
  assert.deepEqual(f.db.getPaper('paperA').attachments, []);
  const b = await f.save({ path: external, fileName: '目录里的结果.md' });
  assert.equal(await f.open(b.link), path.join(external, '目录里的结果.md'));
  assert.equal(f.picks, 0);
  f.choice = { path: external };
  const chosen = await f.save({});
  assert.equal(await f.open(chosen.link), path.join(external, '调研报告.md'));
  f.context.messages.at(-1).content = '保存到当前会话文件夹';
  const chat = await f.save({ useSessionFolder: true });
  assert.equal(path.dirname(await f.open(chat.link)), await f.sessions.outputDirectory(f.context.sessionId));
  assert.equal(f.picks, 1);
  f.choice = null;
  f.context.messages.at(-1).content = '保存上面的内容';
  const canceled = await f.save({});
  assert.equal(canceled.saved, false); assert.equal(canceled.link, undefined);
  assert.equal((await f.sessions.read(f.context.sessionId)).fileOutputs.length, 4);
});

test('单篇按先前实际精读的条目挂载，当前焦点与保存追问不串入正文', async t => {
  const f = await fixture(t), message = f.context.messages[0];
  message.content = report + '\n是否保存？';
  f.context.messages.at(-1).content = '好，保存吧';
  f.context.messages.unshift({ role: 'tool', name: 'summarize_paper', turnId: message.turnId,
    content: JSON.stringify({ paperId: 'paperA', pages: [{ page: 1 }] }) });
  const saved = await f.save({ contentFrom: undefined, newText: '无需模型再写一次' });
  assert.equal(saved.paperId, 'paperA'); assert.equal(f.picks, 0);
  const attachments = f.db.getPaper('paperA').attachments;
  assert.equal(await f.open(saved.link), attachments[0].path);
  assert.equal(await fs.readFile(attachments[0].path, 'utf8'), report.trimEnd());
  assert.deepEqual(f.db.getPaper('paperB').attachments, []);
  f.context.messages.at(-1).content = '不用了';
  assert.equal((await f.save({})).saved, false);
  assert.equal(f.db.getPaper('paperA').attachments.length, 1);
});

test('会话改名、重启、旧快照与分支后文件链接仍指向实际文件', async t => {
  const f = await fixture(t), id = f.context.sessionId;
  const stale = await f.sessions.read(id);
  const saved = await f.save({});
  await f.sessions.commit(id, { ...stale, fileOutputs: [{ id: 'fake', path: f.root }] });
  await f.sessions.rename(id, 'Renamed');
  await f.sessions.flushAll();
  f.sessions = createSessions({ rootDir: f.sessionsDir });
  const original = await f.open(saved.link);
  assert.equal(path.dirname(original), await f.sessions.outputDirectory(id));
  const fork = await f.sessions.fork(id, { title: 'Fork' });
  const copied = await f.open(links.link(fork.id, links.parse(saved.link).id));
  assert.notEqual(original, copied);
  assert.equal(await fs.readFile(copied, 'utf8'), report);
});

test('其他文本输出同样有可用链接，运行型文件只在文件管理器定位', async t => {
  const f = await fixture(t), script = path.join(f.root, 'test.js');
  f.context.messages.at(-1).content = '创建指定的文本文件';
  const saved = await f.save({ path: script, contentFrom: undefined, newText: '// file' });
  assert.equal(await f.open(saved.link), 'reveal:' + script);
  const stored = await f.sessions.saveAttachment(f.context.sessionId, { name: '附录 (A).pdf', dataBase64: Buffer.from('fixture').toString('base64') });
  const url = links.attachmentLink(f.context.sessionId, stored.file);
  assert.equal(await f.open(url), stored.path);
  assert.ok(markdown.render('[查看附件](' + url + ')').includes('data-internal="1"'));
});

test('点击对话中的文件链接会经过登记校验并调用系统默认打开接口', async t => {
  const f = await fixture(t), saved = await f.save({});
  const app = await fs.readFile(path.join(__dirname, '../js/app.js'), 'utf8');
  const code = ['openOutputLink', 'handleLitboardClick'].map(name =>
    app.match(new RegExp('^  function ' + name + '\\([^\\n]*\\) \\{[\\s\\S]*?^  \\}', 'm'))[0]).join('\n');
  let opened, prevented = false;
  const ctx = { window: { LitAgentOutputs: links }, desktop: { agentOpenOutput(url) { opened = f.open(url); return opened; } } };
  vm.runInNewContext(code, ctx);
  ctx.handleLitboardClick({ preventDefault() { prevented = true; }, target: { closest: () => ({ getAttribute: () => saved.link }) } });
  assert.equal(prevented, true);
  assert.equal(await opened, path.join(await f.sessions.outputDirectory(f.context.sessionId), '调研报告.md'));
});

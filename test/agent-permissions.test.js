/* """核对审批矩阵、会话外的配置持久化，以及不可信模型参数的边界。""" */
'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const path = require('node:path');
const os = require('node:os');
const vm = require('node:vm');
const policy = require('../js/agentpermissions.js');
const agent = require('../js/agenttools.js');
const { createFileAccess } = require('../electron/agent-file-access.js');
const prompt = require('../js/agentpapersummary.js');
const outputs = require('../js/agentoutputs.js');
const signal = new AbortController().signal;
const ids = { sessionId: 'chat', turnId: 'turn' };

test('三个审批档位覆盖联网及入库，单纯总结保留独立的保存询问', () => {
  assert.equal(policy.normalize(null), 'auto');
  assert.equal(policy.normalize('bogus'), 'ask');
  for (const [tool, expected] of [
    ['get_paper', [false, false, false]], ['search_papers', [true, false, false]],
    ['find_literature', [true, true, false]], ['collect_papers', [true, true, false]]
  ]) {
    const access = agent.toolAccess(tool, {});
    assert.deepEqual(policy.modes.map(m => policy.needsApproval(m.id, access.action, access.sensitive)), expected);
  }
  assert.match(prompt, /普通总结.*是否保存.*所有审批档位/);
  assert.match(prompt, /明确要求保存.*直接执行/);
});

test('普通文件、敏感读取和已有文件在三档中分别审批', async t => {
  const root = await fs.mkdtemp(path.join(await fs.realpath(os.tmpdir()), 'lb-policy-'));
  t.after(() => fs.rm(root, { recursive: true, force: true }));
  await fs.writeFile(path.join(root, 'secret.txt'), 'private');
  await fs.writeFile(path.join(root, 'old.md'), 'old');
  let mode, reads = 0;
  const access = createFileAccess({ mode: () => mode, documentsDir: () => root, sensitiveDirs: () => [],
    approveRead: async () => { reads++; return true; } });
  for (const setting of ['ask', 'auto', 'full']) {
    mode = setting;
    const ctx = { ...ids, turnId: setting };
    const ordinary = await access.preview({ ...ctx, path: path.join(root, 'new.md'), operation: 'create', newText: 'new' }, signal);
    const script = await access.preview({ ...ctx, path: 'sample.js', operation: 'create', newText: 'export {}' }, signal);
    assert.equal(ordinary.requiresApproval, mode === 'ask');
    assert.equal(script.requiresApproval, mode !== 'full');
    const original = await access.read({ ...ctx, path: 'old.md' }, signal);
    const edited = await access.preview({ ...ctx, path: 'old.md', operation: 'replace', oldText: 'old', newText: 'new', revision: original.revision }, signal);
    assert.equal(edited.requiresApproval, mode !== 'full');
    await access.read({ ...ctx, path: 'secret.txt' }, signal);
    await access.read({ ...ctx, path: 'secret.txt' }, signal);
  }
  assert.equal(reads, 2);
});

test('在自动提交前收紧档位，旧操作不能绕过人工批准', async t => {
  const root = await fs.mkdtemp(path.join(await fs.realpath(os.tmpdir()), 'lb-mode-change-'));
  t.after(() => fs.rm(root, { recursive: true, force: true }));
  let mode = 'auto';
  const file = createFileAccess({ mode: () => mode, documentsDir: () => root, sensitiveDirs: () => [] });
  const args = { ...ids, path: 'data.md', operation: 'create', newText: 'value' };
  const initial = await file.preview(args, signal);
  mode = 'ask';
  await assert.rejects(file.decide({ ...ids, token: initial.token, automatic: true }, signal), /需要批准/);
  const review = await file.preview(args, signal);
  await assert.rejects(file.decide({ ...ids, token: review.token, automatic: true }, signal), /需要用户批准/);
  assert.deepEqual(await fs.readdir(root), []);
});

test('普通论文总结先交付并询问，用户主动要求落文件则直接使用工具', async () => {
  const messages = [{ role: 'user', turnId: 't', content: '用 Markdown 格式总结这篇论文' },
    { role: 'tool', name: 'summarize_paper', turnId: 't', content: '{"paperId":"p","pages":[{"page":1}]}' },
    { role: 'assistant', content: '# 方法\n\n选取样本并与基线比较。', turnId: 't' }];
  const ctx = { messages, turnId: 't' };
  const tool = agent.createTools({ desktop: {}, includeWrite: true });
  assert.equal(JSON.parse(await tool.execute('edit_file', { operation: 'create', newText: 'early' }, ctx)).saved, false);
  outputs.finishAnswer({ core: ctx });
  outputs.finishAnswer({ core: ctx });
  assert.equal(messages[2].content.split('是否保存？').length, 2);
  messages[0].content = '总结这篇论文并保存为文件';
  assert.equal(outputs.summaryIntent(ctx), 'file');
  messages[0].content = '只在对话中总结这篇论文，不要保存';
  assert.equal(outputs.summaryIntent(ctx), 'chat');
});

test('真实工具门按已保存的档位询问，并固定已展示的收藏目标', async () => {
  const src = await fs.readFile(path.join(__dirname, '../js/agentui.js'), 'utf8');
  let mode = 'ask', approved = false, questions = 0;
  const offered = ['search_papers', 'collect_papers'].map(name => ({ function: { name } }));
  const ctx = { window: { LitAgent: agent, LitAgentPermissions: policy }, T: s => s, desk: { getSetting: async () => mode },
    tools: { tools: offered, execute: async (name, args, run) => ({ name, folder: args.folderId, handled: run.libraryApprovalHandled }) },
    deps: { confirm: async () => { questions++; return approved; }, collectionFolder: () => ({ id: 'f1', name: 'F' }) } };
  vm.runInNewContext(src.slice(src.indexOf('  function describeWriteTool('), src.indexOf('  function refreshConfig(')), ctx);
  const run = { id: 'chat', core: { turnId: 't', messages: [] }, doc: { title: 'test' } };
  assert.equal(await ctx.executeToolGated('search_papers', { query: 'Q' }, run), '用户取消了操作');
  mode = 'auto';
  assert.equal((await ctx.executeToolGated('search_papers', { query: 'Q' }, run)).name, 'search_papers');
  approved = true;
  assert.equal((await ctx.executeToolGated('collect_papers', { workIds: ['W1'] }, run)).folder, 'f1');
  mode = 'full'; approved = false;
  assert.equal((await ctx.executeToolGated('collect_papers', { workIds: ['W1'] }, run)).handled, true);
  assert.equal(questions, 2);
});

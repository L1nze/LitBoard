/* """用真实 ripgrep 和隔离目录验证 glob、正文命中、权限、截断及取消。""" */
'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const { createFileAccess } = require('../electron/agent-file-access.js');
const { createTools } = require('../js/agenttools.js');
const signal = new AbortController().signal;
const context = { sessionId: 's1', turnId: 't1' };

/** 建立含忽略规则、中文文件名和敏感子目录的夹具。 */
async function fixture(t) {
  const root = await fs.mkdtemp(path.join(await fs.realpath(os.tmpdir()), 'lb-search-'));
  t.after(() => fs.rm(root, { recursive: true, force: true }));
  const f = { root, mode: 'auto', approvals: 0, consent: false };
  const protectedDir = path.join(root, 'internal');
  f.access = createFileAccess({ documentsDir: () => root, sensitiveDirs: () => [protectedDir], mode: () => f.mode,
    approveRead: async () => { f.approvals++; return f.consent; } });
  for (const name of ['notes', 'ignored', 'node_modules', '.hidden', 'internal']) await fs.mkdir(path.join(root, name));
  await fs.writeFile(path.join(root, '.gitignore'), 'ignored/\n');
  for (const name of ['电池.md', 'notes/电池笔记.md', 'ignored/skip.md', 'node_modules/dep.md', '.hidden/x.md', 'internal/plain.md', 'secret.txt']) {
    await fs.writeFile(path.join(root, name), '前言\r\nCell [A]+ 42\r\n锂电池\r\n');
  }
  f.search = (args, stop = signal) => f.access.search({ ...context, ...args }, stop);
  return f;
}

test('一个工具完成递归文件名匹配、路径筛选与带真实行号的正文检索', async t => {
  const f = await fixture(t);
  const tools = createTools({ desktop: { agentSearchFiles: input => {
    assert.equal(input.sessionId, context.sessionId);
    assert.equal(input.turnId, context.turnId);
    return f.access.search(input, signal);
  } } });
  assert.ok(tools.tools.some(t => t.function.name === 'search_files'));
  const names = JSON.parse(await tools.execute('search_files', { glob: '*电池*.md', sessionId: 'fake', turnId: 'fake' }, context));
  assert.deepEqual(names.matches.map(m => m.path).sort(), ['notes/电池笔记.md', '电池.md']);
  const found = await f.search({ glob: 'notes/**/*.{txt,md}', pattern: '^cell\\s+\\[A\\]\\+\\s+\\d+$', ignoreCase: true });
  assert.deepEqual(found.matches, [{ path: 'notes/电池笔记.md', line: 2, offset: 4, text: 'Cell [A]+ 42' }]);
  const read = await f.access.read({ ...context, path: path.join(found.root, found.matches[0].path), offset: found.matches[0].offset }, signal);
  assert.ok(read.text.startsWith(found.matches[0].text));
  assert.equal(found.partial, false);
  const literal = await f.search({ pattern: '[A]+', literal: true });
  assert.equal(literal.matches.length, 2);
  assert.deepEqual((await f.search({ pattern: 'no such term' })).matches, []);
  await assert.rejects(f.search({ glob: '*.missing', pattern: '[' }), /regex|unclosed/);
});

test('敏感后代不会出现在普通检索中，指定敏感根目录时复用审批', async t => {
  const f = await fixture(t);
  assert.equal((await f.search({ glob: '*.md' })).matches.length, 2);
  assert.equal(f.approvals, 0);
  await assert.rejects(f.search({ path: 'internal', pattern: '锂' }), /未批准/);
  f.consent = true;
  assert.equal((await f.search({ path: 'internal', pattern: '锂' })).matches.length, 1);
  f.mode = 'full'; f.consent = false;
  assert.equal((await f.search({ pattern: '锂' })).matches.length, 4);
  assert.equal(f.approvals, 2);
});

test('限制返回数量与片段长度，跳过链接、二进制及超限正文', async t => {
  const f = await fixture(t);
  const outside = await fs.mkdtemp(path.join(await fs.realpath(os.tmpdir()), 'lb-other-'));
  t.after(() => fs.rm(outside, { recursive: true, force: true }));
  await fs.writeFile(path.join(outside, 'outside.md'), 'marker');
  await fs.link(path.join(outside, 'outside.md'), path.join(f.root, 'alias.md'));
  await fs.symlink(outside, path.join(f.root, 'linked'), 'junction');
  await fs.writeFile(path.join(f.root, 'binary.md'), Buffer.from('marker\0x'));
  await fs.writeFile(path.join(f.root, 'big.md'), 'marker' + 'x'.repeat(1024 * 1024));
  await fs.writeFile(path.join(f.root, '-n.md'), '开'.repeat(2000) + 'marker\n');
  const found = await f.search({ pattern: 'marker' });
  assert.equal(found.matches.length, 1);
  assert.equal(found.matches[0].path, '-n.md');
  assert.match(found.matches[0].text, /marker/);
  assert.ok(found.matches[0].text.length < 330);
  const limited = await f.search({ pattern: '电池', limit: 1 });
  assert.equal(limited.truncated, true);
  assert.equal(limited.matches.length, 1);
  const aborted = new AbortController(); aborted.abort();
  await assert.rejects(f.search({ glob: '*.md' }, aborted.signal), /停止/);
});

test('跨批次搜索保留所有合规命中，返回值可直接供模型解析', async t => {
  const f = await fixture(t);
  await Promise.all(Array.from({ length: 150 }, (_, i) => fs.writeFile(path.join(f.root, i + '.txt'), '批次 ' + i)));
  const unique = await f.search({ glob: '*.txt', pattern: '^批次 137$' });
  assert.deepEqual(unique.matches, [{ path: '137.txt', line: 1, offset: 0, text: '批次 137' }]);
  await fs.writeFile(path.join(f.root, 'quotes.txt'), ('命中' + '"'.repeat(400) + '\n').repeat(90));
  const bounded = await f.search({ path: 'quotes.txt', pattern: '命中', limit: 100 });
  assert.ok(bounded.matches.length > 0 && bounded.truncated && JSON.stringify(bounded).length < 12000);
  assert.deepEqual((await f.search({ path: 'quotes.txt', glob: '*otes.txt' })).matches, [{ path: 'quotes.txt' }]);
});

test('敏感根目录审批时停止或收紧权限，搜索不返回数据', async t => {
  const f = await fixture(t), control = new AbortController();
  f.access.options.approveRead = async () => { control.abort(); return true; };
  await assert.rejects(f.search({ path: 'internal', pattern: 'Cell' }, control.signal), /停止/);
  f.access.options.approveRead = async () => { f.mode = 'ask'; return true; };
  await assert.rejects(f.search({ path: 'internal', glob: '*.md' }), /权限已变更/);
});

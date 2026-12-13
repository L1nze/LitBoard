/* """在隔离 SQLite 库验证 MCP 读取与基准生成保护。""" */
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const { createLibraryDb } = require('../electron/db');
const { createMcpHandlers, resolveDataDir } = require('../electron/mcp-core');
const { generateSyntheticLibrary } = require('../scripts/gen-synthetic-lib');

/** 建立临时库，预置可见与回收站全文。 */
async function fixture(t) {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'litboard-mcp-test-'));
  t.after(() => fs.rm(dir, { recursive: true, force: true }));
  const db = createLibraryDb(dir);
  await db.open();
  const papers = [{ id: 'gone', deletedAt: Date.now() }, { id: 'live', title: 'Visible' }];
  db.replaceState({ papers });
  for (const p of papers) await db.pdfTextPut({ paperId: p.id, pages: ['共同词 term'] });
  await db.close();
  return dir;
}

test('合成库拒绝已有数据，MCP 首次并发读取保留库和备份', async t => {
  const dir = await fixture(t);
  const dbFile = path.join(dir, 'litboard.sqlite');
  const before = await fs.readFile(dbFile);
  await assert.rejects(generateSyntheticLibrary(dir, 2), /已有|非空/);
  await fs.unlink(dbFile + '.bak.stamp');
  const mcp = createMcpHandlers(dir);
  try {
    const [papers, text, short] = await Promise.all([
      mcp.callTool('search_papers'), mcp.callTool('search_fulltext', { query: 'term' }),
      mcp.callTool('search_fulltext', { query: '共同' })
    ]);
    assert.equal(papers.total, 1);
    for (const v of [text, short]) assert.deepEqual(v.hits.map(h => h.paperId), ['live']);
    assert.deepEqual((await mcp.callTool('read_paper_pages', { paperId: 'gone' })).pages, []);
  } finally { await mcp.close(); }
  assert.deepEqual(await fs.readFile(dbFile), before);
  await assert.rejects(fs.access(dbFile + '.bak.stamp'), { code: 'ENOENT' });
});

test('同一 MCP 连接在桌面提交后刷新列表、单篇关联笔记和导出', async t => {
  const dir = await fixture(t);
  const db = createLibraryDb(dir), mcp = createMcpHandlers(dir);
  await db.open();
  try {
    assert.equal((await mcp.callTool('search_papers')).total, 1);
    db.replaceState({ papers: [{ id: 'a', title: 'New article', key: 'RefA', folderIds: ['f'] }, { id: 'b', title: 'Other' }],
      folders: [{ id: 'f', name: 'Folder' }], notes: [{ id: 'n', paperId: 'a', content: 'Kept' },
        { id: 'n1', paperId: 'a', deletedAt: 1, content: 'Deleted' }, { id: 'n2', paperId: 'b', content: 'Other' }] });
    assert.equal((await mcp.callTool('search_papers')).total, 2);
    const result = await mcp.callTool('get_paper', { citekey: 'refa' });
    assert.deepEqual(result.paper.folderIds, ['f']);
    assert.deepEqual(result.notes.map(n => n.content), ['Kept']);
    assert.equal((await mcp.callTool('get_paper', { id: 'live' })).found, false);
    assert.match((await mcp.callTool('export_bibtex', { ids: ['a'] })).bibtex, /New article/);
  } finally { await mcp.close(); await db.close(); }
});

test('MCP 使用文献库目录，缺库时不创建目录', async t => {
  const dir = await fixture(t);
  const config = path.join(dir, 'LitBoard');
  await fs.mkdir(config);
  await fs.writeFile(path.join(config, 'data-paths.json'), JSON.stringify({ configDir: config, libraryDir: dir }));
  const prev = process.env.APPDATA, override = process.env.LITBOARD_DATA_DIR;
  try {
    process.env.APPDATA = dir;
    delete process.env.LITBOARD_DATA_DIR;
    assert.equal(resolveDataDir(), dir);
  } finally {
    if (prev === undefined) delete process.env.APPDATA; else process.env.APPDATA = prev;
    if (override !== undefined) process.env.LITBOARD_DATA_DIR = override;
  }
  const missing = path.join(dir, 'missing');
  const handlers = createMcpHandlers(missing);
  await assert.rejects(handlers.callTool('search_papers'));
  await assert.rejects(fs.access(missing), { code: 'ENOENT' });
});

test('stdio 管道关闭前返回全部工具结果，CLI 与之读取同一库', async t => {
  const dir = await fixture(t), run = require('node:child_process').spawnSync;
  const entry = path.join(__dirname, '..', 'scripts', 'mcp-server.js');
  const calls = [
    ['search_papers', {}], ['get_paper', { id: 'live' }], ['search_fulltext', { query: '共同' }],
    ['read_paper_pages', { paperId: 'live' }], ['export_bibtex', {}]
  ].map(([name, args], i) => JSON.stringify({ jsonrpc: '2.0', id: i + 1, method: 'tools/call',
    params: { name, arguments: args } }));
  const rpc = run(process.execPath, [entry, '--data-dir', dir], { input: calls.join('\n') + '\n', encoding: 'utf8' });
  assert.equal(rpc.status, 0, rpc.stderr);
  const replies = rpc.stdout.trim().split('\n').map(s => JSON.parse(s));
  assert.deepEqual(replies.map(r => r.id), [1, 2, 3, 4, 5]);
  const values = replies.map(r => JSON.parse(r.result.content[0].text));
  assert.equal(values[0].total, 1);
  assert.equal(values[1].paper.id, 'live');
  assert.equal(values[2].hits[0].paperId, 'live');
  assert.deepEqual(values[2].hits[0].pages, [1]); // 页码 1 基
  assert.equal(values[3].indexed, true);
  assert.equal(values[3].total, 1);
  assert.equal(values[3].pages[0].text, '共同词 term');
  assert.equal(values[4].count, 1);
  const cli = run(process.execPath, [entry, '--data-dir', dir, '--cli', 'export_bibtex'], { encoding: 'utf8' });
  assert.equal(cli.status, 0, cli.stderr);
  assert.deepEqual(JSON.parse(cli.stdout), values[4]);
});

/* """通过真实 stdio 端口验证有界列表、书目详情、BibTeX 游标及 CLI 一致性，数据全部来自临时库。""" */
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const path = require('node:path');
const os = require('node:os');
const { spawnSync } = require('node:child_process');
const { createLibraryDb } = require('../electron/db.js');
const LitBib = require('../js/bibtex.js');
const entry = path.join(__dirname, '../scripts/mcp-server.js');
const richText = '文献📖\t"实验"\\\n';

test('末页按实际空游标计入响应预算', () => {
  const { searchPapers } = require('../electron/mcp-catalog.js');
  const { maxResponseBytes, fitsResponse } = require('../electron/mcp-budget.js');
  const paper = { id: '1', key: 'a', title: '', authors: [], year: 2025, venue: '', doi: '', tags: [], attachments: [] };
  const db = { loadState: () => ({ papers: [paper] }) };
  const emptyBytes = Buffer.byteLength(JSON.stringify(JSON.stringify(searchPapers(db, {}), null, 2)));
  paper.title = 'x'.repeat(maxResponseBytes - emptyBytes);
  assert.equal(searchPapers(db, {}).papers[0].title, paper.title);
  paper.title += 'x';
  const last = searchPapers(db, {});
  assert.ok(fitsResponse(last));
  assert.equal(last.papers[0].summaryTruncated, true);
  assert.equal(last.nextOffset, null);
});

/** 预置两个大字段和一批中文元数据。 */
async function fixture(t) {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'litboard-mcp-window-'));
  t.after(() => fs.rm(dir, { recursive: true, force: true, maxRetries: 4 }));
  const db = createLibraryDb(dir);
  await db.open();
  try {
    const papers = Array.from({ length: 55 }, (_, i) => ({ id: 'p' + i, key: 'ref' + i,
      title: '中文论文' + i + richText.repeat(42), year: 2025, authors: ['研究者'], tags: ['样本'] }));
    papers[0].title = richText.repeat(2400);
    papers[0].abstract = richText.repeat(4100);
    papers[1].authors = [];
    papers[1].abstract = '页面预览…';
    papers[2].abstract = '出版商页面预览';
    papers[2].sourceMeta = { abstractPreview: papers[2].abstract };
    papers[3].abstract = ' \t\n';
    papers[3].originalType = 'article-journal';
    papers[1].attachments = [{ id: 'ep', kind: 'epub', fileName: 'sample.epub', path: 'private/sample.epub', cloudHash: 'e'.repeat(64) }];
    const notes = [{ id: 'n', paperId: 'p0', title: '笔记', content: richText.repeat(3600) }];
    db.replaceState({ papers: papers.concat({ id: 'gone', deletedAt: 1 }), notes });
    const pages = require('../js/epub.js').chapterTexts(['one', 'two'], { one: '<p>第一章</p>', two: '<p>第二章含有独特术语 ca&shy;nonical</p>' });
    await db.pdfTextPut({ paperId: 'p1', attachmentId: 'ep', method: 'epub', pages });
    return { dir, state: db.loadState() };
  } finally { await db.close(); }
}

/** 读取真实 stdio 工具响应并检查传输字节数。 */
function rpc(dir, name, args = {}) {
  const message = { jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name, arguments: args } };
  const run = spawnSync(process.execPath, [entry, '--data-dir', dir], { input: JSON.stringify(message) + '\n', encoding: 'utf8' });
  assert.equal(run.status, 0, run.stderr);
  assert.ok(Buffer.byteLength(run.stdout) < 50000, '单条 stdio 响应必须能被 ZCode 完整读取');
  const reply = JSON.parse(run.stdout);
  assert.equal(reply.error, undefined, JSON.stringify(reply.error));
  return JSON.parse(reply.result.content[0].text);
}

/** 同一入参经本地 CLI 调用。 */
function cli(dir, name, args) {
  const run = spawnSync(process.execPath, [entry, '--data-dir', dir, '--cli', name, JSON.stringify(args)], { encoding: 'utf8' });
  assert.equal(run.status, 0, run.stderr);
  return JSON.parse(run.stdout);
}

/** 按导出游标拼回书目和缺失项。 */
function collectBib(dir, ids) {
  let offset = 0, fromChar = 0, entries = 0;
  const chunks = [], missing = [];
  for (let i = 0; i < 100; i++) {
    const page = rpc(dir, 'export_bibtex', { ids, offset, fromChar });
    missing.push(...page.missing);
    chunks.push(page.bibtex);
    entries += page.count;
    if (page.complete) {
      assert.equal(page.nextOffset, null);
      assert.equal(entries, page.total);
      return { text: chunks.join(''), missing, entries, chunks };
    }
    assert.ok(page.nextOffset > offset || (page.nextOffset === offset && page.nextFromChar > fromChar));
    offset = page.nextOffset;
    fromChar = page.nextFromChar || 0;
  }
  assert.fail('导出游标未到达末尾');
}

/** 续读详情直到到达保存字段的末尾。 */
function collectField(dir, id, field) {
  let fromChar = 0, text = '';
  for (;;) {
    const part = rpc(dir, 'get_paper', { id, field, fromChar });
    assert.equal(part.fromChar, text.length);
    text += part.text;
    if (part.nextFromChar == null) return part.encoding === 'json' ? JSON.parse(text) : text;
    assert.equal(part.nextFromChar, text.length);
    assert.ok(part.nextFromChar > fromChar);
    fromChar = part.nextFromChar;
  }
}

/** 递归列出外置 Node 启动所需模块。 */
function runtimeFiles(module, files = new Set()) {
  if (files.has(module.filename)) return files;
  files.add(module.filename);
  for (const child of module.children) runtimeFiles(child, files);
  return files;
}

test('安装版按解包清单复制后，系统 Node 可握手并发现五个工具', async t => {
  const root = path.dirname(path.dirname(entry));
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'litboard-mcp-unpack-'));
  t.after(() => fs.rm(dir, { recursive: true, force: true }));
  const { build } = require('../package.json');
  require(entry);
  for (const file of runtimeFiles(require.cache[entry])) {
    const name = path.relative(root, file).split(path.sep).join('/');
    assert.ok(build.asarUnpack.some(glob => path.matchesGlob(name, glob)), '解包清单缺少 ' + name);
    const target = path.join(dir, name);
    await fs.mkdir(path.dirname(target), { recursive: true });
    await fs.copyFile(file, target);
  }
  const input = ['initialize', 'tools/list'].map((method, id) => JSON.stringify({ jsonrpc: '2.0', id, method })).join('\n') + '\n';
  const run = spawnSync(process.execPath, [path.join(dir, 'scripts/mcp-server.js'), '--data-dir', dir], { input, encoding: 'utf8' });
  assert.equal(run.status, 0, run.stderr);
  const [hello, list] = run.stdout.trim().split('\n').map(s => JSON.parse(s).result);
  assert.equal(hello.serverInfo.name, 'litboard-mcp');
  assert.deepEqual(list.tools.map(t => t.name).sort(), ['export_bibtex', 'get_paper', 'read_paper_pages', 'search_fulltext', 'search_papers']);
});

test('全库与混合引文键导出可逐字拼回，包含超长首条和中文转义字符', async t => {
  const { dir, state } = await fixture(t);
  const visible = state.papers.filter(p => !p.deletedAt);
  const all = collectBib(dir);
  assert.equal(all.text, visible.map(p => LitBib.paperToBibtex(p)).join('\n\n') + '\n');
  assert.equal(all.entries, 55);
  assert.ok(all.chunks.length > 2);
  const mixed = collectBib(dir, ['ref0', 'p0', 'REF1', 'missing', 'gone']);
  assert.equal(mixed.entries, 2);
  assert.deepEqual(mixed.missing, ['missing', 'gone']);
  assert.equal(mixed.text, visible.slice(0, 2).map(p => LitBib.paperToBibtex(p)).join('\n\n') + '\n');
  assert.equal(rpc(dir, 'export_bibtex', { ids: [] }).bibtex, '');
});

test('缺失标识过多时能继续取回，重复和超长标识不会撑破响应', async t => {
  const { dir } = await fixture(t);
  const missing = Array.from({ length: 120 }, (_, i) => '缺失'.repeat(75) + i);
  const selection = ['p1', missing[0], ...missing];
  const result = collectBib(dir, selection);
  assert.equal(result.entries, 1);
  assert.deepEqual(result.missing, missing);
  const longId = rpc(dir, 'export_bibtex', { ids: ['文'.repeat(50000)] });
  assert.ok(longId.complete);
  assert.deepEqual(longId.missingIndices, [0]);
});

test('列表可遍历全部唯一 ID，超长书目字段和关联笔记可按原值取回', async t => {
  const { dir, state } = await fixture(t);
  let offset = 0;
  const ids = [];
  do {
    const page = rpc(dir, 'search_papers', { tag: '样本', yearFrom: 2025, limit: 100, offset });
    assert.equal(page.total, 55);
    if (!offset) assert.equal(page.papers[0].summaryTruncated, true);
    ids.push(...page.papers.map(p => p.id));
    assert.ok(page.nextOffset == null || page.nextOffset > offset);
    offset = page.nextOffset;
  } while (offset != null);
  assert.deepEqual(ids, state.papers.filter(p => !p.deletedAt).map(p => p.id));
  const detail = rpc(dir, 'get_paper', { citekey: 'REF0' });
  assert.ok(detail.deferredFields.includes('paper.abstract'));
  assert.equal(collectField(dir, 'p0', 'paper.abstract'), state.papers[0].abstract);
  const notes = collectField(dir, 'p0', 'notes');
  assert.equal(notes[0].content, state.notes[0].content);
});

test('五个工具的 CLI 与 stdio 一致，全文命中页可回读 EPUB 章节', async t => {
  const { dir } = await fixture(t);
  const calls = [['search_papers', { query: 'ref1', limit: 2 }], ['get_paper', { citekey: 'REF1' }],
    ['search_fulltext', { query: '独特术语' }], ['read_paper_pages', { paperId: 'p1', attachmentId: 'ep', fromPage: 2 }],
    ['export_bibtex', { ids: ['ref1'] }]];
  const results = calls.map(([name, args]) => rpc(dir, name, args));
  calls.forEach(([name, args], i) => assert.deepEqual(cli(dir, name, args), results[i]));
  assert.deepEqual(results[1].paper.attachments, [{ id: 'ep', kind: 'epub', fileName: 'sample.epub' }]);
  assert.ok(!('pdfPath' in results[1].paper));
  assert.deepEqual(results[1].metadataIssues, ['missing_authors', 'possible_abstract_preview']);
  assert.deepEqual(rpc(dir, 'get_paper', { id: 'p2' }).metadataIssues, ['abstract_preview']);
  const imported = rpc(dir, 'get_paper', { id: 'p3' });
  assert.deepEqual(imported.metadataIssues, ['missing_abstract']);
  assert.equal(imported.paper.originalType, 'article-journal');
  assert.deepEqual(results[2].hits[0].pages, [2]);
  assert.equal(results[3].pages[0].text, '第二章含有独特术语 ca\u00adnonical');
  assert.deepEqual(rpc(dir, 'search_fulltext', { query: 'canonical' }).hits[0].pages, [2]);
});

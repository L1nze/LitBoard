/* """用临时只读 SQLite 库验证全文去重、命中位置、片段预算及逐页无损续读。""" */
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const path = require('node:path');
const os = require('node:os');
const { createLibraryDb } = require('../electron/db.js');
const { searchFulltext, readPaperPages } = require('../electron/mcp-reading.js');

const hash = 'a1'.repeat(32), otherHash = 'e2'.repeat(32), marker = '…[截断]';

/** 构造带独立元数据的挂载。 */
function file(id, metadata = {}, kind = 'pdf') {
  return { id, kind, path: id + '.' + kind, fileName: id + '.' + kind, ...metadata };
}

/** 刻意写入不可用于去重的相同索引指纹。 */
function row(paperId, attachmentId, pages, method = 'mupdf') {
  return { paperId, attachmentId, pages, method, fingerprint: hash };
}

/** 写入临时库，关闭写连接后只读重开。 */
async function library(t, papers, rows) {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'litboard-mcp-reading-'));
  const writer = createLibraryDb(dir), reader = createLibraryDb(dir, { readOnly: true });
  t.after(async () => {
    await reader.close();
    await fs.rm(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
  });
  try {
    await writer.open();
    writer.replaceState({ papers });
    for (const entry of rows) await writer.pdfTextPut(entry);
  } finally { await writer.close(); }
  await reader.open();
  return reader;
}

/** 验证完整 stdio 消息的字节数及两层 JSON。 */
function checkWire(value) {
  const text = JSON.stringify(value, null, 2);
  const wire = JSON.stringify({ jsonrpc: '2.0', id: 1, result: { content: [{ type: 'text', text }] } }) + '\n';
  assert.ok(Buffer.byteLength(wire) < 50000);
  assert.deepEqual(JSON.parse(JSON.parse(wire).result.content[0].text), value);
  return value;
}

/** 建立重复挂载、不同索引覆盖与无指纹附件。 */
async function mixedLibrary(t) {
  const papers = [
    { id: 'a', attachments: [file('main', { fingerprint: hash }), file('supp', { fingerprint: otherHash, cloudHash: hash }),
      file('unknown', { fingerprint: 'weak' }), file('other')] },
    { id: 'b', attachments: [file('copy', { cloudHash: hash.toUpperCase() }), file('second', { fingerprint: hash })] },
    { id: 'c', attachments: [file('unknown')] },
    { id: 'gone', deletedAt: 1, attachments: [file('main', { fingerprint: hash })] }
  ];
  const rows = [row('b', 'copy', ['', 'copy token', '', 'copy token', 'copy token']),
    row('a', 'main', ['main token', '', 'main token']), row('b', 'second', ['token']), row('a', 'supp', ['token']),
    row('a', 'unknown', ['token']), row('a', 'other', ['token']), row('a', 'detached', ['token']),
    row('c', 'unknown', ['token']), row('gone', 'main', ['token'])];
  return library(t, papers, rows);
}

test('仅按挂载哈希合并，所有文献、附件和命中页都可回读', async t => {
  const db = await mixedLibrary(t);
  const result = checkWire(await searchFulltext(db, { query: ' token ' }));
  assert.deepEqual([result.query, result.total, result.matchedAttachments, result.coverage],
    ['token', 6, 8, { indexed: 8, attachments: 7 }]);
  assert.deepEqual([result.truncated, result.totalIsExact, result.nextOffset], [false, true, null]);
  const hit = result.hits[0];
  assert.deepEqual([hit.fingerprint, hit.paperId, hit.attachmentId, hit.count, hit.pages], [hash, 'b', 'copy', 3, [2, 4, 5]]);
  assert.deepEqual(hit.paperIds, ['b', 'a']);
  assert.deepEqual(hit.locations, [
    { paperId: 'b', attachmentId: 'copy', pages: [2, 4, 5] }, { paperId: 'a', attachmentId: 'main', pages: [1, 3] },
    { paperId: 'b', attachmentId: 'second', pages: [1] }
  ]);
  assert.ok(hit.snippets.every(s => hit.pages.includes(s.page) && s.text.includes('copy')));
  assert.equal(result.hits.filter(h => h.fingerprint === '').length, 4);
  for (const group of result.hits) for (const { paperId, attachmentId, pages } of group.locations) {
    for (const page of pages) {
      const read = await readPaperPages(db, { paperId, attachmentId, fromPage: page, toPage: page });
      assert.match(read.pages[0].text, /token/);
    }
  }
});

test('同哈希的主附件优先作代表，补充材料独有的页仍可追溯', async t => {
  const other = { id: 'a', attachments: [file('main', { fingerprint: otherHash }), file('extra', { cloudHash: hash })] };
  const owner = { id: 'z', attachments: [file('original', { fingerprint: hash })] };
  const db = await library(t, [other, owner], [row('a', 'extra', ['term', 'term', 'term']), row('z', 'original', ['', 'owner term'])]);
  const { hits: [hit] } = await searchFulltext(db, { query: 'term' });
  assert.deepEqual([hit.paperId, hit.attachmentId, hit.count, hit.pages], ['z', 'original', 1, [2]]);
  assert.match(hit.snippets[0].text, /owner/);
  assert.deepEqual(hit.locations[1], { paperId: 'a', attachmentId: 'extra', pages: [1, 2, 3] });
});

test('旧空键与具名索引分别回读，缺索引和回收站给出原因', async t => {
  const papers = [{ id: 'both', attachments: [file('main', { fingerprint: hash })] },
    { id: 'old', attachments: [file('book', {}, 'epub'), file('main'), file('supp')] },
    { id: 'empty' }, { id: 'gone', deletedAt: 10, attachments: [file('secret')] }];
  const db = await library(t, papers, [row('both', '', ['legacy token']), row('both', 'main', ['named token']),
    row('old', '', ['old main']), row('empty', '', []), row('gone', 'secret', ['secret token'])]);
  const hits = (await searchFulltext(db, { query: 'token' })).hits;
  assert.deepEqual(hits.map(h => h.attachmentId), ['', 'main']);
  for (const hit of hits) {
    const read = await readPaperPages(db, hit);
    assert.equal(read.pages[0].text, hit.attachmentId ? 'named token' : 'legacy token');
  }
  assert.equal((await readPaperPages(db, { paperId: 'both' })).pages[0].text, 'named token');
  assert.equal((await readPaperPages(db, { paperId: 'old', attachmentId: 'main' })).pages[0].text, 'old main');
  for (const attachmentId of ['book', 'supp']) {
    assert.equal((await readPaperPages(db, { paperId: 'old', attachmentId })).reason, 'not_indexed');
  }
  const empty = await readPaperPages(db, { paperId: 'empty' });
  assert.deepEqual([empty.indexed, empty.reason, empty.total, empty.next], [true, 'empty_index', 0, null]);
  for (const paperId of ['gone', 'absent']) {
    const hidden = await readPaperPages(db, { paperId });
    assert.deepEqual([hidden.indexed, hidden.reason, hidden.attachmentId, hidden.pages], [false, 'paper_not_found', '', []]);
  }
});

/** 以逆序写入三十组以及一个相同内容的挂载。 */
async function rankedLibrary(t) {
  const ids = Array.from({ length: 30 }, (_, index) => 'p' + String(index).padStart(2, '0'));
  const papers = ids.map(id => ({ id, attachments: [file('pdf', id === 'p00' ? { fingerprint: hash } : {})] }));
  const rows = ids.map(id => row(id, 'pdf', Array(id === 'p00' ? 4 : 1).fill('ranked')));
  papers.push({ id: 'copy', attachments: [file('extra', { cloudHash: hash })] });
  rows.push(row('copy', 'extra', ['ranked']));
  return library(t, papers.reverse(), rows.reverse());
}

test('先去重再为当页前 24 个代表项取片段，深页可续取', async t => {
  const db = await rankedLibrary(t), calls = [];
  const tracked = { ...db, pdfTextSnippets(query, reps, options) {
    calls.push(reps.map(rep => rep.paperId));
    return db.pdfTextSnippets(query, reps, options);
  } };
  const first = checkWire(await searchFulltext(tracked, { query: 'ranked', limit: 30 }));
  assert.deepEqual([first.total, first.matchedAttachments, first.hits.length], [30, 31, 30]);
  const ids = first.hits.map(hit => hit.paperId);
  assert.deepEqual(ids, [...ids].sort());
  assert.deepEqual(calls[0], ids.slice(0, 24));
  assert.deepEqual([first.hits[0].snippetStatus, first.hits[0].snippets.length, first.hits[0].truncated], ['per_hit_limit', 3, true]);
  assert.ok(first.hits.slice(24).every(hit => hit.snippetStatus === 'group_limit' && hit.snippets.length === 0));
  const deep = checkWire(await searchFulltext(tracked, { query: 'ranked', offset: first.hits[24].offset, limit: 3 }));
  assert.deepEqual(calls[1], ids.slice(24, 27));
  assert.deepEqual([deep.offset, deep.nextOffset], [24, 27]);
  assert.ok(deep.hits.every(hit => hit.snippetStatus === 'complete' && hit.snippets.length === 1));
  const last = await searchFulltext(tracked, { query: 'ranked', offset: deep.nextOffset });
  assert.deepEqual([last.nextOffset, last.hits.map(hit => hit.paperId)], [null, ids.slice(27)]);
});

test('短英文整词和显式子串匹配，EPUB 章节按一基回读', async t => {
  const chapters = ['', 'training', 'AI methods', '深 度\n学习', 'A reader', ...Array(25).fill('Chapter')];
  const db = await library(t, [{ id: 'p', attachments: [file('book', {}, 'epub')] }], [row('p', 'book', chapters, 'epub')]);
  for (const [args, mode, pages] of [[{}, 'word', [3]], [{ matchMode: 'substring' }, 'substring', [2, 3]]]) {
    const out = await searchFulltext(db, { query: 'AI', ...args });
    assert.deepEqual([out.matchMode, out.hits[0].pages, out.hits[0].snippets.map(item => item.page)], [mode, pages, pages]);
  }
  assert.deepEqual((await searchFulltext(db, { query: 'a' })).hits[0].pages, [5]);
  assert.equal((await searchFulltext(db, { query: 'train', matchMode: 'word' })).total, 0);
  const [hit] = (await searchFulltext(db, { query: '深度学习' })).hits;
  const book = await readPaperPages(db, { ...hit, fromPage: hit.pages[0] });
  assert.deepEqual([book.attachmentId, book.fromPage, book.toPage, book.pages.length], ['book', 4, 8, 5]);
  assert.equal(book.pages[0].text, chapters[3]);
  const range = await readPaperPages(db, { paperId: 'p', fromPage: 2, toPage: 29 });
  assert.deepEqual([range.toPage, range.pages.length, range.next.fromPage], [21, 20, 22]);
  await assert.rejects(searchFulltext(db, { query: 'AI', matchMode: 'typo' }), /matchMode/);
});

test('超过 2000 个候选但核对后零命中，仍报告查询截断', async t => {
  const papers = Array.from({ length: 6 }, (_, i) => ({ id: 'c' + i, attachments: [file('a')] }));
  const db = await library(t, papers, papers.map(p => row(p.id, 'a', Array(400).fill('beta before alpha'))));
  const out = checkWire(await searchFulltext(db, { query: 'alpha beta' }));
  assert.deepEqual([out.total, out.matchedAttachments, out.hits, out.truncated, out.totalIsExact], [0, 0, [], true, false]);
  const empty = await searchFulltext(db, { query: '  ' });
  assert.deepEqual([empty.total, empty.truncated, empty.totalIsExact, empty.coverage.indexed], [0, false, true, 6]);
});

test('同一内容的大量挂载可分段取完，位置不跳不重', async t => {
  const ids = Array.from({ length: 100 }, (_, i) => 'p' + String(i).padStart(3, '0') + 'q'.repeat(105));
  const attachmentId = 'f'.repeat(110), query = 'position';
  const papers = ids.map(id => ({ id, attachments: [file(attachmentId, { fingerprint: hash })] }));
  const db = await library(t, papers, ids.map(id => row(id, attachmentId, [query, query])));
  let cursor = { offset: 0, positionOffset: 0 }, requests = 0;
  const collected = [];
  while (cursor) {
    const part = checkWire(await searchFulltext(db, { query, ...cursor }));
    const [hit] = part.hits;
    assert.deepEqual([part.total, part.matchedAttachments, hit.locationCount, hit.positionCount], [1, 100, 100, 200]);
    assert.deepEqual(hit.pages, hit.locations.find(item => item.paperId === hit.paperId)?.pages || []);
    for (const loc of hit.locations) for (const page of loc.pages) collected.push([loc.paperId, loc.attachmentId, page]);
    cursor = part.nextOffset === null ? null : { offset: part.nextOffset, positionOffset: part.nextPositionOffset };
    if (cursor) assert.equal(cursor.positionOffset, collected.length);
    assert.ok(++requests <= 200);
  }
  assert.ok(requests > 1);
  assert.deepEqual(collected, ids.flatMap(id => [[id, attachmentId, 1], [id, attachmentId, 2]]));
});

test('独立组受消息预算分页时，nextOffset 连续且总数精确', async t => {
  const ids = Array.from({ length: 65 }, (_, i) => 'p' + String(i).padStart(2, '0') + 'x'.repeat(105));
  const papers = ids.map(id => ({ id, attachments: [file('f')] }));
  const text = '背景'.repeat(20) + ' budget ' + '尾文'.repeat(20);
  const db = await library(t, papers, ids.map(id => row(id, 'f', [text])));
  const collected = [];
  let offset = 0;
  do {
    const out = checkWire(await searchFulltext(db, { query: 'budget', offset, limit: 100 }));
    assert.deepEqual([out.total, out.offset, out.totalIsExact, out.truncated], [ids.length, collected.length, true, false]);
    assert.ok(out.hits.length > 0 && out.hits.length < ids.length);
    collected.push(...out.hits.map(hit => hit.paperId));
    offset = out.nextOffset;
    if (offset !== null) assert.equal(offset, collected.length);
  } while (offset !== null);
  assert.deepEqual(collected, ids);
});

test('超长查询保留原词与定位，无法装入的片段和查询均明确报告', async t => {
  const query = '证'.repeat(7200), paper = { id: 'p', attachments: [file('a')] };
  const db = await library(t, [paper], [row('p', 'a', [query])]);
  const out = checkWire(await searchFulltext(db, { query }));
  const [hit] = out.hits;
  assert.equal(out.query, query);
  assert.deepEqual([out.truncated, hit.truncated, hit.snippetStatus, hit.snippets, hit.pages],
    [false, true, 'response_budget', [], [1]]);
  const page = await readPaperPages(db, { paperId: hit.paperId, attachmentId: hit.attachmentId });
  assert.equal(page.pages[0].nextFromChar, 3500);
  await assert.rejects(searchFulltext(db, { query: '证'.repeat(17000) }), /byte budget/);
});

test('续读默认只取当前页，显式终页可接读后续页并归一期限', async t => {
  const db = await library(t, [{ id: 'p', attachments: [file('a')] }], [row('p', 'a', ['first', 'second', 'third'])]);
  const request = { paperId: 'p', fromPage: 1, fromChar: 3 };
  const tail = await readPaperPages(db, request);
  assert.deepEqual([tail.toPage, tail.pages.map(p => p.text)], [1, ['st']]);
  const two = checkWire(await readPaperPages(db, { ...request, toPage: 2 }));
  assert.deepEqual(two.pages.map(p => [p.page, p.charOffset, p.text]), [[1, 3, 'st'], [2, 0, 'second']]);
  assert.equal(two.next.fromPage, 3);
  const negative = await readPaperPages(db, { paperId: 'p', fromPage: 0, toPage: -5 });
  assert.deepEqual([negative.fromPage, negative.toPage, negative.pages.map(p => p.page)], [1, 1, [1]]);
});

test('逐页续读跨越 3500 字、代理项及消息预算，能原样拼回所有正文', async t => {
  const source = ['起', 'x'.repeat(3499) + '😀' + '长'.repeat(5000) + marker,
    ...Array(20).fill(('汉字"\\\u0001').repeat(600)), marker, ''];
  const db = await library(t, [{ id: 'p', attachments: [file('main')] }], [row('p', 'main', source)]);
  const rebuilt = source.map(() => '');
  let cursor = { paperId: 'p', fromPage: 1, toPage: 20 }, requests = 0;
  while (cursor) {
    const part = checkWire(await readPaperPages(db, cursor));
    assert.ok(part.pages.length > 0);
    if (cursor.fromChar > 0) assert.deepEqual([part.toPage, part.pages.length], [cursor.fromPage, 1]);
    for (const page of part.pages) {
      assert.equal(page.charOffset, rebuilt[page.page - 1].length);
      const text = page.nextFromChar === null ? page.text : page.text.slice(0, -marker.length);
      if (page.nextFromChar !== null) {
        assert.ok(page.text.endsWith(marker) && !/[\uD800-\uDBFF]$/.test(text));
        assert.equal(page.nextFromChar, page.charOffset + text.length);
      }
      rebuilt[page.page - 1] += text;
    }
    cursor = part.next;
    assert.ok(++requests < 40);
  }
  assert.deepEqual(rebuilt, source);
  const multi = checkWire(await readPaperPages(db, { paperId: 'p', fromPage: 3, toPage: 22 }));
  const last = multi.pages.at(-1);
  assert.ok(multi.pages.length > 1 && multi.pages.length < 20 && last.nextFromChar > 0);
  assert.deepEqual([multi.next.fromPage, multi.next.fromChar], [last.page, last.nextFromChar]);
});

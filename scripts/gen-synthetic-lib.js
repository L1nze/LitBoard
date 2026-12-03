#!/usr/bin/env node
'use strict';

/* """在空目录创建合成文献库，可采集 SQLite 读取、过滤及全文检索基线。""" */

const fs = require('node:fs');
const path = require('node:path');
const { performance } = require('node:perf_hooks');
const { createLibraryDb } = require('../electron/db.js');
const LitModel = require('../js/model.js');

const VENUES = ['Nature', 'Science', 'NeurIPS', 'ICML', 'ACL', 'CVPR', 'IEEE TPAMI', 'PNAS', 'Lancet', 'Cell'];
const TAGS = ['deep-learning', 'citation-graph', 'survey', 'benchmark', 'multimodal', 'retrieval', 'ocr', 'nlp'];
const AUTHORS = ['Zhang Wei', 'Li Na', 'Wang Fang', 'Smith John', 'Johnson Emily', 'Chen Ming', 'Liu Yang', 'Brown Alex'];

/** 创建确定性文献集合与文件夹。 */
function buildSyntheticWorkspace(count) {
  const folders = [
    { id: 'f-root-1', name: 'Machine Learning', parentId: '' },
    { id: 'f-root-2', name: 'Natural Language Processing', parentId: '' },
    { id: 'f-sub-1', name: 'Graph Neural Networks', parentId: 'f-root-1' }
  ];
  const papers = Array.from({ length: count }, (_, i) => syntheticPaper(i, folders[i % folders.length].id));
  return LitModel.normalizeWorkspace({ papers, folders, notes: [] });
}

/** 按序号构造一条合成文献。 */
function syntheticPaper(i, folderId) {
  const year = 2000 + (i % 27);
  const a1 = AUTHORS[i % AUTHORS.length];
  const a2 = AUTHORS[(i * 3 + 1) % AUTHORS.length];
  const venue = VENUES[i % VENUES.length];
  const tag1 = TAGS[i % TAGS.length];
  const tag2 = TAGS[(i + 3) % TAGS.length];
  return LitModel.normalizePaper({
    id: 'syn-' + String(i + 1).padStart(6, '0'),
    key: 'syn' + year + '_' + (i + 1),
    title: 'Synthetic Study ' + (i + 1) + ' on ' + tag1 + ' and ' + tag2 + ' in ' + venue,
    authors: [a1, a2],
    year: year,
    venue: venue,
    doi: '10.1000/litboard.syn.' + (i + 1),
    tags: [tag1, tag2],
    folderIds: [folderId],
    abstract: 'Deterministic synthetic abstract #' + (i + 1) + ' evaluating retrieval latency and citation graphs.',
    attachments: i < 200 ? [{ id: 'att-' + (i + 1), kind: 'pdf', fileName: 'paper-' + (i + 1) + '.pdf', path: '' }] : []
  });
}

/** 计算最近秩百分位数。 */
function percentile(list, p) {
  const sorted = list.slice().sort((a, b) => a - b);
  const idx = Math.min(sorted.length - 1, Math.ceil((p / 100) * sorted.length) - 1);
  return Number(sorted[Math.max(0, idx)].toFixed(2));
}

/** 独占创建新库，所有采样完成后关闭。 */
async function generateSyntheticLibrary(dir, count, options) {
  if (!Number.isSafeInteger(count) || count < 1) throw new Error('文献数必须为正整数');
  fs.mkdirSync(dir, { recursive: true });
  if (fs.readdirSync(dir).length) throw new Error('目标目录非空，请选择新的隔离目录');
  const t0 = performance.now();
  const ws = buildSyntheticWorkspace(count);
  const db = createLibraryDb(dir);
  fs.closeSync(fs.openSync(db.paths.file, 'wx'));
  await db.open();
  try {
    return await populateLibrary(db, dir, ws, count, options, t0);
  } finally { await db.close(); }
}

/** 写入新建隔离库并采样。 */
async function populateLibrary(db, dir, ws, count, options, t0) {
  db.replaceState(ws);
  const ftsCount = Math.min(count, Number(options && options.ftsCount) || 200);
  for (let i = 0; i < ftsCount; i++) {
    const pid = 'syn-' + String(i + 1).padStart(6, '0');
    await db.pdfTextPut({
      paperId: pid,
      attachmentId: 'att-' + (i + 1),
      pages: [
        'Page 1 of synthetic paper ' + (i + 1) + ' covering citation graph topology and neural retrieval.',
        'Page 2 experimental results on 10k benchmark corpus with SQLite WAL and FTS5 trigram index.'
      ],
      method: 'mupdf'
    });
  }
  const buildMs = Number((performance.now() - t0).toFixed(1));
  const bench = options && options.bench ? await measureLibrary(db, count, ftsCount, buildMs) : null;
  return { dir, count, buildMs, bench };
}

/** 重复采集数据库读取、过滤与搜索时间。 */
async function measureLibrary(db, count, ftsCount, buildMs) {
  const loadTimes = [];
  const filterTimes = [];
  const ftsTimes = [];
  for (let r = 0; r < 10; r++) {
    const s1 = performance.now();
    const loaded = db.loadState();
    loadTimes.push(performance.now() - s1);

    const s2 = performance.now();
    const hits = loaded.papers.filter((p) => p.year >= 2020 && p.title.toLowerCase().includes('citation-graph'));
    filterTimes.push(performance.now() - s2);
    if (count >= 27 && !hits.length) throw new Error('expected synthetic metadata hits');

    const s3 = performance.now();
    const ftsHits = await db.pdfTextQuery('citation graph topology');
    ftsTimes.push(performance.now() - s3);
    if (!ftsHits.length) throw new Error('expected synthetic fts hits');
  }
  return {
    count: count,
    ftsDocs: ftsCount,
    buildMs: buildMs,
    loadState: { p50: percentile(loadTimes, 50), p95: percentile(loadTimes, 95) },
    metaFilter: { p50: percentile(filterTimes, 50), p95: percentile(filterTimes, 95) },
    ftsQuery: { p50: percentile(ftsTimes, 50), p95: percentile(ftsTimes, 95) }
  };
}

/** 解析命令行并输出隔离采样结果。 */
async function main() {
  const argv = process.argv.slice(2);
  let dir = '';
  let count = 10000;
  let bench = false;
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === '--dir' && argv[i + 1]) dir = argv[++i];
    else if (argv[i] === '--count' && argv[i + 1]) count = Math.max(1, Number(argv[++i]) || 10000);
    else if (argv[i] === '--bench') bench = true;
  }
  if (!dir) {
    console.error('用法：node scripts/gen-synthetic-lib.js --dir <隔离目录> [--count 10000] [--bench]');
    process.exit(2);
  }
  const res = await generateSyntheticLibrary(path.resolve(dir), count, { bench: bench });
  console.log(JSON.stringify(res, null, 2));
}

if (require.main === module) main();
module.exports = { buildSyntheticWorkspace: buildSyntheticWorkspace, generateSyntheticLibrary: generateSyntheticLibrary };

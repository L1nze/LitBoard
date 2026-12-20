'use strict';

/* 生成和校验阶段 0 兼容性样本（SQLite v1/v8、批注、同步快照与 AI 会话），仅用临时目录。 */

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { DatabaseSync } = require('node:sqlite');
const { createLibraryDb } = require('../electron/db.js');
const data = require('./rust-migration-fixture-data.js');

const ROOT = path.join(__dirname, '..');
const FIXTURES_DIR = path.join(ROOT, 'docs', 'rust-migration', 'fixtures');
const FIXED_PDF_TEXT_AT = 1700000005000;

/** 把 SQLite 列值转义为确定性 SQL 字面量。 */
function sqlLiteral(value) {
  if (value === null || value === undefined) return 'NULL';
  if (typeof value === 'number') return String(value);
  if (value instanceof Uint8Array) return `X'${Buffer.from(value).toString('hex')}'`;
  return `'${String(value).replaceAll('\'', '\'\'')}'`;
}

/** 判断表名是否属于 FTS5 内部影子表。 */
function isFtsShadow(name) {
  return /^pdf_fts_(?:data|idx|content|docsize|config)$/.test(name);
}

/** 将隔离 SQLite 库导出为确定性建表与插入 SQL。 */
function dumpSqliteToSql(file) {
  const db = new DatabaseSync(file, { readOnly: true });
  try {
    const version = db.prepare('PRAGMA user_version').get().user_version;
    const lines = [`PRAGMA user_version = ${version};`];
    const objects = db.prepare(
      "SELECT type, name, sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' ORDER BY CASE type WHEN 'table' THEN 0 ELSE 1 END, name"
    ).all();
    objects.filter((o) => !isFtsShadow(o.name)).forEach((o) => lines.push(`${o.sql};`));
    objects.filter((o) => o.type === 'table' && !isFtsShadow(o.name)).forEach((table) => {
      const cols = db.prepare(`PRAGMA table_info("${table.name}")`).all().map((c) => c.name);
      const colList = cols.map((c) => `"${c}"`).join(', ');
      const rows = db.prepare(`SELECT ${colList} FROM "${table.name}" ORDER BY rowid`).all();
      rows.forEach((row) => {
        const values = cols.map((c) => sqlLiteral(row[c])).join(', ');
        lines.push(`INSERT INTO "${table.name}"(${colList}) VALUES(${values});`);
      });
    });
    return lines.join('\n') + '\n';
  } finally {
    db.close();
  }
}

/** 在隔离临时目录内执行回调并自动清理。 */
async function withTempDir(fn) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'litboard-stage0-'));
  try { return await fn(dir); }
  finally {
    try { fs.rmSync(dir, { recursive: true, force: true, maxRetries: 3, retryDelay: 50 }); } catch { /* Windows 短暂句柄释放 */ }
  }
}

/** 在隔离目录生成 v8 库并导出 SQL 与工作区快照。 */
async function buildV8Artifacts() {
  return withTempDir(async (dir) => {
    const lib = createLibraryDb(dir);
    let snapshot;
    try {
      await lib.open();
      lib.replaceState(data.buildSampleWorkspaceInput());
      await lib.pdfTextPut({
        paperId: 'p_active_1', attachmentId: 'att_pdf_1', fingerprint: 'a'.repeat(64),
        method: 'mupdf', pages: ['Page 1 local-first Rust architecture', '第二页：中文全文索引与对拍样本']
      });
      lib.setSetting('readpos:p_active_1:att_pdf_1', { page: 2, scale: 1.5 });
      lib.setSetting('readpos:epub:p_active_1:att_epub_1', { cfi: 'epubcfi(/6/8[chap02]!/4/2/1:0)' });
      snapshot = lib.loadState();
    } finally { lib.close(); }
    const file = path.join(dir, 'litboard.sqlite');
    const raw = new DatabaseSync(file);
    try {
      const row = raw.prepare('SELECT pages FROM pdf_text WHERE paper_id = ?').get('p_active_1');
      const normalizedBlob = Buffer.from(row.pages);
      if (normalizedBlob.length > 9 && normalizedBlob[0] === 0x1f && normalizedBlob[1] === 0x8b) normalizedBlob[9] = 0xff;
      raw.prepare('UPDATE pdf_text SET updated_at = ?, pages = ?').run(FIXED_PDF_TEXT_AT, normalizedBlob);
      raw.exec('PRAGMA wal_checkpoint(TRUNCATE)');
    } finally { raw.close(); }
    return { sql: dumpSqliteToSql(file), snapshot };
  });
}

/** 在隔离目录把 v1 种子迁移至 v8 并输出稳定校验快照。 */
async function buildV1MigrationArtifact(v1Sql) {
  return withTempDir(async (dir) => {
    const file = path.join(dir, 'litboard.sqlite');
    const seed = new DatabaseSync(file);
    try { seed.exec(v1Sql); } finally { seed.close(); }
    const lib = createLibraryDb(dir);
    let snapshot;
    try {
      await lib.open();
      snapshot = lib.loadState();
    } finally { lib.close(); }
    const migrated = new DatabaseSync(file, { readOnly: true });
    let meta;
    try {
      meta = {
        userVersion: migrated.prepare('PRAGMA user_version').get().user_version,
        hasPaperVec: !!migrated.prepare("SELECT 1 FROM sqlite_master WHERE name='paper_vec'").get(),
        hasCjkColumn: migrated.prepare('PRAGMA table_info(pdf_text)').all().some((c) => c.name === 'has_cjk'),
        pdfTextBlob: migrated.prepare('SELECT pages FROM pdf_text').get().pages instanceof Uint8Array
      };
    } finally { migrated.close(); }
    return { snapshot: stabilizeV1Snapshot(snapshot), meta };
  });
}

/** 归一化 v1 迁移产生的动态 UUID 与缺省时间戳以供确定性对拍。 */
function stabilizeV1Snapshot(snapshot) {
  const clone = JSON.parse(JSON.stringify(snapshot));
  clone.papers.forEach((paper) => {
    const idMap = new Map();
    paper.attachments.forEach((att, idx) => {
      const stableId = `att_migrated_${idx + 1}`;
      idMap.set(att.id, stableId);
      att.id = stableId;
    });
    paper.pdfAnnotations.forEach((ann) => {
      if (idMap.has(ann.attachmentId)) ann.attachmentId = idMap.get(ann.attachmentId);
    });
  });
  clone.savedSearches.forEach((s) => { s.updatedAt = '<migrated-now>'; });
  clone.tagColorRecords.forEach((r) => { r.updatedAt = '<migrated-now>'; });
  return clone;
}

/** 构建全部阶段 0 样本文件的映射表。 */
async function buildAllFixtures() {
  const v1Sql = data.buildLegacyV1Sql();
  const [v8, v1] = await Promise.all([buildV8Artifacts(), buildV1MigrationArtifact(v1Sql)]);
  return {
    'sqlite-v1-seed.sql': v1Sql,
    'sqlite-v8-seed.sql': v8.sql,
    'workspace-snapshot-v1.json': JSON.stringify(v1, null, 2) + '\n',
    'workspace-snapshot-v8.json': JSON.stringify(v8.snapshot, null, 2) + '\n',
    'annotations.json': JSON.stringify(data.buildAnnotationsFixture(), null, 2) + '\n',
    'sync-snapshot.json': JSON.stringify(data.buildSyncSnapshotFixture(v8.snapshot), null, 2) + '\n',
    'ai-session.json': JSON.stringify(data.buildAiSessionFixture(), null, 2) + '\n'
  };
}

/** 将全部样本文件写入 docs/rust-migration/fixtures。 */
function writeFixtures(files) {
  fs.mkdirSync(FIXTURES_DIR, { recursive: true });
  Object.entries(files).forEach(([name, content]) => {
    fs.writeFileSync(path.join(FIXTURES_DIR, name), content, 'utf8');
  });
}

/** 校验磁盘样本与当前代码生成的样本完全一致。 */
function checkFixtures(files) {
  Object.entries(files).forEach(([name, content]) => {
    const target = path.join(FIXTURES_DIR, name);
    const saved = fs.existsSync(target) ? fs.readFileSync(target, 'utf8') : null;
    if (saved !== content) {
      throw new Error(`stage 0 fixture stale (${name}): run node scripts/rust-migration-fixtures.js`);
    }
  });
}

/** 命令行入口：默认生成，带 --check 仅校验。 */
async function main() {
  const files = await buildAllFixtures();
  if (process.argv.includes('--check')) checkFixtures(files);
  else writeFixtures(files);
  console.log('Stage 0 migration fixtures ready:', Object.keys(files).length, 'files');
}

if (require.main === module) main().catch((err) => { console.error(err); process.exit(1); });

module.exports = { FIXTURES_DIR, buildAllFixtures, stabilizeV1Snapshot };

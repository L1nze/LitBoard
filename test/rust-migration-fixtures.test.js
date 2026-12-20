'use strict';

/* 验证阶段 0 迁移样本、同步/会话格式契约，以及 Node 与 Rust 读取同一 SQLite 的对拍一致性。 */

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
const { DatabaseSync } = require('node:sqlite');
const { createLibraryDb } = require('../electron/db.js');
const { createSessions } = require('../electron/sessions.js');
const LitSync = require('../js/sync.js');
const { FIXTURES_DIR, buildAllFixtures, stabilizeV1Snapshot } = require('../scripts/rust-migration-fixtures.js');

const ROOT = path.join(__dirname, '..');
const XTASK_BIN = path.join(ROOT, 'rust', 'target', 'debug', process.platform === 'win32' ? 'xtask.exe' : 'xtask');

/** 在临时目录内执行异步测试并尽量清理句柄。 */
async function withTempDir(fn) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'litboard-stage0-test-'));
  try { return await fn(dir); }
  finally {
    try { fs.rmSync(dir, { recursive: true, force: true, maxRetries: 3, retryDelay: 50 }); } catch { /* Windows 句柄释放 */ }
  }
}

/** 调用 Rust xtask 读取磁盘上的 SQLite 并返回快照 JSON。 */
function runRustReadSqlite(sqliteFile) {
  const useBin = fs.existsSync(XTASK_BIN);
  const res = useBin
    ? spawnSync(XTASK_BIN, ['read-sqlite', sqliteFile], { encoding: 'utf8' })
    : spawnSync('cargo', ['run', '-q', '--manifest-path', path.join(ROOT, 'rust', 'Cargo.toml'), '-p', 'xtask', '--', 'read-sqlite', sqliteFile], { encoding: 'utf8' });
  assert.equal(res.status, 0, res.stderr || 'xtask read-sqlite failed');
  return JSON.parse(res.stdout);
}

test('Stage 0 migration fixtures match current generator output', async () => {
  const expected = await buildAllFixtures();
  Object.entries(expected).forEach(([name, content]) => {
    const saved = fs.readFileSync(path.join(FIXTURES_DIR, name), 'utf8');
    assert.equal(saved, content, `fixture ${name} is stale`);
  });
});

test('Stage 0 sync snapshot and AI session fixtures satisfy runtime contracts', async () => {
  const syncDoc = JSON.parse(fs.readFileSync(path.join(FIXTURES_DIR, 'sync-snapshot.json'), 'utf8'));
  assert.equal(LitSync.isSupportedSyncVersion(syncDoc.syncVersion), true);
  const plan = LitSync.createSyncPlan({
    base: syncDoc.syncBase.workspace,
    local: syncDoc.syncBase.workspace,
    remote: syncDoc.cloudEnvelope
  });
  assert.equal(plan.conflicts.length, 0);

  const sessionDoc = JSON.parse(fs.readFileSync(path.join(FIXTURES_DIR, 'ai-session.json'), 'utf8'));
  await withTempDir(async (dir) => {
    const entry = sessionDoc.index.sessions[0];
    const targetDir = path.join(dir, entry.dir);
    fs.mkdirSync(targetDir, { recursive: true });
    fs.writeFileSync(path.join(dir, 'index.json'), JSON.stringify(sessionDoc.index, null, 2), 'utf8');
    fs.writeFileSync(path.join(targetDir, 'session.json'), JSON.stringify(sessionDoc.session, null, 2), 'utf8');
    const store = createSessions({ rootDir: dir });
    const list = await store.list();
    assert.equal(list.length, 1);
    const loaded = await store.read(entry.id);
    assert.equal(loaded.id, sessionDoc.session.id);
    assert.equal(loaded.messages.length, sessionDoc.session.messages.length);
  });
});

test('Rust xtask reads live SQLite v8 and v1 databases identically to Electron db.loadState', async (t) => {
  if (!fs.existsSync(XTASK_BIN) && process.env.LITBOARD_RUN_RUST_PARITY !== '1') {
    t.skip('prebuilt rust/target/debug/xtask not found; run cargo build --manifest-path rust/Cargo.toml -p xtask');
    return;
  }
  await withTempDir(async (dir) => {
    const v8File = path.join(dir, 'litboard.sqlite');
    const seedV8 = new DatabaseSync(v8File);
    try { seedV8.exec(fs.readFileSync(path.join(FIXTURES_DIR, 'sqlite-v8-seed.sql'), 'utf8')); } finally { seedV8.close(); }
    const rustV8 = runRustReadSqlite(v8File);
    const libV8 = createLibraryDb(dir);
    let jsV8;
    try { await libV8.open(); jsV8 = libV8.loadState(); } finally { libV8.close(); }
    assert.deepEqual(rustV8, jsV8);
  });

  await withTempDir(async (dir) => {
    const v1File = path.join(dir, 'litboard.sqlite');
    const seedV1 = new DatabaseSync(v1File);
    try { seedV1.exec(fs.readFileSync(path.join(FIXTURES_DIR, 'sqlite-v1-seed.sql'), 'utf8')); } finally { seedV1.close(); }
    const rustV1 = runRustReadSqlite(v1File);
    const libV1 = createLibraryDb(dir);
    let jsV1;
    try { await libV1.open(); jsV1 = libV1.loadState(); } finally { libV1.close(); }
    assert.deepEqual(stabilizeV1Snapshot(rustV1), stabilizeV1Snapshot(jsV1));
  });

  await withTempDir(async (dir) => {
    const walFile = path.join(dir, 'litboard.sqlite');
    const lib = createLibraryDb(dir);
    try {
      await lib.open();
      lib.replaceState({
        papers: [{ id: 'p_wal', key: 'wal2026', title: 'Live WAL Paper', authors: ['Wang, Lei'], year: 2026, folderIds: ['f_a'], addedAt: 1700000200000, updatedAt: 1700000200000 }],
        folders: [
          { id: 'f_a', name: 'Cycle A', parentId: 'f_b', sortIndex: 0, updatedAt: 1700000200000, deletedAt: null },
          { id: 'f_b', name: 'Cycle B', parentId: 'f_a', sortIndex: 1, updatedAt: 1700000200000, deletedAt: null }
        ]
      });
      // 库句柄仍打开（处于活体 WAL 状态），验证 Rust 只读快照能读到未 checkpoint 数据并按同口径破环
      const rustWal = runRustReadSqlite(walFile);
      assert.deepEqual(rustWal, lib.loadState());
    } finally { lib.close(); }
  });
});

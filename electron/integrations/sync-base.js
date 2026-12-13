/* """暂存、确认同步基线和维护附件台账。""" */
'use strict';
const fs = require('node:fs/promises');
const path = require('node:path');

/** 绑定当前实例的运行依赖。 */
function create({ options, atomicStateWrite, SYNC_BASE_FILE, assetLedgerRemoteKey, loadAssetLedgerValue }) {
  async function writeSyncBase(value) {
    await atomicStateWrite(SYNC_BASE_FILE, JSON.stringify(value, null, 2));
  }

  async function readSyncBase() {
    try { return JSON.parse(await fs.readFile(SYNC_BASE_FILE, 'utf8')); }
    catch (error) {
      // 主文件损坏 → .bak 回退（与 loadRawConfig 同策略）；两级都读不到才当无基线
      try { return JSON.parse(await fs.readFile(SYNC_BASE_FILE + '.bak', 'utf8')); }
      catch (bakError) { return null; }
    }
  }

  /* 基线确认制：同步结果先带回渲染层，SQLite 落库成功之前基线只进暂存——
   * confirmSyncApplied(token) 之后才真正落盘。两个失败方向都自愈：
   * 落库失败/崩溃 → 基线保持旧值，下次同步把云端内容重新拉回；
   * 确认丢失（渲染层崩在确认前）→ 下次同步把本地当新编辑重传（PUT 幂等）。
   * 修复的旧序：基线先落、渲染层落库失败被吞 → base=合并值/local=旧值，
   * 下次同步把他机内容静默回滚、把本轮收到的实体从云端删除。 */
  const pendingSyncBases = new Map();
  let syncBaseTokenSeq = 0;
  function stashSyncBase(payload) {
    const token = 'sb-' + Date.now().toString(36) + '-' + (++syncBaseTokenSeq);
    pendingSyncBases.set(token, payload);
    while (pendingSyncBases.size > 16) pendingSyncBases.delete(pendingSyncBases.keys().next().value);
    return token;
  }

  async function confirmSyncApplied(token) {
    const key = String(token || '');
    const payload = pendingSyncBases.get(key);
    if (!payload) return false;
    pendingSyncBases.delete(key);
    await writeSyncBase(payload);
    return true;
  }

  const ASSET_LEDGER_FILE = path.join(options.baseDir, 'sync-asset-ledger.json');

  async function loadAssetLedger(remoteOptions) {
    let value = null;
    try { value = JSON.parse(await fs.readFile(ASSET_LEDGER_FILE, 'utf8')); } catch (error) {}
    return loadAssetLedgerValue(value, assetLedgerRemoteKey(remoteOptions));
  }

  async function saveAssetLedger(ledger) {
    await atomicStateWrite(ASSET_LEDGER_FILE, JSON.stringify(ledger));
  }

  return { writeSyncBase, readSyncBase, stashSyncBase, confirmSyncApplied, loadAssetLedger, saveAssetLedger };
}

module.exports = { create };

/* """远端库读写、并发保护与归档。""" */
'use strict';
const fs = require('node:fs/promises');
const path = require('node:path');
const crypto = require('node:crypto');
const LitSync = require('../../js/sync.js');

/** 绑定当前实例的运行依赖。 */
function create({ throwIfSyncCancelled, request, joinUrl, responseEtag, RemoteChangedError,
    throwIfWebDavRateLimited, conditionalPut, SYNC_HISTORY_DIR, xmlText, PROPFIND_BODY, hashWorkspace }) {
  async function readRemoteLibrary(remoteOptions) {
    const response = await request(remoteOptions.fileUrl, { method: 'GET', headers: remoteOptions.headers });
    throwIfWebDavRateLimited(response);
    const result = { exists: false, remote: { papers: [], folders: [] }, etag: responseEtag(response), status: response.status };
    if (response.status === 404 || response.status === 409) {
      if (response.status === 409) result.pathConflict = true;
      return result;
    }
    if (!response.ok) {
      throw new Error(response.status === 503
        ? '坚果云读取失败（503）：服务暂时不可用（维护或访问受限），请稍后重试'
        : '坚果云读取失败（' + response.status + '）');
    }
    const remoteText = await response.text();
    let remote;
    try { remote = JSON.parse(remoteText); } catch (error) { throw new Error('坚果云同步文件不是有效 JSON'); }
    if (!remote || typeof remote !== 'object' || Array.isArray(remote)) throw new Error('坚果云同步文件内容无效');
    if (!LitSync.isSupportedSyncVersion(remote.syncVersion)) {
      throw new Error('不支持的 LitBoard 同步版本：' + remote.syncVersion);
    }
    result.exists = true;
    result.remote = remote;
    // 下载解析处算一次整库哈希挂到返回值上：下游（写前比对、apply 失效判定、
    // 写后校验）直接取 remoteHash / 命中 hashWorkspace 引用缓存，不再重算。
    result.remoteHash = hashWorkspace(remote);
    await archiveLocalLibrary(remote);
    return result;
  }

  async function verifyRemoteLibraryWrite(remoteOptions, expectedWorkspace) {
    const verifyOptions = Object.assign({}, remoteOptions, {
      headers: Object.assign({}, remoteOptions.headers, { 'Cache-Control': 'no-cache' })
    });
    let actual = null;
    for (let attempt = 0; attempt < 3; attempt++) {
      if (attempt) await new Promise(function (resolve) { setTimeout(resolve, attempt * 150); });
      actual = await readRemoteLibrary(verifyOptions);
      if (actual.exists && Number(actual.remote && actual.remote.syncVersion) >= LitSync.SYNC_VERSION &&
          hashWorkspace(actual.remote) === hashWorkspace(expectedWorkspace)) {
        return actual;
      }
    }
    const error = new Error('云端写入后校验失败：坚果云未返回刚刚写入的文献库，请检查云端目录或稍后重试');
    error.code = 'REMOTE_WRITE_VERIFY_FAILED';
    error.remote = actual;
    throw error;
  }

  /** 本地留档：每次读到的云端库内容按内容寻址存进 sync-history/（同内容只存
   *  一份，写后校验的重复读取零成本），保留最近 20 份。覆盖云端前的最后一道
   *  保险——事故后可从数据目录直接取回任意历史版本的库 JSON。 */
  async function archiveLocalLibrary(remoteValue) {
    if (!remoteValue || typeof remoteValue !== 'object') return true;
    try {
      await fs.mkdir(SYNC_HISTORY_DIR, { recursive: true });
      const digest = crypto.createHash('sha256').update(JSON.stringify(remoteValue)).digest('hex').slice(0, 16);
      const file = path.join(SYNC_HISTORY_DIR, 'library-' + digest + '.json');
      try { await fs.access(file); } catch (error) {
        await fs.writeFile(file, JSON.stringify(remoteValue, null, 2), 'utf8');
      }
      const entries = await fs.readdir(SYNC_HISTORY_DIR);
      const archives = [];
      for (const name of entries) {
        if (!/^library-[0-9a-f]{16}\.json$/.test(name)) continue;
        try { archives.push({ name: name, mtimeMs: (await fs.stat(path.join(SYNC_HISTORY_DIR, name))).mtimeMs }); } catch (error) {}
      }
      archives.sort(function (a, b) { return b.mtimeMs - a.mtimeMs; });
      for (let i = 20; i < archives.length; i++) {
        await fs.rm(path.join(SYNC_HISTORY_DIR, archives[i].name), { force: true }).catch(function () {});
      }
      return true;
    } catch (error) {
      return false;
    }
  }

  const REMOTE_BACKUP_KEEP = 5;
  const REMOTE_BACKUP_PRUNE_AT = 8;

  /** 云端备份链：覆盖 litboard-library.json 之前，把现有内容 COPY 到
   *  backups/library-{时间戳}.json（WebDAV COPY 不可用时 GET+PUT 兜底），保留
   *  最近 5 份、超过 8 份才清理（DELETE 也消耗请求配额，不必每次都删）。
   *  云端备份尽力而为（失败不阻断同步），但本地 sync-history 留档必须成功。 */
  async function backupCloudLibrary(remoteOptions, baseline, session) {
    if (!(await archiveLocalLibrary(baseline.remote))) {
      throw new Error('无法在本地留存云端库备份（sync-history 写入失败），已中止覆盖写入');
    }
    const backupsUrl = joinUrl(remoteOptions.folderUrl, 'backups');
    try {
      if (!session.madeBackupDirs.has(backupsUrl)) {
        const mkcol = await request(backupsUrl, { method: 'MKCOL', headers: remoteOptions.headers });
        throwIfWebDavRateLimited(mkcol);
        if (!mkcol.ok && mkcol.status !== 405) throw new Error('HTTP ' + mkcol.status);
        session.madeBackupDirs.add(backupsUrl);
      }
      const stamp = new Date().toISOString().replace(/[:.]/g, '-');
      const backupName = 'library-' + stamp + '.json';
      const destination = new URL(joinUrl(backupsUrl, backupName));
      const copy = await request(remoteOptions.fileUrl, {
        method: 'COPY',
        headers: Object.assign({ Destination: destination.href, Overwrite: 'T' }, remoteOptions.headers)
      });
      throwIfWebDavRateLimited(copy);
      if (!copy.ok && copy.status !== 404) {
        // 服务器不支持 COPY：GET+PUT 兜底复制一份
        const current = await readRemoteLibrary(remoteOptions);
        if (current.exists) {
          const put = await request(joinUrl(backupsUrl, backupName), {
            method: 'PUT',
            headers: Object.assign({ 'Content-Type': 'application/json; charset=utf-8' }, remoteOptions.headers),
            body: JSON.stringify(current.remote, null, 2)
          });
          throwIfWebDavRateLimited(put);
          if (!put.ok) throw new Error('HTTP ' + put.status);
        }
      }
      await pruneRemoteBackups(remoteOptions, backupsUrl);
    } catch (error) {
      if (error && (error.code === 'WEBDAV_RATE_LIMITED' || error.code === 'SYNC_CANCELLED' || error.code === 'SYNC_RATE_PAUSED')) throw error;
      // 云端备份失败不阻断同步：本地 sync-history 已有同一份内容的留档。
    }
  }

  async function pruneRemoteBackups(remoteOptions, backupsUrl) {
    const response = await request(backupsUrl, {
      method: 'PROPFIND',
      headers: Object.assign({ Depth: '1', 'Content-Type': 'application/xml; charset=utf-8' }, remoteOptions.headers),
      body: PROPFIND_BODY
    });
    throwIfWebDavRateLimited(response);
    if (!response.ok) return; // 看不见清单就不删，宁可多留
    const body = await response.text();
    const baseUrl = new URL(backupsUrl.replace(/\/+$/, '') + '/');
    const names = [];
    const hrefPattern = /<(?:[A-Za-z_][\w.-]*:)?href\b[^>]*>([\s\S]*?)<\/(?:[A-Za-z_][\w.-]*:)?href>/gi;
    let match;
    while ((match = hrefPattern.exec(body))) {
      let target;
      try { target = new URL(xmlText(match[1]).trim(), baseUrl); } catch (error) { continue; }
      const name = decodeURIComponent(target.pathname.slice(baseUrl.pathname.length));
      if (/^library-\d{4}-\d{2}-\d{2}T[\w-]+\.json$/.test(name)) names.push(name);
    }
    if (names.length <= REMOTE_BACKUP_PRUNE_AT) return;
    names.sort().reverse(); // 时间戳命名：字典序倒序 = 新在前
    for (let i = REMOTE_BACKUP_KEEP; i < names.length; i++) {
      const del = await request(joinUrl(backupsUrl, names[i]), { method: 'DELETE', headers: remoteOptions.headers });
      throwIfWebDavRateLimited(del);
      if (!del.ok && del.status !== 404) return; // 删除异常就停，下次再清
    }
  }

  async function writeCloudLibrary(remoteOptions, workspace, baseline, reportProgress, session) {
    const sameContent = hashWorkspace(workspace) === hashWorkspace(baseline.remote);
    const currentVersion = Number(baseline.remote && baseline.remote.syncVersion) >= LitSync.SYNC_VERSION;
    if (baseline.exists && sameContent && currentVersion) return { current: baseline, uploaded: false };
    if (baseline.exists && !baseline.etag) {
      const latest = await readRemoteLibrary(remoteOptions);
      if (!latest.exists || hashWorkspace(latest.remote) !== hashWorkspace(baseline.remote)) {
        throw new RemoteChangedError('云端内容已变化，请重新生成同步计划', remoteOptions.fileUrl);
      }
    }
    throwIfSyncCancelled();
    // 覆盖已有云端库之前先留档（同一会话同一份内容只备份一次）：
    if (baseline.exists && session) {
      const contentKey = hashWorkspace(baseline.remote);
      if (!session.backupsDone.has(contentKey)) {
        await backupCloudLibrary(remoteOptions, baseline, session);
        session.backupsDone.add(contentKey);
      }
    }
    reportProgress('upload', '正在写入云端库…');
    const payload = LitSync.createSyncEnvelope(workspace);
    // 紧凑 JSON：体积比 pretty-print 小 10-20%，直接省坚果云流量与按体积放宽的
    // 请求超时预算。读回路径只 JSON.parse，对格式无依赖（远端旧 pretty 文件照常读）。
    await conditionalPut(remoteOptions.fileUrl, JSON.stringify(payload), remoteOptions.headers,
      baseline.etag, { contentType: 'application/json; charset=utf-8', label: '坚果云写入',
        conditional: baseline.exists, createOnly: !baseline.exists });
    reportProgress('verify-write', '正在确认云端写入结果…');
    const verified = await verifyRemoteLibraryWrite(remoteOptions, workspace);
    if (session) {
      // 本次会话自己刚写入（并已核读）的内容登记为「已备份」：同一会话的终写
      // （首写→附件核对→终写是既有顺序）再覆盖它时，不必再 COPY 一份进云端
      // 备份链——真正要保的「覆盖前既有云端内容」首写时已经备份，中间态内容
      // 本地 sync-history 每次读取也都有留档。省一次 MKCOL+COPY（免费档 2 个
      // 请求额度 + 数秒间隔等待）。
      session.backupsDone.add(hashWorkspace(workspace));
    }
    return { current: verified, uploaded: true };
  }

  return { readRemoteLibrary, writeCloudLibrary };
}

module.exports = { create };

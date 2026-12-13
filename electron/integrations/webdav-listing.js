/* """WebDAV 目录遍历与存在性核验。""" */
'use strict';

/** 绑定当前实例的运行依赖。 */
function create({ isPaced, request, spaceReaderListing, joinUrl, throwIfWebDavRateLimited, remoteAssetNames,
    safeCloudName }) {
  function xmlText(value) {
    return String(value || '')
      .replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&quot;/g, '"')
      .replace(/&apos;/g, "'").replace(/&amp;/g, '&');
  }

  const PROPFIND_BODY = '<?xml version="1.0" encoding="utf-8"?><d:propfind xmlns:d="DAV:"><d:prop><d:resourcetype/><d:getetag/></d:prop></d:propfind>';
  const PROPFIND_PAGE_SIZE = 750; // 坚果云单次列目录上限，超出需按 Range: rows=a-b 翻页

  /** 按 <response> 块解析 href→getetag 映射与集合（目录）清单。返回 null 表示清单
   *  含失败条目或无法解析（verifyListing 语义与 walkRemoteAssets 一致）；getetag
   *  缺失的条目记为空串（部分服务端不给文件返回 ETag）。
   *  集合必须按 resourcetype 识别，不能依赖 href 尾斜杠——坚果云目录 href 不带
   *  尾斜杠，只带 <resourcetype><d:collection/>；若把目录当文件，多余文件判定与
   *  MOVE 归档都会把整层子目录当成单个对象，后果是真实的附件目录被整体搬走。 */
  function parsePropfindEntries(body, attachmentsUrl, verifyListing) {
    if (verifyListing) {
      // A DAV href alone is not proof of existence: a multistatus can contain failed entries.
      const blocks = body.match(/<(?:[A-Za-z_][\w.-]*:)?response\b[^>]*>[\s\S]*?<\/(?:[A-Za-z_][\w.-]*:)?response>/gi);
      if (!blocks) return null;
      const confirmed = [];
      for (const entry of blocks) {
        const statuses = Array.from(entry.matchAll(/<(?:[A-Za-z_][\w.-]*:)?status\b[^>]*>\s*HTTP\/[^ ]+\s+(\d{3})/gi), function (match) { return Number(match[1]); });
        if (statuses.some(function (status) { return status >= 200 && status < 300; })) confirmed.push(entry);
        else if (!statuses.length || statuses.some(function (status) { return status !== 404; })) return null;
      }
      body = confirmed.join('');
    }

    const baseUrl = new URL(attachmentsUrl.replace(/\/+$/, '') + '/');
    const basePath = baseUrl.pathname;
    const entriesMap = new Map();
    const collections = [];
    const responsePattern = /<(?:[A-Za-z_][\w.-]*:)?response\b[^>]*>([\s\S]*?)<\/(?:[A-Za-z_][\w.-]*:)?response>/gi;
    const hrefPattern = /<(?:[A-Za-z_][\w.-]*:)?href\b[^>]*>([\s\S]*?)<\/(?:[A-Za-z_][\w.-]*:)?href>/i;
    const etagPattern = /<(?:[A-Za-z_][\w.-]*:)?getetag\b[^>]*>([\s\S]*?)<\/(?:[A-Za-z_][\w.-]*:)?getetag>/i;
    const collectionPattern = /<(?:[A-Za-z_][\w.-]*:)?resourcetype\b[^>]*>[\s\S]*?<(?:[A-Za-z_][\w.-]*:)?collection\b/i;
    let block;
    while ((block = responsePattern.exec(body))) {
      const href = hrefPattern.exec(block[1]);
      if (!href) continue;
      let target;
      try { target = new URL(xmlText(href[1]).trim(), baseUrl); } catch (error) { continue; }
      if (target.origin !== baseUrl.origin || target.pathname.indexOf(basePath) !== 0) continue;
      let relative = target.pathname.slice(basePath.length);
      try { relative = decodeURIComponent(relative); } catch (error) { continue; }
      if (!relative) continue;
      if (collectionPattern.test(block[1]) || relative.endsWith('/')) {
        const folderName = safeCloudName(relative.replace(/\/+$/, ''));
        if (folderName) collections.push(folderName);
        continue;
      }
      const name = safeCloudName(relative);
      if (!name) continue;
      const etagMatch = etagPattern.exec(block[1]);
      entriesMap.set(name, etagMatch ? xmlText(etagMatch[1]).trim() : '');
    }
    return { files: entriesMap, folders: collections };
  }

  /** 分页列出一个目录的一层（Depth: 1）。返回 { files, folders }（名字均为相对
   *  attachments 根的路径）；null —— 服务器不支持 PROPFIND（403/405/501）或
   *  清单不可信。 */
  async function propfindFolder(remoteOptions, folderUrl, verifyListing) {
    const files = new Map();
    const folders = new Set();
    for (let page = 0; page < 40; page++) {
      const start = page * PROPFIND_PAGE_SIZE;
      // 只读列举无节流器时防连发（坚果云突发保护会 503 封禁密集 PROPFIND）；
      // 同步会话内由节流器统一排队，不重复间隔。
      if (!isPaced()) await spaceReaderListing(remoteOptions);
      const response = await request(folderUrl, {
        method: 'PROPFIND',
        headers: Object.assign({
          Depth: '1', 'Content-Type': 'application/xml; charset=utf-8'
        }, remoteOptions.pacing === 'unlimited' ? {} : { Range: 'rows=' + start + '-' + (start + PROPFIND_PAGE_SIZE - 1) }, remoteOptions.headers),
        body: PROPFIND_BODY
      });
      throwIfWebDavRateLimited(response);
      if (response.status === 404 || response.status === 409) return verifyListing && page > 0 ? null : { files: files, folders: folders };
      // 部分 WebDAV 服务不支持 PROPFIND；此时回退到库 JSON 登记名（见调用方）。
      if (response.status === 403 || response.status === 405 || response.status === 501) return null;
      if (!response.ok) {
        throw new Error(response.status === 503
          ? '坚果云附件清单读取失败（503）：服务暂时不可用（维护或访问受限），请稍后重试'
          : '坚果云附件清单读取失败（' + response.status + '）');
      }
      const pageBody = await response.text();
      const parsed = parsePropfindEntries(pageBody, remoteOptions.attachmentsUrl, verifyListing);
      if (parsed === null) return null;
      let fresh = 0;
      parsed.files.forEach(function (etag, name) { if (!files.has(name)) { files.set(name, etag); fresh++; } });
      parsed.folders.forEach(function (name) { if (!folders.has(name)) { folders.add(name); fresh++; } });
      if (remoteOptions.pacing === 'unlimited') return { files, folders };
      // 不足一页 = 最后一页；fresh=0 = 服务器忽略 Range 一次性给全（或分页停滞）
      const entries = verifyListing ? (pageBody.match(/<(?:[A-Za-z_][\w.-]*:)?response\b/gi) || []).length : parsed.files.size + parsed.folders.length;
      if (entries < PROPFIND_PAGE_SIZE) return { files: files, folders: folders };
      if (fresh === 0) return verifyListing ? null : { files: files, folders: folders };
    }
    return verifyListing ? null : { files: files, folders: folders };
  }

  /** 逐层递归的真实云端对象清单（name→getetag）。坚果云忽略 Depth: infinity
   *  （实测与 Depth: 1 返回完全一致），子目录里的对象只有逐层列才能看见——
   *  否则子目录文件会被误判「云端缺失」而每轮重传，子目录本身会被误判成
   *  「多余文件」参与归档。null 语义同 propfindFolder。 */
  const PROPFIND_MAX_DEPTH = 8;     // 附件命名约定最深 2 级（<key>/<file>、notes/<id>/<file>），留足余量
  const PROPFIND_MAX_FOLDERS = 2000; // 防御失控服务端（软链/回环目录）
  async function walkRemoteAssets(remoteOptions, verifyListing, onProgress, wantedFolders) {
    const files = new Map();
    const visited = new Set();
    const queue = [''];
    while (queue.length) {
      const folder = queue.shift();
      if (visited.has(folder)) continue;
      visited.add(folder);
      if (visited.size > PROPFIND_MAX_FOLDERS) break;
      if (folder && folder.split('/').length > PROPFIND_MAX_DEPTH) continue;
      const folderUrl = folder ? joinUrl(remoteOptions.attachmentsUrl, folder) : remoteOptions.attachmentsUrl;
      const listing = await propfindFolder(remoteOptions, folderUrl, verifyListing);
      if (listing === null) return null;
      listing.files.forEach(function (etag, name) { files.set(name, etag); });
      listing.folders.forEach(function (name) {
        // 选择性下钻：同步流程只消费「登记名在不在云端」的证据，没有登记指向的
        // 目录（整理归档树、外部残留）列了也不用；整理预览仍全量走（不带过滤器）
        if (!visited.has(name) && (!wantedFolders || wantedFolders.has(name))) queue.push(name);
      });
      // 逐层列举在节流档位下是分钟级过程：每列完一个目录报一次进度，UI 不能停在
      // 静态的「正在列出云端文件清单…」上让用户以为卡死。
      if (onProgress) onProgress({ folders: visited.size, files: files.size });
    }
    return files;
  }

  /** 真实列出云端 attachments/ 下的对象名（含子目录，分页 + 递归）。返回：
   *  Set —— 实际清单；null —— 服务器不支持该 PROPFIND（403/405/501）。
   *  wantedFolders 给定时只下钻其中列出的目录（根目录恒列举）。 */
  async function listRemoteAssetNames(remoteOptions, verifyListing, onProgress, wantedFolders) {
    const files = await walkRemoteAssets(remoteOptions, verifyListing, onProgress, wantedFolders);
    return files === null ? null : new Set(files.keys());
  }

  /** 与 listRemoteAssetNames 同一路径，返回 name→getetag 映射。
   *  坚果云 HEAD 不返回 ETag，归档前的文件版本核对只能靠清单属性（或回退逐文件
   *  GET/HEAD，见调用方）。返回 null 语义同上。 */
  async function listRemoteAssetEtags(remoteOptions, verifyListing, onProgress) {
    return walkRemoteAssets(remoteOptions, verifyListing, onProgress);
  }

  async function probeRemoteAssetNames(names, remoteOptions, onProgress) {
    const existing = new Set();
    let checked = 0;
    for (const name of Array.from(names).sort()) {
      const response = await request(joinUrl(remoteOptions.attachmentsUrl, name), {
        method: 'HEAD', headers: remoteOptions.headers
      });
      throwIfWebDavRateLimited(response);
      if (response.status === 403 || response.status === 405 || response.status === 501) return null;
      if (response.status === 200) existing.add(name);
      else if (response.status !== 404) throw new Error('坚果云附件核验失败（' + response.status + '）');
      checked++;
      if (onProgress) onProgress({ folders: 0, files: checked });
    }
    return existing;
  }

  /** 本会话的云端对象存在性证据。库 JSON 里的 cloudName 登记绝不能当存在性
   *  证明使用（正是「假元数据自证已上传、永不重传」事故的根源）：调用方按
   *  差异范围传入工作区，范围内出现登记名才做真实 HEAD / PROPFIND。服务器
   *  不支持清单时退回登记名集合（此时不做写前净化，见 sanitizeCloudAssets）。 */
  async function resolveRemoteAssetNames(remoteWorkspace, localWorkspace, remoteOptions, onScan, onProgress, deltaScope) {
    const names = remoteAssetNames(remoteWorkspace);
    const localNames = remoteAssetNames(localWorkspace);
    if (!names.size && !localNames.size) return new Set();
    const wantedFolders = new Set();
    const addFolderPrefixes = function (name) {
      const parts = String(name || '').split('/');
      for (let i = 1; i < parts.length; i++) wantedFolders.add(parts.slice(0, i).join('/'));
    };
    names.forEach(addFolderPrefixes);
    localNames.forEach(addFolderPrefixes);
    let scanStarted = false;
    const startScan = function () {
      if (!scanStarted && onScan) onScan();
      scanStarted = true;
    };
    if (deltaScope) {
      const candidates = new Set(Array.from(names).concat(Array.from(localNames)));
      if (candidates.size <= wantedFolders.size + 1) {
        startScan();
        const probed = await probeRemoteAssetNames(candidates, remoteOptions, onProgress);
        if (probed !== null) return probed;
      }
    }
    startScan();
    // 完整核对不限制目录；差异核对只下钻登记指向的目录，根目录对象场景
    // 传空集合也只列根目录，不把无关子树重新卷进来。
    const folderFilter = deltaScope || wantedFolders.size ? wantedFolders : null;
    const listed = await listRemoteAssetNames(remoteOptions, false, onProgress, folderFilter);
    return listed === null ? names : listed;
  }

  return { xmlText, PROPFIND_BODY, listRemoteAssetNames, listRemoteAssetEtags, resolveRemoteAssetNames };
}

module.exports = { create };

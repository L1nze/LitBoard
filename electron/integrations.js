'use strict';

const fs = require('node:fs/promises');
const path = require('node:path');
const zlib = require('node:zlib');
const crypto = require('node:crypto');
const { AsyncLocalStorage } = require('node:async_hooks');
const LitModel = require('../js/model.js');
const LitSync = require('../js/sync.js');
const { createCloudMirror } = require('./cloud-mirror.js');
const LitEmbedCfg = require('../js/embedcfg.js');
const LitAgentCfg = require('../js/agentcfg.js');
const { itemAttachmentDir } = require('./item-storage.js');
const { createRequestPacer, loadPacingValue, PACING_PROFILES } = require('./webdav-pacer.js');

/** 快照入口解析：目录 → 内部 index.html / 首个 .html；文件 → 原样返回（Zotero 快照是目录型附件，F12） */
async function resolveSnapshotEntry(filePath) {
  const stat = await fs.stat(filePath);
  if (!stat.isDirectory()) return filePath;
  const entries = await fs.readdir(filePath);
  const entry = entries.find(function (name) { return /^index\.html?$/i.test(name); }) ||
    entries.find(function (name) { return /\.html?$/i.test(name); });
  if (!entry) throw new Error('快照目录中没有可读的 HTML 入口文件：' + filePath);
  return path.join(filePath, entry);
}

function extractFirstPdfFromZip(value) {
  const buffer = Buffer.from(value);
  const minEocd = Math.max(0, buffer.length - 65557);
  let eocd = -1;
  for (let i = buffer.length - 22; i >= minEocd; i--) {
    if (buffer.readUInt32LE(i) === 0x06054b50) { eocd = i; break; }
  }
  if (eocd === -1) throw new Error('Zotero 附件不是有效 ZIP');
  const entries = buffer.readUInt16LE(eocd + 10);
  let offset = buffer.readUInt32LE(eocd + 16);
  for (let i = 0; i < entries; i++) {
    if (offset + 46 > buffer.length || buffer.readUInt32LE(offset) !== 0x02014b50) break;
    const flags = buffer.readUInt16LE(offset + 8);
    const method = buffer.readUInt16LE(offset + 10);
    const compressedSize = buffer.readUInt32LE(offset + 20);
    const uncompressedSize = buffer.readUInt32LE(offset + 24);
    const nameLength = buffer.readUInt16LE(offset + 28);
    const extraLength = buffer.readUInt16LE(offset + 30);
    const commentLength = buffer.readUInt16LE(offset + 32);
    const localOffset = buffer.readUInt32LE(offset + 42);
    const name = buffer.slice(offset + 46, offset + 46 + nameLength).toString('utf8');
    if (/\.pdf$/i.test(name) && !name.endsWith('/')) {
      if (flags & 1) throw new Error('不支持加密的 Zotero 附件 ZIP');
      if (uncompressedSize > 500 * 1024 * 1024 || compressedSize > 250 * 1024 * 1024) {
        throw new Error('Zotero PDF 附件过大');
      }
      if (localOffset + 30 > buffer.length || buffer.readUInt32LE(localOffset) !== 0x04034b50) {
        throw new Error('Zotero 附件 ZIP 结构损坏');
      }
      const localNameLength = buffer.readUInt16LE(localOffset + 26);
      const localExtraLength = buffer.readUInt16LE(localOffset + 28);
      const dataStart = localOffset + 30 + localNameLength + localExtraLength;
      const compressed = buffer.slice(dataStart, dataStart + compressedSize);
      let data;
      if (method === 0) data = Buffer.from(compressed);
      else if (method === 8) data = zlib.inflateRawSync(compressed, { maxOutputLength: 500 * 1024 * 1024 });
      else throw new Error('不支持的 Zotero ZIP 压缩格式');
      return { name: path.posix.basename(name.replace(/\\/g, '/')), data: data };
    }
    offset += 46 + nameLength + extraLength + commentLength;
  }
  throw new Error('Zotero ZIP 中没有 PDF');
}

/* ---------- stored-ZIP（不压缩）写入/全量解压：网页快照目录的云端载体（vendored JSZip） ---------- */
const JSZip = require('../vendor/jszip/jszip.min.js');
const ZIP_FIXED_DATE = new Date(1980, 0, 1, 0, 0, 0); // DOS 时间原点

/**
 * 生成确定性的 stored-ZIP：条目按文件名排序、固定 DOS 日期（1980-01-01）、无压缩、不落目录条目。
 * 同样的文件集合在同一 JSZip 版本内永远得到同样的字节，因此 cloudHash（zip 的 sha256）可直接当
 * 目录内容指纹。注意：字节布局与 2026-09 之前的自写实现不同——旧快照内容不变时靠
 * syncSignature 快捷路径免重打包，一旦真的重打包即得新哈希并伴随一次上传（内容等价，仅容器字节变）。
 */
async function zipStoreEntries(entries) {
  const sorted = (entries || []).slice().sort(function (a, b) {
    return String(a.name) < String(b.name) ? -1 : (String(a.name) > String(b.name) ? 1 : 0);
  });
  const zip = new JSZip();
  for (const entry of sorted) {
    const name = String(entry.name).replace(/\\/g, '/').replace(/^\/+/, '');
    if (!name || name.split('/').indexOf('..') !== -1) {
      throw new Error('非法 ZIP 条目名：' + String(entry.name));
    }
    zip.file(name, Buffer.from(entry.data), { date: ZIP_FIXED_DATE, createFolders: false });
  }
  return zip.generateAsync({ type: 'nodebuffer', compression: 'STORE', createFolders: false });
}

/** 全量解压（method 0/8，JSZip 内置 inflate），跳过目录条目；非法条目名（.. / 绝对路径）直接拒绝 */
async function extractZipAll(value) {
  const zip = await JSZip.loadAsync(Buffer.from(value));
  const out = [];
  for (const key of Object.keys(zip.files)) {
    const file = zip.files[key];
    if (file.dir) continue;
    const name = String(file.name || '').replace(/\\/g, '/');
    if (!name || path.isAbsolute(name) || name.split('/').indexOf('..') !== -1) {
      throw new Error('ZIP 包含非法条目名：' + name);
    }
    // 解压前的大小上限（JSZip 内部字段，钉版 3.10.1 可用；缺字段时由解压后检查兜底）
    const preSize = file._data && Number(file._data.uncompressedSize);
    if (preSize > 500 * 1024 * 1024) throw new Error('ZIP 条目过大');
    const data = await file.async('nodebuffer');
    if (data.length > 500 * 1024 * 1024) throw new Error('ZIP 条目过大');
    out.push({ name: name, data: data });
  }
  return out;
}

/* ---------- 受管附件入库复制（files:store-pdf 与 Zotero 导入共用同一命名规则） ---------- */
const STORE_KEY_ALPHABET = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789';
function makeStoreKey() {
  let key = 'z';
  for (let i = 0; i < 8; i++) key += STORE_KEY_ALPHABET.charAt(Math.floor(Math.random() * STORE_KEY_ALPHABET.length));
  return key;
}

/** 把单文件复制进受管目录（z + 8 位随机键命名，防冲突循环；源文件保留） */
async function storeFileInto(dir, src, extHint) {
  const ext = /^\.[a-z0-9]{1,12}$/i.test(String(extHint || '')) ? String(extHint).toLowerCase()
    : (path.extname(String(src || '')).toLowerCase() || '.bin');
  const safeExt = /^\.[a-z0-9]{1,12}$/.test(ext) ? ext : '.bin';
  await fs.mkdir(dir, { recursive: true });
  let target = path.join(dir, makeStoreKey() + safeExt);
  while (true) {
    try { await fs.access(target); target = path.join(dir, makeStoreKey() + safeExt); } catch (error) { break; }
  }
  if (path.resolve(src) === path.resolve(target)) {
    return { path: target, name: path.basename(target), unchanged: true };
  }
  try {
    await fs.copyFile(src, target);
  } catch (error) {
    try { await fs.rm(target, { force: true }); } catch (_e) {}
    throw error;
  }
  return { path: target, name: path.basename(target) };
}

/** 把快照目录整树复制进受管目录（目标 = dir/<z键>/）；返回 { path, files, bytes } */
async function storeDirInto(dir, srcDir, limits) {
  const maxFiles = limits && limits.maxFiles || 2000;
  const maxBytes = limits && limits.maxBytes || 500 * 1024 * 1024;
  await fs.mkdir(dir, { recursive: true });
  let target = path.join(dir, makeStoreKey());
  while (true) {
    try { await fs.access(target); target = path.join(dir, makeStoreKey()); } catch (error) { break; }
  }
  let files = 0, bytes = 0;
  try {
    await fs.cp(srcDir, target, { recursive: true });
    // 复制后统计规模（超限即整目录退回，不留半成品）
    async function measure(current) {
      const entries = await fs.readdir(current, { withFileTypes: true });
      for (const entry of entries) {
        const abs = path.join(current, entry.name);
        if (entry.isDirectory()) { await measure(abs); continue; }
        if (!entry.isFile()) continue;
        files++;
        bytes += (await fs.stat(abs)).size;
      }
    }
    await measure(target);
    if (files > maxFiles || bytes > maxBytes) {
      throw new Error('快照目录过大（>' + maxFiles + ' 个文件或 >500MB）');
    }
  } catch (error) {
    try { await fs.rm(target, { recursive: true, force: true }); } catch (_e) {}
    throw error;
  }
  return { path: target, files: files, bytes: bytes };
}

function createIntegrations(options) {
  const configFile = path.join(options.baseDir, 'integrations.json');
  const rawRequest = options.fetch;
  const syncContext = new AsyncLocalStorage();
  let activeSync = null;
  function syncCancelled() {
    const error = new Error('同步已停止');
    error.code = 'SYNC_CANCELLED';
    return error;
  }
  function throwIfSyncCancelled() {
    if (syncContext.getStore() && syncContext.getStore().signal.aborted) throw syncCancelled();
  }
  async function runSyncTask(task) {
    if (activeSync) throw new Error('已有同步任务正在进行');
    // 同步会话边界：hashWorkspace 引用键控缓存只在单次同步流程内复用。
    // IPC 传入的 workspace 每次都是新克隆对象，跨任务/跨调用的引用天然不同；
    // 会话开始即清空，保证「工作区内容已变更」绝不复用旧哈希（见 hashWorkspace）。
    workspaceHashCache.clear();
    const controller = new AbortController();
    activeSync = controller;
    try { return await syncContext.run(controller, task); }
    finally {
      if (activeSync === controller) activeSync = null;
      workspaceHashCache.clear();
    }
  }
  /* 只读的云端检查/计划生成（inspectNutstoreRemote / createNutstoreSyncPlan）不占
   * 同步串行锁（与正在进行的同步交错读取是既有语义），但必须登记进取消注册表：
   * 「停止同步」此前只能中止同步任务本身，检查/计划生成阶段的在途请求收不到
   * 中止信号。runSyncReader 给它们各自的 AbortController + syncContext，请求
   * 层（dispatchRequest）照常消费 signal，取消即刻生效。 */
  const syncReaders = new Set();
  async function runSyncReader(task) {
    const controller = new AbortController();
    syncReaders.add(controller);
    try { return await syncContext.run(controller, task); }
    finally { syncReaders.delete(controller); }
  }
  function cancelNutstoreSync() {
    let cancelled = false;
    if (activeSync) { activeSync.abort(); cancelled = true; }
    for (const reader of syncReaders) { reader.abort(); cancelled = true; }
    return cancelled;
  }
  const configuredTimeout = Number(options.requestTimeoutMs);
  const REQUEST_TIMEOUT_MS = Number.isFinite(configuredTimeout) && configuredTimeout > 0 ? configuredTimeout : 30000;
  // 同步会话期间非空的节流器：所有 WebDAV 请求经它排队（坚果云 30 分钟窗口预算），
  // 并在响应 429/503（限流形态）时记下暂停时刻。仅在 runSyncTask 串行保护的同步会话内赋值。
  let activePacer = null;
  // 只读路径（查看云端/对比，不经节流器）撞限流后的进程内记忆：恢复时刻前的
  // 后续只读调用在入口直接拒绝，不再拿注定 503 的请求去撞共享额度。
  let readerRateLimitedUntil = 0;
  const dispatchRequest = async function (url, init) {
    const controller = typeof AbortController === 'function' ? new AbortController() : null;
    const sync = syncContext.getStore();
    const requestInit = Object.assign({}, init || {});
    if (controller) requestInit.signal = controller.signal;
    const startedAt = Date.now();
    const reqBody = requestInit.body;
    const bodySize = reqBody == null ? 0 : (typeof reqBody === 'string' ? Buffer.byteLength(reqBody) :
      (typeof reqBody.length === 'number' ? reqBody.length : (typeof reqBody.byteLength === 'number' ? reqBody.byteLength : 0)));
    const timeoutMs = requestTimeoutMs(bodySize, REQUEST_TIMEOUT_MS);
    function timed(operation, remainingMs, deadlineMs) {
      return new Promise(function (resolve, reject) {
        let settled = false;
        if (sync && sync.signal.aborted) {
          if (controller) controller.abort();
          reject(syncCancelled());
          return;
        }
        function finish() { clearTimeout(timer); if (sync) sync.signal.removeEventListener('abort', onAbort); }
        function onAbort() {
          if (settled) return;
          settled = true;
          if (controller) controller.abort();
          finish();
          reject(syncCancelled());
        }
        const timer = setTimeout(function () {
          if (settled) return;
          settled = true;
          if (controller) controller.abort();
          finish();
          reject(new Error('网络请求超时（' + Math.round(deadlineMs / 1000) + 's）：' + String(url)));
        }, Math.max(1, remainingMs));
        if (sync) sync.signal.addEventListener('abort', onAbort, { once: true });
        Promise.resolve().then(function () {
          if (sync && sync.signal.aborted) throw syncCancelled();
          return operation();
        }).then(function (value) {
          if (settled) return;
          settled = true; finish(); resolve(value);
        }, function (error) {
          if (settled) return;
          settled = true; finish(); reject(error);
        });
      });
    }
    const response = await timed(function () { return rawRequest(url, requestInit); }, timeoutMs, timeoutMs);
    // fetch 在响应头到达时即返回；读完整响应体仍需受截止时间和停止信号约束。
    const responseSize = response.headers && response.headers.get ? Number(response.headers.get('content-length')) || 0 : 0;
    const readTimeoutMs = requestTimeoutMs(Math.max(bodySize, responseSize), REQUEST_TIMEOUT_MS);
    for (const method of ['text', 'arrayBuffer']) {
      if (typeof response[method] !== 'function') continue;
      const read = response[method];
      response[method] = function () {
        // 响应头耗时长时剩余预算可能为负：下限 250ms——1ms 下限会让已到达的
        // 响应体读取出假超时，大附件在慢头场景下整批失败
        return timed(function () { return read.call(response); }, Math.max(250, readTimeoutMs - (Date.now() - startedAt)), readTimeoutMs);
      };
    }
    return response;
  };
  /* 限流响应统一在 request 层定性（所有 WebDAV 请求的必经点）：
   *  - 429 恒为限流；
   *  - 503 需读正文确认——坚果云限流正文含「Too Many Requests」(BlockedTemporarily)，
   *    维护期的 503 不是限流。响应体只能读一次，读出后把 text 重绑到缓存值，
   *    不破坏调用方后续读取。 */
  async function rateLimitResponseInfo(response) {
    if (!response || (response.status !== 429 && response.status !== 503)) return null;
    if (response.status === 503) {
      let body = '';
      try { body = await response.text(); } catch (error) {}
      if (body) { try { response.text = function () { return Promise.resolve(body); }; } catch (error) {} }
      if (!NUTSTORE_RATE_LIMIT_BODY.test(body)) return null;
    }
    const retryAfter = response.headers && response.headers.get
      ? String(response.headers.get('retry-after') || '').trim() : '';
    const hintMs = Math.max(0, Number(retryAfter) || 0) * 1000;
    return {
      status: response.status,
      retryAfter: retryAfter,
      // 无 Retry-After 时按 30 分钟窗口估恢复时刻（宁等勿撞：撞墙会延长封禁）
      resumeAt: Date.now() + (hintMs > 0 ? hintMs + 2000 : 30 * 60 * 1000),
      error: new WebDavRateLimitError(response, response.status)
    };
  }

  const request = async function (url, init) {
    if (activePacer) await activePacer.acquire();
    const response = await dispatchRequest(url, init);
    const limited = await rateLimitResponseInfo(response);
    if (!limited) return response;
    if (activePacer) {
      // 会话内交由节流器记账（消费 Retry-After、持久化恢复时刻）并转为软暂停。
      throw activePacer.noteRateLimited(limited.retryAfter, '服务端 ' + limited.status);
    }
    // 未启用节流的只读路径（查看云端/对比）：记住恢复时刻（后续调用入口快速
    // 失败）并直接抛——调用方原有的 WEBDAV_RATE_LIMITED 重抛链路全部兼容。
    readerRateLimitedUntil = Math.max(readerRateLimitedUntil, limited.resumeAt);
    throw limited.error;
  };

  /** 只读路径（inspectNutstoreRemote / createNutstoreSyncPlan）入口守卫：本进程
   *  或台账（节流器持久化）记录的限流恢复时刻未到时直接拒绝——坚果云窗口额度
   *  是全账号共享的，恢复前发请求只会再吃 503 并可能延长封禁。 */
  async function assertReaderNotRateLimited(remoteOptions) {
    let resumeAt = readerRateLimitedUntil;
    try {
      const ledger = await loadAssetLedger(remoteOptions);
      const saved = Number(ledger && ledger.pacing && ledger.pacing.resumeAt) || 0;
      if (saved > resumeAt) resumeAt = saved;
    } catch (error) {}
    if (!(resumeAt > Date.now())) return;
    const error = new Error('坚果云 WebDAV 已触发访问频率限制（503 Too Many Requests）：' +
      new Date(resumeAt).toLocaleTimeString() + ' 前的云端读取会被坚果云拒绝（30 分钟窗口限流，多设备共享额度），请稍后再试');
    error.name = 'WebDavRateLimitError';
    error.code = 'WEBDAV_RATE_LIMITED';
    error.resumeAt = resumeAt;
    throw error;
  }

  /* 无节流器的只读列举（查看云端对账扫描）防连发：坚果云对密集 PROPFIND 的突发
   *  保护会直接 503 封禁。间隔取档位间隔与 1.1s 的较小者——对账扫描不该分钟级
   *  膨胀，窗口级额度由 503 识别 + 入口快速失败兜底。测试可注入更小间隔。 */
  const READER_LISTING_MAX_INTERVAL_MS = 1100;
  let readerListingLastAt = 0;
  const injectedListingIntervalMs = Number(options.readerListingIntervalMs);
  async function spaceReaderListing(remoteOptions) {
    const interval = Number.isFinite(injectedListingIntervalMs) && injectedListingIntervalMs >= 0
      ? injectedListingIntervalMs
      : Math.min((PACING_PROFILES[remoteOptions && remoteOptions.pacing] || PACING_PROFILES.free).minIntervalMs,
          READER_LISTING_MAX_INTERVAL_MS);
    const waitMs = readerListingLastAt + interval - Date.now();
    if (waitMs > 0) await new Promise(function (resolve) { setTimeout(resolve, waitMs); });
    readerListingLastAt = Date.now();
  }
  const safeStorage = options.safeStorage;
  // AI 助手接口协议（与 js/agentproto.js 的 DIALECTS 对应；空串 = 自动判定）
  const AGENT_DIALECTS = ['chat', 'responses', 'messages'];
  // AI 助手上下文 / 单轮输出预算（token）的存储上限；默认值在 js/agentcore DEFAULTS
  const AGENT_CONTEXT_TOKENS_MAX = 10000000;
  const AGENT_MAX_OUTPUT_TOKENS_MAX = 1000000;
  // 未配置/非法服务商时的默认值：火山翻译国内直连可用且无需凭据（开箱即用）
  const DEFAULT_TRANSLATOR = 'volc';
  const translators = {
    qwen: { url: 'https://dashscope.aliyuncs.com/compatible-mode/v1/chat/completions', model: 'qwen-mt-plus' },
    aliyun: { url: 'https://mt.cn-hangzhou.aliyuncs.com/', credential: 'accessKey' },
    openai: { url: 'https://api.openai.com/v1/chat/completions', model: 'gpt-4o-mini' },
    deepseek: { url: 'https://api.deepseek.com/chat/completions', model: 'deepseek-chat' },
    // 免费接口（无需凭据）：free=true，请求/解析逻辑见 LitTranslate 与 translateFreeChunk
    google: { free: true },
    tencent: { free: true },
    volc: { free: true },
    cnki: { free: true },
    mymemory: { free: true }
  };
  const FREE_PROVIDER_LABELS = {
    google: '谷歌翻译免费接口',
    tencent: '腾讯交互翻译',
    volc: '火山翻译',
    cnki: 'CNKI 学术翻译',
    mymemory: 'MyMemory 翻译记忆库'
  };

  function encrypt(value) {
    if (!value) return '';
    if (!safeStorage.isEncryptionAvailable()) throw new Error('系统凭据加密不可用，无法安全保存密码');
    return safeStorage.encryptString(value).toString('base64');
  }
  function decrypt(value) {
    if (!value || !safeStorage.isEncryptionAvailable()) return '';
    try { return safeStorage.decryptString(Buffer.from(value, 'base64')); } catch (error) { return ''; }
  }

  /** 给设置页的安全回显：仅暴露短前缀/后缀，完整凭据仍只在用户点「查看」后按需读取。 */
  function secretHint(value) {
    const secret = decrypt(value);
    if (!secret) return '';
    if (secret.length <= 4) return '****';
    return secret.slice(0, Math.min(3, secret.length - 4)) + '****' + secret.slice(-4);
  }
  /** AI 助手的上下文 / 输出预算（token）：0 或非法值 = 「留空」，由渲染层用
   *  js/agentcore DEFAULTS（256000 / 12800）。上限只挡手输的离谱值（1000 万 token 上下文 /
   *  100 万 token 输出已远超任何真实模型），不猜各模型自己的上限——那类边界由端点在 400 里说。 */
  function agentTokenBudget(value, max) {
    const n = Math.floor(Number(value));
    if (!isFinite(n) || n <= 0) return 0;
    return Math.min(n, max);
  }

  /* ---------- AI 助手「服务商 + 模型」清单 ----------
   * 语义（迁移/镜像/选择/增删）全在 js/agentcfg.js 的纯函数里，这里只管**凭据落盘**：
   * 每个服务商一把自己的 Key（密文进配置文件，明文只在主进程内存里短暂出现）。
   * 扁平字段 agentBaseUrl / agentApiDialect / agentModel / agentApiKey 降级为「当前生效
   * 服务商」的镜像，写盘前由 agentMirror() 重算——agent-net、js/embedcfg 的 legacy-chat
   * 回退、渲染层的就绪判定都还在读它们，因此这些老消费方一行都不用改。 */
  const AGENT_PROVIDER_FIELDS = ['id', 'name', 'baseUrl', 'dialect', 'models', 'activeModel'];

  /** 落盘形态的服务商（只留已知字段 + 密文 apiKey；缺 Key 时空串）。
   *  hasApiKey 是给渲染层的占位，绝不写进配置文件——否则「密文存在但 hasApiKey=false」
   * 这类自相矛盾的行会被后来的读者当成真话。 */
  function storedShape(provider) {
    const out = {};
    AGENT_PROVIDER_FIELDS.forEach(function (key) { out[key] = provider[key]; });
    out.apiKey = String(provider.apiKey || '');
    return out;
  }

  /** 当前配置文件里的服务商清单（旧配置的扁平字段由 normalizeConfig 合成为内置服务商） */
  function storedAgentProviders(raw) {
    return LitAgentCfg.normalizeConfig(raw).providers.map(storedShape);
  }

  /** 提交给渲染层的服务商（带 hasApiKey 与脱敏提示，密文不出主进程） */
  function publicAgentProviders(providers) {
    return (providers || []).map(function (p) {
      return {
        id: p.id, name: p.name, baseUrl: p.baseUrl, dialect: p.dialect,
        models: p.models, activeModel: p.activeModel, hasApiKey: !!p.apiKey, apiKeyHint: secretHint(p.apiKey)
      };
    });
  }

  /**
   * 合并渲染层提交的服务商清单与当前配置。
   * apiKey 语义与其余凭据一致：非空 = 更新为该值；缺省 / 空串 = 保持原值；
   * clearApiKey:true = 清空。未提交的服务商（按 id 匹配）保留原样，被删掉的自然消失。
   */
  function mergeAgentProviders(currentList, inputList) {
    const currentById = {};
    (currentList || []).forEach(function (p) { if (p && p.id) currentById[String(p.id)] = p; });
    const out = [];
    (Array.isArray(inputList) ? inputList : []).forEach(function (item) {
      const incoming = LitAgentCfg.normalizeProvider(item, '');
      if (!incoming.id || out.length >= LitAgentCfg.MAX_PROVIDERS) return;
      if (out.some(function (p) { return p.id === incoming.id; })) return;
      const previous = currentById[incoming.id] || {};
      let apiKey = String(previous.apiKey || '');
      const submitted = item && item.apiKey != null ? String(item.apiKey) : '';
      if (item && item.clearApiKey === true) apiKey = '';
      else if (submitted) apiKey = encrypt(submitted);
      out.push(storedShape(Object.assign({}, incoming, { apiKey: apiKey })));
    });
    if (!out.length) {
      out.push(storedShape({ id: LitAgentCfg.DEFAULT_PROVIDER_ID }));
    }
    return out;
  }

  /** 扁平字段镜像（当前生效服务商）：必须在 providers / activeId 定稿之后调用 */
  function agentMirror(providers, activeId) {
    const cfg = LitAgentCfg.normalizeConfig({ agentProviders: providers, agentActiveProviderId: activeId });
    const active = LitAgentCfg.activeProvider(cfg);
    const flat = LitAgentCfg.mirror(cfg);
    return {
      agentActiveProviderId: cfg.activeId,
      agentBaseUrl: flat.agentBaseUrl,
      agentApiDialect: flat.agentApiDialect,
      agentModel: flat.agentModel,
      agentApiKey: String(active.apiKey || '')
    };
  }

  /** 旧契约兼容：直接提交扁平 AI 助手字段（老渲染层 / 测试）→ 落到当前生效服务商上 */
  function applyLegacyAgentFields(cfg, input) {
    const touched = ['agentBaseUrl', 'agentModel', 'agentApiDialect', 'agentApiKey'].some(function (key) {
      return input[key] != null;
    });
    if (!touched) return cfg;
    const active = LitAgentCfg.activeProvider(cfg);
    const patched = {
      id: active.id, name: active.name,
      baseUrl: input.agentBaseUrl != null ? String(input.agentBaseUrl).trim() : active.baseUrl,
      dialect: input.agentApiDialect != null ? input.agentApiDialect : active.dialect,
      models: active.models.slice(), activeModel: active.activeModel, apiKey: active.apiKey
    };
    if (input.agentModel != null) {
      const model = String(input.agentModel).trim();
      patched.activeModel = model;
      if (model && patched.models.indexOf(model) === -1) patched.models = patched.models.concat([model]);
    }
    if (input.agentApiKey) patched.apiKey = encrypt(String(input.agentApiKey));
    return LitAgentCfg.upsertProvider(cfg, patched);
  }
  async function loadRawConfig() {
    let raw = {};
    try { raw = JSON.parse(await fs.readFile(configFile, 'utf8')); }
    catch (error) {
      // 主文件损坏（copyFile 兜底被中途打断等）→ 先试同目录 .bak 再放弃：
      // 直接回 {} 会让下一次 saveConfig 以默认值整写，已存凭据全部丢失
      try { raw = JSON.parse(await fs.readFile(configFile + '.bak', 'utf8')); }
      catch (bakError) { return {}; }
    }
    if (raw.translatorProvider && !translators[raw.translatorProvider]) {
      // 已移除或未知的翻译服务商：回退默认服务商并丢弃其凭据，
      // 避免残留的 Key 被其他服务商误用。
      raw.translatorProvider = DEFAULT_TRANSLATOR;
      raw.translatorApiKey = '';
    }
    return raw;
  }
  /** 配置/基线/台账共用的原子写：temp + rename（带退避重试，AV 短暂锁文件是
   *  rename 失败的主因）；重试仍失败才走 copyFile 覆盖兜底——覆盖前先把活文件
   *  备份成 .bak（读侧 loadRawConfig/readSyncBase 会回退），覆盖后读回校验，
   *  校验失败用 .bak 还原并抛错。全程尽力把「崩溃截断活文件」的窗口收到最小。 */
  async function atomicStateWrite(file, content) {
    await fs.mkdir(path.dirname(file), { recursive: true });
    const temp = file + '.tmp-' + process.pid + '-' + Date.now();
    await fs.writeFile(temp, content, 'utf8');
    try {
      let renamed = false;
      for (const delay of [0, 60, 200, 500]) {
        if (delay) await new Promise(function (resolve) { setTimeout(resolve, delay); });
        try { await fs.rename(temp, file); renamed = true; break; } catch (error) { /* 重试 */ }
      }
      if (!renamed) {
        let backup = null;
        try { await fs.copyFile(file, file + '.bak'); backup = file + '.bak'; } catch (error) { /* 活文件可能不存在 */ }
        await fs.copyFile(temp, file);
        const written = await fs.readFile(file, 'utf8');
        if (written !== content) {
          if (backup) { try { await fs.copyFile(backup, file); } catch (error) {} }
          throw new Error('写入 ' + path.basename(file) + ' 后校验失败，已还原备份；请重试');
        }
      }
    } finally {
      await fs.rm(temp, { force: true }).catch(function () {});
    }
  }
  async function writeRawConfig(value) {
    await atomicStateWrite(configFile, JSON.stringify(value, null, 2));
  }
  async function getConfig() {
    const raw = await loadRawConfig();
    // AI 助手当前生效的服务商（旧配置读取时由扁平字段合成内置服务商，见 js/agentcfg.js）
    const agentCfg = LitAgentCfg.normalizeConfig(raw);
    const agentActive = LitAgentCfg.activeProvider(agentCfg);
    // 向量模型目标解析（唯一权威规则在 js/embedcfg.js）：设置页据此显示「当前用谁的 Key」
    // 与调研库向量是否可用——Key 只判有无，密文不出主进程。AI 助手端点取当前生效服务商。
    const embedTarget = LitEmbedCfg.resolveTarget({
      embedProvider: raw.embedProvider,
      embedBaseUrl: raw.embedBaseUrl,
      embedApiKey: raw.embedApiKey ? 'set' : '',
      embedModel: raw.embedModel,
      agentBaseUrl: agentActive.baseUrl,
      agentApiKey: agentActive.apiKey ? 'set' : ''
    });
    return {
      nutstoreUrl: raw.nutstoreUrl || 'https://dav.jianguoyun.com/dav/',
      nutstoreUser: raw.nutstoreUser || '',
      hasNutstorePassword: !!raw.nutstorePassword,
      nutstoreFolder: normalizeWebDavFolder(raw.nutstoreFolder, 'LitBoard'),
      // WebDAV 限流档位：free（坚果云免费 600/30min）、pro（坚果云专业 1500/30min）、unlimited（通用 WebDAV）
      nutstorePacing: raw.nutstorePacing === 'pro' || raw.nutstorePacing === 'unlimited' ? raw.nutstorePacing : 'free',
      zoteroWebDavFolder: raw.zoteroWebDavFolder || 'zotero',
      zoteroDataDir: raw.zoteroDataDir || '',
      translatorProvider: translators[raw.translatorProvider] ? raw.translatorProvider : DEFAULT_TRANSLATOR,
      translatorModel: String(raw.translatorModel || ''),
      translatorTarget: raw.translatorTarget === 'en' ? 'en' : 'zh',
      hasTranslatorApiKey: !!raw.translatorApiKey,
      translatorApiKeyHint: secretHint(raw.translatorApiKey),
      rankProvider: 'easyscholar' === raw.rankProvider ? 'easyscholar' : 'scigreat',
      hasScigreatApiKey: !!raw.scigreatApiKey,
      scigreatApiKeyHint: secretHint(raw.scigreatApiKey),
      hasEasyscholarApiKey: !!raw.easyscholarApiKey,
      easyscholarApiKeyHint: secretHint(raw.easyscholarApiKey),
      pdfCacheDir: String(raw.pdfCacheDir || '').trim(),
      pdfDownloadDir: String(raw.pdfDownloadDir || '').trim(),
      renameTemplate: String(raw.renameTemplate || ''),
      autoRenameOnImport: raw.autoRenameOnImport === true,
      proxyPrefix: String(raw.proxyPrefix || ''),
      trashRetentionDays: raw.trashRetentionDays == null ? null : Number(raw.trashRetentionDays),
      autoWriteBack: raw.autoWriteBack == null ? null : raw.autoWriteBack === true,
      bibExportPath: String(raw.bibExportPath || '').trim(),
      agentBaseUrl: String(agentActive.baseUrl || '').trim(),
      agentModel: String(agentActive.activeModel || '').trim(),
      // 接口协议：'' = 自动（按 URL 尾段/域名判定），chat | responses | messages 为显式指定
      agentApiDialect: AGENT_DIALECTS.indexOf(agentActive.dialect) >= 0 ? agentActive.dialect : '',
      // 上下文 / 单轮输出预算（token）：0 = 留空，用渲染层默认值（256000 / 12800）
      agentContextTokens: agentTokenBudget(raw.agentContextTokens, AGENT_CONTEXT_TOKENS_MAX),
      agentMaxOutputTokens: agentTokenBudget(raw.agentMaxOutputTokens, AGENT_MAX_OUTPUT_TOKENS_MAX),
      hasAgentApiKey: !!agentActive.apiKey,
      agentApiKeyHint: secretHint(agentActive.apiKey),
      // 「服务商 + 模型」清单（对话面板底部切换用；每项只报 hasApiKey，密文不出主进程）
      agentProviders: publicAgentProviders(agentCfg.providers),
      agentActiveProviderId: agentCfg.activeId,
      // 向量模型（调研库向量专用）：独立 provider / Base URL / API Key / 模型名
      embedProvider: String(raw.embedProvider || '').trim(),
      embedBaseUrl: String(raw.embedBaseUrl || '').trim(),
      embedModel: String(raw.embedModel || '').trim(),
      hasEmbedApiKey: !!raw.embedApiKey,
      embedApiKeyHint: secretHint(raw.embedApiKey),
      embedReady: embedTarget.ok === true,
      embedSource: embedTarget.source,
      openalexEmail: String(raw.openalexEmail || '').trim(),
      hasOpenalexApiKey: !!raw.openalexApiKey,
      openalexApiKeyHint: secretHint(raw.openalexApiKey),
      hasElsevierApiKey: !!raw.elsevierApiKey,
      elsevierApiKeyHint: secretHint(raw.elsevierApiKey),
      hasTinyfishApiKey: !!raw.tinyfishApiKey,
      tinyfishApiKeyHint: secretHint(raw.tinyfishApiKey),
      hasSemanticscholarApiKey: !!raw.semanticscholarApiKey
    };
  }
  async function saveConfig(input) {
    const current = await loadRawConfig();
    const next = {
      nutstoreUrl: String(input.nutstoreUrl != null ? input.nutstoreUrl : current.nutstoreUrl || 'https://dav.jianguoyun.com/dav/').trim(),
      nutstoreUser: String(input.nutstoreUser != null ? input.nutstoreUser : current.nutstoreUser || '').trim(),
      nutstorePassword: input.nutstorePassword ? encrypt(String(input.nutstorePassword)) : current.nutstorePassword || '',
      nutstoreFolder: normalizeWebDavFolder(input.nutstoreFolder != null ? input.nutstoreFolder : current.nutstoreFolder, 'LitBoard'),
      nutstorePacing: input.nutstorePacing === 'pro' || input.nutstorePacing === 'free' || input.nutstorePacing === 'unlimited'
        ? input.nutstorePacing
        : (current.nutstorePacing === 'pro' || current.nutstorePacing === 'unlimited' ? current.nutstorePacing : 'free'),
      zoteroWebDavFolder: String(input.zoteroWebDavFolder != null ? input.zoteroWebDavFolder : current.zoteroWebDavFolder || 'zotero')
        .trim().replace(/^\/+|\/+$/g, '') || 'zotero',
      zoteroDataDir: String(input.zoteroDataDir != null ? input.zoteroDataDir : current.zoteroDataDir || '').trim(),
      translatorProvider: translators[input.translatorProvider] ? input.translatorProvider : (translators[current.translatorProvider] ? current.translatorProvider : DEFAULT_TRANSLATOR),
      translatorModel: String(input.translatorModel != null ? input.translatorModel : current.translatorModel || '').trim(),
      translatorTarget: input.translatorTarget != null
        ? (input.translatorTarget === 'en' ? 'en' : 'zh')
        : (current.translatorTarget === 'en' ? 'en' : 'zh'),
      translatorApiKey: input.translatorApiKey ? encrypt(String(input.translatorApiKey)) : current.translatorApiKey || '',
      // 显式提交的合法服务商优先，只有未提交（老渲染层）才沿用现值：
      // 反过来写会让「切回 SciGreat」被静默丢弃（存的一直是 easyscholar，回显也跟着错）
      rankProvider: resolveRankProvider(current, input),
      scigreatApiKey: input.scigreatApiKey ? encrypt(String(input.scigreatApiKey)) : current.scigreatApiKey || '',
      easyscholarApiKey: input.easyscholarApiKey ? encrypt(String(input.easyscholarApiKey)) : current.easyscholarApiKey || '',
      pdfCacheDir: String(input.pdfCacheDir != null ? input.pdfCacheDir : current.pdfCacheDir || '').trim(),
      pdfDownloadDir: String(input.pdfDownloadDir != null ? input.pdfDownloadDir : current.pdfDownloadDir || '').trim(),
      renameTemplate: String(input.renameTemplate != null ? input.renameTemplate : current.renameTemplate || '').trim(),
      autoRenameOnImport: input.autoRenameOnImport != null ? input.autoRenameOnImport === true : current.autoRenameOnImport === true,
      proxyPrefix: String(input.proxyPrefix != null ? input.proxyPrefix : current.proxyPrefix || '').trim(),
      trashRetentionDays: input.trashRetentionDays != null ? Math.max(0, Math.min(3650, Number(input.trashRetentionDays) || 0)) : current.trashRetentionDays,
      autoWriteBack: input.autoWriteBack != null ? input.autoWriteBack === true : current.autoWriteBack,
      bibExportPath: String(input.bibExportPath != null ? input.bibExportPath : current.bibExportPath || '').trim(),
      // AI 助手凭据由下面的服务商清单统一承载（扁平字段是它的镜像，不直接接收输入）
      agentContextTokens: input.agentContextTokens != null
        ? agentTokenBudget(input.agentContextTokens, AGENT_CONTEXT_TOKENS_MAX)
        : agentTokenBudget(current.agentContextTokens, AGENT_CONTEXT_TOKENS_MAX),
      agentMaxOutputTokens: input.agentMaxOutputTokens != null
        ? agentTokenBudget(input.agentMaxOutputTokens, AGENT_MAX_OUTPUT_TOKENS_MAX)
        : agentTokenBudget(current.agentMaxOutputTokens, AGENT_MAX_OUTPUT_TOKENS_MAX),
      // 向量模型（专用 Key 一旦填过就保留；留空 = 不改动，与其余 Key 同约定）
      embedProvider: String(input.embedProvider != null ? input.embedProvider : current.embedProvider || '').trim(),
      embedBaseUrl: String(input.embedBaseUrl != null ? input.embedBaseUrl : current.embedBaseUrl || '').trim(),
      embedModel: String(input.embedModel != null ? input.embedModel : current.embedModel || '').trim(),
      embedApiKey: input.embedApiKey ? encrypt(String(input.embedApiKey)) : current.embedApiKey || '',
      openalexEmail: String(input.openalexEmail != null ? input.openalexEmail : current.openalexEmail || '').trim(),
      openalexApiKey: input.openalexApiKey ? encrypt(String(input.openalexApiKey)) : current.openalexApiKey || '',
      elsevierApiKey: input.elsevierApiKey ? encrypt(String(input.elsevierApiKey)) : current.elsevierApiKey || '',
      tinyfishApiKey: input.tinyfishApiKey ? encrypt(String(input.tinyfishApiKey)) : current.tinyfishApiKey || '',
      semanticscholarApiKey: input.semanticscholarApiKey ? encrypt(String(input.semanticscholarApiKey)) : current.semanticscholarApiKey || '',
      configUpdatedAt: Number(current.configUpdatedAt) || 0
    };
    /* AI 助手服务商清单：提交则按 id 合并（Key 语义见 mergeAgentProviders），未提交则保持原样；
       旧契约的扁平字段（老渲染层 / 测试直接提交 agentBaseUrl 等）落到当前生效服务商上。
       最后重算扁平镜像——顺序不能变：镜像必须看到定稿后的 providers 与 activeId。 */
    let agentCfg = LitAgentCfg.normalizeConfig(current);
    if (Array.isArray(input.agentProviders)) {
      agentCfg = { providers: mergeAgentProviders(storedAgentProviders(current), input.agentProviders), activeId: agentCfg.activeId };
    } else {
      agentCfg = applyLegacyAgentFields(agentCfg, input);
    }
    const nextActiveId = input.agentActiveProviderId != null ? String(input.agentActiveProviderId) : agentCfg.activeId;
    next.agentProviders = agentCfg.providers.map(storedShape);
    Object.assign(next, agentMirror(agentCfg.providers, nextActiveId));
    const currentSynced = syncedConfigPayload(current);
    const nextSynced = syncedConfigPayload(next);
    delete currentSynced.updatedAt;
    delete nextSynced.updatedAt;
    if (JSON.stringify(currentSynced) !== JSON.stringify(nextSynced)) {
      next.configUpdatedAt = Math.max(Date.now(), (Number(current.configUpdatedAt) || 0) + 1);
    }
    await writeRawConfig(next);
    return getConfig();
  }
  function basicAuth(user, password) {
    return 'Basic ' + Buffer.from(user + ':' + password, 'utf8').toString('base64');
  }
  function joinUrl(base, suffix) {
    return String(base || '').replace(/\/+$/, '') + '/' + suffix.replace(/^\/+/, '');
  }

  function normalizeWebDavFolder(value, fallback) {
    const folder = String(value == null ? '' : value).trim().replace(/\\/g, '/').replace(/^\/+|\/+$/g, '');
    if (!folder) return fallback;
    if (folder.length > 200 || /[?#\u0000-\u001f]/.test(folder) || folder.split('/').some(function (part) {
      return !part || part === '.' || part === '..';
    })) throw new Error('坚果云同步目录格式无效');
    return folder;
  }

  function validateWebDavUrl(value) {
    let parsed;
    try { parsed = new URL(String(value || '')); } catch (error) { throw new Error('坚果云 WebDAV 地址无效'); }
    const localHttp = parsed.protocol === 'http:' && /^(localhost|127\.0\.0\.1|\[::1\])$/i.test(parsed.hostname);
    if (parsed.protocol !== 'https:' && !localHttp) throw new Error('坚果云 WebDAV 必须使用 HTTPS');
    return parsed.href;
  }

  async function ensureWebDavFolder(baseUrl, folder, headers) {
    let current = String(baseUrl || '').replace(/\/+$/, '');
    let finalStatus = 0;
    for (const part of folder.split('/')) {
      current = joinUrl(current, part);
      const response = await request(current, { method: 'MKCOL', headers: headers });
      throwIfWebDavRateLimited(response);
      finalStatus = response.status;
      if (!response.ok && response.status !== 405) {
        throw new Error('无法在坚果云创建“' + folder + '”目录（' + response.status + '）');
      }
    }
    return finalStatus;
  }

  function deriveConfigKey(password, salt) {
    return new Promise(function (resolve, reject) {
      crypto.scrypt(password, salt, 32, function (error, key) { if (error) reject(error); else resolve(key); });
    });
  }

  const { encryptSyncedConfig, decryptSyncedConfig, syncedConfigPayload, syncedConfigContent, applySyncedConfig } = require('./integrations/portable-settings.js').create({
    DEFAULT_TRANSLATOR, translators, encrypt, decrypt, storedShape, storedAgentProviders, agentMirror,
    writeRawConfig, deriveConfigKey
  });
  function responseEtag(response) {
    if (!response || !response.headers) return '';
    try {
      if (typeof response.headers.get === 'function') return String(response.headers.get('etag') || response.headers.get('ETag') || '').trim();
    } catch (error) {}
    return String(response.headers.etag || response.headers.ETag || '').trim();
  }

  class RemoteChangedError extends Error {
    constructor(message, url) {
      super(message || '云端文件在同步期间发生变化，请重新读取后重试');
      this.name = 'RemoteChangedError';
      this.code = 'REMOTE_CHANGED';
      this.url = url || '';
    }
  }

  /* 坚果云限流的真实形态：HTTP 503 + 正文「Too Many Requests」(BlockedTemporarily)，
   * 官方从不用 429 表达 30 分钟窗口限流（免费版 600 次、专业版 1500 次）。
   * 只认 429 会把限流误报成「坚果云读取失败（503）」这类无法行动的死错。 */
  const NUTSTORE_RATE_LIMIT_BODY = /too\s*many\s*requests|blocked\s*temporarily/i;

  class WebDavRateLimitError extends Error {
    constructor(response, statusHint) {
      const retryAfter = response && response.headers && response.headers.get
        ? String(response.headers.get('retry-after') || '').trim() : '';
      const status = Number(statusHint) || (response && response.status) || 503;
      super('坚果云 WebDAV 已触发访问频率限制（HTTP ' + status + ' Too Many Requests）：' +
        '坚果云按 30 分钟窗口限流（免费版 600 次、专业版 1500 次，多设备/多应用共享额度），' +
        '请等待窗口恢复后重试' + (retryAfter ? '（服务器建议等待 ' + retryAfter + ' 秒）' : '（约 30 分钟）'));
      this.name = 'WebDavRateLimitError';
      this.code = 'WEBDAV_RATE_LIMITED';
      this.status = status;
      this.retryAfter = retryAfter;
    }
  }

  function throwIfWebDavRateLimited(response) {
    if (response && response.status === 429) throw new WebDavRateLimitError(response, 429);
  }

  async function conditionalPut(url, body, headers, etag, options) {
    const settings = options || {};
    const putHeaders = Object.assign({ 'Content-Type': settings.contentType || 'application/octet-stream' }, headers || {});
    if (etag) putHeaders['If-Match'] = etag;
    else if (settings.createOnly) putHeaders['If-None-Match'] = '*';
    const response = await request(url, { method: 'PUT', headers: putHeaders, body: body });
    throwIfWebDavRateLimited(response);
    if (response.status === 412 || (response.status === 409 && settings.conditional)) {
      throw new RemoteChangedError('云端文件已被其他设备修改，请重新生成同步计划', url);
    }
    if (!response.ok) throw new Error((settings.label || '坚果云写入') + '失败（' + response.status + '）');
    return response;
  }

  function portableConfigView(value) {
    if (!value || typeof value !== 'object') return null;
    return {
      version: Number(value.version) || 1,
      updatedAt: Number(value.updatedAt) || 0,
      translatorProvider: translators[value.translatorProvider] ? value.translatorProvider : DEFAULT_TRANSLATOR,
      translatorModel: String(value.translatorModel || ''),
      translatorTarget: value.translatorTarget === 'en' ? 'en' : 'zh',
      hasTranslatorApiKey: !!String(value.translatorApiKey || ''),
      hasScigreatApiKey: !!String(value.scigreatApiKey || ''),
      hasEasyscholarApiKey: !!String(value.easyscholarApiKey || ''),
      rankProvider: value.rankProvider === 'easyscholar' ? 'easyscholar' : 'scigreat',
      zoteroWebDavFolder: String(value.zoteroWebDavFolder || 'zotero'),
      renameTemplate: String(value.renameTemplate || ''),
      proxyPrefix: String(value.proxyPrefix || ''),
      trashRetentionDays: value.trashRetentionDays == null ? null : Number(value.trashRetentionDays),
      autoWriteBack: value.autoWriteBack == null ? null : value.autoWriteBack === true
    };
  }

  async function readRemoteConfig(folderUrl, headers, password, options) {
    const settings = options || {};
    const configFolderUrl = joinUrl(folderUrl, 'config');
    const configFileUrl = joinUrl(configFolderUrl, 'litboard-config.enc');
    const response = await request(configFileUrl, { method: 'GET', headers: headers });
    const result = { exists: false, etag: responseEtag(response), status: response.status, value: null, locked: false,
      folderUrl: configFolderUrl, fileUrl: configFileUrl };
    if (response.status === 404) return result;
    if (response.status === 409) {
      result.pathConflict = true;
      return result;
    }
    if (!response.ok) {
      throw new Error(response.status === 503
        ? '坚果云配置读取失败（503）：服务暂时不可用（维护或访问受限），请稍后重试'
        : '坚果云配置读取失败（' + response.status + '）');
    }
    result.exists = true;
    const text = await response.text();
    if (!password) {
      result.locked = true;
      return result;
    }
    result.value = await decryptSyncedConfig(text, password);
    if (!settings.publicOnly) result.rawText = text;
    return result;
  }

  async function syncEncryptedConfig(folderUrl, headers, rawConfig, options) {
    const settings = options || {};
    const password = settings.passwordOverride || decrypt(rawConfig.nutstorePassword);
    if (!password) return rawConfig;
    const configFolderUrl = joinUrl(folderUrl, 'config');
    const configFileUrl = joinUrl(configFolderUrl, 'litboard-config.enc');
    let current = rawConfig;
    let remote = null;
    let remoteEtag = '';
    let remoteText = '';
    let remoteApplied = false;
    const response = await request(configFileUrl, { method: 'GET', headers: headers });
    remoteEtag = responseEtag(response);
    if (response.status === 404 || response.status === 409) {
      if (settings.readOnly) return current;
      const mkcol = await request(configFolderUrl, { method: 'MKCOL', headers: headers });
      if (!mkcol.ok && mkcol.status !== 405) throw new Error('无法在坚果云创建 config 目录（' + mkcol.status + '）');
      if (response.status === 409 && mkcol.status === 405) throw new Error('坚果云 config 路径冲突，请确认同步目录下的 config 是文件夹');
    } else if (!response.ok) {
      throw new Error('坚果云配置读取失败（' + response.status + '）');
    } else {
      remoteText = await response.text();
      remote = await decryptSyncedConfig(remoteText, password);
      if (Number(remote.updatedAt) > Number(current.configUpdatedAt || 0)) {
        current = await applySyncedConfig(current, remote, settings);
        remoteApplied = true;
      }
    }
    if (settings.readOnly) return current;
    // 远端版本更新并已落盘时，后续写入必须以合并后的 raw 为准，
    // 不能再用本机同步开始时的旧 settings 把远端值写回去。
    const local = syncedConfigPayload(current, remoteApplied ? current : settings.portableSettings);
    const shouldWrite = !remote || Number(local.updatedAt) > Number(remote.updatedAt || 0) ||
      (Number(local.updatedAt) === Number(remote.updatedAt || 0) && syncedConfigContent(local) !== syncedConfigContent(remote));
    if (shouldWrite) {
      if (remote && !remoteEtag) {
        const latest = await request(configFileUrl, { method: 'GET', headers: headers });
        if (!latest.ok) throw new Error('坚果云配置复核失败（' + latest.status + '）');
        const latestText = await latest.text();
        if (latestText !== remoteText) throw new RemoteChangedError('云端配置已被其他设备修改，请重新同步', configFileUrl);
      }
      const encrypted = await encryptSyncedConfig(local, password, settings.envelopeVersion);
      await conditionalPut(configFileUrl, encrypted, headers, remoteEtag, {
        contentType: 'application/json; charset=utf-8', label: '坚果云配置写入', conditional: !!remoteEtag || !!settings.requireEtag,
        createOnly: !remote
      });
    }
    return current;
  }

  const { translateText, testTranslationConnection } = require('./integrations/translation.js').create({
    request, DEFAULT_TRANSLATOR, translators, FREE_PROVIDER_LABELS, decrypt, loadRawConfig
  });

  const { getScigreatRank, testScigreatConnection, resolveRankProvider, getJournalRank,
    testJournalRankConnection } = require('./integrations/journal.js').create({
    request, decrypt, loadRawConfig
  });

  const pendingSyncPlans = new Map();
  // 待确认计划持有整库快照 + 解密远端配置 + WebDAV auth headers；用户关掉对照弹窗
  // 不应用时永不清理会常驻内存。按 TTL + 条数上限（FIFO，Map 保持插入序）淘汰；
  // 过期的计划在 apply 时走既有「计划不存在或已过期」错误路径。
  const PENDING_PLAN_TTL_MS = 30 * 60 * 1000;
  const PENDING_PLAN_MAX = 8;
  const pendingPlanExpired = plan => Number(plan && plan.createdAt) > 0 && Date.now() - plan.createdAt > PENDING_PLAN_TTL_MS;
  const sweepPendingSyncPlans = () => {
    for (const entry of pendingSyncPlans) if (pendingPlanExpired(entry[1])) pendingSyncPlans.delete(entry[0]);
    while (pendingSyncPlans.size > PENDING_PLAN_MAX) pendingSyncPlans.delete(pendingSyncPlans.keys().next().value);
  };
  const SYNC_BASE_FILE = path.join(options.baseDir, 'sync-base.json');
  const SYNC_HISTORY_DIR = path.join(options.baseDir, 'sync-history');
  /** 对照弹窗里「本机为空疑似重置」总体决议的键（渲染层同名常量保持一致） */
  const LOCAL_EMPTY_RESET_KEY = 'plan:local-empty-reset';
  const COLLECTION_RESET_KEY = 'plan:collection-reset';
  /** 「合并会大批移除云端词条」与「云端无库将首次上传」两个强制确认项的键 */
  const MASS_DROP_RESET_KEY = 'plan:mass-drop-reset';
  const FIRST_UPLOAD_KEY = 'plan:first-upload';

  /** 一次同步会话的全部状态：附件台账（含限流 pacing 持久化）、本会话已核实
   *  的云端对象名集合、云端备份链的会话级去重。nutstoreSyncOnce 与
   *  applyNutstoreSyncPlan 各建一个，贯穿库写入与附件同步。 */
  async function createSyncSession(remoteOptions) {
    const ledger = await loadAssetLedger(remoteOptions);
    const session = {
      ledger: ledger,
      verifiedNames: new Set(),
      backupsDone: new Set(),
      madeBackupDirs: new Set(),
      pacer: null
    };
    if (options.pacing) {
      const inject = typeof options.pacing === 'object' ? options.pacing : {};
      session.pacer = createRequestPacer(Object.assign({
        profile: remoteOptions.pacing,
        loadState: async function () { return ledger.pacing; },
        saveState: async function (value) {
          ledger.pacing = value;
          try { await saveAssetLedger(ledger); } catch (error) {}
        }
      }, inject));
    }
    return session;
  }

  /** 限流暂停 → 软结果：不当作同步失败抛给渲染层，而是带上恢复时刻与说明，
   *  由渲染层展示状态并调度自动续传。 */
  function pausedSyncResult(error, workspace) {
    const retryAfter = Number(error && error.retryAfter) || 0;
    const resumeAt = Number(error && error.resumeAt) ||
      Date.now() + (retryAfter > 0 ? retryAfter * 1000 : 30 * 60 * 1000);
    return { paused: true, resumeAt: resumeAt, message: error && error.message || '同步已因限流暂停',
      workspace: workspace || null, uploaded: false };
  }

  /** 同步进度上报（渲染层经 integrations:sync-progress 接收） */
  function emitSyncProgress(payload) {
    try { notifyProgress('integrations:sync-progress', payload); } catch (error) {}
  }

  /** 登记集合的资产同步跳过集：papers:<id> / notes:<id> */
  function pinSkipSet(pins) {
    const skip = new Set();
    Object.keys(pins || {}).forEach(function (key) { if (pins[key]) skip.add(key); });
    return skip;
  }

  function remoteAssetNames(workspace) {
    const names = new Set();
    const add = function (asset) {
      const name = safeCloudName(asset && asset.cloudName);
      if (name) names.add(name);
    };
    (workspace && workspace.papers || []).forEach(function (paper) {
      (paper && paper.attachments || []).forEach(add);
      (paper && paper.pdfAnnotations || []).forEach(function (annotation) {
        if (annotation && annotation.type === 'snapshot') add(annotation);
      });
    });
    (workspace && workspace.notes || []).forEach(function (note) {
      (note && note.assets || []).forEach(add);
    });
    return names;
  }

  function comparableAssets(entity, collection) {
    if (!entity) return null;
    if (collection === 'papers') return {
      attachments: Array.isArray(entity.attachments) ? entity.attachments : [],
      snapshots: (Array.isArray(entity.pdfAnnotations) ? entity.pdfAnnotations : []).filter(function (item) {
        return item && item.type === 'snapshot';
      })
    };
    if (collection === 'notes') return Array.isArray(entity.assets) ? entity.assets : [];
    return null;
  }

  function sameAssetMetadata(left, right) {
    return JSON.stringify(left) === JSON.stringify(right);
  }

  function scopedAssetWorkspace(workspace, scope) {
    if (!scope) return workspace;
    return {
      papers: (workspace && workspace.papers || []).filter(function (paper) {
        return paper && scope.has('papers:' + paper.id);
      }),
      notes: (workspace && workspace.notes || []).filter(function (note) {
        return note && scope.has('notes:' + note.id);
      })
    };
  }

  async function hasLocalAssetDrift(paper) {
    for (const asset of Array.isArray(paper.attachments) ? paper.attachments : []) {
      if (!asset) continue;
      if (asset.kind === 'snapshot') return true;
      const localPath = String(asset.path || '');
      if (!localPath) continue;
      try {
        const stat = await fs.stat(localPath);
        if (!stat.isFile() || !assetSignatureUnchanged(asset,
          assetLocalSignature(stat, asset.cloudHash), safeCloudName(asset.cloudName), null, stat.size)) return true;
      } catch (error) { return true; }
    }
    for (const asset of Array.isArray(paper.pdfAnnotations) ? paper.pdfAnnotations : []) {
      if (!asset || asset.type !== 'snapshot' || !asset.imagePath) continue;
      try {
        const stat = await fs.stat(asset.imagePath);
        if (!stat.isFile() || !assetSignatureUnchanged(asset,
          assetLocalSignature(stat, asset.cloudHash), safeCloudName(asset.cloudName), null, stat.size)) return true;
      } catch (error) { return true; }
    }
    return false;
  }

  async function buildAssetSyncScope(corePlan, workspace) {
    if (!corePlan || !corePlan.baseProvided || corePlan.mode === 'restore') return null;
    const scope = new Set();
    for (const entry of corePlan.entities || []) {
      const collection = entry && entry.collection;
      if (collection !== 'papers' && collection !== 'notes') continue;
      const list = Array.isArray(workspace && workspace[collection]) ? workspace[collection] : [];
      const entity = list.find(function (item) { return item && String(item.id) === String(entry.id); });
      if (!entity || entity.deletedAt) continue;
      const assets = comparableAssets(entity, collection);
      const hasAssets = collection === 'papers'
        ? assets.attachments.length + assets.snapshots.length > 0
        : assets.length > 0;
      if (!hasAssets) continue;
      const key = collection + ':' + entry.id;
      const localAssets = comparableAssets(entry.cloudLocal, collection);
      const remoteAssets = comparableAssets(entry.cloudRemote, collection);
      if (!sameAssetMetadata(localAssets, remoteAssets) ||
          collection === 'notes' || await hasLocalAssetDrift(entity)) scope.add(key);
    }
    return scope;
  }

  const { xmlText, PROPFIND_BODY, listRemoteAssetNames, listRemoteAssetEtags, resolveRemoteAssetNames } = require('./integrations/webdav-listing.js').create({
    isPaced: () => !!activePacer, request, spaceReaderListing, joinUrl, throwIfWebDavRateLimited,
    remoteAssetNames, safeCloudName
  });

  function cloneJson(value) {
    if (value == null) return value;
    return JSON.parse(JSON.stringify(value));
  }

  function inputConfig(input) {
    const value = input && typeof input === 'object' ? input : {};
    const nested = value.config && typeof value.config === 'object' ? value.config : {};
    return Object.assign({}, nested, value);
  }

  async function resolveNutstoreOptions(input) {
    const supplied = inputConfig(input);
    const raw = await loadRawConfig();
    const url = validateWebDavUrl(String(supplied.nutstoreUrl != null ? supplied.nutstoreUrl : raw.nutstoreUrl || 'https://dav.jianguoyun.com/dav/').trim());
    const folderName = normalizeWebDavFolder(supplied.nutstoreFolder != null ? supplied.nutstoreFolder : raw.nutstoreFolder, 'LitBoard');
    const user = String(supplied.nutstoreUser != null ? supplied.nutstoreUser : raw.nutstoreUser || '').trim();
    const password = supplied.nutstorePassword ? String(supplied.nutstorePassword) : decrypt(raw.nutstorePassword);
    if (!user || !password) throw new Error('请先配置坚果云账号和应用密码');
    const folderUrl = joinUrl(url, folderName);
    return {
      raw: raw,
      url: url,
      folderName: folderName,
      user: user,
      password: password,
      configPassword: password,
      headers: { Authorization: basicAuth(user, password) },
      folderUrl: folderUrl,
      fileUrl: joinUrl(folderUrl, 'litboard-library.json'),
      attachmentsUrl: joinUrl(folderUrl, 'attachments'),
      pacing: (function (v) { return v === 'pro' || v === 'unlimited' ? v : 'free'; })(supplied.nutstorePacing != null ? supplied.nutstorePacing : raw.nutstorePacing)
    };
  }

  const { readRemoteLibrary, writeCloudLibrary } = require('./integrations/cloud-library.js').create({
    throwIfSyncCancelled, request, joinUrl, responseEtag, RemoteChangedError, throwIfWebDavRateLimited,
    conditionalPut, SYNC_HISTORY_DIR, xmlText, PROPFIND_BODY, hashWorkspace
  });

  async function hashBuffer(buffer) {
    return crypto.createHash('sha256').update(buffer).digest('hex');
  }

  function safeCloudName(value) {
    const name = String(value || '').replace(/\\/g, '/').replace(/^\/+/, '');
    if (!name || name.length > 200 || /[?#\u0000-\u001f]/.test(name)) return '';
    const parts = name.split('/');
    if (parts.some(function (part) { return !part || part === '.' || part === '..'; })) return '';
    return name;
  }

  function assetExtension(fileName, fallback) {
    const ext = path.extname(String(fileName || '')).toLowerCase();
    return /^[.][a-z0-9]{1,12}$/.test(ext) ? ext : fallback;
  }

  function assetTarget(paper, asset, snapshot) {
    const paperId = String(paper && paper.id || 'paper').replace(/[^A-Za-z0-9_-]/g, '_');
    const assetId = String(asset && (asset.id || asset.cloudName) || 'asset').replace(/[^A-Za-z0-9_-]/g, '_');
    const ext = assetExtension(asset && (asset.fileName || asset.cloudName), snapshot ? '.png' : '.pdf');
    return path.join(itemAttachmentDir(options.baseDir, paperId),
      snapshot ? 'snapshot.' + assetId + ext : assetId + ext);
  }

  async function ensureAssetFolders(attachmentsUrl, cloudName, headers, made) {
    if (!made[attachmentsUrl]) {
      const rootResponse = await request(attachmentsUrl, { method: 'MKCOL', headers: headers });
      throwIfWebDavRateLimited(rootResponse);
      if (!rootResponse.ok && rootResponse.status !== 405) {
        throw new Error('无法在坚果云创建附件根目录（' + rootResponse.status + '）');
      }
      made[attachmentsUrl] = true;
    }
    const parts = String(cloudName || '').split('/');
    parts.pop();
    let current = attachmentsUrl;
    for (const part of parts) {
      current = joinUrl(current, part);
      if (made[current]) continue;
      const response = await request(current, { method: 'MKCOL', headers: headers });
      throwIfWebDavRateLimited(response);
      if (!response.ok && response.status !== 405) throw new Error('无法在坚果云创建附件目录（' + response.status + '）');
      made[current] = true;
    }
  }

  function assetError(message, item, cause) {
    const error = new Error(message);
    error.item = item;
    if (cause) error.cause = cause;
    return error;
  }

  class AssetSyncError extends Error {
    constructor(failures) {
      super('附件同步失败：' + failures.map(function (item) { return item.message; }).join('；'));
      this.name = 'AssetSyncError';
      this.code = 'ASSET_SYNC_FAILED';
      this.failures = failures;
    }
  }

  async function downloadAsset(url, target, expectedHash, expectedSize, headers, item) {
    const response = await request(url, { method: 'GET', headers: headers });
    throwIfWebDavRateLimited(response);
    if (!response.ok) throw assetError('附件下载失败（' + response.status + '）', item);
    const body = Buffer.from(await response.arrayBuffer());
    const actualHash = await hashBuffer(body);
    const actualSize = body.length;
    if (expectedHash && actualHash !== expectedHash) {
      throw assetError('附件校验失败（SHA-256 不匹配）', item);
    }
    if (expectedSize != null && actualSize !== Number(expectedSize)) {
      throw assetError('附件校验失败（文件大小不匹配）', item);
    }
    await fs.mkdir(path.dirname(target), { recursive: true });
    const part = target + '.part-' + process.pid + '-' + Date.now() + '-' + Math.random().toString(16).slice(2);
    const previous = target + '.previous-' + process.pid + '-' + Date.now() + '-' + Math.random().toString(16).slice(2);
    let previousMoved = false;
    let targetInstalled = false;
    try {
      await fs.writeFile(part, body, { flag: 'wx' });
      // On Windows rename cannot replace an existing file.  Move the old
      // target aside first so a failed install can put it back.
      try { await fs.rename(target, previous); previousMoved = true; } catch (error) {
        if (!error || error.code !== 'ENOENT') throw error;
      }
      await fs.rename(part, target);
      targetInstalled = true;
      if (previousMoved) await fs.rm(previous, { force: true });
    } catch (error) {
      await fs.rm(part, { force: true }).catch(function () {});
      if (!targetInstalled && previousMoved) {
        try { await fs.rename(previous, target); } catch (rollbackError) {
          error.rollbackError = String(rollbackError && rollbackError.message || rollbackError);
        }
      } else {
        await fs.rm(previous, { force: true }).catch(function () {});
      }
      throw assetError('附件落盘失败', item, error);
    }
    return { hash: actualHash, size: actualSize };
  }

  /** 附件同步会把 cloudName/cloudHash/cloudSize 等元数据**原地写回**工作区对象；
   *  该对象（以及与它共享实体引用的 cloudWorkspace 形态——applyPinsToWorkspace
   *  在无 pins 时直接返回原引用）此前若进过 hashWorkspace 的引用缓存，哈希已
   *  过期。凡从本函数返回（含抛错）一律整体失效哈希缓存，finalWrite 的内容
   *  比对必须基于当前内容而非变更前。 */
  async function syncWorkspaceAssets(workspace, remoteOptions, settings) {
    try {
      return await runSyncWorkspaceAssets(workspace, remoteOptions, settings);
    } finally {
      workspaceHashCache.clear();
    }
  }

  async function runSyncWorkspaceAssets(workspace, remoteOptions, settings) {
    const config = settings || {};
    const failures = [];
    const made = {};
    const downloadDir = path.join(options.baseDir, 'synced-attachments');
    const knownRemoteAssets = config.remoteAssets instanceof Set ? config.remoteAssets : null;
    // 本会话「上传成功 / 下载核实 / 签名免读核实」的云端对象名：写云端库 JSON 时
    // 只有这些（或真实清单确认存在）的附件元数据才允许保留（sanitizeCloudAssets）。
    const verifiedNames = config.verifiedNames instanceof Set ? config.verifiedNames : new Set();
    const missingRemotely = function (cloudName) {
      return !!knownRemoteAssets && !cloudNameInSet(knownRemoteAssets, cloudName);
    };
    await fs.mkdir(downloadDir, { recursive: true });
    // 附件上传台账：记住哪些云端对象已成功 PUT 过，同步中断后下一轮续传。
    // 会话已带台账（限流 pacing 状态也在里面）时直接复用，避免重复读盘。
    const assetLedger = config.ledger || await loadAssetLedger(remoteOptions);
    const noteLedger = async function (cloudName, hash, size) {
      recordAssetLedger(assetLedger, cloudName, hash, size);
      try { await saveAssetLedger(assetLedger); } catch (error) {}
    };
    let uploaded = 0, downloaded = 0, verified = 0;
    let pendingUpload = 0, missingOnCloud = 0;
    // body/hash 由调用方传入（processAsset 已读过并算过哈希），避免大附件双倍读盘
    const uploadAsset = async function (asset, body, actualHash, cloudName, item) {
      try {
        await ensureAssetFolders(remoteOptions.attachmentsUrl, cloudName, remoteOptions.headers, made);
        const response = await request(joinUrl(remoteOptions.attachmentsUrl, cloudName), {
          method: 'PUT', headers: Object.assign({ 'Content-Type': item.snapshot ? 'image/png' : 'application/octet-stream' }, remoteOptions.headers), body: body
        });
        throwIfWebDavRateLimited(response);
        if (!response.ok) throw new Error('HTTP ' + response.status);
      } catch (error) {
        if (error && (error.code === 'WEBDAV_RATE_LIMITED' || error.code === 'SYNC_CANCELLED' || error.code === 'SYNC_RATE_PAUSED')) throw error;
        throw assetError('附件上传失败：' + (error && error.message || error), item, error);
      }
      // 对象先行不变式：PUT 返回 2xx 之后才把 cloudName/hash/size 写进词条。
      // 失败时云端库 JSON 不留下任何「已上传」的假元数据（旧实现先写名字，
      // 失败后悬空，其他设备只能 404）。
      asset.cloudName = cloudName;
      asset.cloudHash = actualHash;
      asset.cloudSize = body.length;
      verifiedNames.add(cloudName);
      await noteLedger(cloudName, actualHash, body.length);
      uploaded++;
      return { hash: actualHash, size: body.length };
    };
    const processAsset = async function (paper, asset, isSnapshot, primaryId) {
      const item = { paperId: paper.id, id: asset.id, snapshot: !!isSnapshot, message: '' };
      let localPath = isSnapshot ? String(asset.imagePath || '') : String(asset.path || '');
      let cloudName = safeCloudName(asset.cloudName);
      if (localPath) {
        try {
          const stat = await fs.stat(localPath);
          if (!stat.isFile()) throw new Error('不是文件');
          // 稳态快捷路径：cloudName 已定且 cloudHash+size+mtime 与上次核对一致 → 免读盘重哈希
          if (!isSnapshot && cloudName &&
              assetSignatureUnchanged(asset, assetLocalSignature(stat, asset.cloudHash), cloudName, knownRemoteAssets, stat.size)) {
            verifiedNames.add(cloudName);
            verified++;
            return;
          }
          const body = await fs.readFile(localPath);
          const actualHash = await hashBuffer(body);
          cloudName = cloudName || (isSnapshot ? 'snapshots/' + paper.id + '/' + asset.id + '.png' :
            (asset.id === primaryId ? paper.id + '.pdf' : paper.id + '/' + asset.id + assetExtension(asset.fileName, '.pdf')));
          if (!cloudName) throw new Error('云端文件名无效');
          const expectedHash = String(asset.cloudHash || '').toLowerCase();
          const expectedSize = asset.cloudSize == null ? null : Number(asset.cloudSize);
          if ((missingRemotely(cloudName) || !expectedHash || expectedHash !== actualHash || expectedSize != null && expectedSize !== body.length) &&
              !assetLedgerProof(assetLedger, cloudName, actualHash, body.length, knownRemoteAssets)) {
            await uploadAsset(asset, body, actualHash, cloudName, item);
          } else {
            asset.cloudName = cloudName;
            asset.cloudHash = actualHash;
            asset.cloudSize = body.length;
            verifiedNames.add(cloudName);
            verified++;
          }
          if (!isSnapshot) asset.syncSignature = assetLocalSignature(stat, asset.cloudHash);
          return;
        } catch (error) {
          if (error && (error.code === 'WEBDAV_RATE_LIMITED' || error.code === 'SYNC_CANCELLED' || error.code === 'SYNC_RATE_PAUSED')) throw error;
          if (error && error.item) {
            failures.push(error);
            pendingUpload++;
            return;
          }
          // A stale local path is equivalent to a missing local file; if a
          // cloudName exists we can still restore it below.
          if (!cloudName && !asset.cloudName) {
            // 本机独有但已失效的外部路径没有远端对象可恢复；保留元数据，
            // 不把它误报成远端恢复失败。只对明确存在 cloudName 的对象严格失败。
            return;
          }
        }
      }
      cloudName = cloudName || safeCloudName(asset.cloudName);
      if (!cloudName) {
        // 本机没有文件、云端也没有登记：源设备的上传还没成功过，计入「云端缺失」
        // 报告而不是静默跳过——这正是「词条在、PDF 不在」假象的可见化。
        missingOnCloud++;
        return;
      }
      asset.cloudName = cloudName;
      const target = assetTarget(paper, asset, isSnapshot);
      const expectedHash = String(asset.cloudHash || '').toLowerCase();
      const expectedSize = asset.cloudSize == null ? null : Number(asset.cloudSize);
      try {
        const stat = await fs.stat(target);
        if (!stat.isFile()) throw new Error('不是文件');
        const body = await fs.readFile(target);
        const actualHash = await hashBuffer(body);
        if (!expectedHash || actualHash !== expectedHash || expectedSize != null && body.length !== expectedSize) {
          throw new Error('本地缓存完整性不匹配');
        }
        if (isSnapshot) asset.imagePath = target;
        else { asset.path = target; asset.syncSignature = assetLocalSignature(stat, asset.cloudHash); }
        if (!asset.fileName && !isSnapshot) asset.fileName = path.posix.basename(cloudName);
        verifiedNames.add(cloudName);
        verified++;
        return;
      } catch (error) {
        // Download below.  A missing hash is intentionally not trusted: old
        // v3 records are verified by downloading once and receive metadata.
      }
      try {
        const result = await downloadAsset(joinUrl(remoteOptions.attachmentsUrl, cloudName), target, expectedHash, expectedSize,
          remoteOptions.headers, item);
        if (isSnapshot) asset.imagePath = target;
        else {
          asset.path = target;
          // 记真实 stat 签名（而非下载时刻），下一轮同步即可凭签名免读盘
          try {
            const downloaded = await fs.stat(target);
            asset.syncSignature = assetLocalSignature(downloaded, result.hash);
          } catch (error) {
            asset.syncSignature = assetLocalSignature({ size: result.size, mtimeMs: Date.now() }, result.hash);
          }
        }
        asset.cloudHash = result.hash;
        asset.cloudSize = result.size;
        verifiedNames.add(cloudName);
        await noteLedger(cloudName, result.hash, result.size);
        if (!asset.fileName && !isSnapshot) asset.fileName = path.posix.basename(cloudName);
        downloaded++;
      } catch (error) {
        if (error && (error.code === 'WEBDAV_RATE_LIMITED' || error.code === 'SYNC_CANCELLED' || error.code === 'SYNC_RATE_PAUSED')) throw error;
        failures.push(error && error.item ? error : assetError(error.message || '附件下载失败', item, error));
        missingOnCloud++;
      }
    };
    /** 递归枚举目录文件（同步资产用）：[{rel, abs, size, mtimeMs}]，超限额抛错 */
    async function walkDirFiles(dir) {
      const MAX_FILES = 2000, MAX_BYTES = 500 * 1024 * 1024;
      const out = [];
      let totalBytes = 0;
      async function walk(current, prefix) {
        const entries = await fs.readdir(current, { withFileTypes: true });
        for (const entry of entries) {
          const abs = path.join(current, entry.name);
          const rel = prefix ? prefix + '/' + entry.name : entry.name;
          if (entry.isDirectory()) { await walk(abs, rel); continue; }
          if (!entry.isFile()) continue;
          const stat = await fs.stat(abs);
          totalBytes += stat.size;
          out.push({ rel: rel, abs: abs, size: stat.size, mtimeMs: stat.mtimeMs });
          if (out.length > MAX_FILES || totalBytes > MAX_BYTES) throw new Error('快照目录过大');
        }
      }
      await walk(dir, '');
      return out;
    }

    function dirSignature(files) {
      const listing = files.map(function (f) { return f.rel + ':' + f.size + ':' + Math.trunc(f.mtimeMs); }).sort().join('\n');
      return crypto.createHash('sha256').update(listing).digest('hex');
    }

    async function uploadBuffer(asset, body, cloudName, item) {
      const actualHash = await hashBuffer(body);
      try {
        await ensureAssetFolders(remoteOptions.attachmentsUrl, cloudName, remoteOptions.headers, made);
        const response = await request(joinUrl(remoteOptions.attachmentsUrl, cloudName), {
          method: 'PUT', headers: Object.assign({ 'Content-Type': 'application/octet-stream' }, remoteOptions.headers), body: body
        });
        throwIfWebDavRateLimited(response);
        if (!response.ok) throw new Error('HTTP ' + response.status);
      } catch (error) {
        if (error && (error.code === 'WEBDAV_RATE_LIMITED' || error.code === 'SYNC_CANCELLED' || error.code === 'SYNC_RATE_PAUSED')) throw error;
        throw assetError('附件上传失败：' + (error && error.message || error), item, error);
      }
      // 对象先行：PUT 2xx 之后才写 cloudName/hash/size（与 uploadAsset 同款不变式）
      asset.cloudName = cloudName;
      asset.cloudHash = actualHash;
      asset.cloudSize = body.length;
      verifiedNames.add(cloudName);
      await noteLedger(cloudName, actualHash, body.length);
      uploaded++;
    }

    /** 快照目录（attachment.kind='snapshot'，path=目录）：整树打成确定性 stored-ZIP 上传/下载 */
    async function processSnapshotDir(paper, asset) {
      const item = { paperId: paper.id, id: asset.id, snapshot: true, message: '' };
      const localDir = String(asset.path || '');
      let cloudName = safeCloudName(asset.cloudName) || (paper.id + '/' + asset.id + '.zip');
      if (localDir) {
        try {
          const stat = await fs.stat(localDir);
          if (!stat.isDirectory()) throw new Error('不是目录');
          const files = await walkDirFiles(localDir);
          const listingSig = dirSignature(files);
          // 清单（路径+大小+mtime）+ 记录时 cloudHash 与上次核对一致 → 免重读全部文件重新打 ZIP 哈希
          if (assetSignatureUnchanged(asset, listingSig + ':' + String(asset.cloudHash || '').toLowerCase(), cloudName, knownRemoteAssets, null)) {
            verifiedNames.add(cloudName);
            verified++;
            return;
          }
          // 独立文件读，8 路并发读入（zip 本就要持有全部缓冲，峰值内存不变，只重叠 I/O 等待）
          const entries = new Array(files.length);
          let readCursor = 0;
          const readWorker = async function () {
            while (readCursor < files.length) {
              const i = readCursor++;
              entries[i] = { name: files[i].rel, data: await fs.readFile(files[i].abs) };
            }
          };
          await Promise.all([readWorker(), readWorker(), readWorker(), readWorker(),
            readWorker(), readWorker(), readWorker(), readWorker()]);
          const zip = await zipStoreEntries(entries);
          const actualHash = await hashBuffer(zip);
          if ((missingRemotely(cloudName) || String(asset.cloudHash || '').toLowerCase() !== actualHash ||
              (asset.cloudSize != null && Number(asset.cloudSize) !== zip.length)) &&
              !assetLedgerProof(assetLedger, cloudName, actualHash, zip.length, knownRemoteAssets)) {
            await uploadBuffer(asset, zip, cloudName, item);
          } else {
            asset.cloudName = cloudName;
            asset.cloudHash = actualHash;
            asset.cloudSize = zip.length;
            verifiedNames.add(cloudName);
            verified++;
          }
          asset.syncSignature = listingSig + ':' + String(asset.cloudHash || '').toLowerCase();
          return;
        } catch (error) {
          if (error && (error.code === 'WEBDAV_RATE_LIMITED' || error.code === 'SYNC_CANCELLED' || error.code === 'SYNC_RATE_PAUSED')) throw error;
          if (error && error.item) {
            failures.push(error);
            pendingUpload++;
            return;
          }
          if (!asset.cloudName) return; // 本机路径失效且无云端对象：保留元数据不误报
        }
      }
      cloudName = cloudName || safeCloudName(asset.cloudName);
      if (!cloudName) return;
      asset.cloudName = cloudName;
      const paperId = String(paper.id || 'paper').replace(/[^A-Za-z0-9_-]/g, '_');
      const assetId = String(asset.id || 'asset').replace(/[^A-Za-z0-9_-]/g, '_');
      const targetDir = path.join(itemAttachmentDir(options.baseDir, paperId), assetId + '.snapshot');
      try {
        const stat = await fs.stat(targetDir);
        if (stat.isDirectory() && asset.cloudHash) { asset.path = targetDir; verifiedNames.add(cloudName); verified++; return; }
      } catch (error) {}
      try {
        const response = await request(joinUrl(remoteOptions.attachmentsUrl, cloudName), { method: 'GET', headers: remoteOptions.headers });
        throwIfWebDavRateLimited(response);
        if (!response.ok) throw assetError('快照下载失败（' + response.status + '）', item);
        const body = Buffer.from(await response.arrayBuffer());
        const snapshotHash = await hashBuffer(body);
        const expectedHash = String(asset.cloudHash || '').toLowerCase();
        if (expectedHash && snapshotHash !== expectedHash) throw assetError('快照校验失败（SHA-256 不匹配）', item);
        const files = await extractZipAll(body);
        const tempDir = targetDir + '.part-' + process.pid + '-' + Date.now();
        const previousDir = targetDir + '.previous-' + process.pid + '-' + Date.now();
        let previousMoved = false, installed = false;
        try {
          await fs.mkdir(tempDir, { recursive: true });
          for (const file of files) {
            const target = path.join(tempDir, file.name);
            await fs.mkdir(path.dirname(target), { recursive: true });
            await fs.writeFile(target, file.data);
          }
          try { await fs.rename(targetDir, previousDir); previousMoved = true; } catch (error) {
            if (!error || error.code !== 'ENOENT') throw error;
          }
          await fs.rename(tempDir, targetDir);
          installed = true;
          if (previousMoved) await fs.rm(previousDir, { recursive: true, force: true });
        } catch (error) {
          await fs.rm(tempDir, { recursive: true, force: true }).catch(function () {});
          if (!installed && previousMoved) {
            try { await fs.rename(previousDir, targetDir); } catch (rollbackError) {}
          } else {
            await fs.rm(previousDir, { recursive: true, force: true }).catch(function () {});
          }
          throw assetError('快照落盘失败', item, error);
        }
        asset.path = targetDir;
        asset.cloudHash = snapshotHash;
        asset.cloudSize = body.length;
        asset.syncSignature = '';
        verifiedNames.add(cloudName);
        await noteLedger(cloudName, snapshotHash, body.length);
        downloaded++;
      } catch (error) {
        if (error && (error.code === 'WEBDAV_RATE_LIMITED' || error.code === 'SYNC_CANCELLED' || error.code === 'SYNC_RATE_PAUSED')) throw error;
        failures.push(error && error.item ? error : assetError(error.message || '快照下载失败', item, error));
        missingOnCloud++;
      }
    }

    /** 笔记资产（单文件）：上传 / 校验 / 下载到 note-assets/<noteId>/<fileName>。
     *  文件名走 model.sanitizeNoteAssetFileName（云端 JSON 可能被控/损坏，落盘
     *  名必须无路径语义）+ 落盘前包含校验（必须在 noteAssetsDir 之内）双保险；
     *  seenNames 记录本 note 已占用的小写名，大小写不敏感同名追加内容哈希
     *  前缀分名（确定性后缀，跨轮稳定，避免 Windows 大小写不敏感互踩重下）。 */
    async function processNoteAsset(note, asset, noteAssetsDir, seenNames) {
      const item = { paperId: note.paperId || '', id: note.id, snapshot: false, message: '' };
      const baseName = LitModel.sanitizeNoteAssetFileName(asset.fileName);
      let safeName = baseName;
      if (seenNames) {
        if (seenNames.has(safeName.toLowerCase())) {
          safeName = baseName + '-' + String(asset.cloudHash || '').slice(0, 8);
        }
        seenNames.add(safeName.toLowerCase());
      }
      const localPath = String(asset.path || '');
      let cloudName = safeCloudName(asset.cloudName) || ('notes/' + note.id + '/' + safeName);
      if (localPath) {
        try {
          const stat = await fs.stat(localPath);
          if (!stat.isFile()) throw new Error('不是文件');
          const body = await fs.readFile(localPath);
          const actualHash = await hashBuffer(body);
          if ((missingRemotely(cloudName) || String(asset.cloudHash || '').toLowerCase() !== actualHash ||
              (asset.cloudSize != null && Number(asset.cloudSize) !== body.length)) &&
              !assetLedgerProof(assetLedger, cloudName, actualHash, body.length, knownRemoteAssets)) {
            await uploadBuffer(asset, body, cloudName, item);
          } else {
            asset.cloudName = cloudName;
            asset.cloudHash = actualHash;
            asset.cloudSize = body.length;
            verifiedNames.add(cloudName);
            verified++;
          }
          return;
        } catch (error) {
          if (error && (error.code === 'WEBDAV_RATE_LIMITED' || error.code === 'SYNC_CANCELLED' || error.code === 'SYNC_RATE_PAUSED')) throw error;
          if (error && error.item) {
            failures.push(error);
            pendingUpload++;
            return;
          }
          if (!asset.cloudName) return;
        }
      }
      cloudName = cloudName || safeCloudName(asset.cloudName);
      if (!cloudName) {
        missingOnCloud++;
        return;
      }
      asset.cloudName = cloudName;
      const target = path.join(noteAssetsDir, note.id, safeName);
      const containmentRoot = path.resolve(noteAssetsDir) + path.sep;
      if (!path.resolve(target).startsWith(containmentRoot)) {
        // 双保险：消毒后的名字理论上不可能带路径语义，仍校验落点必须留在
        // note-assets/ 内，越界一律跳过并如实上报
        failures.push(assetError('笔记资产文件名越界，已跳过：' + String(asset.fileName || ''), item, null));
        missingOnCloud++;
        return;
      }
      const expectedHash = String(asset.cloudHash || '').toLowerCase();
      const expectedSize = asset.cloudSize == null ? null : Number(asset.cloudSize);
      try {
        const body = await fs.readFile(target);
        if (expectedHash && (await hashBuffer(body)) === expectedHash &&
            (expectedSize == null || body.length === expectedSize)) {
          asset.path = target;
          verifiedNames.add(cloudName);
          verified++;
          return;
        }
      } catch (error) {}
      try {
        const result = await downloadAsset(joinUrl(remoteOptions.attachmentsUrl, cloudName), target,
          expectedHash, expectedSize, remoteOptions.headers, item);
        asset.path = target;
        asset.cloudHash = result.hash;
        asset.cloudSize = result.size;
        verifiedNames.add(cloudName);
        await noteLedger(cloudName, result.hash, result.size);
        downloaded++;
      } catch (error) {
        if (error && (error.code === 'WEBDAV_RATE_LIMITED' || error.code === 'SYNC_CANCELLED' || error.code === 'SYNC_RATE_PAUSED')) throw error;
        failures.push(error && error.item ? error : assetError(error.message || '笔记资产下载失败', item, error));
        missingOnCloud++;
      }
    }

    const papersList = Array.isArray(workspace && workspace.papers) ? workspace.papers : [];
    const notesList = Array.isArray(workspace && workspace.notes) ? workspace.notes : [];
    const skip = config.skip instanceof Set ? config.skip : null;
    const scope = config.scope instanceof Set ? config.scope : null;
    const skipped = function (kind, id) {
      const key = kind + ':' + id;
      return !!skip && skip.has(key) || !!scope && !scope.has(key);
    };
    // 进度：先数一遍待处理资产，再逐个上报 done/total
    let assetTotal = 0;
    const countPaper = function (paper) {
      if (!paper || paper.deletedAt || skipped('papers', paper.id)) return;
      assetTotal += (Array.isArray(paper.attachments) ? paper.attachments : []).length;
      assetTotal += (Array.isArray(paper.pdfAnnotations) ? paper.pdfAnnotations : []).filter(function (a) {
        return a && a.type === 'snapshot';
      }).length;
    };
    const countNote = function (note) {
      if (!note || note.deletedAt || skipped('notes', note.id)) return;
      assetTotal += (Array.isArray(note.assets) ? note.assets : []).length;
    };
    papersList.forEach(countPaper);
    notesList.forEach(countNote);
    let assetDone = 0;
    const reportAssets = config.onProgress || null;
    const progressName = function (asset) {
      return String(asset && (asset.fileName || asset.cloudName || asset.id) || '附件').slice(0, 120);
    };
    const beginAsset = function (asset) {
      if (reportAssets) reportAssets({ done: assetDone, total: assetTotal, current: progressName(asset) });
    };
    const tickAsset = function (asset) {
      assetDone++;
      if (reportAssets) reportAssets({ done: assetDone, total: assetTotal, current: progressName(asset) });
    };
    if (reportAssets) reportAssets({ done: 0, total: assetTotal });

    for (const paper of papersList) {
      throwIfSyncCancelled();
      if (paper && paper.deletedAt) continue;
      if (skipped('papers', paper.id)) continue;
      const attachments = Array.isArray(paper.attachments) ? paper.attachments : [];
      const primary = attachments.find(function (asset) { return asset.kind === 'pdf'; });
      for (const asset of attachments) {
        throwIfSyncCancelled();
        beginAsset(asset);
        if (asset && asset.kind === 'snapshot') await processSnapshotDir(paper, asset);
        else await processAsset(paper, asset, false, primary && primary.id);
        tickAsset(asset);
      }
      const annotations = Array.isArray(paper.pdfAnnotations) ? paper.pdfAnnotations : [];
      for (const annotation of annotations) {
        throwIfSyncCancelled();
        if (annotation && annotation.type === 'snapshot') {
          beginAsset(annotation);
          await processAsset(paper, annotation, true, '');
          tickAsset(annotation);
        }
      }
    }
    // 笔记资产（单文件，如导入的笔记图片）：云端名为 notes/<noteId>/<fileName>
    const noteAssetsDir = path.join(options.baseDir, 'note-assets');
    for (const note of notesList) {
      throwIfSyncCancelled();
      if (!note || note.deletedAt) continue;
      if (skipped('notes', note.id)) continue;
      const seenNames = new Set();
      for (const noteAsset of Array.isArray(note.assets) ? note.assets : []) {
        throwIfSyncCancelled();
        beginAsset(noteAsset);
        await processNoteAsset(note, noteAsset, noteAssetsDir, seenNames);
        tickAsset(noteAsset);
      }
    }
    if (!failures.length) {
      // 全部成功才裁剪：失败时保留台账条目，下一轮据此续传
      pruneAssetLedger(assetLedger, remoteAssetNames(workspace));
      try { await saveAssetLedger(assetLedger); } catch (error) {}
    }
    if (failures.length && config.strict !== false) throw new AssetSyncError(failures);
    return {
      uploaded: uploaded, downloaded: downloaded, verified: verified, failures: failures,
      // 面向 UI 的诚实状态：待上传（本机有文件但没传上去，续传队列）与
      // 云端缺失（登记悬空或源设备尚未传成，本机无从下载）分开计数。
      pendingUpload: pendingUpload, missingOnCloud: missingOnCloud, verifiedNames: verifiedNames
    };
  }

  /** 云端写入前的附件元数据净化（对象先行不变式的写侧执行）：
   *  本次 scope 内，verifiedNames（本会话上传/核实成功）∪ 真实远端清单之外的
   *  cloudName 一律剥离；scope 外未核对登记原样保留，不把未扫描误判为不存在。
   *  绝不原地改动入参：先对原对象只读扫描判定剥离点，确有剥离才深拷贝后在
   *  拷贝上执行（同一判定、同一遍历序，剥离结果与拷贝后判定逐位一致）；
   *  零剥离的常见路径（健康同步的 finalLocal / 无悬空登记的 firstPass）直接
   *  返回原对象引用，省一次全库深克隆。knownRemoteAssets 为 null（服务器
   *  不支持清单）时不净化，维持旧语义。 */
  function sanitizeCloudAssets(workspace, verifiedNames, knownRemoteAssets, scope) {
    if (!knownRemoteAssets) return { workspace: workspace, stripped: 0 };
    const verified = verifiedNames instanceof Set ? verifiedNames : new Set();
    const doomed = [];
    const collect = function (asset, key) {
      if (!asset || scope instanceof Set && !scope.has(key)) return;
      const name = safeCloudName(asset.cloudName);
      if (name && !cloudNameInSet(verified, name) && !cloudNameInSet(knownRemoteAssets, name)) doomed.push(asset);
    };
    const walk = function (value, visit) {
      (Array.isArray(value && value.papers) ? value.papers : []).forEach(function (paper) {
        if (!paper) return;
        const key = 'papers:' + paper.id;
        (Array.isArray(paper.attachments) ? paper.attachments : []).forEach(function (asset) { visit(asset, key); });
        (Array.isArray(paper.pdfAnnotations) ? paper.pdfAnnotations : []).forEach(function (annotation) {
          if (annotation && annotation.type === 'snapshot') visit(annotation, key);
        });
      });
      (Array.isArray(value && value.notes) ? value.notes : []).forEach(function (note) {
        if (note) (Array.isArray(note.assets) ? note.assets : []).forEach(function (asset) { visit(asset, 'notes:' + note.id); });
      });
    };
    walk(workspace, collect);
    if (!doomed.length) return { workspace: workspace, stripped: 0 };
    const out = cloneJson(workspace);
    let stripped = 0;
    walk(out, function (asset, key) {
      if (!asset || scope instanceof Set && !scope.has(key)) return;
      const name = safeCloudName(asset.cloudName);
      if (name && !cloudNameInSet(verified, name) && !cloudNameInSet(knownRemoteAssets, name)) {
        delete asset.cloudName;
        delete asset.cloudHash;
        delete asset.cloudSize;
        stripped++;
      }
    });
    return { workspace: out, stripped: stripped };
  }

  /** 附件核对后是否出现了「清单里没有、本会话新核实」的 cloudName：没有则
   *  finalPass 的净化结果与 firstPass 逐位相同（保留条件 verified ∪ known 与
   *  known 完全一致），可直接复用 firstPass 的结果对象，免第二次全库深克隆；
   *  有新上传/新核实的名字才重建。 */
  function hasUnlistedVerifiedNames(verifiedNames, knownRemoteAssets) {
    if (!(verifiedNames instanceof Set) || !knownRemoteAssets || !verifiedNames.size) return false;
    for (const name of verifiedNames) {
      if (!cloudNameInSet(knownRemoteAssets, name)) return true;
    }
    return false;
  }

  const { writeSyncBase, readSyncBase, stashSyncBase, confirmSyncApplied, loadAssetLedger, saveAssetLedger } = require('./integrations/sync-base.js').create({
    options, atomicStateWrite, SYNC_BASE_FILE, assetLedgerRemoteKey, loadAssetLedgerValue
  });

  async function inspectNutstoreRemote(input) {
    const remoteOptions = await resolveNutstoreOptions(input);
    await assertReaderNotRateLimited(remoteOptions);
    if (input && input.verifyAssets) remoteOptions.headers['Cache-Control'] = 'no-cache';
    const library = input && input._library ? input._library : await readRemoteLibrary(remoteOptions);
    const configPassword = remoteOptions.configPassword;
    const remoteConfig = configPassword
      ? await readRemoteConfig(remoteOptions.folderUrl, remoteOptions.headers, configPassword, { publicOnly: true })
      : { exists: false, locked: false, etag: '', value: null, pathConflict: false };
    const remote = library.remote || { papers: [], folders: [] };
    const papers = (Array.isArray(remote.papers) ? remote.papers : []).filter(function (paper) { return paper && !paper.deletedAt; });
    const attachments = papers.flatMap(function (paper) { return (Array.isArray(paper.attachments) ? paper.attachments : []).filter(Boolean); });
    const assets = [];
    papers.forEach(function (paper) {
      (Array.isArray(paper.attachments) ? paper.attachments : []).forEach(function (asset) {
        if (asset && asset.cloudName) assets.push({ type: 'attachment', paperId: paper.id, id: asset.id, cloudName: asset.cloudName,
          hash: asset.cloudHash || '', size: asset.cloudSize == null ? null : Number(asset.cloudSize) });
      });
      (Array.isArray(paper.pdfAnnotations) ? paper.pdfAnnotations : []).forEach(function (annotation) {
        if (annotation && annotation.type === 'snapshot' && annotation.cloudName) assets.push({ type: 'snapshot', paperId: paper.id,
          id: annotation.id, cloudName: annotation.cloudName, hash: annotation.cloudHash || '', size: annotation.cloudSize == null ? null : Number(annotation.cloudSize) });
      });
    });
    (Array.isArray(remote.notes) ? remote.notes : []).forEach(function (note) {
      if (!note || note.deletedAt || (note.paperId && !papers.some(function (paper) { return paper.id === note.paperId; }))) return;
      (Array.isArray(note.assets) ? note.assets : []).forEach(function (asset) {
        if (asset && asset.cloudName) assets.push({ type: 'noteAsset', paperId: note.paperId || '', id: note.id,
          cloudName: asset.cloudName, hash: asset.cloudHash || '', size: asset.cloudSize == null ? null : Number(asset.cloudSize) });
      });
    });
    // 对账（_skipAudit 的调用方——同步计划流程——稍后会自行列清单，跳过以免重复）：
    // 真实 PROPFIND 云端对象 vs 库 JSON 登记。「词条声称有附件但云端没有对象」
    // 正是历史事故里 210 篇 PDF「看起来已同步、实际从未上传」的缺口，必须可见。
    const names = new Set(assets.filter(function (asset) { return asset.type === 'attachment'; }).map(function (asset) { return asset.cloudName; }));
    const assetCheck = { registered: names.size, existing: null, missing: null,
      unregistered: attachments.filter(function (asset) { return !asset.cloudName; }).length };
    let audit = null;
    if (!input || !input._skipAudit) {
      const claimed = new Set(assets.map(function (item) { return item.cloudName; }));
      let actual = null;
      try {
        actual = await listRemoteAssetNames(remoteOptions, !!(input && input.verifyAssets), function (scan) {
          // 防连发间隔下大库对账是分钟级过程：进度必须透出，静态「正在只读检查云端…」与卡死无异
          emitSyncProgress({ scope: 'inspect', message: '正在读取云端附件清单（已列 ' + scan.folders + ' 个目录 · ' + scan.files + ' 个文件）…' });
        });
      } catch (error) {
        // 限流必须如实上抛：吞掉会让对账静默退化为「服务器不支持清单」，掩盖真问题
        if (error && error.code === 'WEBDAV_RATE_LIMITED') throw error;
      }
      if (actual) {
        assetCheck.existing = Array.from(names).filter(function (name) { return actual.has(name); }).length;
        assetCheck.missing = names.size - assetCheck.existing;
        const missing = [];
        const orphans = [];
        claimed.forEach(function (name) { if (!actual.has(name)) missing.push(name); });
        actual.forEach(function (name) { if (!claimed.has(name)) orphans.push(name); });
        audit = {
          supported: true,
          claimedCount: claimed.size,
          actualCount: actual.size,
          missingCount: missing.length,
          orphanCount: orphans.length,
          missing: missing.slice(0, 50),
          orphans: orphans.slice(0, 50)
        };
      } else {
        audit = { supported: false };
      }
    }
    return {
      ok: true,
      checkedAt: Date.now(),
      assetCheck: assetCheck,
      exists: library.exists,
      status: library.status,
      folder: remoteOptions.folderName,
      folderUrl: remoteOptions.folderUrl,
      fileUrl: remoteOptions.fileUrl,
      libraryEtag: library.etag || '',
      remote: remote,
      remoteHash: library.remoteHash || '',
      config: { exists: remoteConfig.exists, locked: remoteConfig.locked, etag: remoteConfig.etag || '',
        value: portableConfigView(remoteConfig.value), pathConflict: !!remoteConfig.pathConflict },
      counts: {
        papers: papers.length,
        folders: (Array.isArray(remote.folders) ? remote.folders : []).filter(function (item) { return item && !item.deletedAt; }).length,
        savedSearches: (Array.isArray(remote.savedSearches) ? remote.savedSearches : []).filter(function (item) { return item && !item.deletedAt; }).length,
        attachments: attachments.length,
        pdfs: attachments.filter(function (item) { return item.kind === 'pdf'; }).length,
        webSnapshots: attachments.filter(function (item) { return item.kind === 'snapshot'; }).length,
        snapshots: assets.filter(function (item) { return item.type === 'snapshot'; }).length
      },
      assets: assets,
      audit: audit,
      syncVersion: Number(remote.syncVersion) || 0,
      configVersion: remoteConfig.value ? Number(remoteConfig.value.version) || 1 : null
    };
  }

  function planConflictId(conflict, index) {
    return String(conflict && conflict.conflictId || (conflict && conflict.field ? conflict.id + ':' + conflict.field : conflict && conflict.id || 'conflict-' + index));
  }

  async function createNutstoreSyncPlan(input) {
    const value = input && typeof input === 'object' ? input : {};
    if (value.mode === 'mirror') return runSyncTask(function () { return cloudMirror.create(value); });
    const remoteOptions = await resolveNutstoreOptions(value);
    await assertReaderNotRateLimited(remoteOptions);
    // 计划流程随后会自行做真实 PROPFIND（resolveRemoteAssetNames），这里跳过
    // inspect 的对账扫描，避免一次会话列两遍附件清单。
    const inspected = await inspectNutstoreRemote(Object.assign({}, value, { _skipAudit: true }));
    const localValue = value.workspace || value.localValue || (value.papers ? value : { papers: [], folders: [] });
    const mode = value.mode === 'restore' || value.mode === 'pull' || value.mode === 'remote' ? 'restore' : 'merge';
    if (mode === 'restore' && !inspected.exists) {
      throw new Error('未找到云端库文件：' + inspected.fileUrl + '（HTTP ' + inspected.status + '）。' +
        '“云端恢复”不会再把缺失文件当作空库；如需从本机新建云端库，请使用“对比本机与云端”或“立即同步”。');
    }
    let base = await readSyncBase();
    const baseKey = remoteOptions.user + '\n' + remoteOptions.fileUrl;
    if (base && base.remoteKey && base.remoteKey !== baseKey) base = null;
    const basePaperCount = base && base.workspace && Array.isArray(base.workspace.papers) ? base.workspace.papers.length : 0;
    const localPaperCount = Array.isArray(localValue && localValue.papers) ? localValue.papers.length : 0;
    // Reset protection compares raw sync records, including tombstones, on all three sides.
    const remotePaperCount = inspected.remote && Array.isArray(inspected.remote.papers) ? inspected.remote.papers.length : 0;
    // 正常删除走墓碑，不会表现为整库消失。整库「凭空变空」只有两种来源：
    // 远端被清空（本机仍有数据），或本机突然读不到数据（读取失败/数据目录被
    // 切换）。两种都按疑似重置暂停自动写入，人工确认后才写远端——否则
    // 「读不到」会被三方合并当成「本地已删除」传播，把云端清空。
    const baseRecoveryAvailable = mode === 'merge' && inspected.exists && basePaperCount > 0 &&
      localPaperCount === 0 && remotePaperCount === 0;
    const remoteResetSuspected = mode === 'merge' && inspected.exists && basePaperCount > 0 &&
      ((remotePaperCount === 0 && localPaperCount > 0) || (localPaperCount === 0 && remotePaperCount > 0) ||
       baseRecoveryAvailable);
    const localEmptyReset = remoteResetSuspected && localPaperCount === 0;
    const planInput = {
      localWorkspace: localValue,
      remoteWorkspace: inspected.remote || { papers: [], folders: [] },
      mode: mode === 'restore' ? 'restore' : 'sync',
      remoteEtag: inspected.libraryEtag || ''
    };
    // 没有基线时保持“未提供 base”语义：空白新机可直接接收远端，
    // 双方都有同 ID 修改则列为待选择冲突，而不是猜测时间戳胜负。
    if (base && base.workspace) planInput.baseWorkspace = base.workspace;
    const corePlan = LitSync.createSyncPlan(planInput);
    // 防覆盖断路器（比例版，不依赖基线）：三方合并会把远端「有效词条」大批移除。
    // 正常的单篇删除不会触发；触发的是「本机整批实体缺失」被当成删除传播——
    // 数据目录切换/部分读取失败，或用户真删了一批。无论哪种，达到阈值就暂停
    // 自动写入、强制人工确认，杜绝「本地 4 篇覆盖云端 210 篇」这类静默事故。
    const remoteActiveIds = new Set();
    ((inspected.remote && inspected.remote.papers) || []).forEach(function (paper) {
      if (paper && !paper.deletedAt) remoteActiveIds.add(String(paper.id));
    });
    const mergedActiveIds = new Set();
    ((((corePlan.preview || {}).workspace || {}).papers) || []).forEach(function (paper) {
      if (paper && !paper.deletedAt) mergedActiveIds.add(String(paper.id));
    });
    let droppedRemoteCount = 0;
    remoteActiveIds.forEach(function (id) {
      if (!mergedActiveIds.has(id)) droppedRemoteCount++;
    });
    const massDropSuspected = mode === 'merge' && inspected.exists && remoteActiveIds.size > 0 &&
      droppedRemoteCount >= Math.max(3, Math.ceil(remoteActiveIds.size * 0.1));
    // 首传确认：云端没有库文件而本机非空。多数是正常的新库初始化，但也可能是
    // 账号/同步目录名填错（大小写不同即另一个目录）。写之前让用户看一眼。
    const firstUploadSuspected = mode === 'merge' && !inspected.exists && !base && localPaperCount > 0;
    // 集合级断路器（键存在但为空）：papers 的整库变空已由 remoteResetSuspected
    // 覆盖；其余集合「键在、长度 0、基线与本机双侧都有内容」只可能是云端库被
    // 旧版本端/损坏备份清掉了这个集合（正常删除走墓碑不会整集合消失）——强
    // 制人工二选一：以本机恢复重传，或接受清空。键整体缺失（v3 旧格式）不算，
    // 那是「远端零知识」，createSyncPlan 已按 local-only 重传处理。
    const collectionResetCounts = {};
    if (mode === 'merge' && inspected.exists && inspected.remote && typeof inspected.remote === 'object') {
      ['notes', 'folders', 'savedSearches', 'tagColorRecords'].forEach(function (name) {
        const remoteList = inspected.remote[name];
        if (!Array.isArray(remoteList) || remoteList.length > 0) return;
        const activeCount = function (list) {
          return (Array.isArray(list) ? list : []).filter(function (item) { return item && !item.deletedAt; }).length;
        };
        const baseCount = activeCount(base && base.workspace && base.workspace[name]);
        const localCount = activeCount(localValue && localValue[name]);
        if (baseCount > 0 && localCount > 0) collectionResetCounts[name] = { base: baseCount, local: localCount };
      });
    }
    const collectionResetSuspected = Object.keys(collectionResetCounts).length > 0;
    const conflicts = (corePlan.conflicts || []).map(function (conflict) {
      return Object.assign({}, conflict, { choice: null });
    });
    const entryByKey = new Map();
    if (corePlan.byCollection) {
      for (const colName of Object.keys(corePlan.byCollection)) {
        const colList = corePlan.byCollection[colName];
        if (Array.isArray(colList)) {
          for (let i = 0; i < colList.length; i++) {
            const item = colList[i];
            if (item && item.id) entryByKey.set(colName + ':' + item.id, item);
          }
        }
      }
    }
    const localOnly = (corePlan.localOnly || []).map(function (marker) {
      const entry = entryByKey.get(marker.collection + ':' + marker.id);
      const conflict = entry && entry.conflicts && entry.conflicts[0];
      if (conflict) conflict.direction = 'local-only';
      return Object.assign({}, marker, { conflictId: conflict && conflict.conflictId || 'local-only:' + marker.collection + ':' + marker.id });
    });
    const localOnlyConflictIds = new Set();
    localOnly.forEach(function (marker) { localOnlyConflictIds.add(marker.conflictId); });
    conflicts.forEach(function (conflict) {
      if (localOnlyConflictIds.has(conflict.conflictId)) conflict.direction = 'local-only';
    });
    const remoteOnly = corePlan.remoteOnly || [];
    // 基线里的「本机保留登记」：两侧未变则继续维持分叉，任一侧变了即解除
    const survivingPins = LitSync.evaluateSyncPins(base && base.pins, corePlan);
    const planId = crypto.randomUUID ? crypto.randomUUID() : 'plan-' + Date.now() + '-' + Math.random().toString(36).slice(2);
    const plan = {
      planId: planId,
      syncVersion: LitSync.SYNC_VERSION,
      planVersion: 1,
      mode: mode,
      createdAt: Date.now(),
      remoteExists: inspected.exists,
      remoteEtag: inspected.libraryEtag || '',
      remote: inspected.remote || { papers: [], folders: [] },
      // 计划生成时对远端 payload 算好的整库哈希：apply 的失效判定直接复用，
      // 免得跨任务后再把 plan.remote 全库重哈希一遍
      remoteHash: inspected.remoteHash || '',
      local: localValue,
      base: base && base.workspace ? base.workspace : null,
      workspace: corePlan.preview.workspace,
      conflicts: conflicts,
      localOnly: localOnly,
      remoteOnly: remoteOnly,
      pins: survivingPins,
      remoteCount: inspected.counts && inspected.counts.papers || 0,
      remoteResetSuspected: remoteResetSuspected,
      localEmptyReset: localEmptyReset,
      baseRecoveryAvailable: baseRecoveryAvailable,
      baseRecoveryCount: baseRecoveryAvailable ? basePaperCount : 0,
      massDropSuspected: massDropSuspected,
      massDropCount: massDropSuspected ? droppedRemoteCount : 0,
      remoteActiveCount: remoteActiveIds.size,
      firstUploadSuspected: firstUploadSuspected,
      collectionResetSuspected: collectionResetSuspected,
      collectionResetCounts: collectionResetCounts,
      localPaperCount: localPaperCount,
      corePlan: corePlan,
      config: inspected.config,
      assets: inspected.assets,
      remoteKey: baseKey,
      portableSettings: cloneJson(value.portableSettings || {}),
      requiresConfirmation: mode === 'restore' || conflicts.length > 0 || remoteResetSuspected ||
        massDropSuspected || firstUploadSuspected || collectionResetSuspected,
      _options: remoteOptions,
      _remoteConfig: inspected.config && inspected.config.value ? null : null
    };
    // Keep the decrypted config only in the main-process plan state.  The
    // public object above deliberately contains booleans instead of secrets.
    try {
      const privateConfig = await readRemoteConfig(remoteOptions.folderUrl, remoteOptions.headers, remoteOptions.configPassword, {});
      plan._remoteConfig = privateConfig.value || null;
    } catch (error) {
      if (remoteOptions.configPassword) throw error;
    }
    pendingSyncPlans.set(planId, plan);
    sweepPendingSyncPlans();
    return Object.assign({}, plan, { _options: undefined, _remoteConfig: undefined, corePlan: undefined });
  }

  /** 「本机为空疑似重置」的总体决议：对照弹窗以 plan:local-empty-reset 为键
   * 提交 'remote'（把远端拉回本机）或 'local'（确认清空远端）；未选择返回 ''。 */
  function planKeyChoice(resolutions, key) {
    let value = Array.isArray(resolutions)
      ? (resolutions.find(function (item) { return item && (item.conflictId === key || item.key === key || item.id === key); }) || {}).choice
      : resolutions && resolutions[key];
    if (value && typeof value === 'object') value = value.choice || value.resolution || value.value;
    value = String(value || '').toLowerCase();
    return value === 'remote' ? 'remote' : (value === 'local' ? 'local' : '');
  }

  function localEmptyResetChoice(resolutions) {
    return planKeyChoice(resolutions, LOCAL_EMPTY_RESET_KEY);
  }

  function resolutionValue(resolutions, conflict) {
    if (!resolutions) return conflict.choice || (conflict.direction === 'local-only' ? 'keep' : null);
    const id = conflict.conflictId || planConflictId(conflict, 0);
    let value = Array.isArray(resolutions)
      ? resolutions.find(function (entry) { return entry && (entry.conflictId === id || entry.id === id); })
      : resolutions[id];
    if (value && typeof value === 'object') value = value.choice || value.resolution || value.side;
    value = String(value || '').toLowerCase();
    if (value === 'local' || value === 'keep-local' || value === 'keep') return 'local';
    if (value === 'remote' || value === 'keep-remote') return 'remote';
    if (value === 'discard' || value === 'drop' || value === 'none') return 'discard';
    return conflict.choice === 'keep' ? 'local' : '';
  }

  function applyPlanResolutions(plan, resolutions) {
    let workspace = cloneJson(plan.workspace);
    const lists = ['papers', 'notes', 'folders', 'savedSearches', 'tagColorRecords'];
    const indexMaps = {};
    const localMaps = {};
    const remoteMaps = {};
    lists.forEach(function (listName) {
      const idxMap = new Map();
      const list = workspace[listName] || [];
      for (let i = 0; i < list.length; i++) {
        const item = list[i];
        if (item) idxMap.set(listName === 'tagColorRecords' ? item.tag : item.id, i);
      }
      indexMaps[listName] = idxMap;

      const locMap = new Map();
      const localList = plan.local && plan.local[listName] || [];
      for (let i = 0; i < localList.length; i++) {
        const item = localList[i];
        if (item) locMap.set(listName === 'tagColorRecords' ? item.tag : item.id, item);
      }
      localMaps[listName] = locMap;

      const remMap = new Map();
      const remoteList = plan.remote && plan.remote[listName] || [];
      for (let i = 0; i < remoteList.length; i++) {
        const item = remoteList[i];
        if (item) remMap.set(listName === 'tagColorRecords' ? item.tag : item.id, item);
      }
      remoteMaps[listName] = remMap;
    });

    (plan.conflicts || []).forEach(function (conflict) {
      const choice = resolutionValue(resolutions, conflict);
      if (!choice || conflict.direction === 'local-only' && choice === 'local') return;
      const field = conflict.field;
      let listName = conflict.entityType === 'folder' ? 'folders' : 'papers';
      if (conflict.entityType === 'savedSearch') listName = 'savedSearches';
      if (conflict.entityType === 'tagColor') listName = 'tagColorRecords';
      if (conflict.collection === 'notes' || conflict.entityType === 'note') listName = 'notes';
      if (!lists.includes(listName)) listName = 'papers';
      const list = workspace[listName] || [];
      const sourceMap = choice === 'remote' ? remoteMaps[listName] : localMaps[listName];
      const sourceItem = sourceMap ? sourceMap.get(conflict.id) : null;
      const idxMap = indexMaps[listName];
      const index = idxMap && idxMap.has(conflict.id) ? idxMap.get(conflict.id) : -1;
      if (choice === 'discard') {
        if (index >= 0) {
          list.splice(index, 1);
          idxMap.clear();
          for (let i = 0; i < list.length; i++) {
            const item = list[i];
            if (item) idxMap.set(listName === 'tagColorRecords' ? item.tag : item.id, i);
          }
        }
        return;
      }
      if (!sourceItem) {
        if (index >= 0) {
          list.splice(index, 1);
          idxMap.clear();
          for (let i = 0; i < list.length; i++) {
            const item = list[i];
            if (item) idxMap.set(listName === 'tagColorRecords' ? item.tag : item.id, i);
          }
        }
        return;
      }
      if (field && index >= 0) list[index][field] = cloneJson(sourceItem[field]);
      else if (index >= 0) list[index] = cloneJson(sourceItem);
      else {
        list.push(cloneJson(sourceItem));
        if (idxMap) idxMap.set(conflict.id, list.length - 1);
      }
      workspace[listName] = list;
    });
    return LitModel.normalizeWorkspace(workspace);
  }

  // “仅本机”行不是字段冲突，核心三方合并因此不会读取 UI 为它生成的
  // local-only:* 选择。这里把对照弹窗的显式选择落到最终工作区：保留本机
  // 就恢复本机实体，采用远端（远端为空）就从本机结果中移除。
  function applyLocalOnlyResolutions(workspace, plan, resolutions) {
    const output = cloneJson(workspace);
    const allowed = new Set(['papers', 'notes', 'folders', 'savedSearches', 'tagColorRecords']);
    // 先按列表归组，再每列表一次线性应用：原实现对每个标记 findIndex 全量扫 O(标记×实体)，
    // 恢复场景（整库 local-only）会退化成平方级。语义与串行版一致：
    // local+命中=原位替换、local+未命中=按标记顺序补到末尾、discard/remote=移除、其余不动。
    const ops = new Map();
    (plan.localOnly || []).forEach(function (marker) {
      const listName = marker && marker.collection;
      if (!allowed.has(listName)) return;
      const choice = resolutionValue(resolutions, {
        conflictId: marker.conflictId,
        direction: 'local-only',
        choice: 'keep'
      });
      if (choice !== 'local' && choice !== 'remote' && choice !== 'discard') return;
      if (!ops.has(listName)) ops.set(listName, []);
      ops.get(listName).push({ choice: choice, id: marker.id, entity: marker.entity || marker.value });
    });
    ops.forEach(function (listOps, listName) {
      const idKey = listName === 'tagColorRecords' ? 'tag' : 'id';
      const list = Array.isArray(output[listName]) ? output[listName] : [];
      const opById = new Map();
      listOps.forEach(function (op) { opById.set(String(op.id), op); });
      const existed = new Set();
      const kept = [];
      list.forEach(function (item) {
        if (!item) { kept.push(item); return; }
        existed.add(String(item[idKey]));
        const op = opById.get(String(item[idKey]));
        if (!op) { kept.push(item); return; }
        if (op.choice === 'local') kept.push(op.entity ? cloneJson(op.entity) : item);
        // discard / remote：移除该实体
      });
      listOps.forEach(function (op) {
        if (op.choice === 'local' && op.entity && !existed.has(String(op.id))) kept.push(cloneJson(op.entity));
      });
      output[listName] = kept;
    });
    return LitModel.normalizeWorkspace(output);
  }

  async function applyNutstoreSyncPlan(input) {
    const value = input && typeof input === 'object' ? input : {};
    if (cloudMirror.has(value.planId)) return cloudMirror.apply(value);
    let plan = pendingSyncPlans.get(String(value.planId || ''));
    if (pendingPlanExpired(plan)) { pendingSyncPlans.delete(plan.planId); plan = null; } // 淘汰扫不到的过期计划，走既有失效报错
    if (!plan) throw new Error('同步计划不存在或已过期，请重新检查云端');
    const reportProgress = function (phase, extra) {
      emitSyncProgress(Object.assign({ scope: 'apply-plan', planId: plan.planId, phase: phase }, extra || {}));
    };
    reportProgress('verify', { message: '正在校验云端版本…' });
    const current = await readRemoteLibrary(plan._options);
    if (current.exists !== plan.remoteExists || current.etag !== plan.remoteEtag ||
        (!current.etag && current.exists &&
          (current.remoteHash || hashWorkspace(current.remote)) !== (plan.remoteHash || hashWorkspace(plan.remote)))) {
      pendingSyncPlans.delete(plan.planId);
      const error = new RemoteChangedError('云端内容已变化，旧同步计划已失效，请重新生成', plan._options.fileUrl);
      error.code = 'SYNC_PLAN_STALE';
      throw error;
    }
    const resolved = plan.corePlan
      ? LitSync.applySyncPlan(plan.corePlan, value.resolutions || {}, { now: plan.corePlan.now })
      : { ok: true, workspace: applyPlanResolutions(plan, value.resolutions || {}) };
    if (!resolved.ok || resolved.requiresResolution) {
      const count = resolved.unresolved ? resolved.unresolved.length : 0;
      throw new Error('仍有 ' + count + ' 项同步冲突未选择');
    }
    let workspace = resolved.workspace;
    // 本机为空的疑似重置：默认合并结果会把远端整库当「已删除」清空，应用前
    // 必须显式二选一——把远端拉回本机，或确认本机就是空库。
    if (plan.localEmptyReset) {
      const emptyChoice = localEmptyResetChoice(value.resolutions);
      if (emptyChoice === 'remote') {
        workspace = LitSync.adoptRemoteEntities(workspace, plan.baseRecoveryAvailable ? plan.base : plan.remote);
      }
      else if (emptyChoice !== 'local') {
        throw new Error('本机工作区为空而同步基线仍有内容：请先在对照中选择「采用云端版本」（把云端拉回本机）或「采用本机版本」（确认清空云端）');
      }
    }
    // 断路器决议：合并会大批移除云端词条时，'local'=确认删除照常应用，
    // 'remote'=放弃删除、把云端被移除的词条恢复回来；未选择不得应用。
    if (plan.massDropSuspected) {
      const dropChoice = planKeyChoice(value.resolutions, MASS_DROP_RESET_KEY);
      if (dropChoice === 'remote') {
        workspace = LitSync.adoptRemoteEntities(workspace, plan.remote);
      }
      else if (dropChoice !== 'local') {
        throw new Error('本次同步会把云端 ' + plan.massDropCount + ' 篇文献从合并结果中移除：请先在对照顶部选择「确认删除」或「放弃删除」');
      }
    }
    // 首传确认：云端没有库文件时，必须显式选择「确认上传」才新建云端库。
    if (plan.firstUploadSuspected) {
      if (planKeyChoice(value.resolutions, FIRST_UPLOAD_KEY) !== 'local') {
        throw new Error('云端还没有文献库文件：如确认以本机内容新建云端库，请在对照顶部选择「确认上传」；否则请检查账号与同步目录名是否正确');
      }
    }
    // 集合级清空断路器：云端某集合「键在但为空」且基线/本机双侧都有内容——
    // 'local'=以本机为准，把受影响集合按渲染层随计划传入的新鲜工作区覆盖合并
    // 结果（重传恢复云端）；'remote'=接受清空、按计划传播删除；未选择不得应用。
    if (plan.collectionResetSuspected) {
      const resetChoice = planKeyChoice(value.resolutions, COLLECTION_RESET_KEY);
      const resetNames = Object.keys(plan.collectionResetCounts || {});
      if (resetChoice === 'local') {
        if (!value.workspace || typeof value.workspace !== 'object') {
          throw new Error('云端集合疑似被清空：以本机恢复需要随计划传入本机工作区，请重新生成对照');
        }
        workspace = Object.assign({}, workspace);
        resetNames.forEach(function (name) {
          if (Array.isArray(value.workspace[name])) workspace[name] = cloneJson(value.workspace[name]);
        });
      }
      else if (resetChoice !== 'remote') {
        throw new Error('云端的 ' + resetNames.join('、') + ' 集合被清空：请先在对照顶部选择「以本机恢复」或「接受清空」');
      }
    }
    // 云端保留结果：普通同步里用户选「采用本机版本」的实体在云端保持远端
    // 值（本机只保留自己的，不上传覆盖远端），两侧快照登记进 sync base；
    // 任一侧之后发生变化即解除登记、回到正常合并。恢复模式远端权威，不登记。
    let cloudWorkspace = workspace;
    let pins = {};
    if (plan.corePlan && plan.mode !== 'restore') {
      const cloudResolved = LitSync.applySyncPlan(plan.corePlan, LitSync.invertLocalChoices(value.resolutions || {}),
        { now: plan.corePlan.now });
      pins = LitSync.mergePinMaps(plan.pins, LitSync.extractWorkspacePins(workspace, cloudResolved.workspace, plan.corePlan.now));
    }
    workspace = applyLocalOnlyResolutions(workspace, plan, value.resolutions || {});
    cloudWorkspace = LitSync.applyPinsToWorkspace(workspace, pins);
    const session = await createSyncSession(plan._options);
    const previousPacer = activePacer;
    activePacer = session.pacer;
    // 暂停恢复语义与 nutstoreSyncOnce 一致：firstWrite 已完成则落基线，避免
    // 恢复同步因缺基线产生伪冲突；已决议工作区随暂停结果带回渲染层落库。
    let pausedBaseWorkspace = workspace;
    let firstWriteForPause = null;
    try {
      if (!current.exists) {
        const folderStatus = await ensureWebDavFolder(plan._options.url, plan._options.folderName, plan._options.headers);
        if (current.pathConflict && folderStatus === 405) {
          throw new Error('坚果云路径冲突：请确认“' + plan._options.folderName + '”是文件夹而非普通文件');
        }
      }
      const assetScope = await buildAssetSyncScope(plan.corePlan, workspace);
      const knownRemoteAssets = await resolveRemoteAssetNames(
        scopedAssetWorkspace(current.remote, assetScope), scopedAssetWorkspace(workspace, assetScope), plan._options, function () {
          reportProgress('scan-assets', { message: '正在读取云端附件清单，避免重复上传…' });
        }, function (scan) {
          // 逐目录计数上报：分钟级列举期间界面必须看得见在动（2026-10 卡死投诉）
          reportProgress('scan-assets', { message: '正在读取云端附件清单（已列 ' + scan.folders + ' 个目录 · ' + scan.files + ' 个文件）…' });
        }, assetScope instanceof Set);
      const firstPass = sanitizeCloudAssets(cloudWorkspace, null, knownRemoteAssets, assetScope);
      const firstWrite = await writeCloudLibrary(plan._options, firstPass.workspace, current, function (phase, message) {
        reportProgress(phase, { message: message });
      }, session);
      firstWriteForPause = firstWrite;
      const assetResult = await syncWorkspaceAssets(workspace, plan._options, {
        // 附件失败不阻断文献库 JSON 写入：附件靠台账续传，先把文献元数据救回来
        strict: false,
        skip: pinSkipSet(pins),
        scope: assetScope,
        remoteAssets: knownRemoteAssets,
        ledger: session.ledger,
        verifiedNames: session.verifiedNames,
        onProgress: function (progress) {
          const current = progress.current ? ' · ' + progress.current : '';
          reportProgress('assets', { done: progress.done, total: progress.total, current: progress.current || '',
            message: progress.total > 0 ? '正在同步附件与快照（' + progress.done + '/' + progress.total + '）' + current + '…' : '正在核对附件…' });
        }
      });
      throwIfSyncCancelled();
      // 终写净化：附件核对未引入清单外新核实的 cloudName 时，净化结果与
      // firstPass 逐位相同，直接复用同一结果对象（省一次全库深克隆与整库重哈希）；
      // 有新上传/新核实的名字才重建。
      const finalPass = hasUnlistedVerifiedNames(session.verifiedNames, knownRemoteAssets)
        ? sanitizeCloudAssets(cloudWorkspace, session.verifiedNames, knownRemoteAssets, assetScope)
        : firstPass;
      const finalLocal = sanitizeCloudAssets(workspace, session.verifiedNames, knownRemoteAssets, assetScope);
      const finalWrite = await writeCloudLibrary(plan._options, finalPass.workspace, firstWrite.current, function (phase, message) {
        reportProgress(phase, { message: message });
      }, session);
      const uploaded = firstWrite.uploaded || finalWrite.uploaded;
      reportProgress('config', { message: '正在同步配置…' });
      if (plan.mode === 'restore' && plan._remoteConfig) {
        await applySyncedConfig(await loadRawConfig(), plan._remoteConfig, { portableSettings: plan.portableSettings });
      }
      await syncEncryptedConfig(plan._options.folderUrl, plan._options.headers, await loadRawConfig(), {
        passwordOverride: plan._options.configPassword,
        portableSettings: plan.portableSettings
      });
      const etag = finalWrite.current.etag || '';
      throwIfSyncCancelled();
      const syncToken = stashSyncBase({ version: 1, savedAt: Date.now(), remoteKey: plan.remoteKey, etag: etag,
        workspace: LitSync.syncWorkspace(finalPass.workspace), pins: pins });
      pendingSyncPlans.delete(plan.planId);
      reportProgress('done', { message: '同步完成', uploaded: uploaded, pinned: Object.keys(pins).length });
      return { workspace: finalLocal.workspace, conflicts: plan.conflicts || [], uploaded: uploaded, assets: assetResult,
        pinned: Object.keys(pins).length, config: await getConfig(), syncToken: syncToken };
    } catch (error) {
      // 限流软暂停：已决议的工作区照常带回渲染层落库（决议不丢），附件在台账
      // 里，恢复续传由「立即同步」按普通合并完成。
      if (error && (error.code === 'WEBDAV_RATE_LIMITED' || error.code === 'SYNC_RATE_PAUSED')) {
        if (session.pacer && session.pacer.flush) await session.pacer.flush();
        if (firstWriteForPause) {
          const pausedToken = stashSyncBase({ version: 1, savedAt: Date.now(), remoteKey: plan.remoteKey, etag: firstWriteForPause.current.etag || '',
            workspace: LitSync.syncWorkspace(pausedBaseWorkspace), pins: pins });
          const paused = pausedSyncResult(error, workspace);
          paused.syncToken = pausedToken;
          return paused;
        }
        return pausedSyncResult(error, workspace);
      }
      throw error;
    } finally {
      if (activePacer === session.pacer) activePacer = previousPacer;
    }
  }

  async function nutstoreSyncOnce(localValue, remoteOptions) {
    const session = await createSyncSession(remoteOptions);
    const previousPacer = activePacer;
    activePacer = session.pacer;
    // 暂停时需要知道「云端已写到哪一步」：firstWrite 已完成则把合并结果落成
    // 基线（云端已是这份内容），恢复同步不会因缺基线把 normalize 时间戳差异
    // 当成冲突。
    let mergedForPause = null;
    let firstWriteForPause = null;
    let pinsForPause = {};
    try {
      const library = await readRemoteLibrary(remoteOptions);
      const plan = await createNutstoreSyncPlan({
        workspace: localValue, mode: 'merge', _library: library,
        portableSettings: localValue && localValue.portableSettings
      });
      if (plan.conflicts && plan.conflicts.length || plan.remoteResetSuspected ||
          plan.massDropSuspected || plan.firstUploadSuspected || plan.collectionResetSuspected) {
        return { pendingPlan: plan, workspace: plan.workspace, conflicts: plan.conflicts, uploaded: false };
      }
      const internalPlan = pendingSyncPlans.get(plan.planId);
      const corePlan = internalPlan && internalPlan.corePlan;
      pendingSyncPlans.delete(plan.planId);
      if (!library.exists) {
        const folderStatus = await ensureWebDavFolder(remoteOptions.url, remoteOptions.folderName, remoteOptions.headers);
        if (library.pathConflict && folderStatus === 405) {
          throw new Error('坚果云路径冲突：请确认“' + remoteOptions.folderName + '”是文件夹而非普通文件');
        }
      }
      const remote = library.remote || { papers: [], folders: [] };
      const merged = plan.workspace;
      // 计划已确保无未决冲突才会走到这里（有冲突在上方提前返回 pendingPlan）；
      // 冲突日志与结果字段如实带出计划里的冲突列表，不再恒为空。
      const conflicts = plan.conflicts || [];
      const pins = plan.pins || {};
      mergedForPause = merged;
      pinsForPause = pins;
      const cloudWorkspace = LitSync.applyPinsToWorkspace(merged, pins);
      // 真实清单先行：firstWrite 之前就知道哪些登记是悬空的，写入云端的词条
      // 从第一笔起就不带假元数据；无附件差异时不列举。
      const assetScope = await buildAssetSyncScope(corePlan, merged);
      const knownRemoteAssets = await resolveRemoteAssetNames(
        scopedAssetWorkspace(remote, assetScope), scopedAssetWorkspace(merged, assetScope), remoteOptions, function () {
          emitSyncProgress({ scope: 'sync', phase: 'scan-assets', message: '正在读取云端附件清单，避免重复上传…' });
        }, function (scan) {
          emitSyncProgress({ scope: 'sync', phase: 'scan-assets', message: '正在读取云端附件清单（已列 ' + scan.folders + ' 个目录 · ' + scan.files + ' 个文件）…' });
        }, assetScope instanceof Set);
      const firstPass = sanitizeCloudAssets(cloudWorkspace, null, knownRemoteAssets, assetScope);
      const firstWrite = await writeCloudLibrary(remoteOptions, firstPass.workspace, library, function (phase, message) {
        emitSyncProgress({ scope: 'sync', phase: phase, message: message });
      }, session);
      firstWriteForPause = firstWrite;
      const assetResult = await syncWorkspaceAssets(merged, remoteOptions, {
        // 附件失败不阻断文献库 JSON 写入：附件靠台账续传，先把文献元数据救回来
        strict: false,
        skip: pinSkipSet(pins),
        scope: assetScope,
        remoteAssets: knownRemoteAssets,
        ledger: session.ledger,
        verifiedNames: session.verifiedNames,
        onProgress: function (progress) {
          const current = progress.current ? ' · ' + progress.current : '';
          emitSyncProgress({ scope: 'sync', phase: 'assets', done: progress.done, total: progress.total, current: progress.current || '',
            message: progress.total > 0 ? '正在同步附件与快照（' + progress.done + '/' + progress.total + '）' + current + '…' : '正在核对附件…' });
        }
      });
      throwIfSyncCancelled();
      emitSyncProgress({ scope: 'sync', phase: 'config', message: '正在同步配置…' });
      await syncEncryptedConfig(remoteOptions.folderUrl, remoteOptions.headers, remoteOptions.raw, {
        portableSettings: localValue && localValue.portableSettings
      });
      // 终写净化：只有本会话核实（上传/下载/签名）或真实清单确认存在的附件
      // 元数据才进云端 JSON；悬空登记剥离。云端写/基线用净化后的 cloud 形态，
      // 本地应用用净化后的合并结果（保持 pins 的两侧分叉语义）。附件核对未引入
      // 清单外新核实的 cloudName 时复用 firstPass 的结果对象，免第二次全库深克隆。
      const finalPass = hasUnlistedVerifiedNames(session.verifiedNames, knownRemoteAssets)
        ? sanitizeCloudAssets(cloudWorkspace, session.verifiedNames, knownRemoteAssets, assetScope)
        : firstPass;
      const finalLocal = sanitizeCloudAssets(merged, session.verifiedNames, knownRemoteAssets, assetScope);
      const finalWrite = await writeCloudLibrary(remoteOptions, finalPass.workspace, firstWrite.current, function (phase, message) {
        emitSyncProgress({ scope: 'sync', phase: phase, message: message });
      }, session);
      const uploaded = firstWrite.uploaded || finalWrite.uploaded;
      if (conflicts.length) {
        const lines = conflicts.map(function (c) {
          return JSON.stringify({ at: new Date().toISOString(), id: c.id, title: c.title, direction: c.direction, overwritten: c.overwritten });
        }).join('\n') + '\n';
        await fs.appendFile(path.join(options.baseDir, 'sync-conflicts.jsonl'), lines, 'utf8').catch(function () {});
      }
      throwIfSyncCancelled();
      const syncToken = stashSyncBase({ version: 1, savedAt: Date.now(), remoteKey: remoteOptions.user + '\n' + remoteOptions.fileUrl,
        etag: finalWrite.current.etag || '',
        workspace: LitSync.syncWorkspace(finalPass.workspace), pins: pins });
      emitSyncProgress({ scope: 'sync', phase: 'done', message: '同步完成', uploaded: uploaded, pinned: Object.keys(pins).length });
      return { workspace: finalLocal.workspace, conflicts: conflicts, uploaded: uploaded, assets: assetResult,
        pinned: Object.keys(pins).length, config: await getConfig(), syncToken: syncToken };
    } catch (error) {
      // 限流不是失败：软暂停 + 恢复时刻。已上传的附件在台账里，下一轮免重传。
      // firstWrite 已完成时，云端已是合并结果——把它同时落成基线并随结果带回
      // 本地落库，两侧从同一份内容继续，恢复同步不会产生伪冲突。
      if (error && (error.code === 'WEBDAV_RATE_LIMITED' || error.code === 'SYNC_RATE_PAUSED')) {
        if (session.pacer && session.pacer.flush) await session.pacer.flush();
        if (mergedForPause && firstWriteForPause) {
          const pausedToken = stashSyncBase({ version: 1, savedAt: Date.now(), remoteKey: remoteOptions.user + '\n' + remoteOptions.fileUrl,
            etag: firstWriteForPause.current.etag || '',
            workspace: LitSync.syncWorkspace(mergedForPause), pins: pinsForPause });
          const paused = pausedSyncResult(error, mergedForPause);
          paused.syncToken = pausedToken;
          return paused;
        }
        return pausedSyncResult(error, localValue);
      }
      throw error;
    } finally {
      if (activePacer === session.pacer) activePacer = previousPacer;
    }
  }

  async function nutstoreSync(localValue) {
    const remoteOptions = await resolveNutstoreOptions({});
    let lastError;
    for (let attempt = 0; attempt < 3; attempt++) {
      try {
        // nutstoreSyncOnce 在同一次 library GET 后先生成只读计划；有歧义时
        // 直接暂停远端写入，避免预检与实际写入之间再产生一次竞态读取。
        return await nutstoreSyncOnce(localValue, remoteOptions);
      }
      catch (error) {
        lastError = error;
        if (!error || error.code !== 'REMOTE_CHANGED' || attempt >= 2) throw error;
      }
    }
    throw lastError;
  }

  async function inspectRemote(input) { return inspectNutstoreRemote(input); }
  async function createSyncPlan(input) { return createNutstoreSyncPlan(input); }
  async function applySyncPlan(input) { return applyNutstoreSyncPlan(input); }

  /* 引用键控的哈希缓存：同一次同步流程内对同一 workspace 对象（引用相等）只
   * 算一次哈希。一次自动同步原本要对全库过 4-8 遍 hashWorkspace（写前比对、
   * 备份去重、写后校验、apply 失效判定各 1-2 遍，全在主进程消息泵里）。
   * 失效防线有三：runSyncTask 会话开始/结束各清一次（绝不跨任务复用）；
   * syncWorkspaceAssets 出口清一次（它会把附件元数据原地写回工作区，是链路里
   * 唯一的原地变更点，见其注释）；条目超上限整体清空兜底（同一会话同时存活
   * 的形态屈指可数，上限只防理论上的镜像整理长循环）。 */
  const WORKSPACE_HASH_CACHE_LIMIT = 24;
  const workspaceHashCache = new Map();

  function hashWorkspace(value) {
    if (value && typeof value === 'object' && workspaceHashCache.has(value)) {
      return workspaceHashCache.get(value);
    }
    const ws = LitSync.syncWorkspace(value);
    const signatures = LitModel.workspaceSignatures(ws);
    const hash = crypto.createHash('sha1')
      // 内容哈希排除由 normalize 生成的 addedAt/updatedAt，避免同一
      // 旧格式远端在两次读取之间因补默认时间而被误判为发生变化。
      .update(JSON.stringify([signatures.papers, signatures.notes, signatures.folders, signatures.savedSearches, signatures.tagColorRecords]))
      .digest('hex');
    if (value && typeof value === 'object') {
      if (workspaceHashCache.size >= WORKSPACE_HASH_CACHE_LIMIT) workspaceHashCache.clear();
      workspaceHashCache.set(value, hash);
    }
    return hash;
  }

  async function testNutstoreConnection(input) {
    const current = await loadRawConfig();
    const baseUrl = validateWebDavUrl(String(input && input.nutstoreUrl || current.nutstoreUrl || 'https://dav.jianguoyun.com/dav/').trim());
    const folder = normalizeWebDavFolder(input && input.nutstoreFolder != null ? input.nutstoreFolder : current.nutstoreFolder, 'LitBoard');
    const url = joinUrl(baseUrl, folder);
    const user = String(input && input.nutstoreUser || current.nutstoreUser || '').trim();
    const password = input && input.nutstorePassword ? String(input.nutstorePassword) : decrypt(current.nutstorePassword);
    if (!user || !password) throw new Error('请输入坚果云账号和应用密码');
    const response = await request(url, {
      method: 'PROPFIND',
      headers: { Authorization: basicAuth(user, password), Depth: '0' }
    });
    if (response.status === 401 || response.status === 403) throw new Error('坚果云账号或应用密码不正确');
    if (!response.ok && response.status !== 207 && response.status !== 404) throw new Error('坚果云 WebDAV 连接失败（' + response.status + '）');
    return { ok: true, status: response.status, folder: folder, folderExists: response.status !== 404 };
  }

  const { detectZoteroDataDir, setZoteroDataDir, openZoteroDb, closeZoteroDb, importZoteroLocal } = require('./integrations/zotero-db.js').create({
    options, loadRawConfig, saveConfig
  });

  // ============ Zotero 导入向导：抽取 → 映射（js/zotero.js）→ 资产复制 ============

  const notifyProgress = typeof options.notify === 'function' ? options.notify : function () {};

  const { extractZoteroRaw, resolveZoteroDir, zoteroFileExists, scanZoteroLibrary } = require('./integrations/zotero-reader.js').create({
    detectZoteroDataDir, openZoteroDb, closeZoteroDb
  });

  const { importZoteroLibrary, migrateZoteroCloudAttachments } = require('./integrations/zotero-import.js').create({
    options, request, decrypt, loadRawConfig, basicAuth, joinUrl, throwIfWebDavRateLimited, emitSyncProgress,
    openZoteroDb, closeZoteroDb, notifyProgress, extractZoteroRaw, resolveZoteroDir, zoteroFileExists,
    extractFirstPdfFromZip, storeFileInto, storeDirInto
  });

  const { getResearchRuntimeConfig, getAgentProviderRuntime, revealSecret, setAgentSelection } = require('./integrations/agent-config.js').create({
    AGENT_DIALECTS, decrypt, loadRawConfig, saveConfig
  });

  const cloudMirror = createCloudMirror({
    resolveOptions: resolveNutstoreOptions, readWorkspace: options.readWorkspace,
    readLibrary: readRemoteLibrary, listAssets: listRemoteAssetNames, listAssetEtags: listRemoteAssetEtags,
    request: request,
    hash: hashWorkspace, safeName: safeCloudName, join: joinUrl,
    checkCancelled: throwIfSyncCancelled, rateLimit: throwIfWebDavRateLimited,
    ensureFolder: ensureWebDavFolder, syncAssets: syncWorkspaceAssets,
    sanitizeAssets: sanitizeCloudAssets,
    writeLibrary: writeCloudLibrary, writeBase: writeSyncBase, syncWorkspace: LitSync.syncWorkspace,
    progress: emitSyncProgress,
    withSession: async function (remoteOptions, task) {
      const session = await createSyncSession(remoteOptions);
      const previous = activePacer;
      activePacer = session.pacer;
      try { return await task(session); }
      finally { if (activePacer === session.pacer) activePacer = previous; }
    }
  });

  return { getConfig, saveConfig, getResearchRuntimeConfig, getAgentProviderRuntime, revealSecret, setAgentSelection,
    nutstoreSync: function (value) { return runSyncTask(function () { return nutstoreSync(value); }); }, cancelNutstoreSync,
    // 检查/计划生成走「可取消的读侧」而非串行锁：允许与进行中的同步交错（既有语义），
    // 但「停止同步」能即刻中止它们的在途请求（见 runSyncReader 注释）
    inspectNutstoreRemote: function (value) { return runSyncReader(function () { return inspectNutstoreRemote(value); }); },
    createNutstoreSyncPlan: function (value) { return runSyncReader(function () { return createNutstoreSyncPlan(value); }); },
    applyNutstoreSyncPlan: function (value) { return runSyncTask(function () { return applyNutstoreSyncPlan(value); }); },
    confirmSyncApplied: confirmSyncApplied,
    inspectRemote: function (value) { return runSyncReader(function () { return inspectRemote(value); }); },
    createSyncPlan: function (value) { return runSyncReader(function () { return createSyncPlan(value); }); },
    applySyncPlan: function (value) { return runSyncTask(function () { return applySyncPlan(value); }); },
    testNutstoreConnection, translateText, testTranslationConnection, getScigreatRank, testScigreatConnection, getJournalRank, testJournalRankConnection, detectZoteroDataDir, setZoteroDataDir,
    importZoteroLocal, scanZoteroLibrary, importZoteroLibrary, migrateZoteroCloudAttachments };
}

/* ----------------------------------------------------------------------
 * 附件上传台账（sync-asset-ledger.json，纯函数部分）
 *
 * 云端 hash 元数据（cloudHash/cloudSize）平时存于文献库 blob 与远端 JSON，
 * 但只有一次同步完整走完（渲染层 applySyncedWorkspace → save）才会落库；
 * 同步在中途被限流/断网打断时进度全丢，下一轮会把所有 PDF 从头上传一遍。
 * 台账在附件每次成功 PUT/下载后立即落盘「cloudName → 字节流 SHA-256 + 大小」，
 * 使下一轮同步能证明该对象已在远端、跳过重传，从断点续传。台账按
 * remoteKey（账号 + 远端库 URL）失效；成功收尾后按当前工作区裁剪。
 * -------------------------------------------------------------------- */

/** 按传输大小放宽超时：请求体或响应 Content-Length 无大小时用基准值；有大小按
 * 256KB/s 悲观速率 + 15s 余量，封顶 10 分钟防止连接真挂死。这只是「放弃等
 * 待的最后期限」，不影响实际传输速度——客户端不做任何限速。 */
function requestTimeoutMs(bodySize, baseMs) {
  const base = Number.isFinite(Number(baseMs)) && Number(baseMs) > 0 ? Number(baseMs) : 30000;
  const size = Number(bodySize);
  if (!Number.isFinite(size) || size <= 0) return base;
  return Math.min(600000, Math.max(base, Math.ceil(size / 262144) * 1000 + 15000));
}

function assetLedgerRemoteKey(remoteOptions) {
  return String(remoteOptions && remoteOptions.user || '') + '\n' + String(remoteOptions && remoteOptions.fileUrl || '');
}

/** 解析台账文件内容；结构无效或 remoteKey 不符（换账号/换远端目录）时返回空台账 */
function loadAssetLedgerValue(value, remoteKey) {
  const fresh = { version: 1, remoteKey: remoteKey, assets: {}, pacing: loadPacingValue(value && value.pacing) };
  if (!value || typeof value !== 'object' || !value.assets || typeof value.assets !== 'object') return fresh;
  if (value.remoteKey !== remoteKey) return fresh;
  const assets = {};
  Object.keys(value.assets).forEach(function (cloudName) {
    const entry = value.assets[cloudName];
    if (!entry || typeof entry !== 'object' || !/^[a-f0-9]{64}$/.test(String(entry.hash || ''))) return;
    const size = entry.size == null ? null : Number(entry.size);
    if (size != null && (!isFinite(size) || size < 0)) return;
    assets[String(cloudName)] = { hash: String(entry.hash).toLowerCase(), size: size == null ? null : Math.trunc(size) };
  });
  return { version: 1, remoteKey: remoteKey, assets: assets, pacing: loadPacingValue(value.pacing) };
}

/** cloudName 的清单成员判断（%XX 容错）：PROPFIND 清单里的名字经过
 *  decodeURIComponent，而资产登记名可能是未编码原文（文件名含 % 等字符时
 *  两侧形态不同）。查询侧同时尝试原始串与解码串，避免「每轮幻影重传」。 */
function cloudNameInSet(set, name) {
  if (!set || typeof set.has !== 'function') return false;
  if (typeof name !== 'string' || !name) return false;
  if (set.has(name)) return true;
  try {
    const decoded = decodeURIComponent(name);
    return decoded !== name && set.has(decoded);
  } catch (error) { return false; }
}

/** 台账能否证明该对象已在远端（同一字节流成功 PUT 过）。只要有真实/派生的
 *  远端清单且其中没有该对象，一律不采信台账、照常上传——包括清单为空的
 *  情况（对象确实都不在了）。只有拿不到清单（null）时才退回台账断点续传。 */
function assetLedgerProof(ledger, cloudName, hash, size, knownRemoteAssets) {
  const entry = ledger && ledger.assets && ledger.assets[String(cloudName || '')];
  if (!entry || entry.hash !== String(hash || '').toLowerCase()) return false;
  if (entry.size != null && size != null && entry.size !== size) return false;
  if (knownRemoteAssets && !cloudNameInSet(knownRemoteAssets, cloudName)) return false;
  return true;
}

function recordAssetLedger(ledger, cloudName, hash, size) {
  ledger.assets[String(cloudName)] = { hash: String(hash).toLowerCase(), size: size, at: Date.now() };
}

/** 按当前工作区裁剪台账，只保留仍被引用的云端对象，避免无限增长 */
function pruneAssetLedger(ledger, keepNames) {
  const assets = {};
  Object.keys(ledger.assets).forEach(function (cloudName) {
    if (keepNames.has(cloudName)) assets[cloudName] = ledger.assets[cloudName];
  });
  ledger.assets = assets;
  return ledger;
}

/** 附件本机签名：记录时对应的 cloudHash + size + mtimeMs 截断，即
 * attachments.syncSignature 的格式。cloudHash 编进签名：另一台设备改了
 * 同一附件（合并采纳远端 cloudHash 而本机签名沿用）时旧签名自动失效，
 * 退回逐字节核对，避免漏掉本该重传的差异。 */
function assetLocalSignature(stat, cloudHash) {
  return String(cloudHash || '').toLowerCase() + ':' + stat.size + ':' + Math.trunc(stat.mtimeMs);
}

/** 签名缓存判定：本机签名（含记录时的 cloudHash）与上次核对记录一致、
 * 云端哈希在册、大小相容、远端清单不缺该对象时，可免读盘重哈希直接按
 * 「已核对」处理（判定口径与逐字节核对的上传分支严格互补）。localSize
 * 传 null 表示目录签名（快照确定性 ZIP：清单一致 ⇒ 字节一致），不做
 * 大小比对。 */
function assetSignatureUnchanged(asset, signature, cloudName, knownRemoteAssets, localSize) {
  if (!asset || !cloudName || !asset.syncSignature || asset.syncSignature !== signature) return false;
  if (!String(asset.cloudHash || '').toLowerCase()) return false;
  if (asset.cloudSize != null && localSize != null && Number(asset.cloudSize) !== localSize) return false;
  if (knownRemoteAssets instanceof Set && !knownRemoteAssets.has(cloudName)) return false;
  return true;
}

module.exports = {
  createIntegrations, extractFirstPdfFromZip, zipStoreEntries, extractZipAll, storeFileInto, storeDirInto, resolveSnapshotEntry,
  assetLedgerRemoteKey, loadAssetLedgerValue, assetLedgerProof, recordAssetLedger, pruneAssetLedger,
  assetLocalSignature, assetSignatureUnchanged, requestTimeoutMs
};

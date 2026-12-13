'use strict';

const { app, BrowserWindow, dialog, ipcMain, net, safeStorage, shell } = require('electron');
const { spawn } = require('node:child_process');
const fs = require('node:fs/promises');
const path = require('node:path');
const { createLibraryStorage } = require('./storage.js');
const { createLibraryDb } = require('./db.js');
const { createIntegrations } = require('./integrations.js');
const { createBridgeServer } = require('./bridge-server.js');
const { createResearchDb } = require('./research-db.js');
const { createResearchNet } = require('./research-net.js');
const { createResearchEmbedder } = require('./research-build.js');
const { createAgentNet } = require('./agent-net.js');
const { createEmbedService } = require('./embed-net.js');
const { createSessions } = require('./sessions.js');
const { createDataPathManager } = require('./data-paths.js');
const { createBackupManager } = require('./backup.js');
const { createWebFetchNet } = require('./webfetch-net.js');
const { createUpdateManager } = require('./update-check.js');
const { createReleaseFetcher } = require('./update-release.js');
/* 界面语言：与渲染层共用 js/i18n.js + js/i18n-en.js（UMD 双出口）。
 * 键 = 中文源串；语言存 settings 表 uiLang（渲染层切换时经 settings:set 写入）。 */
const LitI18n = require('../js/i18n.js');
require('../js/i18n-en.js');
const T = LitI18n.t.bind(LitI18n);

/* IPC 域模块：全部 handler 注册按域拆在 electron/ipc/ 下（通道/行为与拆分前逐字一致）。
 * ctx 是跨模块共享的可变状态单例——main.js 启动装配写入、域模块在 handler 被调用时读取
 * （晚绑定约定与理由见 ipc/context.js 头注释）。 */
const ctx = require('./ipc/context.js');
const { registerAll } = require('./ipc');
const { agentSessionsRoot } = require('./ipc/agent.js');
const agentOutputs = require('../js/agentoutputs.js');
const { scheduleAutoEmbed } = require('./ipc/research.js');
const { openAccessPdfDir } = require('./ipc/api.js');
const { itemAttachmentDir } = require('./item-storage.js');
const startupLog = ctx.startupLog;

function ignoreBrokenPipe(stream) {
  stream.on('error', function (error) {
    if (error && error.code === 'EPIPE') return;
    throw error;
  });
}

ignoreBrokenPipe(process.stdout);
ignoreBrokenPipe(process.stderr);

const SMOKE_TEST = process.env.LITBOARD_SMOKE_TEST === '1';
// M4 分段计时起点：主进程模块加载时刻
const BOOT_T0 = Date.now();

// 启动诊断日志的实现随 IPC 域拆分移至 ipc/context.js（全进程唯一实例：
// 整文件重写式日志，两份实例会互相覆盖）；main.js 经上方 ctx.startupLog 别名调用。

const hasSingleInstanceLock = app.requestSingleInstanceLock();
let bootstrapUserData = '';
if (!hasSingleInstanceLock) {
  startupLog(T('single-instance lock NOT acquired（已有实例在运行或残留），本次启动静默退出'));
  app.quit();
} else {
  startupLog('single-instance lock acquired');
  bootstrapUserData = app.getPath('userData');
  ctx.dataPathManager = createDataPathManager({ defaultDir: bootstrapUserData });
  ctx.dataPathState = ctx.dataPathManager.prepareAtStartup();
  ctx.setStartupLogFile(path.join(ctx.dataPathState.configDir, 'litboard-startup.log'));
  startupLog('data paths ready, config=' + ctx.dataPathState.configDir + ' library=' + ctx.dataPathState.libraryDir +
    (ctx.dataPathState.fatalError ? ' FATAL: ' + ctx.dataPathState.migrationError : ''));
  if (!ctx.dataPathState.fatalError) {
    // 必须在 ready/BrowserWindow 之前设置，Chromium 的 Local Storage、Preferences
    // 与 session 数据才会随“配置目录”一起迁移。
    app.setPath('userData', ctx.dataPathState.configDir);
    app.setPath('sessionData', ctx.dataPathState.configDir);
  }
}

/* 子系统实例统一挂在 ctx（ipc/ipc 域模块调用时读取）；main.js 侧只有 mainWindow
 * 保留本地引用——createWindow 是唯一赋值点，与 ctx.mainWindow 同时写入（单点镜像）。 */
let mainWindow = null;

/* M4 分段计时：主进程启动 → 首个窗口 did-finish-load 的毫秒数。必须在 did-finish-load
 * 事件发生那一刻定格（createWindow 里的共享 once 处理器）；此前在整段 smoke 断言之后
 * 取值，量到的是「启动 + 全部断言」的耗时，与指标名义不符。 */
let bootToFinishLoadMs = 0;
// 渲染进程崩溃自动 reload 次数（同会话累计；上限防崩溃循环）
let rendererCrashReloads = 0;
// did-finish-load 后的启动维护链是否已调度（会话级一次；activate 重建窗口不重复跑）
let postLoadMaintenanceStarted = false;

/* 深链只接受文献定位或登记文件身份，文件路径由主进程在点击时解析。 */
function parseLitboardUrl(raw) {
  if (agentOutputs.parse(raw)) return { outputUrl: raw };
  try {
    const url = new URL(String(raw || ''));
    if (url.protocol !== 'litboard:') return null;
    if (url.hostname.toLowerCase() !== 'open') return null;
    const match = /^\/paper\/([A-Za-z0-9_-]{1,120})$/.exec(url.pathname);
    if (!match) return null;
    const validId = function (v) { return /^[A-Za-z0-9_-]{1,120}$/.test(String(v || '')) ? String(v) : ''; };
    const page = Number(url.searchParams.get('page'));
    return {
      paperId: match[1],
      attachmentId: validId(url.searchParams.get('attachment')),
      annotationId: validId(url.searchParams.get('annotation')),
      page: Number.isFinite(page) && page > 0 ? Math.trunc(page) : 0
    };
  } catch (error) { return null; }
}

function openLitboardTarget(raw) {
  const target = parseLitboardUrl(raw);
  if (!target) return false;
  if (mainWindow && !mainWindow.isDestroyed()) {
    mainWindow.webContents.send('app:open-target', target);
    return true;
  }
  pendingOpenTarget = target;
  return true;
}

let pendingOpenTarget = null;

if (hasSingleInstanceLock) {
  app.on('second-instance', function (event, argv) {
    startupLog(T('second-instance：另一次启动被本实例接管') +
      (mainWindow && !mainWindow.isDestroyed() ? '' : T('（但本实例当前没有窗口！）')));
    // Windows 下 litboard:// 拉起经 second-instance argv 传入
    (Array.isArray(argv) ? argv : []).forEach(function (arg) {
      if (String(arg).indexOf('litboard://') === 0) openLitboardTarget(arg);
    });
    if (!mainWindow || mainWindow.isDestroyed()) return;
    if (mainWindow.isMinimized()) mainWindow.restore();
    mainWindow.show();
    mainWindow.focus();
  });
}

async function finishSmokeTest(payload, exitCode) {
  if (process.env.LITBOARD_SMOKE_RESULT) {
    await fs.writeFile(process.env.LITBOARD_SMOKE_RESULT, JSON.stringify(payload, null, 2), 'utf8');
  }
  app.exit(exitCode);
}

function safeExternalUrl(raw) {
  try {
    const url = new URL(raw);
    return url.protocol === 'https:' || url.protocol === 'http:' ? url.href : '';
  } catch (error) { return ''; }
}

function createWindow() {
  mainWindow = ctx.mainWindow = new BrowserWindow({
    show: !SMOKE_TEST,
    width: 1280,
    height: 820,
    minWidth: 1080,
    minHeight: 600,
    backgroundColor: '#f9f9f7',
    icon: path.join(__dirname, '..', 'build', 'icon.ico'),
    autoHideMenuBar: true,
    frame: false,
    webPreferences: {
      preload: path.join(__dirname, 'preload.js'),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: true,
      backgroundThrottling: !SMOKE_TEST // smoke 截图需要隐藏窗口也正常绘制
    }
  });

  mainWindow.webContents.once('did-finish-load', function () {
    // M4 分段计时：真·「主进程启动 → 页面加载完成」在这一刻定格（smoke 的 result.mainBootMs
    // 读这里记录的值，而不是在断言跑完后现取）。
    bootToFinishLoadMs = Date.now() - BOOT_T0;
    startupLog('did-finish-load +' + bootToFinishLoadMs + 'ms（主进程启动→页面加载完成）');
    // 启动维护链（延迟完整性校验 / 旧存储迁移 / 到期备份）：窗口可用之后再跑，
    // 不再挡住窗口创建与首帧（见 runPostLoadMaintenance）。
    schedulePostLoadMaintenance();
    // 启动时经命令行传入的 litboard:// 深链：窗口与渲染层就绪后派发
    if (pendingOpenTarget) {
      mainWindow.webContents.send('app:open-target', pendingOpenTarget);
      pendingOpenTarget = null;
    }
  });

  // 渲染进程崩溃恢复：OOM/崩溃后的白屏死窗口会一直占着单实例锁。记 startupLog（reason/
  // exitCode）并自动 reload；同会话最多 3 次防崩溃循环，超过则 dialog 告知后退出。
  // clean-exit（正常关窗/退出路径的渲染进程收尾）不算崩溃，直接忽略。
  mainWindow.webContents.on('render-process-gone', function (_event, details) {
    const reason = (details && details.reason) || 'unknown';
    const exitCode = details && details.exitCode;
    startupLog('render-process-gone: reason=' + reason + ' exitCode=' + exitCode +
      ' reloads=' + rendererCrashReloads);
    if (reason === 'clean-exit' || quitting || quitApproved || ctx.forceQuitNext) return;
    if (mainWindow.isDestroyed()) return;
    if (SMOKE_TEST) {
      // smoke 有独立失败报告路径；崩溃时直接失败退出，reload 只会把断言流程搅成假挂起
      app.exit(1);
      return;
    }
    if (rendererCrashReloads >= 3) {
      dialog.showErrorBox('LitBoard',
        T('窗口渲染进程反复崩溃（本会话已自动重载 3 次），应用即将退出。\n\n') +
        T('最近一次崩溃：') + 'reason=' + reason + '，exitCode=' + exitCode + '\n' +
        T('详细信息见配置目录下的 litboard-startup.log。'));
      app.exit(1);
      return;
    }
    rendererCrashReloads++;
    mainWindow.webContents.reload();
  });
  // 渲染层事件循环长时间无响应只落日志（不弹窗打扰），供事后定位
  mainWindow.webContents.on('unresponsive', function () {
    startupLog('renderer unresponsive（渲染层事件循环阻塞超过 Electron 默认阈值）');
  });

  if (SMOKE_TEST) require('./smoke/index.js').register(mainWindow, ctx,
    () => bootToFinishLoadMs || (Date.now() - BOOT_T0), finishSmokeTest);

  // 无边框窗口：把最大化状态推给渲染层，用于切换窗口控制按钮图标
  mainWindow.on('maximize', function () {
    if (!mainWindow.isDestroyed()) mainWindow.webContents.send('window:maximize-changed', true);
  });
  mainWindow.on('unmaximize', function () {
    if (!mainWindow.isDestroyed()) mainWindow.webContents.send('window:maximize-changed', false);
  });
  // M1：关闭前让渲染层完成本地保存收尾（见 askRendererToFinishBeforeClose）
  mainWindow.on('close', function (event) {
    if (quitApproved || ctx.forceQuitNext) return;
    event.preventDefault();
    if (closeWaiter) return; // 已有收尾在途，等它的结果
    askRendererToFinishBeforeClose();
  });

  mainWindow.webContents.setWindowOpenHandler(function (details) {
    const url = safeExternalUrl(details.url);
    if (url) shell.openExternal(url);
    return { action: 'deny' };
  });
  mainWindow.webContents.on('will-navigate', function (event, url) {
    if (url !== mainWindow.webContents.getURL()) {
      event.preventDefault();
      const external = safeExternalUrl(url);
      if (external) shell.openExternal(external);
    }
  });
  mainWindow.loadFile(path.join(__dirname, '..', 'index.html'));
}


let quitting = false;

/* M1 关闭收尾：窗口 close 被拦截后向渲染层请求保存收尾（等待「已持久化」而非「已入队」）。
 * app:close-ack 回报结果：ok=false 保存失败保留窗口（渲染层负责向用户确认）；用户在失败
 * 弹窗里确认放弃强退时，渲染层同样以 close-ack ok=true 放行（app.js → closeAck({ok:!!force})）。
 * 渲染层崩溃/无响应超时放行，避免出现无法退出的死锁。
 * 内部 relaunch（数据目录切换 / 备份恢复重启）置 forceQuitNext 直接放行——彼时数据库已切换，
 * 渲染层的保存收尾不再有意义。 */
let quitApproved = false;
let closeWaiter = null;
let sessionsFlushPromise = null; // R04：关闭时的会话冲刷，will-quit 清理链等待它
const CLOSE_ACK_TIMEOUT = 8000;

function proceedClose() {
  quitApproved = true;
  if (mainWindow && !mainWindow.isDestroyed()) mainWindow.close();
  else app.quit();
}

ipcMain.on('app:close-ack', function (_event, payload) {
  if (!closeWaiter) return;
  const waiter = closeWaiter;
  closeWaiter = null;
  clearTimeout(waiter.timer);
  if (payload && payload.ok === false) return; // 保存失败：窗口保留，渲染层负责向用户确认
  proceedClose();
});

function askRendererToFinishBeforeClose() {
  // 关闭收尾窗口期顺带冲刷 AI 会话（1s 防抖外的兜底；会话是用户成果，尽力不丢）。
  // R04：flushPromise 交给 will-quit 的清理链等待——冲刷失败/超时由既有的 8s 强退兜底，
  // 不再 fire-and-forget（否则「清理完成」可能先于磁盘写入发生）。
  sessionsFlushPromise = ctx.agentSessions ? ctx.agentSessions.flushAll().catch(function (error) {
    startupLog('session flushAll on close failed: ' + (error && error.message || error));
  }) : null;
  if (!mainWindow || mainWindow.isDestroyed() || mainWindow.webContents.isDestroyed()) {
    proceedClose();
    return;
  }
  const timer = setTimeout(function () {
    if (!closeWaiter) return;
    closeWaiter = null;
    proceedClose();
  }, CLOSE_ACK_TIMEOUT);
  closeWaiter = { timer: timer };
  mainWindow.webContents.send('app:close-request');
}

app.on('will-quit', function (event) {
  if (quitting || !ctx.libraryDb) return;
  quitting = true;
  event.preventDefault();
  startupLog('will-quit: closing (db checkpoint / backup / bridge stop)');
  if (ctx.wordBridgeInstance) ctx.wordBridgeInstance.stop();
  let finished = false;
  const done = function () {
    if (finished) return;
    finished = true;
    startupLog('will-quit: cleanup done, exiting');
    const closeDb = function () {
      // 调研库（research.db/vec.db）同步关闭，退出时正常 WAL checkpoint；
      // try/catch 守卫不影响既有退出流程与 8s 强退兜底
      if (ctx.researchDb) {
        try { ctx.researchDb.close(); } catch (error) {
          startupLog('will-quit: research db close failed: ' + (error && error.message || error));
        }
        ctx.researchDb = null;
      }
      ctx.libraryDb.close().finally(function () { app.exit(0); });
    };
    // R04：等关闭窗口期启动的会话冲刷完成（有 8s 强退兜底，不会无限等）
    const afterSessions = function () {
      if (ctx.bridgeServer) ctx.bridgeServer.stop().then(closeDb, closeDb);
      else closeDb();
    };
    if (sessionsFlushPromise) sessionsFlushPromise.then(afterSessions, afterSessions);
    else afterSessions();
  };
  // 硬兜底：cleanup 若因文件锁/IO 永不结束，8 秒后强制退出，
  // 绝不留下「进程活着但没有窗口」的僵尸占着单实例锁
  const killTimer = setTimeout(function () {
    startupLog('will-quit: cleanup timed out after 8s, force exit');
    app.exit(0);
  }, 8000);
  if (typeof killTimer.unref === 'function') killTimer.unref();
  if (mainWindow && !mainWindow.isDestroyed()) {
    const timer = setTimeout(done, 5000);
    ipcMain.once('app:quit-ack', function () { clearTimeout(timer); done(); });
    mainWindow.webContents.send('app:before-quit');
  } else {
    done();
  }
});

/* 数据目录迁移收尾：旧目录里常剩被别的进程短暂占用的运行时缓存（典型就是 Chromium 的
 * lockfile），启动那一刻删不掉。这里在运行期补删几次，通常几秒后就干净了——否则旧目录会
 * 永久留一个 0 字节小尾巴，用户只能靠反复重启去碰运气。 */
function scheduleDataDirCleanupRetries() {
  [3000, 10000, 30000, 90000, 240000].forEach(function (delay) {
    const timer = setTimeout(function () {
      try {
        if (!ctx.dataPathManager) return;
        const state = ctx.dataPathManager.getState();
        if (!state.cleanupPending && !state.runtimeSweepPending) return;
        ctx.dataPathState = ctx.dataPathManager.retryCleanup();
      } catch (error) {
        console.error('LitBoard pending data directory cleanup retry failed:', error);
      }
    }, delay);
    if (timer && typeof timer.unref === 'function') timer.unref();
  });
}

/* —— 启动维护链（did-finish-load 之后）——
 * 启动序列瘦身后，非关键路径（延迟完整性校验、旧存储迁移探测、到期备份）不再挡在
 * createWindow 前面：quick_check 是同步全页扫描、备份的同步段含 loadState 全库解析 +
 * wal_checkpoint(TRUNCATE)，它们在窗口创建前跑会直接推迟首帧，在渲染层加载期跑又会
 * 占住主进程消息泵。这里统一挪到「窗口加载完成 + 渲染层首屏就绪」之后串行执行。
 * 单实例锁与退出清理（will-quit 链）语义不变：维护链不参与关闭握手，timer 均 unref。 */
function schedulePostLoadMaintenance() {
  if (postLoadMaintenanceStarted) return;
  postLoadMaintenanceStarted = true;
  // 再延迟 5s：先让渲染层完成首屏与初始 IPC（library:load 等），避免重活正好压上加载期
  const timer = setTimeout(function () {
    runPostLoadMaintenance().catch(function (error) {
      startupLog('post-load maintenance failed: ' + (error && error.stack || error));
    });
  }, 5000);
  if (typeof timer.unref === 'function') timer.unref();
}

async function runPostLoadMaintenance() {
  const startedAt = Date.now();
  // 1) 延迟完整性校验：db.open({deferIntegrityCheck:true}) 腾出的启动时间在这里还账。
  //    防御式接线——旧版 db.js 没有该 API 时静默跳过（其打开路径的同步 quick_check 仍在）。
  if (ctx.libraryDb && typeof ctx.libraryDb.runDeferredIntegrityCheck === 'function') {
    const checkT0 = Date.now();
    try {
      await ctx.libraryDb.runDeferredIntegrityCheck();
      startupLog('deferred integrity check ok in ' + (Date.now() - checkT0) + 'ms');
    } catch (error) {
      await handleDeferredCorruption(error);
      return; // 恢复/退出流程已接管，后续维护无意义
    }
  }
  // 2) 旧 JSON 存储 / 旧全文缓存 → SQLite（一次性迁移，旧文件改名留底）。迁移发生在
  //    窗口就绪之后：迁到了数据要通知渲染层重载，否则升级用户的首屏还是旧空库。
  try {
    const state = ctx.dataPathState;
    const config = await ctx.integrations.getConfig();
    const customCacheDir = config.pdfCacheDir && path.isAbsolute(config.pdfCacheDir) ? config.pdfCacheDir : '';
    const seenPaths = new Set();
    const uniquePaths = function (values) {
      return values.filter(Boolean).filter(function (value) {
        const resolved = path.resolve(value);
        const key = process.platform === 'win32' ? resolved.toLowerCase() : resolved;
        if (seenPaths.has(key)) return false;
        seenPaths.add(key);
        return true;
      });
    };
    const migrated = [];
    const legacyDirs = uniquePaths([state.libraryDir, state.configDir, bootstrapUserData]);
    for (const directory of legacyDirs) {
      migrated.push(...await ctx.libraryDb.migrateLegacy(createLibraryStorage(directory), null));
    }
    seenPaths.clear();
    const cacheFiles = uniquePaths([customCacheDir && path.join(customCacheDir, 'pdftext.v1.json')]
      .concat(legacyDirs.map(function (directory) { return path.join(directory, 'pdftext.v1.json'); })));
    for (const cacheFile of cacheFiles) {
      migrated.push(...await ctx.libraryDb.migrateLegacy(null, cacheFile));
    }
    if (migrated.length) {
      console.log('LitBoard migrated legacy stores:', migrated.join(', '));
      if (mainWindow && !mainWindow.isDestroyed()) {
        mainWindow.webContents.send('library:externally-updated', { source: 'legacy-migration' });
      }
    }
  } catch (error) {
    console.error('LitBoard legacy migration failed:', error);
  }
  // 3) 到期备份 + 数据目录清扫重试 + 每小时完整备份巡检（原启动链里的非关键路径平移）
  ctx.libraryDb.backupIfDue(false).catch(function () {});
  scheduleDataDirCleanupRetries();
  // 完整备份：启动时检查一次，之后每小时检查；距上次成功超过 24 小时则自动备份
  ctx.backupManager.maybeAutoBackup().catch(function (error) {
    console.error('LitBoard auto backup at startup failed:', error);
  });
  setInterval(function () {
    ctx.backupManager.maybeAutoBackup().catch(function (error) {
      console.error('LitBoard auto backup failed:', error);
    });
  }, 60 * 60 * 1000);
  startupLog('post-load maintenance done in ' + (Date.now() - startedAt) + 'ms');
}

/* 延迟完整性校验发现损坏：走与启动路径同源的 fail-closed 处置——先关库句柄，再按
 * 「最新完整快照 → .bak 兜底」恢复（损坏文件原样隔离保留，绝不删除/覆盖）；成功则清
 * 同步基线并重启应用（数据库已切换，置 forceQuitNext 跳过渲染层保存收尾——与
 * backup:restore 的重启语义一致），无可恢复来源则 dialog 告知后退出。 */
async function handleDeferredCorruption(error) {
  startupLog('deferred integrity check FAILED: ' + (error && error.message || error));
  if (SMOKE_TEST) {
    await finishSmokeTest({ error: T('数据库损坏且无有效备份：') + (error && error.message || error) }, 1);
    return;
  }
  console.error('LitBoard database corrupted (deferred integrity check):', error && error.message || error);
  try { await ctx.libraryDb.close(); } catch (closeError) {}
  let restored = null;
  const attempt = await ctx.backupManager.restoreLatestValid();
  if (attempt.ok) restored = attempt;
  else {
    const legacy = await ctx.backupManager.restoreLegacyBak();
    if (legacy.ok) restored = legacy;
  }
  dialog.showErrorBox(T('LitBoard 数据库已损坏'),
    restored
      ? T('完整性校验发现数据库损坏，已从最近一次可用备份恢复，应用即将自动重启。\n\n') +
        T('损坏的主库/WAL/SHM 文件已原样隔离保留，不会被删除或覆盖。\n\n') + (error && error.message || error)
      : T('完整性校验发现数据库损坏，且没有找到可用的完整备份，应用即将退出。\n\n') +
        T('（损坏的主库/WAL/SHM 文件会原样保留，不会被删除或覆盖；下次启动时可选择备份目录重试恢复。）\n\n') +
        (error && error.message || error));
  if (restored) {
    // 数据库已切换到历史状态，旧的远端同步基线不再可信；下次同步必须重新建立基线
    await fs.rm(path.join(ctx.dataPathState.configDir, 'sync-base.json'), { force: true }).catch(function () {});
    setImmediate(function () {
      ctx.forceQuitNext = true;
      app.relaunch();
      app.quit();
    });
  } else {
    app.exit(1);
  }
}

if (hasSingleInstanceLock) app.whenReady().then(async function () {
  const dbOpenT0 = Date.now();
  startupLog('app ready, opening database…');
  // litboard:// 深链：注册协议（用户级）；本次启动经命令行传入的深链在窗口就绪后派发
  if (!SMOKE_TEST) {
    try { app.setAsDefaultProtocolClient('litboard'); } catch (error) {}
  }
  (Array.isArray(process.argv) ? process.argv : []).forEach(function (arg) {
    if (String(arg).indexOf('litboard://') === 0) openLitboardTarget(arg);
  });
  if (ctx.dataPathState.fatalError) {
    const message = ctx.dataPathState.migrationError + T('\n\n为避免打开错误或空白文献库，LitBoard 已停止启动。请恢复原目录后重试。');
    if (SMOKE_TEST) {
      await finishSmokeTest({ error: message }, 1);
    } else {
      dialog.showErrorBox(T('LitBoard 数据目录不可用'), message);
      app.exit(1);
    }
    return;
  }
  const configDir = ctx.dataPathState.configDir;
  const libraryDir = ctx.dataPathState.libraryDir;
  ctx.libraryDb = createLibraryDb(libraryDir);
  ctx.backupManager = createBackupManager({
    libraryDir: libraryDir,
    configDir: configDir,
    dataPathManager: ctx.dataPathManager,
    getDb: function () { return ctx.libraryDb; },
    // M9 二期：快照附带调研库身份核（getter 延迟到创建快照时才读 researchDb）
    getResearchIdentity: function () { return ctx.researchDb ? ctx.researchDb.exportIdentityCore() : null; }
  });
  try {
    // deferIntegrityCheck：把打开路径里的同步 quick_check（全页扫描）推迟到窗口加载完成后
    // 的维护链执行（runPostLoadMaintenance），不让它挡住窗口创建。旧版 db.js 忽略该参数，
    // 同步 quick_check 仍在打开时执行——调用点无需分叉。损坏处置在两条路径上等价
    // （fail-closed：快照 → .bak → 用户选目录/退出，绝不静默覆盖）。
    await ctx.libraryDb.open({ deferIntegrityCheck: true });
    startupLog('database open done in ' + (Date.now() - dbOpenT0) + 'ms');
    // 主进程界面语言跟随上次保存的选择（渲染层启动后也会实时推 uiLang）
    LitI18n.setLang(String(ctx.libraryDb.getSetting('uiLang') || ''), { persist: false });
  } catch (error) {
    startupLog('database open FAILED: ' + (error && error.message || error));
    if (error.code !== 'LITBOARD_DB_CORRUPT') throw error;
    // 数据库损坏：绝不删除/覆盖损坏文件；按「最新完整快照 → .bak 兼容兜底 → 用户选目录/退出」恢复
    console.error('LitBoard database corrupted:', error.message);
    let recovered = false;
    const attempt = await ctx.backupManager.restoreLatestValid();
    if (attempt.ok) { recovered = true; }
    else {
      const legacy = await ctx.backupManager.restoreLegacyBak();
      if (legacy.ok) { recovered = true; }
    }
    while (!recovered) {
      if (SMOKE_TEST) {
        await finishSmokeTest({ error: T('数据库损坏且无有效备份：') + error.message }, 1);
        return;
      }
      const choice = await dialog.showMessageBox({
        type: 'error',
        title: T('LitBoard 数据库已损坏'),
        message: T('LitBoard 数据库已损坏，且没有找到可用的完整备份。\n\n') + error.message +
          T('\n\n您可以手动选择包含 LitBoard 备份快照的目录重试恢复，或退出应用。') +
          T('\n（损坏的主库/WAL/SHM 文件会原样保留，不会被删除或覆盖。）'),
        buttons: [T('选择备份目录…'), T('退出')],
        defaultId: 0,
        cancelId: 1
      });
      if (choice.response !== 0) { app.exit(1); return; }
      const picked = await dialog.showOpenDialog({
        title: T('选择包含 LitBoard 备份快照（snapshots 目录）的文件夹'),
        properties: ['openDirectory']
      });
      if (picked.canceled || !picked.filePaths[0]) { app.exit(1); return; }
      const restored = await ctx.backupManager.restoreLatestValid(picked.filePaths[0]);
      if (restored.ok) { recovered = true; }
      else {
        await dialog.showMessageBox({
          type: 'error', title: T('备份不可用'),
          message: T('所选目录中没有可用的备份快照：') + (restored.error || '') + T('\n\n可重新选择目录，或退出应用。')
        });
      }
    }
    if (recovered) await fs.rm(path.join(configDir, 'sync-base.json'), { force: true }).catch(function () {});
    // 还原成功后重新打开；仍失败则停止启动，绝不静默继续空白库
    try {
      await ctx.libraryDb.open({ deferIntegrityCheck: true });
    } catch (openError) {
      console.error('LitBoard database still unusable after restore:', openError);
      if (SMOKE_TEST) await finishSmokeTest({ error: String(openError && openError.message || openError) }, 1);
      else {
        dialog.showErrorBox(T('LitBoard 启动失败'),
          String(openError && openError.message || openError) + T('\n\n已停止启动；损坏文件保留在文献库目录中。'));
        app.exit(1);
      }
      return;
    }
    console.warn('LitBoard database was damaged and has been restored from a full snapshot.');
  }
  ctx.integrations = createIntegrations({
    readWorkspace: function () { return ctx.libraryDb.loadState(); },
    baseDir: configDir,
    homeDir: app.getPath('home'),
    appDataDir: app.getPath('appData'),
    safeStorage: safeStorage,
    // 坚果云 WebDAV 限流节流（免费/专业档位由设置页 nutstorePacing 控制）
    pacing: true,
    fetch: function (url, init) { return net.fetch(url, init); },
    notify: function (channel, payload) {
      if (mainWindow && !mainWindow.isDestroyed()) mainWindow.webContents.send(channel, payload);
    }
  });
  // 调研助手子系统：调研库（<configDir>/research，受管目录）+ 检索/LLM 网络 + 会话存储。
  // 初始化失败不阻断启动（handlers 带 null 守卫，设置页可见错误）。
  try {
    ctx.researchDb = createResearchDb({ dir: path.join(configDir, 'research') });
    const { createChineseBrowserSearch } = require('./chinese-search-browser.js');
    ctx.researchNet = createResearchNet({
      browserSearch: createChineseBrowserSearch({ BrowserWindow, getParent: () => mainWindow }),
      fetch: function (url, init) { return net.fetch(url, init); },
      getConfig: function () { return ctx.integrations.getResearchRuntimeConfig(); }
    });
    // M9-4：科研网页检索（TinyFish；默认关 + 出境告知确认后才可用，双端把关）
    ctx.webFetchNet = createWebFetchNet({
      fetch: function (url, init) { return net.fetch(url, init); },
      getConfig: function () { return ctx.integrations.getResearchRuntimeConfig(); }
    });
    ctx.agentNet = createAgentNet({
      fetch: function (url, init) { return net.fetch(url, init); },
      getConfig: function () { return ctx.integrations.getResearchRuntimeConfig(); },
      // 「服务商 + 模型」清单：设置页按 providerId 测试连接/拉取模型时，由主进程解该服务商
      // 自己存的 Key（用户没重填也要能测；明文不出主进程）
      getProvider: function (id) { return ctx.integrations.getAgentProviderRuntime(id); },
      // 出网身份：OpenCode 等网关要求客户端自带 User-Agent（通用 HTTP 库名会被区别对待）
      userAgent: 'LitBoard/' + app.getVersion(),
      notify: function (channel, payload) {
        if (mainWindow && !mainWindow.isDestroyed()) mainWindow.webContents.send(channel, payload);
      },
    });
    // 调研库向量模型的统一出网层（AI 助手语义检索工具 / 段落找文献向量召回 / 空闲增量构建
    // 三条链共用；用量记账随服务走，重启从 settings 恢复）
    ctx.embedService = createEmbedService({
      fetch: function (url, init) { return net.fetch(url, init); },
      getConfig: function () { return ctx.integrations.getResearchRuntimeConfig(); },
      userAgent: 'LitBoard/' + app.getVersion(),
      initialUsage: (function () {
        try { return JSON.parse(ctx.libraryDb.getSetting('embedUsageTotals') || 'null'); } catch (error) { return null; }
      })(),
      persistUsage: function (totals) {
        try { ctx.libraryDb.setSetting('embedUsageTotals', JSON.stringify(totals)); } catch (error) {}
        return Promise.resolve();
      }
    });
    ctx.agentSessions = createSessions({
      rootDir: agentSessionsRoot(),
      trashItem: function (dir) { return shell.trashItem(dir); },
      log: function (message) { startupLog('sessions: ' + message); }
    });
    await ctx.researchDb.open();
    // R19 临时全文链：清扫上次异常退出可能残留的临时 PDF（正常路径抽取完即删，目录应为空）
    await fs.rm(path.join(ctx.dataPathState.configDir, 'tmp-fulltext'), { recursive: true, force: true }).catch(function () {});
    // 二期：调研库向量构建器（空闲调度；向量模型配置就绪即由 60s 巡检自动增量构建）
    ctx.researchEmbedder = createResearchEmbedder({
      researchDb: ctx.researchDb,
      embed: ctx.embedService,
      // R14：失败批次的持久标记存 settings 表——巡检/入库触发改走 maybeAutoBuild，
      // 见到标记就跳过，直到用户手动「构建」清除（失败不自动重试计费）
      getSetting: function (key) { return ctx.libraryDb.getSetting(key); },
      setSetting: function (key, value) { return ctx.libraryDb.setSetting(key, value); },
      isIdle: function () { return (Date.now() - ctx.lastLibraryWriteAt > 8000) && !ctx.syncInFlight; },
      notify: function (channel, payload) {
        if (mainWindow && !mainWindow.isDestroyed()) mainWindow.webContents.send(channel, payload);
      },
      log: function (message) { startupLog('embed: ' + message); }
    });
    setInterval(function () {
      scheduleAutoEmbed();
    }, 60000).unref();
  } catch (error) {
    startupLog('research subsystem init FAILED: ' + (error && error.message || error));
    ctx.researchDb = null;
  }
  // 旧 JSON 存储 / 旧全文缓存 → SQLite 的一次性迁移、到期备份与清扫重试，
  // 已平移到窗口 did-finish-load 之后的维护链（runPostLoadMaintenance）：
  // 它们的同步段（迁移探测的 fs 扫描、备份的 loadState + wal_checkpoint）不再
  // 挡在 createWindow 前面，也不与渲染层初始加载抢主进程消息泵。
  const pendingRebase = ctx.dataPathManager.pendingRebase();
  if (pendingRebase) {
    try {
      const rebased = ctx.dataPathManager.rebaseWorkspacePaths(
        ctx.libraryDb.loadState(), pendingRebase.fromConfigDir, pendingRebase.toConfigDir);
      if (rebased.changed) ctx.libraryDb.saveState(rebased.workspace);
      ctx.dataPathState = ctx.dataPathManager.completeRebase();
    } catch (error) {
      // 保留 pendingRebase；下次启动会重试，原目录也仍保留，避免丢失附件引用。
      console.error('LitBoard managed path rebase failed:', error);
      ctx.dataPathState = ctx.dataPathManager.getState();
    }
  }
  // 到期备份（backupIfDue）、数据目录清扫重试、每小时完整备份巡检：
  // 已平移到 did-finish-load 之后的维护链（runPostLoadMaintenance），不再排在窗口创建前
  registerAll();
  // 应用自动更新：发现更高版本即后台预下载安装包（SHA-256 校验 + 单份缓存），
  // 就绪后通知渲染层；点「立即更新」直接拉起 NSIS 安装界面并退出本应用。
  ctx.updateManager = createUpdateManager({
    getConfigDir: function () { return ctx.dataPathState.configDir; },
    currentVersion: app.getVersion(),
    isPackaged: app.isPackaged,
    isPortable: !!process.env.PORTABLE_EXECUTABLE_FILE,
    fetchRelease: createReleaseFetcher((url, init) => net.fetch(url, init)),
    fetchText: async function (url) {
      const response = await net.fetch(url, { headers: { 'User-Agent': 'LitBoard' }, signal: AbortSignal.timeout(30000) });
      if (!response.ok) throw new Error(T('读取安装包校验清单失败') + ' · HTTP ' + response.status);
      return response.text();
    },
    netFetch: function (url, init) { return net.fetch(url, init); },
    spawnInstaller: function (file) {
      spawn(file, [], { detached: true, stdio: 'ignore' }).unref();
    },
    revealPath: function (file) { shell.showItemInFolder(file); },
    requestQuit: function () {
      setImmediate(function () {
        if (mainWindow && !mainWindow.isDestroyed()) mainWindow.close();
        else app.quit();
      });
    },
    sendStatus: function (status) {
      if (mainWindow && !mainWindow.isDestroyed()) mainWindow.webContents.send('update:status', status);
    },
    log: startupLog
  });
  // 启动清扫（含「装完新版自动删安装包」）后静默自检一次；离线/失败只落日志不打扰。
  // 之后每 6 小时复查一次：应用常开时新发布的版本也能在会话内发现并提示（含启动时离线、
  // 稍后才联网的场景）。checkNow 对「下载中/已就绪」自带去重不会重复下载，渲染层 toast
  // 按版本去重，复查不会重复打扰。
  ctx.updateManager.init().then(function () {
    const silentUpdateCheck = function () {
      ctx.updateManager.checkNow().catch(function (error) {
        startupLog('auto update check failed: ' + (error && error.message || error));
      });
    };
    const updateTimer = setTimeout(silentUpdateCheck, 8000);
    if (updateTimer.unref) updateTimer.unref();
    setInterval(silentUpdateCheck, 6 * 60 * 60 * 1000);
  }).catch(function (error) { startupLog('update manager init failed: ' + (error && error.message || error)); });
  // 浏览器扩展桥接服务（仅 127.0.0.1）
  // 主进程网络出口：OpenAlex DOI 补全（api.openalex.org）；知网 PDF 走的浏览器会话，不直连知网。
  ctx.bridgeServer = createBridgeServer({
    libraryDb: ctx.libraryDb,
    fetch: function (url, init) { return net.fetch(url, init); },
    // 扩展抓取的 PDF 一律落受管目录，避免把文献库附件散落到不受 LitBoard 管理的位置。
    resolveDownloadDir: async function (paperId) {
      return paperId ? itemAttachmentDir(ctx.dataPathState.configDir, paperId) : openAccessPdfDir();
    },
    onSaved: function (info) {
      if (mainWindow && !mainWindow.isDestroyed()) {
        mainWindow.webContents.send('library:externally-updated', {
          paperId: info.paperId,
          title: info.paper && info.paper.title,
          duplicated: info.duplicated,
          pdfAttached: info.pdfAttached
        });
      }
    }
  });
  // 先建立桥接对象再加载渲染页：页面启动时的“当前文件夹”上报不能落到 null。
  createWindow();
  startupLog('main window created');
  ctx.bridgeServer.start().then(function (status) {
    if (status.running) console.log('LitBoard bridge listening on 127.0.0.1:' + status.port);
  }).catch(function (error) { console.error('LitBoard bridge failed:', error); });
  app.on('activate', function () {
    if (BrowserWindow.getAllWindows().length === 0) createWindow();
  });
}).catch(function (error) {
  startupLog('startup FAILED: ' + (error && error.stack || error));
  console.error('LitBoard startup failed:', error);
  if (SMOKE_TEST) finishSmokeTest({ error: String(error && error.message || error) }, 1);
  else {
    dialog.showErrorBox(T('LitBoard 启动失败'), String(error && error.message || error));
    app.exit(1);
  }
});

app.on('window-all-closed', function () {
  startupLog('window-all-closed');
  if (process.platform !== 'darwin') app.quit();
});

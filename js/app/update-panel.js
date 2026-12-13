/* """检查更新与版本展示。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).updatePanel = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, desktop, $, toast } = ports;

  // 应用更新：主进程在后台预下载并校验安装包（状态机见 electron/update-check.js），
  // 这里只把状态映射成按钮与提醒；就绪的 toast 按版本去重，重启后仍能再次提醒。
  var appUpdateToastKey = '';
  var manualUpdatePending = false;

  function applyAppUpdate() {
    if (!desktop || !desktop.applyAppUpdate) return;
    desktop.applyAppUpdate().then(function (result) {
      if (result && result.ok && result.mode === 'installer') {
        toast(T('正在退出并启动安装程序…'));
      } else if (result && result.ok && result.mode === 'reveal') {
        toast(T('便携版已下载到本机，关闭 LitBoard 后用新文件替换旧文件即可完成更新。'), 8000);
      } else {
        toast(T('更新尚未就绪，请先检查更新'));
      }
    }).catch(function (error) {
      toast(T('⚠ 启动安装程序失败：') + (error && error.message || error));
    });
  }

  // 顶栏按钮带图标，状态文案只写 <span class="btn-label">——整按钮 textContent 会抹掉图标
  function setUpdateButtonLabel(text) {
    var button = $('#topbar-check-update');
    if (!button) return;
    var label = button.querySelector('.btn-label');
    if (label) label.textContent = text;
    else button.textContent = text;
  }

  function describeUpdateStatus(status, manual) {
    if (!status) return;
    ports.appUpdateState = status;
    var failed = status.status === 'error', link = $('#topbar-update-download');
    var reason = failed ? T('⚠ 检查更新失败：') + status.error : '';
    link.hidden = !failed;
    link.title = reason;
    $('#topbar-check-update').title = failed ? reason : T('检查更新');
    if (failed && (manual || manualUpdatePending)) {
      if (appUpdateToastKey !== reason) toast(reason, 20000, { label: T('手动下载'), fn: function () { link.click(); } });
      appUpdateToastKey = reason;
    }
    if (failed || status.status === 'ready' || status.status === 'up-to-date' || status.packaged === false) manualUpdatePending = false;
    if (status.packaged === false) {
      if (manual) { link.hidden = false; toast(T('开发版跳过自动更新，可到发布页手动下载。')); }
      return;
    }
    if (status.status === 'ready') {
      setUpdateButtonLabel(T('立即更新 ') + status.version);
      var readyKey = 'ready:' + status.version;
      if (appUpdateToastKey !== readyKey) {
        appUpdateToastKey = readyKey;
        toast(T('LitBoard 新版本 ') + status.version + T(' 已下载完成，点击即可更新'), 30000, {
          label: T('立即更新'),
          fn: applyAppUpdate
        });
      }
    } else if (status.status === 'downloading') {
      var pct = status.progress && status.progress.total
        ? Math.floor(100 * status.progress.done / status.progress.total) + '%'
        : '…';
      setUpdateButtonLabel(T('下载新版 ') + status.version + '（' + pct + '）');
      if (manual) toast(T('发现 LitBoard 新版本 ') + status.version + T('，正在后台下载安装包…'));
    } else if (status.status === 'available') {
      setUpdateButtonLabel(T('下载新版 ') + status.version);
      var availKey = 'available:' + status.version;
      if (appUpdateToastKey !== availKey) {
        appUpdateToastKey = availKey;
        toast(T('发现 LitBoard 新版本 ') + status.version + T('，正在后台下载安装包…'), 8000);
      }
    } else if (status.status === 'checking') {
      setUpdateButtonLabel(T('检查更新') + '…');
    } else if (status.status === 'up-to-date') {
      setUpdateButtonLabel(T('检查更新'));
      if (manual) toast(T('当前已是最新版本'));
    } else if (status.status === 'error') {
      setUpdateButtonLabel(T('检查更新'));
    }
  }

  function checkForAppUpdate(manual) {
    if (!desktop || !desktop.checkAppUpdate) return;
    var button = $('#topbar-check-update');
    if (manual && button) { button.disabled = true; manualUpdatePending = true; appUpdateToastKey = ''; }
    desktop.checkAppUpdate().then(function (status) {
      describeUpdateStatus(status || { status: 'error', error: T('更新服务尚未就绪') }, manual);
    }).catch(function (error) {
      describeUpdateStatus({ status: 'error', error: String(error.message || error).replace(/^Error invoking remote method '[^']+': (?:Error: )?/, '') }, manual);
    }).finally(function () { if (button) button.disabled = false; });
  }

  // 顶栏 logo 旁的版本号：启动时取一次；语言切换时由 LitI18n.onChange 重设
  //（动态文案不走 applyStatic，取不到版本就留空）
  function renderTopbarVersion() {
    var vEl = $('#topbar-version');
    if (!vEl || !desktop || !desktop.getAppVersion) return;
    desktop.getAppVersion().then(function (v) {
      if (vEl && v) vEl.textContent = T('版本') + ' ' + v;
    }).catch(function () {});
  }

  return { applyAppUpdate, describeUpdateStatus, checkForAppUpdate, renderTopbarVersion };
});

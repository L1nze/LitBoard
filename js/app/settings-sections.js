/* """数据目录、翻译选项与设置导航。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).settingsSections = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, desktop, $, $all, toast, TRANSLATOR_HELP, markRetainedKey } = ports;

  function fillDataPathForm(info) {
    ports.dataPathInfo = info || null;
    var configDir = info && (info.pendingConfigDir || info.configDir) || '';
    var libraryDir = info && (info.pendingLibraryDir || info.libraryDir) || '';
    $('#sync-config-dir').value = configDir;
    $('#sync-library-dir').value = libraryDir;
    var apply = $('#sync-data-paths-apply');
    apply.disabled = !info || !!info.fatalError || !!info.rebasePending;
    if (!info) {
      setSyncInlineStatus('sync-data-path-status', T('无法读取数据目录'), 'error');
    } else if (info.migrationError) {
      setSyncInlineStatus('sync-data-path-status', info.migrationError, 'error');
    } else if (info.rebasePending) {
      setSyncInlineStatus('sync-data-path-status', T('上次迁移的托管附件路径尚未重定位，请重启后再试'), 'warning');
    } else if (info.cleanupPending) {
      setSyncInlineStatus('sync-data-path-status', info.cleanupError || T('上次迁移的旧数据目录尚未清理完成，重启后将自动重试'), 'warning');
    } else if (info.restartRequired) {
      setSyncInlineStatus('sync-data-path-status', T('已选择新目录，重启后迁移生效'), 'warning');
    } else if (info.runtimeSweepFailed > 0) {
      setSyncInlineStatus('sync-data-path-status', T('旧数据目录里的运行时缓存仍被别的程序占用，LitBoard 会自动重试清理'), 'warning');
    } else if (info.cleanupPreserved && info.cleanupPreserved.length) {
      // 这类文件在新目录里没有对应副本（多半是迁移后原地自我更新的伴生文件），保留但不删除
      setSyncInlineStatus('sync-data-path-status',
        T('旧数据目录保留了 ') + info.cleanupPreserved.length + T(' 项未迁移内容：') + info.cleanupPreserved.join('、'), '');
    } else {
      setSyncInlineStatus('sync-data-path-status', T('当前目录正在使用中'), 'success');
    }
  }

  function updateTranslatorFields() {
    var provider = $('#sync-translator-provider').value;
    var help = TRANSLATOR_HELP[provider] || TRANSLATOR_HELP.volc;
    var free = !!(help && help.free);
    var aliyun = provider === 'aliyun';
    var usesModel = !free && !aliyun;
    $('#sync-translator-model').disabled = !usesModel;
    $('#sync-translator-model').placeholder = usesModel ? T('留空使用服务商默认模型') : (free ? T('免费接口无需模型') : T('机器翻译无需模型'));
    $('#sync-translator-credential-label').textContent = free ? T('凭据') : (aliyun ? 'AccessKey ID@AccessKey Secret' : 'API Key');
    var keyInput = $('#sync-translator-api-key');
    keyInput.disabled = free;
    var hasSavedKey = ports.integrationConfig && ports.integrationConfig.hasTranslatorApiKey;
    if (free) {
      markRetainedKey('sync-translator-api-key', false);
      keyInput.placeholder = T('免费接口无需凭据');
    } else if (hasSavedKey) {
      markRetainedKey('sync-translator-api-key', true, ports.integrationConfig.translatorApiKeyHint, { kind: 'translator' });
    } else {
      markRetainedKey('sync-translator-api-key', false);
      keyInput.placeholder = aliyun ? T('留空则保持原 AK/SK') : T('留空则保持原 Key');
    }
    var keyHelp = $('#sync-translator-key-help');
    if (keyHelp) keyHelp.hidden = free;
    var helpEl = $('#sync-translator-provider-help');
    if (!helpEl) return;
    if (free) {
      helpEl.textContent = help.name + '：' + help.note + T(' 参考入口：');
    } else {
      helpEl.textContent = help.name + '：' + help.note + T(' 申请入口：');
    }
    var link = document.createElement('a');
    link.href = help.url;
    link.target = '_blank';
    link.rel = 'noopener';
    link.textContent = help.label;
    helpEl.appendChild(link);
    helpEl.appendChild(document.createTextNode('。'));
  }

  function setSyncInlineStatus(id, message, stateName) {
    var status = $('#' + id);
    status.textContent = message || '';
    status.className = 'sync-inline-status' + (stateName ? ' ' + stateName : '');
  }

  function activateSyncGroup(groupId) {
    if (!groupId) groupId = 'storage';
    $all('#sync-nav .sync-nav-btn').forEach(function (btn) {
      btn.classList.toggle('active', btn.dataset.syncGroup === groupId);
    });
    $all('#sync-mask .sync-section').forEach(function (section) {
      section.hidden = section.dataset.syncGroup !== groupId;
    });
  }

  /* 顶栏快捷入口：Word 写作与浏览器扩展（原来埋在设置 → 集成与服务，主界面看不到）。
   * 面板元素从设置弹窗整体搬了出来，ID 不变，处理器照旧工作。 */
  function openWordPanel() { if (ports.wordPanel) ports.wordPanel.open(); }

  function openBridgePanel() {
    if (!desktop) { toast(T('浏览器扩展仅在桌面版可用')); return; }
    $('#bridge-panel-mask').hidden = false;
    if (desktop.getSetting) {
      desktop.getSetting('bridgeEnabled').then(function (value) {
        $('#sync-bridge-enabled').checked = value !== false;
      }).catch(function () {});
    }
    ports.refreshBridgeStatus();
  }
  function closeBridgePanel() { $('#bridge-panel-mask').hidden = true; }

  return { fillDataPathForm, updateTranslatorFields, setSyncInlineStatus, activateSyncGroup, openWordPanel,
    openBridgePanel, closeBridgePanel };
});

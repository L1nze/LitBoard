/* """设置弹窗、配置保存与目录变更。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).settingsDialog = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, desktop, state, $, readModalSizes, applyModalSize, toast, waitForLocalSave, refreshJournalRank,
   scheduleBibAutoExport, scheduleNutstoreSync, syncFormValue, fillSyncForm, afterAgentProvidersSaved,
   fillDataPathForm, setSyncInlineStatus, activateSyncGroup, currentTheme } = ports;

  function openSyncSettings(sectionId) {
    if (!desktop || !desktop.getIntegrationConfig) { toast(T('同步功能仅在桌面版可用')); return; }
    $('#sync-mask').hidden = false;
    // 后台运行中的对照应用：重新打开设置即回到实时进度视图（含「停止同步」）
    if (ports.remotePlan && ports.remotePlan.reopen) ports.remotePlan.reopen();
    applyModalSize($('.sync-modal'), readModalSizes().settings, 560, 360);
    activateSyncGroup('storage');
    $('#sync-status').classList.remove('error');
    $('#sync-status').textContent = T('正在读取配置…');
    setSyncInlineStatus('sync-data-path-status', T('正在读取…'), 'pending');
    setSyncInlineStatus('sync-nutstore-test-status', '', '');
    setSyncInlineStatus('sync-translator-test-status', '', '');
    setSyncInlineStatus('sync-scigreat-test-status', '', '');
    var dataPathsPromise = desktop.getDataPaths
      ? desktop.getDataPaths()
      : Promise.reject(new Error(T('当前桌面版本不支持自定义数据目录')));
    Promise.all([desktop.getIntegrationConfig(), dataPathsPromise]).then(function (values) {
      fillSyncForm(values[0]);
      fillDataPathForm(values[1]);
      if (ports.remotePlan && !ports.syncBusy && values[0].nutstoreUser && values[0].hasNutstorePassword) ports.remotePlan.inspect();
      if (window.LitAgentUi) LitAgentUi.onSettingsOpen();
      ports.refreshPdfIndexStats();
      ports.refreshBackupStatus();
      $('#sync-status').textContent = '';
      if (desktop.getSetting) {
        desktop.getSetting('translatorAutoTranslate').then(function (value) {
          $('#sync-translator-auto').checked = value === true;
        }).catch(function () {});
        desktop.getSetting('autoSyncEnabled').then(function (value) {
          $('#sync-auto-sync').checked = value !== false;
          ports.autoSyncEnabled = value !== false;
        }).catch(function () {});
      }
      var syncThemeSelect = $('#sync-theme-select');
      if (syncThemeSelect) {
        syncThemeSelect.value = currentTheme();
      }
      var syncLangSelect = $('#sync-lang-select');
      if (syncLangSelect) {
        syncLangSelect.value = localStorage.getItem('litboard.lang') || 'auto';
      }
      // 指定 sectionId 时切到其所在分组并短暂高亮（首次使用清单「扩展」步、划词翻译、
      // 对话面板的「管理模型…」）；分组里该段可能不在视野内，滚动过去高亮才看得见
      if (sectionId && typeof sectionId === 'string') {
        var section = $('#' + sectionId + '-section');
        if (section) {
          activateSyncGroup(section.dataset.syncGroup);
          if (section.scrollIntoView) section.scrollIntoView({ block: 'start' });
          section.classList.add('sync-section-flash');
          setTimeout(function () { section.classList.remove('sync-section-flash'); }, 1600);
        }
      }
    }).catch(function (error) {
      // 配置没读上来：表单停在 HTML 默认值，装载守卫会拦住后续提交（不让默认值覆盖已存配置），
      // 所以必须说清楚「这里改了不会存」，否则用户以为改完就生效了
      $('#sync-status').textContent = T('读取配置失败：') + (error && error.message || error) +
        T('（配置未装载，本页改动不会保存；请重开设置页）');
      $('#sync-status').classList.add('error');
    });
  }

  function chooseDataPath(kind) {
    if (!desktop || !desktop.chooseDirectory) return;
    var input = kind === 'config' ? $('#sync-config-dir') : $('#sync-library-dir');
    var label = kind === 'config' ? T('配置与缓存目录') : T('文献库目录');
    desktop.chooseDirectory({ title: T('选择 LitBoard ') + label, defaultPath: input.value }).then(function (directory) {
      if (!directory) return;
      input.value = directory;
      setSyncInlineStatus('sync-data-path-status', T('目录已选择；应用后将重启并把数据搬到新目录'), 'warning');
    }).catch(function (error) {
      setSyncInlineStatus('sync-data-path-status', error && error.message || String(error), 'error');
    });
  }

  function applyDataPathChanges() {
    if (!desktop || !desktop.stageDataPaths || !desktop.relaunchApp) return;
    var button = $('#sync-data-paths-apply');
    button.disabled = true;
    setSyncInlineStatus('sync-data-path-status', T('正在保存当前文献库…'), 'pending');
    waitForLocalSave().then(function (ok) {
      if (!ok) throw new Error(T('本地保存失败'));
      setSyncInlineStatus('sync-data-path-status', T('正在检查目标目录…'), 'pending');
      return desktop.stageDataPaths({
        configDir: $('#sync-config-dir').value.trim(),
        libraryDir: $('#sync-library-dir').value.trim()
      });
    }).then(function (result) {
      fillDataPathForm(result);
      if (!result.changed) {
        setSyncInlineStatus('sync-data-path-status', T('目录未更改，无需重启'), 'success');
        button.disabled = false;
        return false;
      }
      setSyncInlineStatus('sync-data-path-status', T('数据已安全保存，正在重启并迁移…'), 'pending');
      return desktop.relaunchApp().then(function (started) {
        if (!started) throw new Error(T('未能安排重启，请手动重启 LitBoard'));
        return true;
      });
    }).catch(function (error) {
      button.disabled = !!(ports.dataPathInfo && (ports.dataPathInfo.fatalError || ports.dataPathInfo.rebasePending));
      setSyncInlineStatus('sync-data-path-status', error && error.message || String(error), 'error');
    });
  }

  function saveSyncSettings(opts, value) {
    if (!desktop) return Promise.reject(new Error(T('同步功能仅在桌面版可用')));
    var auto = !!(opts && opts.auto);
    return desktop.saveIntegrationConfig(value || syncFormValue()).then(function (config) {
      var previousBib = ports.integrationConfig && ports.integrationConfig.bibExportPath;
      ports.integrationConfig = config;
      var pathSaved = ports.bibPathEditing && $('#sync-bib-export-path').value.trim() === config.bibExportPath;
      if (pathSaved) ports.bibPathEditing = false;
      if (pathSaved || previousBib !== config.bibExportPath) scheduleBibAutoExport(state.papers);
      if (ports.remotePlan) ports.remotePlan.markRefreshFormAfterSync();
      // 自动保存不回填表单：异步返回时会覆盖用户正在编辑的其他字段
      if (!auto) fillSyncForm(config);
      else afterAgentProvidersSaved();
      $('#sync-status').classList.remove('error');
      $('#sync-status').textContent = auto ? T('已自动保存 · ') + new Date().toLocaleTimeString() : T('配置已保存');
      // 这几个开关只活在设置表单的 DOM 里：表单没装载时读到的是 HTML 默认值，
      // 写回去等于替用户改开关（关掉的自动同步被打开、网页检索被打开）。未装载就整块跳过。
      if (desktop.setSetting && ports.syncFormLoaded) {
        ports.autoSyncEnabled = $('#sync-auto-sync').checked;
        desktop.setSetting('autoSyncEnabled', ports.autoSyncEnabled).catch(function () {});
        // AI 助手（一期）：会话根目录走 settings 表；凭据走 integrations.json
        if ($('#sync-agent-session-root')) {
          var agentRoot = $('#sync-agent-session-root').value.trim();
          if (agentRoot) desktop.setSetting('agentSessionRoot', agentRoot).catch(function () {});
          // R17：自动压缩上下文开关（与凭据同区，保存即生效）
          if ($('#sync-agent-autocompact')) {
            desktop.setSetting('autoCompactEnabled', $('#sync-agent-autocompact').checked).catch(function () {});
          }
          // 空态引导建议 / 生成中排队栏（只影响展示，保存即生效）
          if ($('#sync-agent-suggestions')) {
            desktop.setSetting('agentShowSuggestions', $('#sync-agent-suggestions').checked).catch(function () {});
          }
          if ($('#sync-agent-steering')) {
            desktop.setSetting('agentSteeringQueue', $('#sync-agent-steering').checked).catch(function () {});
          }
          if (window.LitAgentUi) LitAgentUi.refreshConfig();
        }
        // M9-4：科研网页检索开关（出境告知在开启瞬间的 change 监听里落 webSearchEgressAcknowledged）
        if ($('#sync-web-search-enabled')) {
          desktop.setSetting('webSearchEnabled', $('#sync-web-search-enabled').checked).catch(function () {});
          if (window.LitAgentUi) LitAgentUi.refreshConfig();
        }
        // 扩展桥开关不在这里落：它是顶栏「扩展」面板的控件（自己的 change 监听立即生效），
        // 本函数读不到它的真实勾选态——面板没开过就是 HTML 默认的未勾选，写了会停掉扩展桥
      }
      // 自动保存只落本机；上传云端仍由「立即同步」/内容变化自动同步触发
      if (!auto) scheduleNutstoreSync();
      if (ports.drawerId) refreshJournalRank(true);
      return config;
    });
  }

  var syncAutoSaveTimer = null;
  var syncAutoSaveDirty = false;
  var syncAutoSaveChain = Promise.resolve(null);
  function queueSyncAutoSave(event) {
    if (event && event.target && event.target.id === 'sync-bib-export-path') {
      ports.bibPathEditing = true;
      clearTimeout(ports.bibAutoExportTimer);
      ports.bibPendingPapers = null;
    }
    syncAutoSaveDirty = true;
    if (syncAutoSaveTimer) clearTimeout(syncAutoSaveTimer);
    syncAutoSaveTimer = setTimeout(function () {
      syncAutoSaveTimer = null;
      flushSyncAutoSave();
    }, 600);
  }
  function flushSyncAutoSave() {
    if (syncAutoSaveTimer) { clearTimeout(syncAutoSaveTimer); syncAutoSaveTimer = null; }
    if (!syncAutoSaveDirty) return syncAutoSaveChain;
    syncAutoSaveDirty = false;
    // 返回 promise：调用方（服务商的「测试连接 / 拉取模型」）要等落盘完成才能按 id 取凭据
    var config = syncFormValue();
    syncAutoSaveChain = syncAutoSaveChain.then(function () { return saveSyncSettings({ auto: true }, config); }).catch(function (error) {
      $('#sync-status').classList.add('error');
      $('#sync-status').textContent = T('自动保存失败：') + (error && error.message || String(error));
      toast(T('设置自动保存失败：') + (error && error.message || error));
    });
    return syncAutoSaveChain;
  }
  function cancelSyncAutoSave() {
    if (syncAutoSaveTimer) { clearTimeout(syncAutoSaveTimer); syncAutoSaveTimer = null; }
    syncAutoSaveDirty = false;
  }
  function closeSyncSettings() {
    flushSyncAutoSave();
    $('#sync-mask').hidden = true;
  }

  function refreshBridgeStatus() {
    if (!desktop || !desktop.bridgeStatus) return;
    desktop.bridgeStatus().then(function (status) {
      ports.bridgeTokenCache = status.token || '';
      var el = $('#sync-bridge-status');
      if (el) {
        el.textContent = status.running
          ? T('运行中 · 端口 ') + status.port
          : T('未运行');
      }
    }).catch(function () {});
  }

  return { openSyncSettings, chooseDataPath, applyDataPathChanges, saveSyncSettings, queueSyncAutoSave,
    flushSyncAutoSave, cancelSyncAutoSave, closeSyncSettings, refreshBridgeStatus };
});

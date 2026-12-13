/* """设置入口与首选项事件。""" */
(function (root, bind) {
  if (typeof module === 'object' && module.exports) module.exports = { bind };
  if (root) (root.LitAppModules ||= {}).settingsEvents = { bind };
})(typeof window === 'undefined' ? null : window, function bind(ports) {
  'use strict';
  const { T, desktop, applyFontScale, applyTableColumns, $, debounce, applyPaneSizes, setLeftSidebarCollapsed,
   setRightSidebarCollapsed, bindPaneResizer, readModalSizes, applyModalSize, bindModalResizer, toast,
   registerTopbarMenu, toggleTopbarMenu, initRemotePlan, setTranslatorAutoTranslate, exportBibToConfiguredPath,
   updateRankProviderFields, bindAgentSettings, updateTranslatorFields, activateSyncGroup, openWordPanel,
   openBridgePanel, closeBridgePanel, applyAppUpdate, checkForAppUpdate, openSyncSettings, chooseDataPath,
   applyDataPathChanges, queueSyncAutoSave, closeSyncSettings, refreshBridgeStatus, chooseBackupDir,
   runBackupNow, restoreFromBackup, openBackupDir, openFolderCreator, setTheme, applyLanguage } = ports;

  bindPaneResizer('resizer-left', 'left');
  bindPaneResizer('resizer-right', 'right');
  $('#btn-left-sidebar-collapse').addEventListener('click', function () { setLeftSidebarCollapsed(true, true); });
  $('#btn-left-sidebar-open').addEventListener('click', function () { setLeftSidebarCollapsed(false, true); });
  $('#btn-right-sidebar-toggle').addEventListener('click', function () {
    setRightSidebarCollapsed(!$('.workspace').classList.contains('rail-collapsed'), true);
  });
  new ResizeObserver(function () { applyTableColumns(true); }).observe($('#table-wrap'));
  bindModalResizer($('.sync-modal'), $('#sync-resize-grip'), 'settings', 560, 360);
  bindModalResizer($('.graph-modal'), $('#graph-resize-grip'), 'graph', 900, 560);
  applyModalSize($('.graph-modal'), readModalSizes().graph, 900, 560);
  window.addEventListener('resize', debounce(function () {
    applyPaneSizes({
      left: Number($('.workspace').dataset.leftWidth) || 220,
      right: Number($('.workspace').dataset.rightWidth) || 370
    });
  }, 100));
  // 资料库与文件夹
  $('#btn-new-folder').addEventListener('click', function () { openFolderCreator(''); });
  $('#btn-sync').addEventListener('click', function () { openSyncSettings(); });
  $('#btn-word').addEventListener('click', openWordPanel);
  $('#btn-bridge').addEventListener('click', openBridgePanel);
  // 右栏图标轨（详情 / AI 助手 / 阅读批注）在 agentui 内部绑定，此处不重复
  // 更多菜单（顶栏瘦身：低频操作收进这里）
  registerTopbarMenu($('#btn-more'), $('#more-menu'));
  $('#btn-more').addEventListener('click', function (e) {
    e.stopPropagation();
    toggleTopbarMenu($('#more-menu'));
  });
  document.addEventListener('click', function () { $('#more-menu').hidden = true; });
  $('#more-menu').addEventListener('click', function () { $('#more-menu').hidden = true; });
  bindAgentSettings();
  $('#bridge-panel-close').addEventListener('click', closeBridgePanel);
  $('#bridge-panel-mask').addEventListener('click', function (e) { if (e.target === this) closeBridgePanel(); });
  $('#sync-nav').addEventListener('click', function (e) {
    var btn = e.target.closest('.sync-nav-btn');
    if (btn) activateSyncGroup(btn.dataset.syncGroup);
  });
  $('#sync-close').addEventListener('click', closeSyncSettings);
  $('#topbar-check-update').addEventListener('click', function () {
    if (ports.appUpdateState && ports.appUpdateState.status === 'ready') applyAppUpdate();
    else checkForAppUpdate(true);
  });
  // 设置项改动即自动保存：文本输入在失焦/回车时（change），勾选与下拉即时
  ['sync-nutstore-url', 'sync-nutstore-user', 'sync-nutstore-password', 'sync-nutstore-folder',
    'sync-nutstore-pacing',
    'sync-bib-export-path',
    'sync-rename-template',
    'sync-auto-rename-import',
    'sync-zotero-webdav-folder', 'sync-translator-provider', 'sync-translator-target',
    'sync-translator-model', 'sync-translator-api-key', 'sync-rank-provider',
    'sync-scigreat-api-key', 'sync-easyscholar-api-key', 'sync-auto-sync',
    // 检索/元数据服务、向量模型与 AI 预算：以前只搭别的字段的顺风车，
    // 单改这些字段（页脚承诺「改动即时保存」）关窗就丢，这里补齐
    'sync-openalex-email', 'sync-openalex-key', 'sync-elsevier-key', 'sync-tinyfish-key',
    'sync-embed-provider', 'sync-embed-base-url', 'sync-embed-model', 'sync-embed-api-key',
    'sync-agent-context-tokens', 'sync-agent-max-output-tokens', 'sync-agent-session-root',
    'sync-agent-autocompact', 'sync-agent-suggestions', 'sync-agent-steering'
  ].forEach(function (id) {
    $('#' + id).addEventListener('change', queueSyncAutoSave);
  });
  $('#sync-rank-provider').addEventListener('change', updateRankProviderFields);
  if ($('#sync-bib-choose')) {
    $('#sync-bib-choose').addEventListener('click', function () {
      if (!desktop || !desktop.chooseBibTarget) return;
      desktop.chooseBibTarget($('#sync-bib-export-path').value.trim()).then(function (chosen) {
        if (chosen) {
          $('#sync-bib-export-path').value = chosen;
          $('#sync-bib-export-path').dispatchEvent(new Event('change'));
        }
      }).catch(function () {});
    });
  }
  if ($('#sync-bib-clear')) {
    $('#sync-bib-clear').addEventListener('click', function () {
      $('#sync-bib-export-path').value = '';
      $('#sync-bib-export-path').dispatchEvent(new Event('change'));
    });
  }
  if ($('#sync-bib-export-now')) {
    $('#sync-bib-export-now').addEventListener('click', function () {
      exportBibToConfiguredPath(true);
    });
  }
  if ($('#sync-mcp-copy')) {
    $('#sync-mcp-copy').addEventListener('click', function () {
      var text = $('#sync-mcp-config') ? $('#sync-mcp-config').textContent : '';
      if (!text) return;
      var done = function () {
        if ($('#sync-mcp-status')) $('#sync-mcp-status').textContent = T('✓ 已复制到剪贴板');
        toast(T('✓ 已复制 MCP 配置'));
      };
      if (desktop && desktop.copyText) desktop.copyText(text).then(done).catch(function () {});
      else if (navigator.clipboard) navigator.clipboard.writeText(text).then(done).catch(function () {});
    });
  }
  // 扩展开关已搬到顶栏「扩展」面板：不能走设置自动保存（设置从未打开时表单是空的，
  // 保存会把空配置写回去抹掉凭据），改为立即生效
  $('#sync-bridge-enabled').addEventListener('change', function () {
    if (!desktop || !desktop.bridgeSetEnabled) return;
    desktop.bridgeSetEnabled(this.checked).then(refreshBridgeStatus).catch(function () {});
  });
  var syncThemeSelect = $('#sync-theme-select');
  if (syncThemeSelect) {
    syncThemeSelect.addEventListener('change', function () {
      setTheme(this.value);
    });
  }
  var syncLangSelect = $('#sync-lang-select');
  if (syncLangSelect) {
    syncLangSelect.addEventListener('change', function () {
      applyLanguage(this.value);
    });
  }
  $('#sync-font-size-down').addEventListener('click', function () { applyFontScale(ports.fontScale - 0.1); });
  $('#sync-font-size-reset').addEventListener('click', function () { applyFontScale(1); });
  $('#sync-font-size-up').addEventListener('click', function () { applyFontScale(ports.fontScale + 0.1); });
  $('#sync-choose-config-dir').addEventListener('click', function () { chooseDataPath('config'); });
  $('#sync-choose-library-dir').addEventListener('click', function () { chooseDataPath('library'); });
  $('#sync-data-paths-apply').addEventListener('click', applyDataPathChanges);
  $('#sync-backup-choose').addEventListener('click', chooseBackupDir);
  $('#sync-backup-now').addEventListener('click', runBackupNow);
  $('#sync-backup-restore').addEventListener('click', restoreFromBackup);
  $('#sync-backup-open').addEventListener('click', openBackupDir);
  $('#sync-stop').addEventListener('click', function () {
    if (!ports.syncBusy || !desktop || !desktop.cancelNutstoreSync) return;
    this.disabled = true;
    $('#sync-status').textContent = T('正在停止同步…');
    desktop.cancelNutstoreSync().catch(function (error) {
      $('#sync-stop').disabled = false;
      $('#sync-status').textContent = error && error.message || String(error);
    });
  });
  /* 远端对照/冲突弹窗整体在 js/app/remote-plan.js */
  initRemotePlan();
  $('#sync-translator-provider').addEventListener('change', updateTranslatorFields);
  $('#sync-translator-auto').addEventListener('change', function () { setTranslatorAutoTranslate(this.checked, true); });

});

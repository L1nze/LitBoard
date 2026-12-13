/* """服务商设置、引文、保存与分页冒烟。由主进程在隔离窗口执行。""" */
/* global document, Event, getComputedStyle, window, requestAnimationFrame, performance */
'use strict';

/** 核验服务商设置、引文、保存与分页。 */
module.exports = async function settings(input) {
  const { result, settle } = input;
  // AI 助手「服务商 + 模型」编辑器（设置 → 集成与服务）：加一个服务商 → 加一个模型 →
  // 自动保存落盘 → 底部模型菜单能列出它（配置读写与切换入口的完整链路）
  document.querySelector('#btn-sync').click();
  await settle();
  document.querySelector('#sync-nav .sync-nav-btn[data-sync-group="integrations"]').click();
  await settle();
  const providerRows = function () { return document.querySelectorAll('#agent-provider-items .agent-provider-row'); };
  const bibPath = document.querySelector('#sync-bib-export-path');
  const rename = document.querySelector('#sync-rename-template');
  const autoRename = document.querySelector('#sync-auto-rename-import');
  const smokeBib = input.bibPath;
  bibPath.value = smokeBib;
  rename.value = '{year}-{title}';
  autoRename.checked = true;
  autoRename.dispatchEvent(new Event('change', { bubbles: true }));
  const providersBefore = providerRows().length;
  document.querySelector('#agent-provider-add').click();
  await settle();
  const providerRowAdded = providerRows().length === providersBefore + 1;
  const pName = document.querySelector('#agent-p-name');
  pName.value = 'Smoke Provider';
  pName.dispatchEvent(new Event('input', { bubbles: true }));
  const pBase = document.querySelector('#agent-p-base-url');
  pBase.value = 'https://api.deepseek.com/anthropic';
  pBase.dispatchEvent(new Event('change', { bubbles: true }));
  const pModel = document.querySelector('#agent-p-model-input');
  pModel.value = 'deepseek-smoke';
  document.querySelector('#agent-p-model-add').click();
  await settle();
   const modelRowAdded = document.querySelectorAll('#agent-p-models .agent-model-row').length === 1 &&
     document.querySelector('#agent-p-models .agent-model-row').className.indexOf('active') !== -1 &&
     document.querySelector('#agent-p-dialect-hint').textContent.indexOf('api.deepseek.com/anthropic/v1/messages') !== -1;
  const providerDetailRect = document.querySelector('#agent-provider-detail').getBoundingClientRect();
  const modelBlockRect = document.querySelector('.agent-model-block').getBoundingClientRect();
  result.agentProviderWideLayout = Math.abs(modelBlockRect.left - providerDetailRect.left) <= 1 &&
    Math.abs(modelBlockRect.width - providerDetailRect.width) <= 1;
  result.embeddingZhipuPresetPresent = !!document.querySelector('#sync-embed-provider option[value="zhipu"]');
  // 内联状态框在纵向 flex 容器（服务商详情的 .agent-model-block）里必须是内容高度：
  // 曾因全局 flex:1 1 240px 变成「高 240px 且继续撑满」，一行提示占掉大半个面板
  const inlineStatus = document.querySelector('#agent-p-status');
  inlineStatus.textContent = '✓ 拉取到 33 个模型，其中 25 个已加入清单';
  inlineStatus.className = 'sync-inline-status success';
  await settle();
  const inlineStatusRect = inlineStatus.getBoundingClientRect();
  result.inlineStatusCompact = inlineStatusRect.height > 0 && inlineStatusRect.height <= 60 &&
    inlineStatusRect.width > 200;
  result.inlineStatusDiag = {
    height: Math.round(inlineStatusRect.height),
    width: Math.round(inlineStatusRect.width),
    flex: getComputedStyle(inlineStatus).flex
  };
  inlineStatus.textContent = '';
  inlineStatus.className = 'sync-inline-status';
  document.querySelector('#sync-close').click();
  await settle();
  // 自动保存是 600ms 防抖：等它落盘再核对配置文件（凭据按 id 合并、扁平镜像随选中项）
  await new Promise(function (resolve) { setTimeout(resolve, 900); });
  const savedAgentCfg = await window.litboardDesktop.getIntegrationConfig();
  const bibSettingsSaved = savedAgentCfg.bibExportPath === smokeBib && savedAgentCfg.renameTemplate === '{year}-{title}' && savedAgentCfg.autoRenameOnImport;
  const savedProviders = savedAgentCfg.agentProviders || [];
  const smokeProvider = savedProviders.filter(function (p) { return p.name === 'Smoke Provider'; })[0];
  result.agentProviderEditorWorks = providerRowAdded && modelRowAdded &&
    !!smokeProvider && smokeProvider.models.length === 1 &&
    smokeProvider.activeModel === 'deepseek-smoke' &&
    smokeProvider.baseUrl === 'https://api.deepseek.com/anthropic' &&
    savedAgentCfg.agentActiveProviderId === smokeProvider.id &&
    savedAgentCfg.agentBaseUrl === 'https://api.deepseek.com/anthropic' &&
    savedAgentCfg.agentModel === 'deepseek-smoke';
  // 「立即同步」在未配置坚果云时必须是可见的失败提示，而不是未捕获的 promise rejection
  // （曾如此：控制台报错，界面上却停在「配置已保存」，看着像点了没反应）
  const syncRejections = [];
  const syncRejectionHook = function (e) {
    syncRejections.push(String(e && e.reason && (e.reason.message || e.reason) || 'unknown'));
  };
  window.addEventListener('unhandledrejection', syncRejectionHook);
  bibPath.value = ''; rename.value = ''; autoRename.checked = false;
  document.querySelector('#btn-sync').click();
  for (let i = 0; i < 120 && bibPath.value !== smokeBib; i++) await settle();
  result.bibSettingsRoundTrip = bibSettingsSaved && bibPath.value === smokeBib && rename.value === '{year}-{title}' && autoRename.checked;
  document.querySelector('#sync-nav .sync-nav-btn[data-sync-group="cloud"]').click();
  await settle();
  document.querySelector('#sync-run').click();
  await settle();
  await new Promise(function (resolve) { setTimeout(resolve, 800); });
  const syncRunStatus = document.querySelector('#sync-status');
  result.syncRunUnconfiguredGuarded = syncRunStatus.textContent.indexOf('请先配置坚果云') !== -1 &&
    syncRunStatus.classList.contains('error') && syncRejections.length === 0;
  result.syncRunUnconfiguredDiag = {
    status: syncRunStatus.textContent,
    errorClass: syncRunStatus.classList.contains('error'),
    rejections: syncRejections
  };
  window.removeEventListener('unhandledrejection', syncRejectionHook);
  document.querySelector('#sync-close').click();
  await settle();
  for (let i = 0; i < 600 && !window.litboardReadyAt; i++) {
    await new Promise(function (resolve) { requestAnimationFrame(resolve); });
  }
  // M4 分段计时：库加载 / 全量保存（毫秒；与功能断言同轮收集，作为基准数据源）
  const perfLoadT0 = performance.now();
  const smokeWorkspace = await window.litboardDesktop.loadLibrary();
  result.loadLibraryMs = Math.round(performance.now() - perfLoadT0);
  const perfSaveT0 = performance.now();
  const saveStats = await window.litboardDesktop.saveLibrary(smokeWorkspace);
  result.saveLibraryMs = Math.round(performance.now() - perfSaveT0);
  result.saveLibraryWorks = !!saveStats && typeof saveStats.papersWritten === 'number';
  const dataPaths = await window.litboardDesktop.getDataPaths();
  const unchangedPaths = await window.litboardDesktop.stageDataPaths({
    configDir: dataPaths.configDir,
    libraryDir: dataPaths.libraryDir
  });
  result.dataPathApiWorks = !!dataPaths.configDir && !!dataPaths.libraryDir &&
    unchangedPaths.changed === false && unchangedPaths.restartRequired === false;
  const cslFiles = await Promise.all([
    fetch('vendor/citeproc/styles/apa.csl').then(function (response) {
      if (!response.ok) throw new Error('CSL style load failed');
      return response.text();
    }),
    fetch('vendor/citeproc/locales/en-US.xml').then(function (response) {
      if (!response.ok) throw new Error('CSL locale load failed');
      return response.text();
    })
  ]);
  const cslOutput = await window.LitCsl.renderBibliography([
    { id: 'smoke-csl', entryType: 'article', title: 'Smoke CSL Citation', authors: ['Test Author'], year: 2026 }
  ], cslFiles[0], cslFiles[1]);
  result.cslVendorRender = Array.isArray(cslOutput) && /Smoke CSL Citation/.test(cslOutput[0] || '');
  result.libraryLoadMs = Math.round(window.litboardReadyAt || performance.now());
  result.renderedRows = document.querySelectorAll('#table-body tr').length;
  result.domNodes = document.getElementsByTagName('*').length;
  const nextPage = document.querySelector('#table-page-next');
  const pageInfo = document.querySelector('#table-page-info');
  const initialPage = pageInfo.textContent;
  if (nextPage && !nextPage.disabled) {
    nextPage.click();
    await new Promise(function (resolve) { requestAnimationFrame(resolve); });
  }
  result.paginationWorks = !!nextPage && (nextPage.disabled || (pageInfo.textContent !== initialPage && document.querySelectorAll('#table-body tr').length > 0));
};

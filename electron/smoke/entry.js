/* """桌面入口、工具栏和助手接口冒烟。由主进程在隔离窗口执行。""" */
/* global window, document, Event, getComputedStyle */
'use strict';

/** 核验桌面入口、工具栏和助手接口。 */
module.exports = async function entry(input) {
  Object.assign(input.result, {
    desktopBridge: !!window.litboardDesktop,
    modelLoaded: !!window.LitModel,
    tablePresent: !!document.querySelector('#lit-table'),
    pdfColumnPresent: !!document.querySelector('.col-attachment'),
    tableColumnsPresent: !!document.querySelector('#table-columns-btn') &&
      !!document.querySelector('#table-columns-btn .ic use[href="#lb-i-columns"]') &&
      !!document.querySelector('#table-columns-btn')?.closest('.table-footer-actions') &&
      !!document.querySelector('#lit-table th[data-column="status"]') &&
      !!document.querySelector('#lit-table th[data-column="tags"]') &&
      !!document.querySelector('#lit-table th[data-column="title"] .column-resizer'),
    markdownLoaded: !!window.LitMarkdown,
    syncUiPresent: !!document.querySelector('#sync-mask'),
    syncNavGroups: document.querySelectorAll('#sync-mask .sync-nav-btn').length,
    dataPathUiPresent: !!document.querySelector('#sync-config-dir') &&
      !!document.querySelector('#sync-library-dir') && !!document.querySelector('#sync-data-paths-apply'),
    // 路径要能直接手输（不只靠「选择…」按钮），别被改回 readonly
    dataPathTypable: !!document.querySelector('#sync-config-dir') &&
      !document.querySelector('#sync-config-dir').readOnly &&
      !document.querySelector('#sync-library-dir').readOnly,
    dataPathApiPresent: !!window.litboardDesktop.getDataPaths &&
      !!window.litboardDesktop.stageDataPaths && !!window.litboardDesktop.relaunchApp,
    nutstoreTestPresent: !!document.querySelector('#sync-test-nutstore'),
    nutstoreFolderPresent: !!document.querySelector('#sync-nutstore-folder'),
    remoteRecoveryUiPresent: !!document.querySelector('#sync-remote-inspect') && !document.querySelector('#sync-remote-config') &&
      !!document.querySelector('#sync-remote-restore') && !!document.querySelector('#sync-remote-merge') &&
      !!document.querySelector('#sync-remote-plan-mask'),
    remotePlanProgressPresent: !!document.querySelector('#sync-remote-plan-progress') &&
      !!document.querySelector('#sync-remote-plan-progress-bar') && !!document.querySelector('#sync-remote-plan-progress-text') &&
      !!window.litboardDesktop.onSyncProgress,
    syncStopPresent: !!document.querySelector('#sync-stop') && !!window.litboardDesktop.cancelNutstoreSync &&
      !!document.querySelector('#sync-remote-plan-cancel'),
    autoSyncTogglePresent: !!document.querySelector('#sync-auto-sync') && !!window.litboardDesktop.getSetting &&
      !!window.litboardDesktop.setSetting,
    // 「立即同步」按钮归属云同步分组，不再挂在弹窗页脚（改动本就即时保存，
    // 页脚再放一个「保存并同步」会让人以为不点就丢设置）
    syncNowInCloudPresent: !!document.querySelector('#sync-run') &&
      !!document.querySelector('#sync-run').closest('.sync-section[data-sync-group="cloud"]') &&
      !document.querySelector('.sync-modal-actions #sync-run'),
    cloudMirrorControlsPresent: !!document.querySelector('#sync-remote-mirror') &&
      !!document.querySelector('#sync-mirror-confirm') && !document.querySelector('#sync-mirror-confirm').checked &&
      !!document.querySelector('#sync-mirror-cleanup') && !document.querySelector('#sync-mirror-cleanup').checked &&
      !!document.querySelector('#sync-mirror-cleanup-option') && document.querySelector('#sync-mirror-cleanup-option').hidden &&
      !!document.querySelector('#sync-mirror-cleanup-option #sync-mirror-cleanup') &&
      !!document.querySelector('#sync-mirror-cleanup-hint'),
    remoteRecoveryApiPresent: !!window.litboardDesktop.inspectNutstoreRemote && !window.litboardDesktop.pullNutstoreConfig &&
      !!window.litboardDesktop.createNutstoreSyncPlan && !!window.litboardDesktop.applyNutstoreSyncPlan,
    // 「数据与备份」的排列：本地数据位置 → 会话记录 → Zotero 文献库 → 完整备份…
    // 前三个都是「数据落在哪」，排在备份/索引等维护动作之前
    dataSectionOrderPresent: (function () {
      var secs = document.querySelectorAll('.sync-section[data-sync-group="storage"]');
      return !!secs[0] && !!secs[0].querySelector('#sync-config-dir') &&
        !!secs[1] && !!secs[1].querySelector('#sync-agent-session-root') &&
        !!secs[2] && !!secs[2].querySelector('#sync-zotero-dir');
    })(),
    inlineTestStatusPresent: !!document.querySelector('#sync-nutstore-test-status') && !!document.querySelector('#sync-scigreat-test-status'),
    nestedFolderUiPresent: !!document.querySelector('#folder-create-parent'),
    folderTreeModulePresent: !!window.LitFolderTree,
    muPdfLoaded: !!window.LitMuPdf,
    pdfLayoutTogglePresent: !!document.querySelector('#pdf-layout-toggle'),
    translationUiPresent: !!document.querySelector('#pdf-translate-selection') && !!document.querySelector('#sync-translator-provider'),
    // 检索语法速查：占位符不再罗列语法，帮助必须有看得见的入口（? 按钮 + 浮层可开）
    searchHelpUiPresent: !!document.querySelector('#btn-search-help') && !!document.querySelector('#search-help-pop'),
    // 「插入引文」的检索框与主检索框同构：内嵌放大镜 + 语法速查入口 + 语法错误提示
    wordCiteSearchUiPresent: !!document.querySelector('#word-cite-search').closest('.search-wrap') &&
      !!document.querySelector('#word-cite-search').closest('.search-wrap').querySelector('.search-icon') &&
      !!document.querySelector('#btn-word-cite-help') && !!document.querySelector('#word-cite-hint'),
    // AI 调研助手（一期）：抽屉 + 顶栏入口 + 设置区（AI 助手/检索服务/调研库/会话记录）+ IPC 面
    agentDrawerPresent: !!document.querySelector('#agent-drawer') && !!document.querySelector('#agent-chat-root') &&
      !!document.querySelector('#agent-history') && !!document.querySelector('#btn-agent') &&
      !!document.querySelector('#agent-model') && !!document.querySelector('#agent-thinking') &&
      // 模型徽标是可点开的切换按钮（分组菜单 + 「管理模型…」）
      !!document.querySelector('#agent-model-btn') && !!window.LitAgentCfg &&
      !!document.querySelector('#agent-provider-items') && !!document.querySelector('#agent-provider-detail') &&
      !!document.querySelector('#agent-provider-add') &&
      !!window.litboardDesktop.agentSetSelection &&
      !!document.querySelector('#sync-openalex-email') &&
      !!document.querySelector('#sync-agent-session-root'),
    agentApiPresent: !!window.litboardDesktop.agentChat && !!window.litboardDesktop.agentCancel &&
      !!window.litboardDesktop.agentOpenOutput && !!window.litboardDesktop.agentReadFile && !!window.litboardDesktop.agentSearchFiles &&
      !!window.litboardDesktop.agentPreviewEdit && !!window.litboardDesktop.agentDecideEdit &&
      !!window.litboardDesktop.researchQuery && !!window.litboardDesktop.researchSearchOpenalex &&
      !!window.litboardDesktop.researchSearchPapers && !!window.LitAgentDiscovery &&
      window.LitAgent.createTools({ desktop: window.litboardDesktop }).tools.some(function (t) {
        if (t.function.name !== 'search_papers') return false;
        const fields = t.function.parameters.properties;
        return ['cnki', 'wanfang', 'cqvip', 'pubscholar', 'openalex', 'pubmed'].every(id => fields.sources.items.enum.includes(id)) &&
          ['master', 'doctoral'].every(type => fields.documentType.enum.includes(type));
      }) &&
      !!window.litboardDesktop.sessionList && !!window.litboardDesktop.sessionFork && !!window.litboardDesktop.onAgentEvent,
    agentFileReview: await (async function () {
      const desk = window.litboardDesktop, agent = window.LitAgent;
      const tools = agent.createTools({ desktop: desk, includeWrite: true }).tools.map(t => t.function.name);
      const dialogs = window.LitDialogs.create({ $: s => document.querySelector(s), T: s => s });
      const pending = dialogs.reviewFile('Review', 'fixture.md', '+ <strong>literal</strong>');
      const diff = document.getElementById('dlg-file-diff');
      const shown = !diff.hidden && diff.textContent.includes('<strong>literal</strong>') && !diff.children.length;
      dialogs.cancel();
      const picker = document.getElementById('agent-permission-mode'), select = document.getElementById('sync-agent-permission-mode');
      picker.click();
      const choices = Array.from(document.querySelectorAll('#ctx-menu [role="menuitemradio"]'));
      const checked = choices.length === 3 && choices[1].getAttribute('aria-checked') === 'true';
      if (choices.length) choices[0].click();
      for (let i = 0; i < 40 && select.value !== 'ask'; i++) await new Promise(r => setTimeout(r, 15));
      const persisted = select.value === 'ask' && await desk.getSetting('agentPermissionMode') === 'ask';
      select.value = 'auto'; select.dispatchEvent(new Event('change'));
      return shown && (await pending) === false && checked && persisted &&
        tools.includes('read_file') && tools.includes('search_files') && tools.includes('edit_file') && agent.isWriteTool('edit_file');
    })(),
    // M9 二期：向量嵌入区 / Elsevier 凭据 / 回填 / 补登记 / 语义检索与 PDF 两步 IPC 面
    agentPhase2Present: !!document.querySelector('#sync-embed-model') && !!document.querySelector('#sync-embed-build') &&
      !!document.querySelector('#sync-embed-provider') && !!document.querySelector('#sync-embed-base-url') &&
      !!document.querySelector('#sync-embed-api-key') && !!document.querySelector('#sync-embed-test') &&
      !!window.litboardDesktop.embedTest &&
      !!document.querySelector('#sync-elsevier-key') && !!document.querySelector('#sync-research-backfill') &&
      !!document.querySelector('#sync-research-register') &&
      !!window.litboardDesktop.researchSemanticSearch && !!window.litboardDesktop.researchBackfill &&
      !!window.litboardDesktop.researchEmbedBuild && !!window.litboardDesktop.researchDownloadPdfs &&
      !!window.litboardDesktop.researchStagePdfs && !!window.litboardDesktop.researchRegister,
    // M9 三期：引文网络面板 + 组装模块 + IPC 面 + 双入口菜单项
    // （版式对照 literature-mcp：三栏 = 本图论文 / 画布 / 详情 + 图例）
    // vis/graphgen/graphview 改为按需加载：启动期只断言注入器存在，
    // 组件本身的加载与端到端验证在下方 graphViewerWorks 里 await 注入器后进行
    agentGraphPresent: !!document.querySelector('#graph-mask') && !!document.querySelector('#graph-canvas') &&
      !!document.querySelector('#graph-resize-grip') &&
      !!document.querySelector('.graph-modal') &&
      getComputedStyle(document.querySelector('.graph-modal')).position === 'relative' &&
      !!document.querySelector('#graph-export') &&
      !!document.querySelector('#graph-list') && !!document.querySelector('#graph-detail') &&
      !!document.querySelector('#graph-legend') && !!document.querySelector('#graph-meta') &&
      typeof window.LitBoardEnsureGraph === 'function' &&
      !!window.litboardDesktop.researchGraph,
    // 引文网络三栏端到端：先按需注入组件 → 纯函数建图 → 面板渲染 → 左列表/右详情/图例/画布都真的产出
    // （不联网、不碰调研库：数据源注入内存库）
    graphViewerWorks: await (async function () {
      try {
        if (typeof window.LitBoardEnsureGraph !== 'function') return 'graph loader missing';
        await window.LitBoardEnsureGraph();
        if (!window.vis || !window.vis.Network || !window.LitGraphGen || !window.LitGraphView) {
          return 'graph components not loaded on demand';
        }
        const G = window.LitGraphGen;
        if (!G.viewerData || !G.buildGraphData) return false;
        const lib = {};
        for (let i = 0; i < 24; i++) {
          lib['W' + i] = {
            id: 'W' + i, title: 'Smoke paper ' + i, year: 2000 + (i % 12), citedBy: i * 5,
            authors: [{ name: 'Author' + i + ' Surname' }], sourceName: 'Journal',
            abstract: 'abstract ' + i, refs: []
          };
        }
        for (let i = 0; i < 24; i++) lib['W' + i].refs = ['W' + ((i + 1) % 24), 'W0'];
        const graph = await G.buildGraphData(Object.keys(lib), { depth: 0, maxNodes: 120 }, {
          getWorks: async function (ids) { return ids.map(function (id) { return lib[id]; }).filter(Boolean); }
        });
        window.LitGraphView.showData(graph, '冒烟引文网络');
        const view = G.viewerData(graph, { palette: 'light' });
        const rows = document.querySelectorAll('#graph-list .paper-row').length;
        const detail = document.querySelector('#graph-detail');
        const legend = document.querySelector('#graph-legend');
        const meta = document.querySelector('#graph-meta');
        const labels = view.nodes.filter(function (n) { return n.label; }).length;
        const ok = rows === 24 && graph.meta.nodeCount === 24 && graph.meta.edgeCount > 0 &&
          !!document.querySelector('#graph-canvas canvas') &&
          !!detail && detail.textContent.indexOf('Smoke paper') !== -1 &&
          !!legend && legend.innerHTML.indexOf('yearbar') !== -1 &&
          !!document.querySelector('#physicsToggle') &&
          !!meta && meta.textContent.indexOf('节点 24') !== -1 &&
          labels > 0 && labels < 24;   // 标签必须稀疏（每个节点都挂标签就是那团毛线球）
        window.LitGraphView.close();
        return ok;
      } catch (error) { return String(error && error.message || error); }
    })(),
  });
};

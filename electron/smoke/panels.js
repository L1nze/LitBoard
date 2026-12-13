/* """助手上下文、侧栏布局与面板切换冒烟。由主进程在隔离窗口执行。""" */
/* global document, window */
'use strict';

/** 核验助手上下文、侧栏布局与面板切换。 */
module.exports = async function panels(input) {
  Object.assign(input.result, {
    // M9-4：科研网页检索——设置 UI + IPC 面 + 纯函数模块 + 工具门控（默认关：未传 includeWebSearch 不注册）
    agentWebSearchPresent: !!document.querySelector('#sync-web-search-enabled') &&
      !!document.querySelector('#sync-tinyfish-key') &&
      !!window.litboardDesktop.researchWebSearch && !!window.litboardDesktop.researchFetchPage &&
      !!window.LitWebFetch &&
      !window.LitAgent.createTools({ desktop: {} }).tools.some(function (t) { return t.function.name === 'web_search'; }) &&
      window.LitAgent.createTools({ desktop: {}, includeWebSearch: true }).tools.some(function (t) { return t.function.name === 'web_search'; }),
    sourceApiLinksPresent: !!document.querySelector('a[href="https://openalex.org/settings/api"]') &&
      !!document.querySelector('a[href="https://dev.elsevier.com/apikey/create"]') &&
      !!document.querySelector('a[href="https://agent.tinyfish.ai/"]'),
    updateCheckPresent: !!window.litboardDesktop.checkAppUpdate &&
      !!window.litboardDesktop.getAppUpdateStatus &&
      !!window.litboardDesktop.applyAppUpdate &&
      !!document.querySelector('#topbar-check-update') &&
      !!document.querySelector('#topbar-version'),
    // PDF 阅读助手（期一）：agent 的按页读取/批注工具 + 页区间 IPC
    //（阅读器「AI 解释」按钮已于 2026-09-20 整体移除，用户反馈无实际作用）
    agentReaderPresent: !!window.litboardDesktop.pdfSearchGetPageRange,
    // R16：段落找文献——IPC 面 + 纯函数层 + 工具常驻注册；
    // 语义检索只作为 agent 工具（供应商开关与手动模式「语义检索」按钮已移除）；
    // Semantic Scholar Key 输入框已从设置页移除（共享池够用），故不再断言该元素
    agentFindLiteraturePresent: !!window.LitLitSearch &&
      !!window.litboardDesktop.researchFindLiterature &&
      !!window.litboardDesktop.researchSearchSemanticscholar &&
      !!window.litboardDesktop.researchSearchCrossref &&
      window.LitAgent.createTools({ desktop: {} }).tools.some(function (t) {
        return t.function.name === 'find_literature';
      }),
    // 上下文 / 输出预算（设置 → AI 助手）：两项设置 UI + 预算真的落进请求体
    agentBudgetSettingsPresent: !!document.querySelector('#sync-agent-context-tokens') &&
      !!document.querySelector('#sync-agent-max-output-tokens') &&
      window.LitAgentCore.DEFAULTS.contextTokens === 256000 &&
      window.LitAgentCore.DEFAULTS.maxOutputTokens === 12800 &&
      window.LitAgentCore.buildRequestBody({ messages: [] }, { maxOutputTokens: 4321 }).max_tokens === 4321,
    // R17/R18：上下文压缩 + 文献检索能力补齐——设置/按钮 UI、纯函数层、
    // buildRequestBody 真的跳过已压缩消息，新工具（get_work 等）已注册
    agentExecutablePlanPresent: !!window.LitAgentPlan && !!window.LitAgentDispatch &&
      window.LitAgentPlan.validateProposal({ goal: 'x', steps: [{ content: 'read', status: 'completed' }] }, {}).ok === false,
    // 注意此处不查 .aui-composer-wrap：本对象字面量在服务商配置前求值，真实
    // 聊天组件此时尚未挂载（该 DOM 检查恒假）；composer 渲染端到端由下方
    // agentChatRendered（探针挂载 + 几何断言，已入通过判定）覆盖
    agentSteeringPresent: typeof window.LitAgentLoop.createRunner({ core: window.LitAgentCore }).enqueue === 'function' &&
      !!window.LitAgentChat && typeof window.LitAgentChat.mount === 'function',
    agentReferenceSearchPresent: !!window.LitAgentFileContext &&
      !!window.litboardDesktop.sessionListReferences && !!window.litboardDesktop.sessionSearchReference &&
      window.LitAgent.createTools({ desktop: {} }).tools.some(function (t) { return t.function.name === 'search_session_file'; }),
    agentContextUsagePresent: !!document.querySelector('#agent-tokens') &&
      typeof window.LitAgentCore.currentInputTokens === 'function' &&
      window.LitAgentCore.currentInputTokens({ tokens: { in: 700000, out: 14000 } }, { messages: [{ role: 'user', content: 'hello' }] }) < 100,
    agentContextMgmtPresent: !!document.querySelector('#agent-compact-btn') &&
      !!document.querySelector('#sync-agent-autocompact') &&
      !!window.LitAgentContext && window.LitAgentContext.isContextOverflowError('context_length_exceeded') &&
      (function () {
        const msgs = [
          { role: 'user', content: 'x'.repeat(20000) },
          { role: 'assistant', content: 'y'.repeat(20000) },
          { role: 'user', content: 'w'.repeat(20000) },
          { role: 'assistant', content: 'v'.repeat(20000) },
          { role: 'user', content: '最新问题' },
          { role: 'assistant', content: 'z'.repeat(20000) }
        ];
        const est = function (msg) { return window.LitAgentCore.estimateTokens(JSON.stringify(msg || {})); };
        const plan = window.LitAgentContext.planCompaction(msgs, { estimate: est, thresholdTokens: 1000, preserveRecentTokens: 500 });
        if (!plan) return false;
        window.LitAgentContext.applyCompaction({ messages: msgs, turnId: 't' }, plan, '摘要', { estimate: est });
        const body = window.LitAgentCore.buildRequestBody({ messages: msgs, historyMessageCap: 40 }, {});
        return msgs.some(function (m) { return m.compacted === true; }) &&
          body.messages.some(function (m) { return String(m.content || '').indexOf('摘要') !== -1; });
      })(),
    agentReferenceUiPresent: !!document.querySelector('#agent-upload-btn') &&
      !!document.querySelector('#agent-pending-references') && !!window.litboardDesktop.sessionReadReference &&
      (function () {
        const holder = document.querySelector('#agent-plan');
        const run = { core: { messages: [{ role: 'tool', name: 'update_research_plan', content: JSON.stringify({ goal: '<img src=x onerror=alert(1)>', steps: [{ content: '<script>x</script>', status: 'pending', note: 'file=附件/test.txt' }] }) }] }, streaming: false };
        window.LitAgentUi.renderPlan(run);
        const safe = !holder.hidden && holder.textContent.includes('<script>x</script>') && !holder.querySelector('img, script') && !!holder.querySelector('button');
        window.LitAgentUi.renderPlan(null);
        return safe;
      })(),
    agentLitSearchToolsPresent: ['read_research_plan', 'update_research_plan', 'read_session_file', 'get_work', 'autocomplete_entity', 'backfill_abstracts', 'graph_neighbors', 'read_work_fulltext'].every(function (name) {
      return window.LitAgent.createTools({ desktop: {} }).tools.some(function (t) { return t.function.name === name; });
    }) && !!window.litboardDesktop.researchGetWork &&
      !!window.litboardDesktop.researchAutocomplete && !!window.litboardDesktop.researchGraphNeighbors &&
      !!window.litboardDesktop.researchFulltextRead && !!window.litboardDesktop.researchFulltextStore,
    agentCoreLoaded: !!window.LitResearch && !!window.LitAgentCore && !!window.LitAgentLoop &&
      !!window.LitAgent && !!window.LitAgentUi && !!window.LitAgentChat &&
      // 2026-10 拆分出的三个子模块也一并断言（漏挂 script 标签时这里先红）
      !!window.LitAgentSnapshot && !!window.LitAgentSessions && !!window.LitAgentChatRich,
    // 右栏图标轨（Zotero 式）：AI 与详情共用同一栏宽度，点击图标互相切换。
    // 断言用真实可见性（offsetParent），不只看 hidden 属性——嵌套错误会让
    // 「hidden=false 但被祖先隐藏」这类问题漏网。
    rightRailPresent: !!document.querySelector('#right-rail') && !!document.querySelector('#rail-detail') &&
      !!document.querySelector('#panel-detail') && !!document.querySelector('#agent-drawer') &&
      document.querySelector('#agent-drawer').parentElement.classList.contains('detail-sidebar') &&
      !!document.querySelector('#btn-right-sidebar-toggle') && !!document.querySelector('#btn-left-sidebar-collapse') &&
      !!document.querySelector('#btn-left-sidebar-open'),
    railToggleAtBottom: (function () {
      const rail = document.querySelector('#right-rail');
      const toggle = document.querySelector('#btn-right-sidebar-toggle');
      if (!rail || !toggle || !toggle.closest('.right-rail-footer')) return false;
      const railRect = rail.getBoundingClientRect();
      const toggleRect = toggle.getBoundingClientRect();
      return toggleRect.width <= 36 && toggleRect.top > railRect.top + railRect.height / 2 &&
        railRect.bottom - toggleRect.bottom <= 12;
    })(),
    sidebarCollapseWorks: (function () {
      try {
        const ws = document.querySelector('.workspace');
        const leftClose = document.querySelector('#btn-left-sidebar-collapse');
        const leftOpen = document.querySelector('#btn-left-sidebar-open');
        const rightToggle = document.querySelector('#btn-right-sidebar-toggle');
        const sidebarRect = document.querySelector('#library-sidebar').getBoundingClientRect();
        const closeRect = leftClose.getBoundingClientRect();
        const closeAtTop = closeRect.top >= sidebarRect.top && closeRect.bottom <= sidebarRect.top + 42;
        leftClose.click();
        const leftOnly = ws.classList.contains('left-collapsed') && !ws.classList.contains('rail-collapsed');
        const openRect = leftOpen.getBoundingClientRect();
        const openAtTop = Math.abs(openRect.top - (sidebarRect.top + 12)) <= 2;
        rightToggle.click();
        const both = ws.classList.contains('left-collapsed') && ws.classList.contains('rail-collapsed');
        leftOpen.click();
        const rightOnly = !ws.classList.contains('left-collapsed') && ws.classList.contains('rail-collapsed');
        rightToggle.click();
        const expanded = !ws.classList.contains('left-collapsed') && !ws.classList.contains('rail-collapsed');
        return closeAtTop && openAtTop && leftOnly && both && rightOnly && expanded;
      } catch (error) { return String(error && error.message || error); }
    })(),
    railSwitchWorks: (function () {
      try {
        const railAi = document.querySelector('#btn-agent');
        const railDetail = document.querySelector('#rail-detail');
        const aiPane = document.querySelector('#agent-drawer');
        const detailPane = document.querySelector('#panel-detail');
        if (!railAi || !railDetail || !aiPane || !detailPane) return false;
        const visible = (node) => !!node.offsetParent && node.getBoundingClientRect().height > 0;
        railAi.click();
        const toAi = visible(aiPane) && !visible(detailPane) && railAi.classList.contains('active');
        railDetail.click();
        const toDetail = !visible(aiPane) && visible(detailPane) && railDetail.classList.contains('active');
        return toAi && toDetail;
      } catch (error) { return String(error && error.message || error); }
    })(),
    // 三栏和图标轨共用工作区的上下边界。
    workspacePanesAligned: (function () {
      try {
        const workspace = document.querySelector('.workspace').getBoundingClientRect();
        return ['#library-sidebar', '.center-pane', '#detail-sidebar', '.right-rail'].every(function (selector) {
          const pane = document.querySelector(selector).getBoundingClientRect();
          return Math.abs(pane.top - workspace.top) <= 1 && Math.abs(pane.bottom - workspace.bottom) <= 1;
        });
      } catch (error) { return String(error && error.message || error); }
    })(),
  });
};

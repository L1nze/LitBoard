/* """阅读主题与侧栏切换冒烟。由主进程在隔离窗口执行。""" */
/* global document, window, localStorage, innerHeight, getComputedStyle, innerWidth, PointerEvent */
'use strict';

/** 核验阅读主题与侧栏切换。 */
module.exports = async function rail(input) {
  const { result, settle } = input;
  // 顶栏「设置」必须挂在明面上：语言切换在 设置 → 偏好，而设置本身此前只藏在「···」溢出菜单里，
  // 等于双语界面根本没有可见入口（同 Word/扩展面板当年被投诉「看不到」的坑）
  const settingsBtn = document.querySelector('#btn-sync');
  const settingsRect = settingsBtn && settingsBtn.getBoundingClientRect();
  result.settingsEntryInTopbar = !!settingsBtn && !settingsBtn.hidden &&
    settingsBtn.closest('.menu') === null && !!settingsBtn.closest('.topbar') &&
    !!settingsRect && settingsRect.width > 0 && settingsRect.height > 0;
  // 阅读模式右栏可达且可拖宽：PDF 层打开时轨栏/侧栏浮到遮罩上，把手贴住侧栏左缘，
  // PDF 让位宽度 = 轨栏 + 侧栏实际渲染宽（CSS 的 vw 视觉钳制后也必须贴合，不留缝隙）
  const smokePdfOverlay = document.querySelector('#pdf-overlay');
  smokePdfOverlay.hidden = false;
  await new Promise(function (resolve) { setTimeout(resolve, 80); });
  result.pdfReadingThemesWork = (function () {
    const btn = document.querySelector('#pdf-theme');
    const originalBtn = document.querySelector('#pdf-original-colors');
    if (!btn || !originalBtn || !window.LitTheme) return false;
    const saved = localStorage.getItem('litboard.pdfTheme');
    const raster = document.createElement('canvas');
    raster.className = 'pdf-page';
    const mark = document.createElement('i');
    mark.className = 'pdf-search-mark';
    smokePdfOverlay.append(raster, mark);
    let ok = true;
    try {
      for (const preset of window.LitTheme.PDF_THEMES) {
        btn.click();
        const menu = document.querySelector('#ctx-menu');
        const item = Array.from(menu.querySelectorAll('button')).find(function (el) {
          return preset.name ? el.textContent.includes(preset.name) : el.textContent.includes('原始白纸');
        });
        if (!item) { ok = false; break; }
        const rect = menu.getBoundingClientRect();
        ok = ok && rect.bottom <= innerHeight + 1 && rect.top >= 0;
        item.click();
        ok = ok && smokePdfOverlay.getAttribute('data-reading-theme') === preset.id &&
          document.querySelector('#pdf-tone-hue').getAttribute('values') === (preset.group === 'dark' ? '180' : '0') &&
          localStorage.getItem('litboard.pdfTheme') === preset.id &&
          (getComputedStyle(raster).filter !== 'none') === (preset.id !== 'original') &&
          getComputedStyle(mark).mixBlendMode === (preset.group === 'dark' ? 'screen' : 'multiply');
      }
      originalBtn.click();
      ok = ok && originalBtn.getAttribute('aria-pressed') === 'true' && getComputedStyle(raster).filter === 'none';
      originalBtn.click();
      return ok && originalBtn.getAttribute('aria-pressed') === 'false' && getComputedStyle(raster).filter !== 'none';
    } finally {
      raster.remove(); mark.remove();
      const menu = document.querySelector('#ctx-menu');
      if (menu) menu.remove();
      const api = window.LitTheme.create({ T: function (s) { return s; }, $: function (s) { return document.querySelector(s); } });
      if (saved === null) localStorage.removeItem('litboard.pdfTheme');
      else localStorage.setItem('litboard.pdfTheme', saved);
      api.applyPdfTheme();
    }
  })();
  (function () {
    const wsEl = document.querySelector('.workspace');
    const rail = document.querySelector('.right-rail');
    const sidebar = document.querySelector('.detail-sidebar');
    const resizer = document.querySelector('#resizer-right');
    const railRect = rail.getBoundingClientRect();
    const sideRect = sidebar.getBoundingClientRect();
    const resizerRect = resizer.getBoundingClientRect();
    const giveW = parseFloat(document.body.style.getPropertyValue('--reading-rail-w')) || 0;
    const checks = {
      readingOn: document.body.classList.contains('reading-open') && !wsEl.classList.contains('rail-collapsed'),
      // 固定定位的参照是「布局视口」（不含经典滚动条）——用 clientWidth 而不是 innerWidth，
      // 否则文档一旦出现滚动条，innerWidth 多出滚动条宽度，这条断言会假红
      railFloats: getComputedStyle(rail).position === 'fixed' &&
        Math.abs(railRect.right - document.documentElement.clientWidth) < 1,
      sidebarFloats: getComputedStyle(sidebar).position === 'fixed' && sideRect.width > 40,
      handleFloats: getComputedStyle(resizer).position === 'fixed' && resizerRect.height > 0,
      handleAtSidebarEdge: Math.abs(resizerRect.left + resizerRect.width / 2 - sideRect.left) < 4,
      giveMatches: Math.abs(giveW - (railRect.width + sideRect.width)) < 3
    };
    checks.ok = checks.readingOn && checks.railFloats && checks.sidebarFloats &&
      checks.handleFloats && checks.handleAtSidebarEdge && checks.giveMatches;
    result.readingRail = checks;
  })();
  // 顶栏下拉：同时只允许一个展开，且阅读模式下展开的面板必须完整可见（不被浮层右栏裁掉）。
  // 回归背景：菜单按钮的 click 都 stopPropagation（否则 document 级 dismiss 会把刚展开的
  // 面板立刻关掉），于是「先开导出、再点通知」两个面板都留着——它们同在一个 .menu-wrap 内、
  // 都是 right:0 / top:100%，直接叠在一起；阅读模式下浮层侧栏 z-index 又高于顶栏，面板被裁一半。
  // 逐一点开每个下拉（前一个还开着，正是出问题的时序），检查：只开一个 + 菜单矩形内每点都命中自己。
  await (async function () {
    const toggles = Array.prototype.map.call(
      document.querySelectorAll('.topbar .menu-wrap > button'),
      function (button) { return { button: button, menu: button.nextElementSibling }; }
    ).filter(function (entry) { return !!entry.menu && entry.menu.classList.contains('menu'); });
    const rectOf = function (el) {
      const r = el.getBoundingClientRect();
      return { left: Math.round(r.left), top: Math.round(r.top), right: Math.round(r.right),
        bottom: Math.round(r.bottom), width: Math.round(r.width), height: Math.round(r.height) };
    };
    const openCount = function () {
      return Array.prototype.filter.call(document.querySelectorAll('.topbar .menu'),
        function (m) { return !m.hidden; }).length;
    };
    document.querySelector('#btn-issues').hidden = false; // 无问题记录时通知中心按钮是 hidden
    const diag = { toggles: toggles.length, openCounts: [], covered: [], probeHits: [] };
    let exclusive = toggles.length >= 2;
    let onTop = true;
    for (const entry of toggles) {
      entry.button.click();
      await new Promise(function (resolve) { setTimeout(resolve, 40); });
      const count = openCount();
      diag.openCounts.push(count);
      if (count !== 1 || entry.menu.hidden) exclusive = false;
      const rect = rectOf(entry.menu);
      let miss = 0;
      for (let row = 1; row <= 3; row++) {
        const y = Math.round(rect.top + rect.height * row / 4);
        for (let col = 1; col <= 4; col++) {
          const x = Math.round(rect.left + rect.width * col / 5);
          const hit = document.elementFromPoint(x, y);
          if (!hit || !(hit === entry.menu || entry.menu.contains(hit))) {
            miss++;
            diag.probeHits.push((entry.menu.id || 'menu') + ' ' + x + ',' + y + '=>' +
              (hit ? (hit.id || String(hit.className).slice(0, 30) || hit.tagName) : 'null'));
          }
        }
      }
      diag.covered.push(miss);
      if (miss) onTop = false;
    }
    diag.sidebarRect = rectOf(document.querySelector('.detail-sidebar'));
    diag.railRect = rectOf(document.querySelector('.right-rail'));
    diag.z = {
      topbar: getComputedStyle(document.querySelector('.topbar')).zIndex,
      sidebar: getComputedStyle(document.querySelector('.detail-sidebar')).zIndex,
      rail: getComputedStyle(document.querySelector('.right-rail')).zIndex
    };
    result.topbarMenuExclusive = exclusive;
    result.topbarMenuOnTop = onTop;
    result.topbarMenuDiag = diag;
    Array.prototype.forEach.call(document.querySelectorAll('.topbar .menu'), function (m) { m.hidden = true; });
    await new Promise(function (resolve) { setTimeout(resolve, 20); });
  })();
  smokePdfOverlay.hidden = true;
  await new Promise(function (resolve) { setTimeout(resolve, 80); });
  result.readingRail.restores = !document.body.classList.contains('reading-open');
  result.readingRailOk = result.readingRail.ok && result.readingRail.restores;
  // 右栏停在 AI 面板时点中间列表的条目 → 必须切回详情页；否则详情写进了隐藏面板，看着像「点了没反应」
  document.querySelector('#btn-agent').click();
  await settle();
  const agentPaneShown = !document.querySelector('#agent-drawer').hidden &&
    document.querySelector('#panel-detail').hidden;
  // 离线造一条数据（粘贴 BibTeX）：冒烟库初始为空，没有行就测不了「点行」
  document.querySelector('#btn-paste').click();
  document.querySelector('#paste-area').value =
    '@article{smokeRailPane1, title={Rail Pane Smoke Entry}, author={Doe, Jane}, year={2026}, journal={Smoke}}';
  document.querySelector('#paste-ok').click();
  await settle();
  document.querySelector('#import-folder-ok').click();
  for (let i = 0; i < 60 && !document.querySelector('#table-body tr.lit-row'); i++) await settle();
  const railSeedRow = document.querySelector('#table-body tr.lit-row');
  result.railSeedRow = !!railSeedRow;
  if (railSeedRow) {
    const titleCell = railSeedRow.querySelector('.t-title');
    result.compactTableRows = !!titleCell && getComputedStyle(titleCell).whiteSpace === 'nowrap' &&
      railSeedRow.getBoundingClientRect().height <= 36 &&
      railSeedRow.cells.length === document.querySelectorAll('#lit-table thead th').length;
    const pdfColumnWidth = document.querySelector('#lit-table th[data-column="attachment"]').getBoundingClientRect().width;
    const yearColumnWidth = document.querySelector('#lit-table th[data-column="year"]').getBoundingClientRect().width;
    result.tableNarrowColumnsKeepWidth = Math.abs(pdfColumnWidth - 38) < 2 && Math.abs(yearColumnWidth - 64) < 2;
    result.tableColumnWidthDiag = { viewport: innerWidth, pdf: pdfColumnWidth, year: yearColumnWidth };
    document.querySelector('#table-columns-btn').click();
    const tagsChoice = Array.from(document.querySelectorAll('#ctx-menu .menu-item'))
      .find(function (item) { return item.textContent.trim() === '标签'; });
    if (tagsChoice) tagsChoice.click();
    result.tableColumnPickerWorks = !!tagsChoice &&
      !document.querySelector('#lit-table th[data-column="tags"]').hidden &&
      !!document.querySelector('#table-body tr[data-id] td[data-column="tags"]');
    const titleGrip = document.querySelector('#lit-table th[data-column="title"] .column-resizer');
    const titleWidthBefore = titleGrip.parentElement.getBoundingClientRect().width;
    const widthBefore = JSON.parse(localStorage.getItem('litboard.tableColumns') || '{"title":{"width":260}}').title.width;
    titleGrip.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, clientX: 200 }));
    document.dispatchEvent(new PointerEvent('pointermove', { bubbles: true, clientX: 230 }));
    document.dispatchEvent(new PointerEvent('pointerup', { bubbles: true }));
    result.tableColumnResizeWorks = JSON.parse(localStorage.getItem('litboard.tableColumns') || '{"title":{"width":0}}').title.width > widthBefore &&
      titleGrip.parentElement.getBoundingClientRect().width > titleWidthBefore;
    const sortedBeforeResizeClick = titleGrip.parentElement.classList.contains('sorted');
    titleGrip.parentElement.click(); // 浏览器可能把拖拽收尾 click 派给表头本身
    result.tableResizeDoesNotSort = titleGrip.parentElement.classList.contains('sorted') === sortedBeforeResizeClick;
    titleGrip.parentElement.click();
    result.tableHeaderStillSorts = titleGrip.parentElement.classList.contains('sorted') !== sortedBeforeResizeClick;
    const currentRailSeedRow = document.querySelector('#table-body tr.lit-row');
    (currentRailSeedRow.querySelector('td') || currentRailSeedRow).click();
    await settle();
    result.railPaneSwitchesToDetail = agentPaneShown &&
      document.querySelector('#agent-drawer').hidden &&
      !document.querySelector('#panel-detail').hidden &&
      !document.querySelector('#drawer').hidden &&
      // 切过去还得是「被点那一条」的详情，不能只是面板翻过来了
      String(document.querySelector('#d-title').textContent).indexOf('Rail Pane Smoke Entry') >= 0;
  } else {
    result.railPaneSwitchesToDetail = false;
  }
};

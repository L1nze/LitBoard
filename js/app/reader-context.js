/* """阅读侧栏与助手上下文。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).readerContext = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { RIGHT_SIDEBAR_COLLAPSED_KEY, $, rafThrottle, epubState, pdfState } = ports;

  /* ===== 阅读模式右栏可达性 ===== */
  var annoDockHome = null; // 批注面板还原位（离开阅读模式时回插 PDF 阅读层）
  /** 批注面板收编为右栏第四个页签（仅 PDF 阅读层打开时停靠）；阅读器工具条的
   *  「批注」开关与 rail 页签共用同一 hidden 状态。还原时记住原位插回。 */
  function dockAnnotations(pdfOpen) {
    var anno = document.getElementById('pdf-annotations');
    var aside = document.querySelector('.detail-sidebar');
    if (!anno || !aside) return;
    if (pdfOpen && anno.parentElement !== aside) {
      if (!annoDockHome) annoDockHome = { parent: anno.parentElement, next: anno.nextElementSibling };
      aside.insertBefore(anno, aside.firstElementChild);
      // 停靠前若批注面板正开着 → 切到批注页签，保持「开着」的观感连续
      if (!anno.hidden && window.LitAgentUi && LitAgentUi.switchPane) LitAgentUi.switchPane('anno');
    } else if (!pdfOpen && annoDockHome && anno.parentElement === aside) {
      var anchor = annoDockHome.next && annoDockHome.next.parentElement === annoDockHome.parent ? annoDockHome.next : null;
      annoDockHome.parent.insertBefore(anno, anchor);
      annoDockHome = null;
      anno.hidden = true; // 回阅读层后由阅读器工具条开关重新唤起
      // 若离开时正停在批注页签：右栏其它面板都被 switchPane 藏了，回落到详情
      if (window.LitAgentUi && LitAgentUi.switchPane) LitAgentUi.switchPane('detail');
    }
  }

  /** body.reading-open + 阅读层让位宽度同步：rail 恒可见（--rail-width），
   *  侧栏未收起时再让出 --detail-width。收起/展开经 .rail-collapsed 类变化驱动。 */
  function syncReadingRail() {
    var pdfEl = $('#pdf-overlay');
    var epubEl = $('#epub-overlay');
    var pdfOpen = !!(pdfEl && !pdfEl.hidden);
    var reading = pdfOpen || !!(epubEl && !epubEl.hidden);
    document.body.classList.toggle('reading-open', reading);
    dockAnnotations(pdfOpen);
    var ws = document.querySelector('.workspace');
    var rightCollapsed = !!(ws && ws.classList.contains('rail-collapsed'));
    var detailSidebar = $('#detail-sidebar');
    if (detailSidebar) {
      detailSidebar.setAttribute('aria-hidden', String(rightCollapsed));
      detailSidebar.inert = rightCollapsed;
    }
    var rightToggle = $('#btn-right-sidebar-toggle');
    if (rightToggle) {
      rightToggle.setAttribute('aria-expanded', String(!rightCollapsed));
      var icon = rightToggle.querySelector('use');
      if (icon) icon.setAttribute('href', rightCollapsed ? '#lb-i-chev-l' : '#lb-i-chev-r');
    }
    var railW = parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--rail-width')) || 42;
    var detail = 0;
    if (ws && !ws.classList.contains('rail-collapsed')) {
      detail = parseFloat(getComputedStyle(ws).getPropertyValue('--detail-width')) || 0;
      // 阅读模式侧栏是浮层（CSS 另有 vw 视觉钳制会生效）——按实际渲染宽让位，
      // 拖动把手时 PDF 让位宽度与侧栏左缘严格贴合、不出现缝隙
      if (reading) {
        var sidebar = document.querySelector('.detail-sidebar');
        if (sidebar) detail = Math.round(sidebar.getBoundingClientRect().width);
      }
    }
    document.body.style.setProperty('--reading-rail-w', Math.round(railW + detail) + 'px');
  }

  /** 阅读视图的可用矩形（阅读层实际占用的那块）：阅读模式下右栏让位后，阅读区内的
   *  临时浮层（划词翻译等）必须收在里面——右栏浮层 z-index 高于阅读层，越界部分会被它
   *  盖掉；越到顶栏上也会被顶栏压住。非阅读模式退化为整窗。 */
  function readingViewport() {
    var overlay = $('#pdf-overlay');
    if (document.body.classList.contains('reading-open') && overlay && !overlay.hidden) {
      var rect = overlay.getBoundingClientRect();
      if (rect.width > 0 && rect.height > 0) {
        return { left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom };
      }
    }
    return { left: 0, top: 0, right: window.innerWidth, bottom: window.innerHeight };
  }

  /** 观察两个阅读层的 hidden 与 workspace 的 rail-collapsed 类，保持 body 状态与让位宽度实时同步 */
  function watchReadingRail() {
    var workspace = document.querySelector('.workspace');
    [$('#pdf-overlay'), $('#epub-overlay'), workspace].forEach(function (node) {
      if (!node || typeof MutationObserver === 'undefined') return;
      new MutationObserver(function (mutations) {
        syncReadingRail();
        if (node === workspace && mutations.some(function (mutation) { return mutation.attributeName === 'class'; })) {
          try {
            localStorage.setItem(RIGHT_SIDEBAR_COLLAPSED_KEY,
              workspace.classList.contains('rail-collapsed') ? '1' : '0');
          } catch (error) {}
        }
      }).observe(node, { attributes: true, attributeFilter: ['hidden', 'class'] });
    });
    if (typeof window !== 'undefined') window.addEventListener('resize', rafThrottle(syncReadingRail));
    syncReadingRail();
  }

  /* R19：当前阅读上下文——阅读层可见时返回正在读的文献与位置。
   * getCurrentPaper 的「阅读优先」与 agent 的阅读位置冻结共用这一个来源，避免两处判断漂移。 */
  function currentReadingContext() {
    try {
      var pdfOverlay = document.getElementById('pdf-overlay');
      if (pdfOverlay && !pdfOverlay.hidden && pdfState && pdfState.paper) {
        return { kind: 'pdf', paper: pdfState.paper, attachmentId: pdfState.attachmentId || '',
          page: pdfState.currentPage || 1, pageCount: pdfState.pageCount || 0 };
      }
      var epubOverlay = document.getElementById('epub-overlay');
      if (epubOverlay && !epubOverlay.hidden && epubState && epubState.paper) {
        var prog = epubState.api && epubState.api.progress ? epubState.api.progress() : null;
        return { kind: 'epub', paper: epubState.paper,
          progress: prog && isFinite(prog.percent) ? Math.round(prog.percent) : null };
      }
    } catch (error) {}
    return null;
  }

  /* 阅读器当前划词选区（VSCode 式「当前选中」上下文）：复用划词翻译面板维护的
   * pdfState.selectedText / selectionPositions——选区塌陷或阅读层关闭时它们已被清空，
   * 生命周期天然一致。页码按 R1 契约转成 1 基物理页。 */
  function currentPdfSelectionContext() {
    try {
      var overlay = document.getElementById('pdf-overlay');
      if (!overlay || overlay.hidden || !pdfState || !pdfState.paper) return null;
      var text = String(pdfState.selectedText || '').trim();
      var positions = pdfState.selectionPositions || [];
      if (!text || !positions.length) return null;
      return {
        paperId: pdfState.paper.id,
        attachmentId: pdfState.attachmentId || '',
        page: (positions[0].pageIndex || 0) + 1,
        pageTo: (positions[positions.length - 1].pageIndex || 0) + 1,
        pageCount: pdfState.pageCount || 0,
        text: text
      };
    } catch (error) { return null; }
  }

  /* EPUB 划词选区：位置身份是 CFI + 章节名 + 进度百分比（流式排版没有固定页码）。
   * 章节标签与 #epub-location 用同一算法（TOC href 前缀匹配），与阅读器显示一致。 */
  function currentEpubSelectionContext() {
    try {
      var overlay = document.getElementById('epub-overlay');
      if (!overlay || overlay.hidden || !epubState || !epubState.paper) return null;
      var sel = epubState.pendingSelection;
      var selText = String((sel && sel.text) || '').trim();
      if (!sel || !selText || !sel.cfi) return null;
      var progress = null;
      var chapter = '';
      if (epubState.api) {
        var prog = epubState.api.progress ? epubState.api.progress() : null;
        if (prog && isFinite(prog.percent)) progress = prog.percent;
        var href = epubState.api.currentHref ? epubState.api.currentHref() : '';
        (epubState.tocItems || []).forEach(function (item) {
          if (item.href && href && (href === item.href || href.indexOf(item.href.split('#')[0]) === 0)) chapter = item.label;
        });
      }
      return {
        kind: 'epub',
        paperId: epubState.paper.id,
        attachmentId: epubState.attachmentId || '',
        cfi: sel.cfi,
        chapter: chapter,
        progress: progress,
        text: selText
      };
    } catch (error) { return null; }
  }

  /* R19：阅读位置 / 列表焦点变化后刷新 AI 面板上下文 chips（面板未开或未初始化时安全） */
  function refreshAgentChips() {
    if (window.LitAgentUi && LitAgentUi.refreshChips) LitAgentUi.refreshChips();
  }

  return { syncReadingRail, readingViewport, watchReadingRail, currentReadingContext, currentPdfSelectionContext,
    currentEpubSelectionContext, refreshAgentChips };
});

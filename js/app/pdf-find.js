/* """PDF 页码导航、缩放与搜索。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).pdfFind = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, $, $all, pdfState, saveReadPos, hidePdfOverlay, closePdfTab, updatePdfPageUi, applyPdfViewChange } = ports;

  function closePdfViewer() {
    if ($('#pdf-overlay').hidden) return;
    pdfSearchPanelOpen(false);
    if (!pdfState.paper) { hidePdfOverlay(); return; }
    closePdfTab(pdfState.paper.id + ':' + pdfState.attachmentId); // 关闭当前标签；最后一个关闭时收起阅读器
  }
  /* M3：窄窗 PDF 搜索浮层——≤1220px 时搜索框收起，经切换按钮 / Ctrl+F 唤出；Esc 先收起 */
  function pdfSearchPanelOpen(open) {
    var tools = document.querySelector('.pdf-tools');
    if (!tools) return;
    var wantOpen = typeof open === 'boolean' ? open : !tools.classList.contains('pdf-search-open');
    tools.classList.toggle('pdf-search-open', wantOpen);
    var toggleBtn = $('#pdf-search-toggle');
    if (toggleBtn) toggleBtn.setAttribute('aria-pressed', wantOpen ? 'true' : 'false');
    if (wantOpen) {
      var input = $('#pdf-search');
      input.focus();
      input.select();
    }
  }
  function zoomPdf(delta) {
    pdfState.scale = Math.max(0.6, Math.min(3, Math.round((pdfState.scale + delta) * 100) / 100));
    applyPdfViewChange();
  }
  function togglePdfLayout() {
    pdfState.layout = pdfState.layout === 'single' ? 'spread' : 'single';
    applyPdfViewChange();
  }
  function rotatePdf() {
    pdfState.rotation = (pdfState.rotation + 90) % 360;
    applyPdfViewChange();
  }
  function fitPdfWidth() {
    if (!pdfState.handle || !pdfState.handle.doc) return;
    var scroll = $('#pdf-scroll');
    var pageNumber = pdfState.currentPage || 1;
    pdfState.handle.doc.getPage(pageNumber).then(function (page) {
      var viewport = page.getViewport({ scale: 1, rotation: pdfState.rotation });
      var available = Math.max(240, scroll.clientWidth - 48);
      if (pdfState.layout === 'spread' && scroll.clientWidth > 900) available = (available - 16) / 2;
      pdfState.scale = Math.max(0.6, Math.min(3, Math.round(available / viewport.width * 100) / 100));
      applyPdfViewChange();
    });
  }
  function goToPdfPage(page) {
    if (!pdfState.handle || !pdfState.pageCount) return;
    page = Math.max(1, Math.min(pdfState.pageCount, Number(page) || 1));
    pdfState.handle.goToPage(page);
    updatePdfPageUi(page, pdfState.pageCount);
    saveReadPos();
  }

  function markPdfSearchPage(page) {
    $all('#pdf-scroll .pdf-page-sheet.pdf-search-hit-page').forEach(function (sheet) { sheet.classList.remove('pdf-search-hit-page'); });
    var sheet = $('#pdf-scroll .pdf-page-sheet[data-page="' + page + '"]');
    if (sheet) sheet.classList.add('pdf-search-hit-page');
  }
  function pageSearchResult(pageIndex) {
    for (var i = 0; i < pdfState.searchResults.length; i++) {
      if (pdfState.searchResults[i].pageIndex === pageIndex) return pdfState.searchResults[i];
    }
    return null;
  }
  function applyPdfSearchHighlights(pageIndex, activeIndex) {
    var sheet = $('#pdf-scroll .pdf-page-sheet[data-page="' + (pageIndex + 1) + '"]');
    if (!sheet || !sheet._litTextDivs) return;
    var pageResult = pageSearchResult(pageIndex);
    window.LitPdf.renderSearchLayer(sheet, pageResult ? pageResult.matches : [], activeIndex == null ? -1 : activeIndex);
  }
  /** 换查询后重画全部已渲染页：goToPdfSearchResult 只重画当前命中页，其它页上一轮
   *  查询的高亮会残留（逐字输入时每个中间态各跳一次页，残留更多）；renderSearchLayer
   *  对空结果也会先移除旧层，无命中的页借此一并清干净 */
  function repaintAllPdfSearchHighlights() {
    $all('#pdf-scroll .pdf-page-sheet').forEach(function (sheet) {
      var page = Number(sheet.dataset.page);
      if (page) applyPdfSearchHighlights(page - 1, -1);
    });
  }
  function clearPdfSearchHighlights() {
    $all('#pdf-scroll .pdf-search-layer').forEach(function (layer) { layer.remove(); });
  }
  function onPdfSheetRendered(sheet, pageIndex) {
    if (!pdfState.searchMatches.length) return;
    var activeIndex = -1;
    var current = pdfState.searchMatches[pdfState.searchIndex];
    if (current && current.pageIndex === pageIndex) activeIndex = current.matchIndex;
    applyPdfSearchHighlights(pageIndex, activeIndex);
  }
  function goToPdfSearchResult(delta) {
    if (!pdfState.searchMatches.length) return;
    pdfState.searchIndex = (pdfState.searchIndex + delta + pdfState.searchMatches.length) % pdfState.searchMatches.length;
    var match = pdfState.searchMatches[pdfState.searchIndex];
    $('#pdf-search-status').textContent = (pdfState.searchIndex + 1) + '/' + pdfState.searchMatches.length + T(' 匹配');
    $('#pdf-search-status').title = T('第 ') + (match.pageIndex + 1) + T(' 页');
    markPdfSearchPage(match.pageIndex + 1);
    pdfState.handle.goToPage(match.pageIndex + 1).then(function () {
      applyPdfSearchHighlights(match.pageIndex, match.matchIndex);
    });
    updatePdfPageUi(match.pageIndex + 1, pdfState.pageCount);
  }
  /** 检索选项开关（区分大小写 / 全字匹配）：aria-pressed 是唯一状态源，偏好存 localStorage */
  function pdfSearchOptionOn(id) {
    var button = $(id);
    return !!(button && button.getAttribute('aria-pressed') === 'true');
  }
  function bindPdfSearchOption(id, key) {
    var button = $(id);
    if (!button) return;
    button.setAttribute('aria-pressed', localStorage.getItem(key) === '1' ? 'true' : 'false');
    button.addEventListener('click', function () {
      var on = button.getAttribute('aria-pressed') !== 'true';
      button.setAttribute('aria-pressed', on ? 'true' : 'false');
      try { localStorage.setItem(key, on ? '1' : '0'); } catch (e) {}
      performPdfSearch(false);
    });
  }
  function performPdfSearch(preserveIndex) {
    var query = $('#pdf-search').value.trim();
    if (!pdfState.handle || !query) {
      pdfState.searchResults = []; pdfState.searchMatches = []; pdfState.searchIndex = -1;
      $('#pdf-search-status').textContent = '';
      markPdfSearchPage(-1);
      clearPdfSearchHighlights();
      return;
    }
    var handle = pdfState.handle;
    $('#pdf-search-status').textContent = T('搜索中');
    handle.search(query, {
      caseSensitive: pdfSearchOptionOn('#pdf-search-case'),
      wholeWord: pdfSearchOptionOn('#pdf-search-word')
    }).then(function (results) {
      if (handle !== pdfState.handle) return;
      var matches = [];
      results.forEach(function (pageResult) {
        pageResult.matches.forEach(function (match, matchIndex) {
          matches.push({ pageIndex: pageResult.pageIndex, page: pageResult.page, matchIndex: matchIndex, text: match.text });
        });
      });
      pdfState.searchResults = results;
      pdfState.searchMatches = matches;
      pdfState.searchIndex = preserveIndex ? Math.min(pdfState.searchIndex, matches.length - 1) : -1;
      if (!matches.length) {
        $('#pdf-search-status').textContent = T('无结果');
        markPdfSearchPage(-1);
        clearPdfSearchHighlights();
        return;
      }
      repaintAllPdfSearchHighlights();
      goToPdfSearchResult(1);
    }).catch(function () { $('#pdf-search-status').textContent = T('搜索失败'); });
  }

  return { closePdfViewer, pdfSearchPanelOpen, zoomPdf, togglePdfLayout, rotatePdf, fitPdfWidth, goToPdfPage,
    onPdfSheetRendered, goToPdfSearchResult, bindPdfSearchOption, performPdfSearch };
});

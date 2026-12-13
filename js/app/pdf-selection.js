/* """选区翻译与创建批注。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).pdfSelection = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, desktop, $, toast, save, makeSnapshot, commitUndo, scheduleAutoWriteBack, pdfState,
   syncViewerAnnotations, annotationUid, renderPdfAnnotations } = ports;

  function createPdfAnnotation(type, comment) {
    if (!pdfState.paper || !pdfState.selectionPositions.length) return;
    var now = Date.now();
    var undoBefore = makeSnapshot({ papers: [pdfState.paper.id] });
    var additions = pdfState.selectionPositions.map(function (position) {
      return {
        id: annotationUid(), type: type, color: pdfState.annotationColor, attachmentId: pdfState.attachmentId,
        text: pdfState.selectedText, comment: comment || '', position: position,
        createdAt: now, updatedAt: now
      };
    });
    pdfState.paper.pdfAnnotations = window.LitModel.normalizePdfAnnotations(
      (pdfState.paper.pdfAnnotations || []).concat(additions)
    );
    syncViewerAnnotations();
    commitUndo(T('添加批注'), undoBefore, { papers: [pdfState.paper.id] });
    save();
    scheduleAutoWriteBack();
    renderPdfAnnotations(additions[0] && additions[0].id);
    var selection = window.getSelection();
    if (selection) selection.removeAllRanges();
    hidePdfTranslation();
    toast(T('已添加') + ({ highlight: T('高亮'), underline: T('下划线'), note: T('批注') }[type] || T('批注')));
  }

  var pdfTranslationAnchor = null;
  function positionPdfTranslation() {
    var popover = $('#pdf-translation-popover');
    if (popover.hidden || !pdfTranslationAnchor) return;
    var view = ports.readingViewport();
    var rect = pdfTranslationAnchor;
    popover.style.maxHeight = Math.max(0, Math.min(330, view.bottom - view.top - 24)) + 'px';
    var top = rect.bottom + 10;
    if (top + popover.offsetHeight > view.bottom - 12) top = Math.max(view.top + 12, rect.top - popover.offsetHeight - 10);
    var left = Math.max(view.left + 12, Math.min(view.right - popover.offsetWidth - 12, rect.left));
    popover.style.left = left + 'px';
    popover.style.top = Math.max(view.top + 12, Math.min(view.bottom - popover.offsetHeight - 12, top)) + 'px';
  }
  function hidePdfTranslation() {
    pdfState.translationRequest++;
    pdfTranslationAnchor = null;
    $('#pdf-translation-popover').hidden = true;
    $('#pdf-translation-result').hidden = true;
    $('#pdf-note-composer').hidden = true;
    $('#pdf-note-text').value = '';
    pdfState.selectedText = '';
    pdfState.selectionPositions = [];
    if (pdfState.handle && pdfState.handle.clearSelection) pdfState.handle.clearSelection();
    ports.refreshAgentChips(); // 选区清空，agent 上下文 chip 同步摘掉
  }
  // 自动翻译偏好：阅读器弹层与设置页两处勾选共享同一状态，落 DB settings 表
  var translatorAutoTranslate = false;
  function setTranslatorAutoTranslate(value, persist) {
    translatorAutoTranslate = value === true;
    var popoverBox = $('#pdf-auto-translate');
    if (popoverBox) popoverBox.checked = translatorAutoTranslate;
    var settingsBox = $('#sync-translator-auto');
    if (settingsBox) settingsBox.checked = translatorAutoTranslate;
    if (persist && desktop && desktop.setSetting) {
      desktop.setSetting('translatorAutoTranslate', translatorAutoTranslate).catch(function () {});
    }
  }
  function showPdfTranslationSelection() {
    var selection = window.getSelection();
    if (!selection || selection.rangeCount === 0 || selection.isCollapsed) return hidePdfTranslation();
    var range = selection.getRangeAt(0);
    var scroll = $('#pdf-scroll');
    var node = range.commonAncestorContainer.nodeType === 1 ? range.commonAncestorContainer : range.commonAncestorContainer.parentElement;
    if (!node || !scroll.contains(node)) return hidePdfTranslation();
    var selectionData = pdfState.handle && pdfState.handle.selectionToData
      ? pdfState.handle.selectionToData(range)
      : { text: selection.toString(), positions: pdfState.handle ? pdfState.handle.selectionToPositions(range) : [] };
    var text = selectionData.text.replace(/\s+/g, ' ').trim();
    if (!text) return hidePdfTranslation();
    var positions = selectionData.positions;
    if (!positions.length) return hidePdfTranslation();
    pdfState.selectedText = text.slice(0, 12000);
    pdfState.selectionPositions = positions;
    ports.refreshAgentChips(); // 新选区落定，agent 上下文 chip 即时反映「选中：第 N 页」
    $('#pdf-translation-source').textContent = pdfState.selectedText;
    $('#pdf-translation-provider').textContent = T('可批注或翻译');
    $('#pdf-translation-result').hidden = true;
    $('#pdf-translation-result').textContent = '';
    $('#pdf-translate-selection').disabled = false;
    $('#pdf-translate-selection').textContent = T('翻译');
    var popover = $('#pdf-translation-popover');
    popover.hidden = false;
    // 译文异步填入会改变高度；保留选区位置，让 ResizeObserver 在尺寸变化后重新定位。
    pdfTranslationAnchor = range.getBoundingClientRect();
    positionPdfTranslation();
    if (translatorAutoTranslate) translatePdfSelection();
  }
  function translatePdfSelection() {
    if (!pdfState.selectedText) return;
    if (!desktop || !desktop.translateSelection) { toast(T('划词翻译仅在桌面版可用')); return; }
    var requestId = ++pdfState.translationRequest;
    var button = $('#pdf-translate-selection');
    button.disabled = true;
    button.textContent = T('翻译中…');
    $('#pdf-translation-provider').textContent = T('正在请求翻译服务');
    $('#pdf-translation-result').hidden = false;
    $('#pdf-translation-result').textContent = T('正在翻译…');
    desktop.translateSelection({ text: pdfState.selectedText }).then(function (result) {
      if (requestId !== pdfState.translationRequest) return;
      $('#pdf-translation-provider').textContent = ports.TRANSLATOR_NAMES[result.provider] || result.provider;
      $('#pdf-translation-result').textContent = result.translation;
    }).catch(function (error) {
      if (requestId !== pdfState.translationRequest) return;
      $('#pdf-translation-provider').textContent = T('翻译失败');
      $('#pdf-translation-result').textContent = error && error.message || String(error);
    }).finally(function () {
      if (requestId === pdfState.translationRequest) { button.disabled = false; button.textContent = T('翻译'); }
    });
  }

  return { createPdfAnnotation, positionPdfTranslation, hidePdfTranslation, setTranslatorAutoTranslate,
    showPdfTranslationSelection, translatePdfSelection };
});

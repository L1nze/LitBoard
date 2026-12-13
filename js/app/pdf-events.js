/* """PDF 工具栏、批注与选区事件。""" */
(function (root, bind) {
  if (typeof module === 'object' && module.exports) module.exports = { bind };
  if (root) (root.LitAppModules ||= {}).pdfEvents = { bind };
})(typeof window === 'undefined' ? null : window, function bind(ports) {
  'use strict';
  const { T, desktop, $, $all, toast, save, createNote, addAnnotationsToNote, makeSnapshot, commitUndo,
   dlgPrompt, scheduleAutoWriteBack, pdfState, syncViewerAnnotations, annotationsForAttachment,
   savePdfAnnotationComment, runPdfSearch, applyPdfWheelZoom, renderPdfAnnotations, revealPdfAnnotation,
   focusPdfAnnotation, currentPdfNote, renderPdfNoteEditor, openExcerptDialog, renderExcerptDialog,
   confirmExcerptDialog, openPdfAt, openOutputLink, handleLitboardClick, createPdfAnnotation,
   positionPdfTranslation, hidePdfTranslation, setTranslatorAutoTranslate, showPdfTranslationSelection,
   translatePdfSelection, closePdfViewer, pdfSearchPanelOpen, zoomPdf, togglePdfLayout, rotatePdf, fitPdfWidth,
   goToPdfPage, goToPdfSearchResult, bindPdfSearchOption, openSyncSettings } = ports;

  // PDF 阅读器
  $('#pdf-close').addEventListener('click', closePdfViewer);
  $('#pdf-zoom-in').addEventListener('click', function () { zoomPdf(0.2); });
  $('#pdf-zoom-out').addEventListener('click', function () { zoomPdf(-0.2); });
  $('#pdf-fit-width').addEventListener('click', fitPdfWidth);
  $('#pdf-rotate').addEventListener('click', rotatePdf);
  $('#pdf-layout-toggle').addEventListener('click', togglePdfLayout);
  $('#pdf-theme').addEventListener('click', function (e) { e.stopPropagation(); if (ports.theme) ports.theme.showPdfMenu(); });
  $('#pdf-original-colors').addEventListener('click', function () { if (ports.theme) ports.theme.togglePdfOriginalColors(); });
  $('#rail-translation').addEventListener('click', function () { openSyncSettings('translation'); });
  $('#pdf-page-prev').addEventListener('click', function () { goToPdfPage(pdfState.currentPage - 1); });
  $('#pdf-page-next').addEventListener('click', function () { goToPdfPage(pdfState.currentPage + 1); });
  $('#pdf-page-number').addEventListener('change', function (e) { goToPdfPage(e.target.value); });
  $('#pdf-search').addEventListener('input', runPdfSearch);
  $('#pdf-search').addEventListener('keydown', function (e) {
    if (e.key === 'Enter') { e.preventDefault(); runPdfSearch.flush(); goToPdfSearchResult(e.shiftKey ? -1 : 1); }
  });
  bindPdfSearchOption('#pdf-search-case', 'litboard.pdfSearchCase');
  bindPdfSearchOption('#pdf-search-word', 'litboard.pdfSearchWord');
  $('#pdf-search-prev').addEventListener('click', function () { goToPdfSearchResult(-1); });
  $('#pdf-search-next').addEventListener('click', function () { goToPdfSearchResult(1); });
  $('#pdf-search-toggle').addEventListener('click', function () { pdfSearchPanelOpen(); });
  $('#pdf-annotation-colors').addEventListener('click', function (e) {
    var color = e.target.closest('[data-annotation-color]');
    if (!color) return;
    pdfState.annotationColor = color.dataset.annotationColor;
    $all('#pdf-annotation-colors .pdf-color').forEach(function (button) { button.classList.toggle('active', button === color); });
  });
  $('#pdf-add-highlight').addEventListener('click', function () { createPdfAnnotation('highlight'); });
  $('#pdf-add-underline').addEventListener('click', function () { createPdfAnnotation('underline'); });
  $('#pdf-add-note').addEventListener('click', function () {
    $('#pdf-note-composer').hidden = false;
    $('#pdf-note-text').focus();
  });
  $('#pdf-note-cancel').addEventListener('click', function () { $('#pdf-note-composer').hidden = true; });
  $('#pdf-note-save').addEventListener('click', function () { createPdfAnnotation('note', $('#pdf-note-text').value.trim()); });
  $('#pdf-translate-selection').addEventListener('click', translatePdfSelection);
  $('#pdf-auto-translate').addEventListener('change', function () { setTranslatorAutoTranslate(this.checked, true); });
  $('#pdf-translation-close').addEventListener('click', hidePdfTranslation);
  new ResizeObserver(positionPdfTranslation).observe($('#pdf-translation-popover'));
  $('#pdf-scroll').addEventListener('mouseup', function () { setTimeout(showPdfTranslationSelection, 0); });
  $('#pdf-scroll').addEventListener('keyup', function () { setTimeout(showPdfTranslationSelection, 0); });
  document.addEventListener('selectionchange', function () {
    if ($('#pdf-overlay').hidden || !pdfState.handle || !pdfState.handle.selectionToData) return;
    if (ports.pdfSelectionFrame) cancelAnimationFrame(ports.pdfSelectionFrame);
    ports.pdfSelectionFrame = requestAnimationFrame(function () {
      ports.pdfSelectionFrame = 0;
      var selection = window.getSelection();
      if (!selection || !selection.rangeCount || selection.isCollapsed) {
        // 点翻译/批注弹框（按钮、勾选框、批注输入框）会让原生选区作为 mousedown
        // 默认行为塌掉，但选区仍被弹框钉住：已画高亮驻留，随弹框关闭统一清理
        var pinnedPopover = $('#pdf-translation-popover');
        if (!pinnedPopover || pinnedPopover.hidden) pdfState.handle.clearSelection();
        return;
      }
      var range = selection.getRangeAt(0);
      var ancestor = range.commonAncestorContainer.nodeType === 1
        ? range.commonAncestorContainer : range.commonAncestorContainer.parentElement;
      if (ancestor && $('#pdf-scroll').contains(ancestor)) pdfState.handle.selectionToData(range);
    });
  });
  $('#pdf-scroll').addEventListener('wheel', function (e) {
    if (e.ctrlKey) {
      e.preventDefault();
      applyPdfWheelZoom(e.deltaY < 0 ? 1 : -1);
    } else if (e.shiftKey && Math.abs(e.deltaY) > Math.abs(e.deltaX)) {
      e.preventDefault();
      this.scrollLeft += e.deltaY;
    }
  }, { passive: false });
  $('#pdf-scroll').addEventListener('click', function (e) {
    if (e.target.closest('a, button, input, textarea')) return;
    var selection = window.getSelection();
    if (selection && !selection.isCollapsed) return;
    var sheet = e.target.closest('.pdf-page-sheet');
    if (!sheet) return;
    var marks = sheet.querySelectorAll('.pdf-annotation-mark:not(.pdf-annotation-ink)');
    for (var i = marks.length - 1; i >= 0; i--) {
      var rect = marks[i].getBoundingClientRect();
      if (e.clientX >= rect.left && e.clientX <= rect.right && e.clientY >= rect.top && e.clientY <= rect.bottom) {
        revealPdfAnnotation(marks[i].dataset.annotationId);
        return;
      }
    }
  });
  $('#pdf-annotation-list').addEventListener('click', function (e) {
    var removeButton = e.target.closest('[data-delete-annotation]');
    if (removeButton) {
      var id = removeButton.dataset.deleteAnnotation;
      var annotations = pdfState.paper && pdfState.paper.pdfAnnotations || [];
      var index = annotations.findIndex(function (item) { return item.id === id; });
      if (index === -1) return;
      var removed = annotations[index];
      var undoBefore = makeSnapshot({ papers: [pdfState.paper.id] });
      annotations.splice(index, 1);
      syncViewerAnnotations();
      commitUndo(T('删除批注'), undoBefore, { papers: [pdfState.paper.id] });
      save(); scheduleAutoWriteBack(); renderPdfAnnotations();
      toast(T('已删除批注（笔记中的摘录不受影响）'), 5000, { label: T('撤销'), fn: function () {
        if (!pdfState.paper) return;
        pdfState.paper.pdfAnnotations.splice(Math.min(index, pdfState.paper.pdfAnnotations.length), 0, removed);
        pdfState.paper.pdfAnnotations = window.LitModel.normalizePdfAnnotations(pdfState.paper.pdfAnnotations);
        syncViewerAnnotations();
        save(); renderPdfAnnotations(removed.id);
      } });
      return;
    }
    // 阶段三：单条批注 → 摘录加入当前目标笔记
    var toNoteButton = e.target.closest('[data-annotation-to-note]');
    if (toNoteButton) {
      if (!pdfState.paper) return;
      var annId = toNoteButton.dataset.annotationToNote;
      var source = pdfState.paper.pdfAnnotations.find(function (item) { return item.id === annId; });
      if (!source) return;
      var note = currentPdfNote() || createNote(pdfState.paper.id, '');
      var added = addAnnotationsToNote(note, [source], pdfState.paper);
      if (added) {
        if (ports.pdfNotePanel) ports.pdfNotePanel.setCurrentId(note.id);
        renderPdfNoteEditor();
        toast(T('✓ 已加入「') + (note.title || T('笔记')) + T('」（可在预览中点 ↩ 定位）'));
      }
      return;
    }
    // 阶段三：批注标签 chips（点击移除）
    var tagChip = e.target.closest('[data-annotation-tag-remove]');
    if (tagChip) {
      if (!pdfState.paper) return;
      var tagAnn = pdfState.paper.pdfAnnotations.find(function (item) { return item.id === tagChip.dataset.annotationTagRemove; });
      if (!tagAnn) return;
      var undoBeforeTag = makeSnapshot({ papers: [pdfState.paper.id] });
      tagAnn.tags = (tagAnn.tags || []).filter(function (tag) { return tag !== tagChip.dataset.tag; });
      tagAnn.updatedAt = Date.now();
      pdfState.paper.pdfAnnotations = window.LitModel.normalizePdfAnnotations(pdfState.paper.pdfAnnotations);
      syncViewerAnnotations();
      commitUndo(T('批注移除标签'), undoBeforeTag, { papers: [pdfState.paper.id] });
      save(); renderPdfAnnotations(tagAnn.id);
      return;
    }
    if (e.target.closest('textarea') || e.target.closest('input')) return;
    var item = e.target.closest('[data-annotation-id]');
    if (item) focusPdfAnnotation(item.dataset.annotationId);
  });
  // 阶段三：批注标签输入（回车添加）
  $('#pdf-annotation-list').addEventListener('keydown', function (e) {
    var input = e.target.closest('[data-annotation-tag-input]');
    if (!input || e.key !== 'Enter') return;
    e.preventDefault();
    if (!pdfState.paper) return;
    var tagAnn = pdfState.paper.pdfAnnotations.find(function (item) { return item.id === input.dataset.annotationTagInput; });
    var tag = input.value.trim();
    if (!tagAnn || !tag) return;
    var undoBefore = makeSnapshot({ papers: [pdfState.paper.id] });
    tagAnn.tags = (tagAnn.tags || []).concat([tag]);
    tagAnn.updatedAt = Date.now();
    pdfState.paper.pdfAnnotations = window.LitModel.normalizePdfAnnotations(pdfState.paper.pdfAnnotations);
    syncViewerAnnotations();
    commitUndo(T('批注加标签'), undoBefore, { papers: [pdfState.paper.id] });
    save(); renderPdfAnnotations(tagAnn.id);
  });
  // 阶段三：批注 → 笔记入口
  $('#pdf-annotations-to-note').addEventListener('click', function () {
    if (pdfState.paper) openExcerptDialog(pdfState.paper);
  });
  $('#pdf-annotations-all-note').addEventListener('click', function () {
    if (!pdfState.paper) return;
    var annotations = annotationsForAttachment(pdfState.paper, pdfState.attachment);
    if (!annotations.length) { toast(T('本篇还没有批注')); return; }
    var note = createNote(pdfState.paper.id, '《' + pdfState.paper.title + T('》批注笔记'));
    var n = addAnnotationsToNote(note, annotations.slice(), pdfState.paper);
    if (ports.pdfNotePanel) ports.pdfNotePanel.setCurrentId(note.id);
    renderPdfNoteEditor();
    toast(T('✓ 已生成批注笔记（') + n + T(' 条摘录）'));
  });
  $('#excerpt-cancel').addEventListener('click', function () { $('#excerpt-mask').hidden = true; ports.excerptDlg = null; });
  $('#excerpt-confirm').addEventListener('click', confirmExcerptDialog);
  $('#excerpt-tag-filter').addEventListener('change', function (e) {
    if (!ports.excerptDlg) return;
    ports.excerptDlg.tagFilter = e.target.value;
    renderExcerptDialog();
  });
  $('#excerpt-target-new').addEventListener('click', function () {
    if (!ports.excerptDlg) return;
    var paper = ports.excerptDlg.paper;
    dlgPrompt(T('新建笔记'), T('标题；留空则创建跨文献主题笔记'), '').then(function (title) {
      if (title == null) return;
      var note = createNote(title.trim() ? paper.id : '', title.trim());
      save(); renderExcerptDialog();
      $('#excerpt-target').value = note.id;
    });
  });
  $('#pdf-annotation-list').addEventListener('input', function (e) {
    var input = e.target.closest('[data-annotation-comment]');
    if (!input || !pdfState.paper) return;
    var annotation = pdfState.paper.pdfAnnotations.find(function (item) { return item.id === input.dataset.annotationComment; });
    if (!annotation) return;
    annotation.comment = input.value;
    annotation.updatedAt = Date.now();
    savePdfAnnotationComment();
  });
  // 阶段三：litboard:// 出处定位（笔记预览/正文内的摘录锚）
  document.addEventListener('click', handleLitboardClick);
  if (desktop && desktop.onOpenTarget) {
    desktop.onOpenTarget(function (target) { if (target && target.outputUrl) openOutputLink(target.outputUrl); else openPdfAt(target); });
  }
  $('#pdf-external').addEventListener('click', function () {
    if (pdfState.paper && desktop) desktop.openPath(pdfState.paper.pdfPath);
  });

});

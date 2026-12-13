/* """PDF 版式、渲染与批注定位。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).pdfView = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, $, esc, maybeImportPdfAnnotations, pdfState, startPdfReadingTimer, saveReadPos,
   annotationsForAttachment, updatePdfPageUi, detectScannedPdf, renderPdfOutline, renderPdfThumbs } = ports;

  function updatePdfViewUi() {
    $('#pdf-zoom').textContent = Math.round(pdfState.scale * 100) + '%';
    $('#pdf-layout-toggle').setAttribute('aria-pressed', pdfState.layout === 'spread' ? 'true' : 'false');
    $('#pdf-layout-toggle').title = pdfState.layout === 'spread' ? T('切换为单栏阅读') : T('切换为双栏阅读');
  }

  // 视图参数（缩放/版式/旋转）变化：优先走 relayout 原位重排（复用文档、保留旧位图
  // 做拉伸预览，无白屏闪烁）；文档尚未就绪时回退全量重开
  function applyPdfViewChange() {
    updatePdfViewUi();
    var handle = pdfState.handle;
    var fast = !!(handle && handle.relayout && handle.relayout({
      scale: pdfState.scale,
      layout: pdfState.layout,
      rotation: pdfState.rotation
    }));
    if (!fast) renderPdfViewer();
    saveReadPos();
  }

  function renderPdfViewer() {
    var scroll = $('#pdf-scroll');
    var attachment = pdfState.attachment;
    if (ports.pdfThumbsObserver) { ports.pdfThumbsObserver.disconnect(); ports.pdfThumbsObserver = null; }
    $('#pdf-outline').innerHTML = '';
    $('#pdf-thumbs').innerHTML = '';
    ports.pdfOutlineRows = [];
    if (!pdfState.paper || !attachment || !attachment.path) {
      scroll.innerHTML = T('<div class="pdf-loading">⚠ 当前附件没有本地 PDF 文件</div>');
      return;
    }
    var targetPage = pdfState.currentPage;
    var token = ++pdfState.renderToken;
    if (pdfState.handle) pdfState.handle.cancel();
    scroll.innerHTML = T('<div class="pdf-loading">正在渲染 PDF…</div>');
    updatePdfViewUi();
    pdfState.handle = window.LitPdf.renderPdf(attachment.path, scroll, {
      scale: pdfState.scale,
      layout: pdfState.layout,
      rotation: pdfState.rotation,
      textLayer: true,
      annotations: annotationsForAttachment(pdfState.paper, attachment),
      onPageChange: updatePdfPageUi,
      onSheetRendered: ports.onPdfSheetRendered,
      onAnnotationClick: revealPdfAnnotation
    });
    pdfState.handle.promise.then(function (doc) {
      if (token !== pdfState.renderToken || !doc) return;
      updatePdfPageUi(Math.min(targetPage, doc.numPages), doc.numPages);
      startPdfReadingTimer(pdfState.paper, pdfState.attachmentId);
      updatePdfViewUi();
      if (targetPage > 1) pdfState.handle.goToPage(targetPage);
      if ($('#pdf-search').value.trim()) ports.performPdfSearch(true);
      maybeImportPdfAnnotations(pdfState.paper, pdfState.attachment);
      detectScannedPdf(doc);
      if (!$('#pdf-side').hidden) {
        if ($('#pdf-side').dataset.tab === 'thumbs') renderPdfThumbs(doc);
        else renderPdfOutline(doc);
      }
    }).catch(function (err) {
      if (token !== pdfState.renderToken) return;
      scroll.innerHTML = T('<div class="pdf-loading">⚠ 无法渲染：') + esc(err && err.message || String(err)) + '</div>';
    });
  }

  function renderPdfAnnotations(activeId) {
    var list = $('#pdf-annotation-list');
    var empty = $('#pdf-annotation-empty');
    var annotations = annotationsForAttachment(pdfState.paper, pdfState.attachment);
    list.innerHTML = '';
    $('#pdf-annotation-count').textContent = annotations.length;
    empty.hidden = annotations.length > 0;
    annotations.forEach(function (annotation) {
      var item = document.createElement('article');
      item.className = 'pdf-annotation-item' + (annotation.id === activeId ? ' active' : '');
      item.dataset.annotationId = annotation.id;
      item.style.setProperty('--annotation-color', annotation.color);
      var head = document.createElement('div');
      head.className = 'pdf-annotation-item-head';
      var label = document.createElement('strong');
      label.textContent = { highlight: T('高亮'), underline: T('下划线'), note: T('批注'), snapshot: T('截图'), ink: T('手写') }[annotation.type] || T('批注');
      var page = document.createElement('span');
      page.textContent = T('第 ') + (annotation.position.pageIndex + 1) + T(' 页');
      var remove = document.createElement('button');
      remove.type = 'button';
      remove.className = 'pdf-annotation-delete';
      remove.dataset.deleteAnnotation = annotation.id;
      remove.title = T('删除批注');
      remove.setAttribute('aria-label', T('删除批注'));
      remove.textContent = '×';
      head.appendChild(label); head.appendChild(page); head.appendChild(remove);
      var quote = document.createElement('p');
      quote.className = 'pdf-annotation-quote';
      if (annotation.type === 'snapshot' && annotation.imagePath) {
        var img = document.createElement('img');
        img.className = 'pdf-annotation-thumb';
        img.src = 'file:///' + String(annotation.imagePath).replace(/\\/g, '/');
        img.alt = T('区域截图');
        quote.appendChild(img);
      } else {
        quote.textContent = annotation.text || T('无文字内容');
      }
      var comment = document.createElement('textarea');
      comment.className = 'pdf-annotation-comment';
      comment.dataset.annotationComment = annotation.id;
      comment.rows = 2;
      comment.placeholder = T('添加批注内容…');
      comment.value = annotation.comment || '';
      var actions = document.createElement('div');
      actions.className = 'pdf-annotation-actions';
      var toNote = document.createElement('button');
      toNote.type = 'button';
      toNote.className = 'btn btn-ghost btn-xs';
      toNote.dataset.annotationToNote = annotation.id;
      toNote.title = T('把这条批注作为摘录加入笔记');
      toNote.textContent = T('加到笔记');
      actions.appendChild(toNote);
      var tagBox = document.createElement('span');
      tagBox.className = 'pdf-annotation-tags';
      (annotation.tags || []).forEach(function (tag) {
        var chipEl = document.createElement('span');
        chipEl.className = 'pdf-annotation-tag';
        chipEl.dataset.annotationTagRemove = annotation.id;
        chipEl.dataset.tag = tag;
        chipEl.title = T('点击移除标签');
        chipEl.textContent = tag;
        tagBox.appendChild(chipEl);
      });
      var tagInput = document.createElement('input');
      tagInput.className = 'pdf-annotation-tag-input';
      tagInput.dataset.annotationTagInput = annotation.id;
      tagInput.placeholder = T('＋标签');
      tagInput.setAttribute('aria-label', T('批注标签'));
      tagBox.appendChild(tagInput);
      actions.appendChild(tagBox);
      item.appendChild(head); item.appendChild(quote); item.appendChild(comment); item.appendChild(actions);
      list.appendChild(item);
    });
  }

  function revealPdfAnnotation(annotationId) {
    if (!annotationsForAttachment(pdfState.paper, pdfState.attachment).some(function (item) { return item.id === annotationId; })) return;
    if (window.LitAgentUi && window.LitAgentUi.switchPane) window.LitAgentUi.switchPane('anno');
    renderPdfAnnotations(annotationId);
    var item = $('#pdf-annotation-list [data-annotation-id="' + annotationId + '"]');
    if (item) item.scrollIntoView({ block: 'nearest' });
  }

  function focusPdfAnnotation(annotationId) {
    if (!pdfState.paper) return;
    var annotation = annotationsForAttachment(pdfState.paper, pdfState.attachment).find(function (item) { return item.id === annotationId; });
    if (!annotation) return;
    var paperId = pdfState.paper.id, attachmentId = pdfState.attachment.id;
    if (pdfState.handle) pdfState.handle.goToPage(annotation.position.pageIndex + 1).then(function () {
      if (!pdfState.paper || pdfState.paper.id !== paperId || !pdfState.attachment || pdfState.attachment.id !== attachmentId) return;
      var sheet = $('#pdf-scroll .pdf-page-sheet[data-page="' + (annotation.position.pageIndex + 1) + '"]');
      if (!sheet) return;
      var marks = sheet.querySelectorAll('.pdf-annotation-mark');
      var first = null;
      marks.forEach(function (mark) {
        if (mark.dataset.annotationId !== annotationId) return;
        if (!first) first = mark;
        mark.classList.remove('pdf-annotation-flash');
        void mark.offsetWidth;
        mark.classList.add('pdf-annotation-flash');
      });
      if (first) first.scrollIntoView({ block: 'center', inline: 'nearest', behavior: 'smooth' });
    });
    renderPdfAnnotations(annotationId);
    var item = $('#pdf-annotation-list [data-annotation-id="' + annotationId + '"]');
    if (item) item.scrollIntoView({ block: 'nearest' });
  }

  return { updatePdfViewUi, applyPdfViewChange, renderPdfViewer, renderPdfAnnotations, revealPdfAnnotation,
    focusPdfAnnotation };
});

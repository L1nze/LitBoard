/* """侧栏宽度与 OCR 事件。""" */
(function (root, bind) {
  if (typeof module === 'object' && module.exports) module.exports = { bind };
  if (root) (root.LitAppModules ||= {}).pdfLayoutEvents = { bind };
})(typeof window === 'undefined' ? null : window, function bind(ports) {
  'use strict';
  const { T, $, clamp, dlgConfirm, pdfState, PDF_SIDE_WIDTH_KEY, PDF_SIDE_COLLAPSED_KEY, hideOcrBanner,
   ocrPdfPages, setPdfSideVisible, selectPdfSideTab } = ports;

  try {
    var savedPdfSideWidth = Number(localStorage.getItem(PDF_SIDE_WIDTH_KEY));
    if (savedPdfSideWidth) $('#pdf-reader-main').style.setProperty('--pdf-side-width', clamp(savedPdfSideWidth, 160, 420) + 'px');
    if (localStorage.getItem(PDF_SIDE_COLLAPSED_KEY) === '1') setPdfSideVisible(false);
  } catch (e) {}
  $('#pdf-side-toggle').addEventListener('click', function () { setPdfSideVisible($('#pdf-side').hidden); });
  $('#pdf-side-collapse').addEventListener('click', function () { setPdfSideVisible(false); });
  $('#pdf-side-open').addEventListener('click', function () { setPdfSideVisible(true); });
  $('#pdf-side-tab-outline').addEventListener('click', function () { selectPdfSideTab('outline'); });
  $('#pdf-side-tab-thumbs').addEventListener('click', function () { selectPdfSideTab('thumbs'); });
  $('#pdf-side').querySelector('.pdf-side-tabs').addEventListener('keydown', function (e) {
    if (!e.target.classList.contains('pdf-side-tab') || (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight')) return;
    e.preventDefault();
    var next = e.target.id === 'pdf-side-tab-outline' ? 'thumbs' : 'outline';
    selectPdfSideTab(next);
    $('#pdf-side-tab-' + next).focus();
  });
  (function () {
    var grip = $('#pdf-side-resizer');
    var main = $('#pdf-reader-main');
    var startX = 0, startWidth = 240;
    function width() { return parseFloat(getComputedStyle(main).getPropertyValue('--pdf-side-width')) || 240; }
    function resize(value) {
      var max = Math.max(160, Math.min(420, main.clientWidth - 340));
      var next = clamp(value, 160, max);
      main.style.setProperty('--pdf-side-width', next + 'px');
      grip.setAttribute('aria-valuenow', String(next));
      grip.setAttribute('aria-valuemax', String(max));
    }
    function saveWidth() {
      try { localStorage.setItem(PDF_SIDE_WIDTH_KEY, String(width())); } catch (e) {}
    }
    grip.setAttribute('aria-valuemin', '160');
    grip.setAttribute('aria-valuemax', '420');
    grip.setAttribute('aria-valuenow', String(width()));
    grip.addEventListener('pointerdown', function (e) {
      startX = e.clientX;
      startWidth = width();
      grip.setPointerCapture(e.pointerId);
      grip.classList.add('dragging');
      document.body.classList.add('resizing-panes');
    });
    grip.addEventListener('pointermove', function (e) {
      if (grip.hasPointerCapture(e.pointerId)) resize(startWidth + e.clientX - startX);
    });
    function finish(e) {
      if (grip.hasPointerCapture(e.pointerId)) grip.releasePointerCapture(e.pointerId);
      grip.classList.remove('dragging');
      document.body.classList.remove('resizing-panes');
      saveWidth();
    }
    grip.addEventListener('pointerup', finish);
    grip.addEventListener('pointercancel', finish);
    grip.addEventListener('dblclick', function () { resize(240); saveWidth(); });
    grip.addEventListener('keydown', function (e) {
      if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return;
      e.preventDefault();
      resize(width() + (e.key === 'ArrowRight' ? 10 : -10));
      saveWidth();
    });
  })();
  $('#pdf-ocr-page').addEventListener('click', function () {
    if (!pdfState.handle || !pdfState.pageCount) return;
    ocrPdfPages([pdfState.currentPage - 1]);
  });
  $('#pdf-ocr-all').addEventListener('click', function () {
    if (!pdfState.handle || !pdfState.pageCount) return;
    dlgConfirm(T('全文 OCR'), T('对全部 ') + pdfState.pageCount + T(' 页执行 OCR？耗时较长，期间可继续浏览。'), T('开始 OCR')).then(function (ok) {
      if (!ok) return;
      var all = [];
      for (var i = 0; i < pdfState.pageCount; i++) all.push(i);
      ocrPdfPages(all);
    });
  });
  $('#pdf-ocr-cancel').addEventListener('click', function () {
    if (ports.ocrBusy && window.LitOcr) window.LitOcr.cancel();
    hideOcrBanner();
  });

});

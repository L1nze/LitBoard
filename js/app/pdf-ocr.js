/* """扫描件识别与 OCR 任务。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).pdfOcr = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, desktop, $, toast, primaryAttachment, pdfState } = ports;

  // ---------- OCR（扫描件） ----------

  function hideOcrBanner() {
    $('#pdf-ocr-banner').hidden = true;
  }

  function detectScannedPdf(doc) {
    if (!doc || !desktop || !window.LitOcr) return;
    var checks = [];
    var pagesToCheck = Math.min(3, doc.numPages);
    // 轻路径：doc.pageTextLength(p)（pdfimport 内核实装）直接给页字符数；
    // 旧内核无此方法时回退「拉 3 页完整 quads 只为数字符」的旧路径
    var lightPath = typeof doc.pageTextLength === 'function';
    for (var p = 1; p <= pagesToCheck; p++) {
      (function (pageNum) {
        var task = lightPath
          ? Promise.resolve(doc.pageTextLength(pageNum))
          : doc.getPage(pageNum).then(function (page) {
            return page.getTextContent();
          }).then(function (content) {
            return content.items.reduce(function (sum, item) { return sum + (item.str || '').trim().length; }, 0);
          });
        checks.push(task.catch(function () { return 0; }));
      })(p);
    }
    Promise.all(checks).then(function (counts) {
      if (token0Invalid()) return;
      var hasText = counts.some(function (c) { return c > 20; });
      var banner = $('#pdf-ocr-banner');
      if (hasText) { banner.hidden = true; return; }
      // 已有 OCR 索引则不必提示
      desktop.pdfSearchMeta().then(function (meta) {
        if (token0Invalid()) return;
        var entry = meta && (meta[pdfState.paper.id + ':' + pdfState.attachmentId] || meta[pdfState.paper.id]);
        banner.hidden = !!(entry && entry.method === 'ocr');
      }).catch(function () {});
    });
    function token0Invalid() { return !pdfState.paper || pdfState.handle && pdfState.handle.doc !== doc; }
  }

  function ocrPdfPages(pageIndexes) {
    if (!window.LitOcr || !pdfState.handle || !pdfState.handle.doc || !pdfState.paper) return;
    if (ports.ocrBusy) { toast(T('OCR 正在进行中…')); return; }
    var doc = pdfState.handle.doc;
    var paper = pdfState.paper;
    // OCR 是跨多个异步边界的长任务。目标身份必须在启动时冻结；用户切换阅读标签后
    // pdfState 会指向另一附件，若落库时再读它，会把旧文档正文写进新附件索引。
    var attachmentId = pdfState.attachmentId;
    var attachment = pdfState.attachment;
    var fingerprint = attachment && attachment.fingerprint || paper.pdfFingerprint || '';
    ports.ocrBusy = true;
    var banner = $('#pdf-ocr-banner');
    var textEl = $('#pdf-ocr-banner-text');
    banner.hidden = false;
    textEl.textContent = T('OCR 准备中（首次需下载约 21MB 识别模型）…');
    window.LitOcr.ensureData().then(function (status) {
      return window.LitOcr.ocrPages(pageIndexes, status.dir, function (pageIndex) {
        return doc.getPage(pageIndex + 1).then(function (page) {
          var viewport = page.getViewport({ scale: 2 });
          var canvas = document.createElement('canvas');
          return page.renderToCanvas(canvas, viewport.scale, viewport.rotation);
        });
      }, function (progress) {
        textEl.textContent = T('OCR 识别中 ') + progress.done + '/' + progress.total + T('（第 ') + progress.page + T(' 页）…');
      });
    }).then(function (result) {
      var pages = result && result.pages || {};
      if (!Object.keys(pages).length) return null;
      // A-followup #2：旧版单 PDF 时代的索引行写在 attachmentId='' 上。只有当前打开的
      // 正是该文献主 PDF 时才允许读它——读补充材料的索引绝不能被主文献正文顶上。
      var ocrMainAtt = primaryAttachment(paper);
      var ocrLegacy = !!ocrMainAtt && ocrMainAtt.id === attachmentId;
      return desktop.pdfSearchGetPages(paper.id, attachmentId, ocrLegacy).then(function (existing) {
        var merged = Array.isArray(existing) ? existing.slice() : [];
        Object.keys(pages).forEach(function (idx) { merged[Number(idx)] = pages[idx]; });
        return desktop.pdfSearchPut({
          paperId: paper.id,
          attachmentId: attachmentId,
          fingerprint: fingerprint,
          method: 'ocr',
          pages: merged
        });
      }).then(function () {
        if (window.LitPdfSearch) window.LitPdfSearch.resetCache();
        toast(T('✓ OCR 完成：') + Object.keys(pages).length + T(' 页，全文检索已可用'));
      });
    }).catch(function (error) {
      toast(T('⚠ OCR 失败：') + (error && error.message || error));
    }).finally(function () {
      ports.ocrBusy = false;
      hideOcrBanner();
    });
  }

  return { hideOcrBanner, detectScannedPdf, ocrPdfPages };
});

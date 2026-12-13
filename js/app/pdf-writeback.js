/* """PDF 批注写回与导入。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).pdfWriteback = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, desktop, toast, save } = ports;

  // ---------- 批注写回 / 标准批注导入 ----------
  var writeBackTimer = null;

  function writeBackPdfAnnotations(paper, attachment, silent) {
    if (typeof attachment === 'boolean') { silent = attachment; attachment = ports.pdfAttachment(paper, ''); }
    if (!desktop || !desktop.writePdf || !window.LitPdf || !window.LitPdf.writeAnnotations) {
      if (!silent) toast(T('写回批注需要桌面版'));
      return Promise.resolve(false);
    }
    if (!paper || !attachment || !attachment.path) {
      if (!silent) toast(T('没有本地 PDF'));
      return Promise.resolve(false);
    }
    var annotations = ports.annotationsForAttachment(paper, attachment);
    return desktop.readFileBytes(attachment.path).then(function (bytes) {
      return window.LitPdf.writeAnnotations(new Uint8Array(bytes), annotations);
    }).then(function (result) {
      if (!result.written) {
        if (!silent) toast(T('所有批注已在 PDF 中（幂等跳过）'));
        return false;
      }
      return desktop.writePdf({ path: attachment.path, bytes: result.bytes }).then(function (writeResult) {
        if (writeResult && writeResult.error) {
          if (!silent) toast(T('⚠ 写回失败：') + writeResult.error);
          return false;
        }
        if (!silent) toast(T('✓ 已写回 ') + result.written + T(' 条批注（原文件已留 .litbak 备份）'));
        return true;
      });
    }).catch(function (e) {
      if (!silent) toast(T('⚠ 写回失败：') + (e && e.message || e));
      return false;
    });
  }

  function scheduleAutoWriteBack() {
    if (!ports.autoWriteBack || !ports.pdfState.paper) return;
    var targetPaper = ports.pdfState.paper;
    var targetAttachment = ports.pdfState.attachment;
    clearTimeout(writeBackTimer);
    writeBackTimer = setTimeout(function () {
      if (targetPaper && targetAttachment) writeBackPdfAnnotations(targetPaper, targetAttachment, true);
    }, 1500);
  }

  /** 打开 PDF 后检测文件内已有的标准批注，提示导入到库 */
  function maybeImportPdfAnnotations(paper, attachment) {
    if (!window.LitPdf || !window.LitPdf.readAnnotations || !paper || !attachment) return;
    window.LitPdf.readAnnotations(attachment.path).then(function (found) {
      if (!found || !found.length) return;
      found = found.map(function (annotation) { return Object.assign({}, annotation, { attachmentId: attachment.id }); });
      var existing = {};
      var existingFp = {};
      ports.annotationsForAttachment(paper, attachment).forEach(function (a) {
        existing[a.id] = true;
        existingFp[window.LitModel.annotationFingerprint(a)] = true;
      });
      // 内容级去重：与库内已有批注同指纹（页+矩形+文本）的 PDF 内嵌批注视为重复
      // （典型来源：Zotero 数据库批注已入库，同一 PDF 又内嵌了一份）
      var fresh = found.filter(function (a) {
        return !existing[a.id] && !existingFp[window.LitModel.annotationFingerprint(a)];
      });
      if (!fresh.length) return;
      toast(T('PDF 里自带 ') + fresh.length + T(' 条批注'), 9000, {
        label: T('导入到库'), fn: function () {
          paper.pdfAnnotations = window.LitModel.normalizePdfAnnotations(
            (paper.pdfAnnotations || []).concat(fresh));
          save();
          if (ports.pdfState.paper === paper && ports.pdfState.attachment === attachment) {
            ports.syncViewerAnnotations();
            ports.renderPdfAnnotations();
          }
          toast(T('✓ 已导入 ') + fresh.length + T(' 条批注'));
        }
      });
    }).catch(function () {});
  }

  return { scheduleAutoWriteBack, maybeImportPdfAnnotations };
});

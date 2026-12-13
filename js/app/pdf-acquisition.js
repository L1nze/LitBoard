/* """开放获取 PDF 下载与后台补全。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).pdfAcquisition = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, desktop, state, $, setBtnLabel, uid, toast, save, renderAll, dlgPick, openDrawer } = ports;

  // ---------- 开放获取 PDF 下载（详情栏「PDF」按钮 + 扩展抓取自动补全共用） ----------
  var pdfDownloading = false;
  var pdfDownloadSource = '';
  function pdfSafeFileName(p) {
    var base = String(p.title || p.pdfFileName || 'paper')
      .replace(/[\\/:*?"<>|\u0000-\u001f]+/g, ' ').replace(/\s+/g, ' ').trim().slice(0, 120);
    if (p.year) base += '-' + p.year;
    return (base || 'paper') + '.pdf';
  }
  /* 下载文件名固定使用默认模板（与「按模板重命名」同一口径），回退标题-年份。
   * 返回不含扩展名的主名（.pdf 由主进程 safePdfFileName 统一补）。 */
  function pdfDownloadBaseName(p) {
    var template = (window.LitRename && window.LitRename.DEFAULT_TEMPLATE) || '{author} - {year} - {title}';
    var base = (window.LitRename && window.LitRename.buildName(p, template)) || '';
    if (!base || base === 'paper') {
      base = pdfSafeFileName(p).replace(/\.pdf$/i, '');
    }
    return base;
  }
  function setPdfButton(label, disabled) {
    var btn = $('#d-fetch-pdf');
    if (!btn) return;
    btn.disabled = !!disabled;
    setBtnLabel(btn, label);
    btn.title = label === 'PDF' ? T('从 OpenAlex / Semantic Scholar 查找开放获取 PDF 并保存到本机') : label;
    btn.setAttribute('aria-label', label === 'PDF' ? T('获取 PDF') : label);
  }
  /* 下载落盘后静默构建该篇全文索引：新附件不在索引 meta 里，reindex 只提取这一篇 */
  function indexPaperFulltext(paper) {
    if (!window.LitPdfSearch || !window.LitPdfSearch.reindex) return;
    window.LitPdfSearch.reindex([paper]).catch(function () {});
  }
  /* opts.quiet = 后台自动补全：不弹抽屉、不 toast，失败静默（详情栏按钮流程保持原交互） */
  function downloadPdfCandidate(p, candidates, index, opts) {
    var quiet = !!(opts && opts.quiet);
    var c = candidates[index];
    pdfDownloadSource = c.source;
    setPdfButton(c.source + '…', true);
    return desktop.downloadPdf({
      url: c.url,
      name: pdfDownloadBaseName(p),
      paperId: p.id
    }).then(function (result) {
      if (!result || result.canceled) {
        if (!quiet) toast(T('已取消下载'));
        setPdfButton('PDF', false);
        return;
      }
      if (result.error) {
        if (index + 1 < candidates.length) {
          if (!quiet) toast(c.source + T(' 下载失败：') + result.error + T('，尝试下一个来源…'));
          return downloadPdfCandidate(p, candidates, index + 1, opts);
        }
        if (!quiet) toast(T('⚠ 下载失败：') + result.error);
        setPdfButton('PDF', false);
        return;
      }
      p.attachments = (p.attachments || []).filter(function (att) {
        return !(att && att.kind === 'pdf' && att.path === result.path);
      });
      p.attachments.unshift({
        id: uid(),
        kind: 'pdf',
        fileName: result.path.split(/[\\/]/).pop(),
        path: result.path,
        fingerprint: '',
        cloudName: '',
        syncSignature: '',
        addedAt: Date.now()
      });
      window.LitModel.touch(p);
      var norm = window.LitModel.normalizePaper(p, uid);
      norm.id = p.id;
      var idx = state.papers.indexOf(p);
      if (idx !== -1) state.papers[idx] = norm;
      save(); renderAll();
      indexPaperFulltext(norm);
      setPdfButton('PDF', false);
      if (!quiet) { openDrawer(p.id); toast(T('✓ PDF 已保存到 ') + result.path); }
    });
  }
  function fetchPdfForPaper(p) {
    if (!desktop) { toast(T('下载 PDF 需要桌面版')); return Promise.resolve(); }
    if (pdfDownloading) return Promise.resolve();
    pdfDownloading = true;
    setPdfButton(T('查找中…'), true);
    return window.LitEnrich.findPdfUrls(p).then(function (candidates) {
      if (!candidates.length) {
        toast(T('未找到开放获取 PDF：OpenAlex 和 Semantic Scholar 都没有可下载的全文链接'));
        return;
      }
      if (candidates.length === 1) return downloadPdfCandidate(p, candidates, 0);
      return dlgPick(T('选择 PDF 来源'), T('找到 ') + candidates.length + T(' 个可下载的 PDF 链接：'),
        candidates.map(function (c, i) { return { id: i, label: c.source + ' — ' + c.url }; })
      ).then(function (picked) {
        if (picked == null) return;
        return downloadPdfCandidate(p, candidates, picked);
      });
    }).catch(function (err) {
      toast(T('⚠ 查找 PDF 失败：') + (err && err.message || T('网络错误')));
    }).then(function () {
      pdfDownloading = false;
      setPdfButton('PDF', false);
    });
  }
  /* 扩展抓取的条目若没带上 PDF：后台按开放获取来源（OpenAlex / S2 / Crossref / arXiv）
   * 自动补下载并建索引。串行队列避免列表页批量保存时的并发风暴；失败静默。 */
  var bridgePdfQueue = Promise.resolve();
  function autoFetchPdfAfterBridgeSave(info) {
    var paperId = String(info && info.paperId || '');
    if (!paperId || !desktop || !window.LitEnrich) return;
    bridgePdfQueue = bridgePdfQueue.then(function () {
      var p = state.papers.find(function (x) { return x.id === paperId; });
      if (!p || p.deletedAt) return;
      var hasPdf = !!p.pdfPath || (p.attachments || []).some(function (a) {
        return a && a.kind === 'pdf' && a.path;
      });
      if (hasPdf) { indexPaperFulltext(p); return; }
      return window.LitEnrich.findPdfUrls(p).then(function (candidates) {
        if (!candidates || !candidates.length) return;
        return downloadPdfCandidate(p, candidates, 0, { quiet: true });
      }).catch(function () { /* 后台补全失败不打扰 */ });
    });
  }
  if (desktop && desktop.onDownloadProgress) {
    desktop.onDownloadProgress(function (info) {
      if (!pdfDownloading) return;
      var total = Number(info && info.total) || 0;
      var received = Number(info && info.received) || 0;
      setPdfButton(pdfDownloadSource + (total ? ' ' + Math.round(received / total * 100) + '%' : '…'), true);
    });
  }

  return { indexPaperFulltext, fetchPdfForPaper, autoFetchPdfAfterBridgeSave };
});

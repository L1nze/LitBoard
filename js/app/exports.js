/* """文献、附件和引用导出。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).exports = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, desktop, state, toast, primaryAttachment, STATUS_LABEL } = ports;

  // ---------- 导出 ----------
  function download(name, content, mime) {
    if (desktop) {
      var ext = name.split('.').pop().toUpperCase();
      desktop.saveFile({ name: name, content: content, filters: [{ name: ext + T(' 文件'), extensions: [name.split('.').pop()] }] })
        .then(function (saved) { if (saved) toast(T('✓ 已导出 ') + name); })
        .catch(function (e) { toast(T('⚠ 导出失败：') + (e && e.message || e)); });
      return;
    }
    var blob = new Blob([content], { type: mime || 'text/plain;charset=utf-8' });
    var a = document.createElement('a');
    a.href = URL.createObjectURL(blob);
    a.download = name;
    a.click();
    setTimeout(function () { URL.revokeObjectURL(a.href); }, 5000);
  }

  function stamp() {
    var d = new Date();
    return d.getFullYear() + '' + String(d.getMonth() + 1).padStart(2, '0') + String(d.getDate()).padStart(2, '0');
  }

  function exportJson() {
    var livePapers = state.papers.filter(function (p) { return !p.deletedAt; });
    download('litboard-' + stamp() + '.json', JSON.stringify({
      exportedAt: new Date().toISOString(), papers: livePapers, notes: state.notes.filter(function (n) { return !n.deletedAt; }),
      folders: state.folders, savedSearches: state.savedSearches, tagColors: state.tagColors
    }, null, 2), 'application/json');
  }

  function csvCell(v) {
    var s = String(v == null ? '' : v);
    if (/^[=+\-@]/.test(s)) s = "'" + s;
    if (/[",\n]/.test(s)) s = '"' + s.replace(/"/g, '""') + '"';
    return s;
  }

  function exportCsv() {
    var head = [T('标题'), T('作者'), T('年份'), T('期刊/会议'), 'DOI', T('被引'), T('被引来源'), T('状态'), T('评分'), T('标签'), T('笔记'), T('摘要')];
    var rows = state.papers.filter(function (p) { return !p.deletedAt; }).map(function (p) {
      return [p.title, (p.authors || []).join('; '), p.year, p.venue, p.doi, p.citations,
        p.citationSource, STATUS_LABEL[p.status], p.rating, (p.tags || []).join('; '), p.notes, p.abstract].map(csvCell).join(',');
    });
    download('litboard-' + stamp() + '.csv', '﻿' + head.join(',') + '\n' + rows.join('\n'), 'text/csv;charset=utf-8');
  }

  function exportBib() {
    var out = state.papers.filter(function (p) { return !p.deletedAt; }).map(window.LitBib.paperToBibtex).join('\n\n');
    var name = 'litboard-' + stamp() + '.bib';
    if (!desktop || !desktop.saveFile) { download(name, out); return; }
    desktop.saveFile({
      name: name,
      bytes: new TextEncoder().encode(out),
      filters: [{ name: T('BibTeX 文件'), extensions: ['bib'] }]
    }).catch(function (error) {
      toast(T('⚠ BibTeX 导出失败：') + (error && error.message || error));
    });
  }

  function exportRis() {
    var livePapers = state.papers.filter(function (p) { return !p.deletedAt; });
    if (!livePapers.length) { toast(T('文献库为空')); return; }
    download('litboard-' + stamp() + '.ris', window.LitCite.ris(livePapers), 'application/x-research-info-systems');
  }

  function exportCslJson() {
    var livePapers = state.papers.filter(function (p) { return !p.deletedAt; });
    if (!livePapers.length) { toast(T('文献库为空')); return; }
    if (!window.LitCslJson || !window.LitCslJson.exportCslJson) { toast(T('CSL-JSON 导出模块未加载')); return; }
    download('litboard-' + stamp() + '.csl.json', JSON.stringify(window.LitCslJson.exportCslJson(livePapers), null, 2), 'application/json');
  }

  /** 导出 Word（.docx）：每篇文献一个可刷新引文域（复杂域 + LitBoard.Citation.1 payload）+ 参考文献表 */
  function exportDocx() {
    if (!window.LitDocx || !window.LitCslDoc) { toast(T('Word 导出模块未加载')); return; }
    if (!desktop) { toast(T('导出 Word 需要桌面版')); return; }
    var livePapers = state.papers.filter(function (p) { return !p.deletedAt; });
    if (!livePapers.length) { toast(T('文献库为空')); return; }
    var styleId = localStorage.getItem('litboard.cslStyle') || 'apa';
    var isBuiltin = window.LitCsl.BUILTIN_STYLES.some(function (s) { return s.id === styleId; });
    var stylePromise = isBuiltin
      ? fetch('vendor/citeproc/styles/' + styleId + '.csl').then(function (r) {
          if (!r.ok) throw new Error(T('样式文件缺失'));
          return r.text();
        })
      : desktop.fetchCslStyle(styleId);
    Promise.all([
      stylePromise,
      fetch('vendor/citeproc/locales/zh-CN.xml').then(function (r) { return r.text(); })
    ]).then(function (texts) {
      var doc = window.LitCslDoc.createDocument({ styleXml: texts[0], localeXml: texts[1], styleId: styleId, localeId: 'zh-CN' });
      return doc.updateLibrary(livePapers).then(function () {
        var chain = Promise.resolve();
        livePapers.forEach(function (paper) {
          chain = chain.then(function () { return doc.addCitation({ items: [{ paperId: paper.id }] }); });
        });
        return chain.then(function () {
          var clusters = doc.toJSON().citations;
          var paragraphs = livePapers.map(function (paper, index) {
            return { runs: [{ citation: {
              payload: clusters[index],
              runs: window.LitCsl.htmlToRuns(doc.getCitationText(clusters[index].id))
            } }] };
          });
          paragraphs.push({ runs: [{ text: T('参考文献'), bold: true }] });
          // 引文文本是 citeproc 的 HTML：交给 htmlToRuns 转成带真格式的 run（否则 <sup> 会被印出来）；
          // 条目再套上按 CSL 样式算出的段落格式（悬挂缩进 + 编号制表位）
          var bibFormat = doc.getBibliographyFormat();
          doc.getBibliography().forEach(function (entry) {
            paragraphs.push(Object.assign({ runs: window.LitCsl.htmlToRuns(entry) }, bibFormat));
          });
          return window.LitDocx.buildDocx(paragraphs);
        });
      });
    }).then(function (bytes) {
      return desktop.saveFile({
        name: 'litboard-' + stamp() + '.docx',
        bytes: bytes,
        filters: [{ name: T('Word 文档'), extensions: ['docx'] }]
      });
    }).then(function (saved) {
      if (saved) toast(T('✓ 已导出 Word 文档（含 ') + livePapers.length + T(' 个可刷新引文域）'));
    }).catch(function (error) {
      toast(T('⚠ Word 导出失败：') + (error && error.message || error));
    });
  }

  /** 批量导出选中条目的本地主 PDF 到指定目录（按重命名模板生成文件名，重名自动加后缀） */
  function exportPdfs(papers) {
    if (!desktop || !desktop.exportPdfs || !desktop.chooseDirectory) { toast(T('导出 PDF 需要桌面版')); return; }
    var targets = papers.filter(function (p) {
      var att = primaryAttachment(p);
      return !!(att && att.path && /\.pdf$/i.test(att.path));
    });
    if (!targets.length) { toast(T('所选条目没有本地 PDF 附件')); return; }
    var template = (window.LitRename && window.LitRename.DEFAULT_TEMPLATE) || '{author} - {year} - {title}';
    desktop.chooseDirectory({ title: T('选择导出 PDF 的文件夹') }).then(function (dir) {
      if (!dir) return;
      var files = targets.map(function (p) {
        var att = primaryAttachment(p);
        var base = window.LitRename ? window.LitRename.buildName(p, template) : (p.key || p.title || 'paper');
        return { path: att.path, name: base };
      });
      return desktop.exportPdfs({ dir: dir, files: files }).then(function (result) {
        if (result && result.error) { toast(T('⚠ 导出失败：') + result.error); return; }
        var copied = (result && result.copied) || [];
        var failed = (result && result.failed) || [];
        var msg = T('✓ 已导出 ') + copied.length + T(' 个 PDF 到 ') + dir;
        if (failed.length) msg += '，' + failed.length + T(' 个失败');
        toast(msg, 6000, { label: T('打开文件夹'), fn: function () { desktop.openPath(dir); } });
      });
    }).catch(function (e) { toast(T('⚠ 导出失败：') + (e && e.message || e)); });
  }

  return { download, stamp, exportJson, exportCsv, exportBib, exportRis, exportCslJson, exportDocx, exportPdfs };
});

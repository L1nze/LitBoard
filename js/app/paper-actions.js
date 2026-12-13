/* """文献与附件菜单命令。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).paperActions = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, desktop, state, uid, toast, copyToClipboard, removePapers, currentFolderLinkTarget,
   removePapersFromFolder, restorePapers, purgePapers, save, makeSnapshot, commitUndo, renderAll, folderTree,
   folderPath, primaryAttachment, openAttachment, STATUS_LABEL, dlgConfirm, dlgPrompt, openDrawerAndReveal,
   openPdfViewer, bulkEnrich } = ports;

  function ctxSetStatus(status, papers) {
    papers.forEach(function (p) { p.status = status; });
    save(); renderAll();
    toast(T('✓ 已标记 ') + papers.length + T(' 篇为') + STATUS_LABEL[status]);
  }

  function ctxAddTags(papers) {
    dlgPrompt(T('添加标签'), T('给选中的 ') + papers.length + T(' 篇添加标签（逗号分隔）'), T('如：综述, 机器学习')).then(function (t) {
      if (t == null) return;
      var tags = t.split(/[,，;；]/).map(function (x) { return x.trim(); }).filter(Boolean);
      if (!tags.length) return;
      papers.forEach(function (p) {
        var set = {};
        (p.tags || []).forEach(function (x) { set[x] = true; });
        tags.forEach(function (x) { set[x] = true; });
        p.tags = Object.keys(set);
      });
      papers.forEach(function (paper) { paper.tags = window.LitModel.cleanTags(paper.tags); });
      save(); renderAll(); toast(T('✓ 已为 ') + papers.length + T(' 篇加标签'));
    });
  }

  function ctxFolderChildren(papers) {
    var entries = folderTree(true);
    var byId = Object.create(null);
    state.folders.forEach(function (f) { byId[f.id] = f; });

    return entries.map(function (entry) {
      var folder = entry.folder;
      var depth = entry.depth || 0;
      var fullPath = folderPath(folder);
      var parentFolder = folder.parentId ? byId[folder.parentId] : null;
      var parentPath = parentFolder ? folderPath(parentFolder) : '';
      var isAssigned = papers.length > 0 && papers.every(function (p) {
        return (p.folderIds || []).indexOf(folder.id) !== -1;
      });

      return {
        id: folder.id,
        folder: folder,
        depth: depth,
        label: folder.name,
        fullPath: fullPath,
        parentPath: parentPath,
        assigned: isAssigned,
        icon: 'lb-i-folder',
        fn: function () {
          var undoBefore = makeSnapshot({ papers: papers.map(function (p) { return p.id; }) });
          if (isAssigned) {
            papers.forEach(function (paper) {
              paper.folderIds = (paper.folderIds || []).filter(function (id) { return id !== folder.id; });
            });
            commitUndo(T('从文件夹「') + folder.name + T('」移出'), undoBefore, { papers: papers.map(function (p) { return p.id; }) });
            save(); renderAll();
            toast(T('✓ 已将 ') + papers.length + T(' 篇从“') + folder.name + T('”移出'));
          } else {
            papers.forEach(function (paper) {
              if ((paper.folderIds || []).indexOf(folder.id) === -1) {
                paper.folderIds = (paper.folderIds || []).concat([folder.id]);
              }
            });
            commitUndo(T('加入文件夹「') + folder.name + '」', undoBefore, { papers: papers.map(function (p) { return p.id; }) });
            save(); renderAll();
            toast(T('✓ 已将 ') + papers.length + T(' 篇加入“') + folder.name + '”');
          }
        }
      };
    });
  }

  function buildPaperCtxItems(target, papers) {
    var items = [];
    items.push({ header: papers.length > 1
      ? T('已选 ') + papers.length + T(' 篇文献')
      : String(target.title || T('(无标题)')) });
    items.push('sep');
    if (target.deletedAt) {
      items.push({ label: T('恢复'), icon: 'lb-i-undo', fn: function () {
        var n = restorePapers(papers.map(function (p) { return p.id; }));
        state.selected = {}; renderAll(); toast(T('✓ 已恢复 ') + n + T(' 篇'));
      } });
      items.push({ label: T('彻底删除'), icon: 'lb-i-x-circle', danger: true, fn: function () {
        dlgConfirm(T('彻底删除'), T('彻底删除选中的 ') + papers.length + T(' 篇？此操作不可恢复！'), T('彻底删除'), true).then(function (ok) {
          if (!ok) return;
          var n = purgePapers(papers.map(function (p) { return p.id; }));
          toast(T('已彻底删除 ') + n + T(' 篇'));
        });
      } });
      return items;
    }
    items.push({ label: T('打开详情'), icon: 'lb-i-book', fn: function () { openDrawerAndReveal(target.id); } });
    items.push({ label: T('构建引文网络'), icon: 'lb-i-layers', fn: function () { ports.openGraphForPapers(papers); } });
    var hasLocalPdf = papers.some(function (p) {
      var att = primaryAttachment(p);
      return !!(att && att.path);
    });
    if (desktop && hasLocalPdf) {
      if (target.pdfPath) {
        items.push({ label: T('内置阅读器打开'), icon: 'lb-i-book', fn: function () { openPdfViewer(target); } });
        items.push({ label: T('外部程序打开 PDF'), icon: 'lb-i-external', fn: function () {
          desktop.openPath(target.pdfPath).then(function (err) { if (err) toast(T('⚠ 无法打开 PDF：') + err); });
        } });
        items.push({ label: T('打开所在位置'), icon: 'lb-i-folder', fn: function () {
          desktop.revealInFolder(target.pdfPath).then(function (err) { if (err) toast(T('⚠ 无法定位：') + err); });
        } });
      }
      items.push({ label: T('导出 PDF…'), icon: 'lb-i-tray-up', fn: function () { ports.exportPdfs(papers); } });
      items.push({ label: papers.length > 1 ? T('构建全文索引（') + papers.length + T(' 篇）') : T('构建全文索引'),
        icon: 'lb-i-search', fn: function () { ctxBuildFulltextIndex(papers); } });
    }
    items.push('sep');
    items.push({ label: T('标为未读'), dot: 'unread', fn: function () { ctxSetStatus('unread', papers); } });
    items.push({ label: T('标为在读'), dot: 'reading', fn: function () { ctxSetStatus('reading', papers); } });
    items.push('sep');
    items.push({ label: T('添加标签…'), icon: 'lb-i-tag', fn: function () { ctxAddTags(papers); } });
    if (state.folders.length) {
      items.push({ label: T('加入文件夹'), icon: 'lb-i-folder', children: ctxFolderChildren(papers) });
    }
    items.push('sep');
    items.push({ label: T('复制 BibTeX'), icon: 'lb-i-doc', fn: function () {
      copyToClipboard(window.LitBib.paperToBibtex(target)).then(function () { toast(T('✓ BibTeX 已复制')); });
    } });
    items.push({ label: T('生成引用…'), icon: 'lb-i-quote', fn: function () { ports.openCiteModal(target); } });
    items.push({ label: T('编辑…'), icon: 'lb-i-pencil', fn: function () { ports.openEditModal(target); } });
    items.push({ label: T('一键补全'), icon: 'lb-i-sparkle', fn: function () { bulkEnrich(papers); } });
    items.push('sep');
    var linkFolder = currentFolderLinkTarget();
    if (linkFolder) {
      items.push({ label: T('从当前文件夹移出'), icon: 'lb-i-folder', fn: function () {
        dlgConfirm(T('从当前文件夹移出'), T('将选中的 ') + papers.length + T(' 篇从“') + linkFolder.name +
          T('”移出？文献、附件及其它文件夹中的链接都会保留。'), T('移出')).then(function (ok) {
          if (ok) removePapersFromFolder(papers, linkFolder);
        });
      } });
    }
    items.push({ label: linkFolder ? T('移入回收站（所有文件夹）') : T('移入回收站'), icon: 'lb-i-trash', danger: true, fn: function () {
      dlgConfirm(T('移入回收站'), T('删除选中的 ') + papers.length + T(' 篇？可在提示条点「撤销」恢复，也可稍后在回收站找回。'), T('移入回收站')).then(function (ok) {
        if (!ok) return;
        removePapers(papers.map(function (p) { return p.id; }));
      });
    } });
    return items;
  }

  /* 右键「构建全文索引」：对该条目（或多选）的全部 PDF 附件提取正文入库。
   * reindex 只处理缺失/过期的附件（stale 语义），已最新的条目不重复提取。 */
  function ctxBuildFulltextIndex(papers) {
    if (!desktop || !window.LitPdfSearch || !window.LitPdfSearch.reindex) { toast(T('全文索引需要桌面版')); return; }
    var list = (papers || []).filter(function (p) { return p && !p.deletedAt; });
    if (!list.length) { toast(T('没有可索引的文献')); return; }
    toast(list.length > 1 ? T('正在构建 ') + list.length + T(' 篇全文索引…') : T('正在构建全文索引…'));
    window.LitPdfSearch.reindex(list).then(function (result) {
      if (!result || !result.stale) { toast(T('全文索引已是最新')); return; }
      if (result.indexed) toast(T('✓ 已构建 ') + result.indexed + T(' 份全文索引'));
      else toast(T('⚠ 未能提取 PDF 文本（可能没有文本层）'));
    }).catch(function (err) {
      toast(T('⚠ 构建失败：') + (err && err.message || err));
    });
  }

  function buildAttachmentCtxItems(paper, att) {
    var items = [];
    var name = att.fileName || (att.path ? att.path.split(/[/\\]/).pop() : '') || T('附件');
    items.push({ header: name });
    items.push('sep');
    items.push({ label: T('打开附件'), icon: 'lb-i-external', fn: function () { openAttachment(paper, att); } });
    if (att.path && desktop) {
      items.push({ label: T('打开所在位置'), icon: 'lb-i-folder', fn: function () {
        desktop.revealInFolder(att.path).then(function (err) { if (err) toast(T('⚠ 无法定位：') + err); });
      } });
    }
    var primary = primaryAttachment(paper);
    if (att.kind === 'pdf' && primary !== att) {
      items.push({ label: T('设为主 PDF'), icon: 'lb-i-doc', fn: function () {
        paper.attachments = [att].concat((paper.attachments || []).filter(function (a) { return a !== att; }));
        var norm = window.LitModel.normalizePaper(paper, uid);
        norm.id = paper.id;
        state.papers[state.papers.indexOf(paper)] = norm;
        save(); renderAll();
        toast(T('✓ 已设为主 PDF'));
      } });
    }
    items.push('sep');
    items.push({ label: T('移除附件'), icon: 'lb-i-trash', danger: true, fn: function () {
      dlgConfirm(T('移除附件'), T('从库中移除附件「') + name + T('」？本机文件不会被删除。'), T('移除'), true).then(function (ok) {
        if (!ok) return;
        paper.attachments = (paper.attachments || []).filter(function (a) { return a !== att; });
        var norm = window.LitModel.normalizePaper(paper, uid);
        norm.id = paper.id;
        state.papers[state.papers.indexOf(paper)] = norm;
        save(); renderAll();
        toast(T('✓ 附件已移除'));
      });
    } });
    return items;
  }

  return { buildPaperCtxItems, buildAttachmentCtxItems };
});

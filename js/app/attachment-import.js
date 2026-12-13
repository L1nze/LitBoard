/* """附件收纳与拖放导入。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).attachmentImport = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, desktop, state, uid, toast, save, waitForLocalSave, getById, renderAll, attachmentUid,
   pdfRenameTargets, autoRenamePdfs, openDrawer, backfillPdfFingerprints } = ports;

  var itemOrganizeInFlight = Object.create(null);
  var itemOrganizeSeen = Object.create(null);
  function attachmentPathsKey(paper) {
    return (paper && paper.attachments || []).map(function (att) {
      return att && att.path ? att.id + ':' + att.path : '';
    }).join('\n');
  }

  /** 旧附件在首次打开该条目时复制进专属目录；先校验副本，再保存路径，原件保留。 */
  function organizePaperAttachments(paperId) {
    if (!paperId || !desktop || !desktop.organizeItemAttachments) return Promise.resolve();
    var paper = getById(paperId);
    if (!paper || paper.deletedAt || !(paper.attachments || []).some(function (att) { return att && att.path; })) return Promise.resolve();
    var key = attachmentPathsKey(paper);
    if (itemOrganizeSeen[paperId] === key) return Promise.resolve();
    if (itemOrganizeInFlight[paperId]) return itemOrganizeInFlight[paperId];
    var list = paper.attachments.filter(function (att) { return att && att.id && att.path; }).map(function (att) {
      return { id: att.id, kind: att.kind, fileName: att.fileName, path: att.path };
    });
    itemOrganizeInFlight[paperId] = desktop.organizeItemAttachments({ paperId: paperId, attachments: list })
      .then(function (result) {
        if (!result || result.error) throw new Error(result && result.error || T('附件整理失败'));
        if (result.failed && result.failed.length) {
          toast('⚠ ' + T('部分附件整理失败：') + result.failed[0].error);
        }
        return waitForLocalSave().then(function (ready) {
          if (!ready) return;
          var current = getById(paperId);
          if (!current || current.deletedAt) return;
          var changes = {};
          (result.updated || []).forEach(function (entry) { changes[entry.id] = entry; });
          var changed = false;
          var attachments = (current.attachments || []).map(function (att) {
            var entry = att && changes[att.id];
            if (!entry || att.path !== entry.from) return att;
            changed = true;
            return Object.assign({}, att, { path: entry.path });
          });
          if (!changed) {
            itemOrganizeSeen[paperId] = attachmentPathsKey(current);
            return backfillPdfFingerprints([paperId]);
          }
          var next = window.LitModel.normalizePaper(Object.assign({}, current, { attachments: attachments }), uid);
          next.id = current.id;
          var index = state.papers.indexOf(current);
          if (index === -1) return;
          state.papers[index] = next;
          return save(true).then(function (saved) {
            if (!saved) return;
            itemOrganizeSeen[paperId] = attachmentPathsKey(next);
            renderAll();
            if (ports.drawerId === paperId) openDrawer(paperId);
            return backfillPdfFingerprints([paperId]);
          });
        });
      }).catch(function (error) { toast('⚠ ' + T('附件整理失败：') + (error && error.message || error)); })
      .finally(function () { delete itemOrganizeInFlight[paperId]; });
    return itemOrganizeInFlight[paperId];
  }

  function attachmentSourcePath(file) {
    if (desktop && desktop.getPathForFile) {
      try {
        var resolved = desktop.getPathForFile(file);
        if (resolved) return resolved;
      } catch (error) { /* 文件选择对话框返回的是普通路径对象，不是 File */ }
    }
    return file && file.path ? String(file.path) : '';
  }

  /** Zotero 式子附件：先复制到条目受管目录，成功后一次性提交附件记录。 */
  function attachFilesToPaper(paper, files, fromDrop) {
    if (!desktop || !desktop.storeAttachment) { toast(T('附加文件需要桌面版')); return Promise.resolve(); }
    var list = Array.prototype.slice.call(files || []);
    if (list.some(function (file) { return /\.lnk$/i.test(file.name); })) toast(T('⚠ 快捷方式（.lnk）无法作为附件，已跳过'));
    list = list.filter(function (file) { return !/\.lnk$/i.test(file.name); });
    // DataTransfer 的 File 离开 drop 事件后可能失效；必须在这里同步解析真实路径。
    var sources = list.map(function (file) {
      return { name: file.name, path: attachmentSourcePath(file) };
    });
    var added = [];
    var chain = Promise.resolve();
    sources.forEach(function (file) {
      chain = chain.then(function () {
        var sourcePath = file.path;
        if (!sourcePath) {
          toast('⚠ ' + file.name + T(' 存储失败：') + T('无效的源文件路径'));
          return;
        }
        var current = getById(paper.id);
        var existing = (current && current.attachments || []).concat(added).filter(function (att) {
          return att && att.kind === 'pdf' && att.path;
        }).map(function (att) { return { kind: att.kind, path: att.path }; });
        return desktop.storeAttachment({ paperId: paper.id, path: sourcePath, existing: existing }).then(function (result) {
          if (!result || result.error) {
            toast('⚠ ' + file.name + T(' 存储失败：') + (result && result.error || T('无效的源文件路径')));
            return;
          }
          if (result.duplicate) {
            toast('⚠ ' + file.name + ' · ' + T('文件已在库中'));
            return;
          }
          added.push(window.LitModel.normalizeAttachment({
            id: attachmentUid(),
            kind: window.LitModel.attachmentKindForFile(file.name) || 'supp',
            fileName: file.name,
            path: result.path
          }));
        });
      });
    });
    return chain.then(function () {
      if (!added.length) return;
      var current = getById(paper.id);
      if (!current || current.deletedAt) return;
      var attachments = (current.attachments || []).slice();
      added.forEach(function (attachment) {
        if (attachment.kind === 'pdf' && !attachments.some(function (a) { return a && a.kind === 'pdf'; })) {
          attachments.unshift(attachment);
        } else attachments.push(attachment);
      });
      var next = Object.assign({}, current, { attachments: attachments });
      window.LitModel.touch(next);
      var norm = window.LitModel.normalizePaper(next, uid);
      norm.id = current.id;
      state.papers[state.papers.indexOf(current)] = norm;
      return save().then(async function (saved) {
        if (!saved) return;
        await autoRenamePdfs(pdfRenameTargets(paper.id, added));
        renderAll();
        if (!fromDrop) openDrawer(paper.id);
        toast(fromDrop
          ? T('✓ 已附加 ') + added.length + T(' 个文件到「') + String(paper.title || '').slice(0, 24) + '」'
          : T('✓ 已添加 ') + added.length + T(' 个附件'));
        if (added.some(function (a) { return a.kind === 'pdf' || a.kind === 'epub'; })) {
          backfillPdfFingerprints([paper.id]).then(function () {
            var updated = getById(paper.id);
            if (updated) ports.indexPaperFulltext(updated);
            renderAll();
            return organizePaperAttachments(paper.id);
          }).catch(function () {});
        } else organizePaperAttachments(paper.id);
      });
    }).catch(function (error) { toast(T('⚠ 附加失败：') + (error && error.message || error)); });
  }

  function addAttachmentsTo(paper) {
    if (!desktop || !desktop.chooseFiles) { toast(T('添加附件需要桌面版')); return; }
    desktop.chooseFiles({ title: T('添加附件到「') + String(paper.title).slice(0, 24) + '」' }).then(function (files) {
      if (files && files.length) return attachFilesToPaper(paper, files, false);
    }).catch(function (error) { toast(T('⚠ 添加附件失败：') + (error && error.message || error)); });
  }

  /* 文件拖到条目行上：File 路径必须经 preload 的 webUtils.getPathForFile 解析。 */
  function attachDroppedFiles(paper, files) {
    return attachFilesToPaper(paper, files, true);
  }

  return { itemOrganizeSeen, organizePaperAttachments, addAttachmentsTo, attachDroppedFiles };
});

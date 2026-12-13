/* """合并 Zotero 快照和已有工作区。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).zoteroMerge = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { uid } = ports;

  /**
   * Zotero 快照并入当前工作区（重复导入幂等）：
   * - papers 按 sourceLibraryId+zoteroKey 匹配（多库防跨库误命中）；元数据只补空字段，非空差异记入 conflicts（只读，不覆盖本地已改内容）；
   * - 阅读状态/评分/笔记/批注/引用数等用户内容一律保留本地；批注按 id 并集（Zotero key 派生 id 幂等）；
   * - 附件按 zoteroKey 判重补缺；已有同 key 附件缺本地路径时回填本次路径；notes 按 zoteroKey 幂等（已有同 key 笔记跳过不覆盖）；
   * - 文件夹按 id 合并：本地 fzc 文件夹保留（用户重命名不丢），只新增源内缺失的；标签颜色只补缺失。
   * 返回 { workspace, conflicts, stats }。
   */
  function mergeZoteroImport(currentValue, zoteroValue) {
    var current = window.LitModel.normalizeWorkspace(currentValue, uid);
    var zotero = window.LitModel.normalizeWorkspace(zoteroValue, uid);
    var conflicts = [];
    var stats = { papersAdded: 0, papersUpdated: 0, attachmentsAdded: 0, notesAdded: 0, notesSkipped: 0, annotationsAdded: 0 };
    // 匹配键 = 来源库 + Zotero key（多库/群组库同 key 不串库；单库时与旧行为一致）
    function zKeyOf(item) {
      return item && item.zoteroKey ? String(item.sourceLibraryId || '') + ':' + item.zoteroKey : '';
    }
    var byZoteroKey = {};
    current.papers.forEach(function (paper, index) {
      var key = zKeyOf(paper);
      if (key) byZoteroKey[key] = index;
    });
    // 只补空的元数据字段；阅读状态等用户内容经 preserve 保留
    var FILL_FIELDS = ['abstract', 'doi', 'url', 'venue', 'volume', 'issue', 'pages', 'publisher',
      'place', 'series', 'journalAbbreviation', 'issn', 'isbn', 'edition', 'language',
      'date', 'accessDate', 'oaUrl', 'openalexId', 'key'];
    // 冲突对照（只读）：双方都非空且不一致的字段
    var CONFLICT_FIELDS = ['title', 'date', 'venue', 'doi', 'volume', 'issue', 'pages', 'publisher', 'abstract'];
    zotero.papers.forEach(function (incoming) {
      var inKey = zKeyOf(incoming);
      var index = inKey ? byZoteroKey[inKey] : undefined;
      if (index == null) {
        current.papers.push(incoming);
        if (inKey) byZoteroKey[inKey] = current.papers.length - 1;
        stats.papersAdded++;
        return;
      }
      var existing = current.papers[index];
      var next = Object.assign({}, existing);
      var changed = false;
      FILL_FIELDS.forEach(function (field) {
        if (!next[field] && incoming[field]) { next[field] = incoming[field]; changed = true; }
      });
      if (next.year == null && incoming.year != null) { next.year = incoming.year; changed = true; }
      if ((!next.creators || !next.creators.length) && incoming.creators && incoming.creators.length) {
        next.creators = incoming.creators; changed = true;
      }
      if (!next.entryType || next.entryType === 'misc' && incoming.entryType !== 'misc') {
        if (incoming.entryType && incoming.entryType !== next.entryType) { next.entryType = incoming.entryType; changed = true; }
      }
      CONFLICT_FIELDS.forEach(function (field) {
        var localValue = existing[field], remoteValue = incoming[field];
        if (localValue && remoteValue && String(localValue) !== String(remoteValue) &&
            (field !== 'doi' || window.LitDedupe.normDoi(localValue) !== window.LitDedupe.normDoi(remoteValue))) {
          conflicts.push({ zoteroKey: incoming.zoteroKey, paperId: existing.id, field: field,
            localValue: String(localValue).slice(0, 300), zoteroValue: String(remoteValue).slice(0, 300) });
        }
      });
      if (String(existing.authors || '') !== String(incoming.authors || '') &&
          (existing.authors || []).length && (incoming.authors || []).length) {
        conflicts.push({ zoteroKey: incoming.zoteroKey, paperId: existing.id, field: 'authors',
          localValue: (existing.authors || []).join('; ').slice(0, 300),
          zoteroValue: (incoming.authors || []).join('; ').slice(0, 300) });
      }
      // 附件按 zoteroKey 补缺（多库复合键）；同 key 已存在但本地缺路径 → 回填本次路径（上次源文件缺失时导入空路径）
      var attachmentKeys = {};
      (next.attachments || []).forEach(function (att) { var k = zKeyOf(att); if (k) attachmentKeys[k] = true; });
      (incoming.attachments || []).forEach(function (att) {
        var attKey = zKeyOf(att);
        if (attKey && attachmentKeys[attKey]) {
          var prev = (next.attachments || []).find(function (x) { return zKeyOf(x) === attKey; });
          if (prev && !prev.path && att.path) {
            prev.path = att.path;
            if (!prev.fileName && att.fileName) prev.fileName = att.fileName;
            changed = true;
          }
          return;
        }
        if (!attKey && (next.attachments || []).some(function (x) { return x.fingerprint && x.fingerprint === att.fingerprint; })) return;
        next.attachments = (next.attachments || []).concat([att]);
        if (attKey) attachmentKeys[attKey] = true;
        stats.attachmentsAdded++;
        changed = true;
      });
      // 批注按 id 并集（id 由 Zotero key 派生，重复导入幂等），再做内容指纹去重
      var annIds = {};
      (next.pdfAnnotations || []).forEach(function (ann) { annIds[ann.id] = true; });
      var freshAnns = (incoming.pdfAnnotations || []).filter(function (ann) { return !annIds[ann.id]; });
      if (freshAnns.length) {
        next.pdfAnnotations = window.LitModel.dedupeAnnotations((next.pdfAnnotations || []).concat(freshAnns));
        stats.annotationsAdded += freshAnns.length;
        changed = true;
      }
      // 文件夹：本地非 fzc + Zotero fzc
      var localFolderIds = (next.folderIds || []).filter(function (id) { return !/^fzc/.test(id); });
      next.folderIds = localFolderIds.concat(incoming.folderIds || []);
      // 用户内容一律保留本地（不动 status/rating/notes/addedAt/citations/引用来源等）
      if (changed) {
        stats.papersUpdated++;
        var norm = window.LitModel.normalizePaper(next, uid);
        norm.id = existing.id;
        current.papers[index] = norm;
      }
    });
    // 笔记按 zoteroKey 幂等：本地已有同 key 笔记一律跳过（不覆盖本地笔记）
    var noteKeys = {};
    (current.notes || []).forEach(function (note) { var k = zKeyOf(note); if (k) noteKeys[k] = true; });
    (zotero.notes || []).forEach(function (note) {
      var noteKey = zKeyOf(note);
      if (noteKey && noteKeys[noteKey]) { stats.notesSkipped++; return; }
      current.notes.push(note);
      if (noteKey) noteKeys[noteKey] = true;
      stats.notesAdded++;
    });
    // 标签颜色只补缺失
    var tagSeen = {};
    (current.tagColorRecords || []).forEach(function (record) { tagSeen[record.tag] = true; });
    (zotero.tagColorRecords || []).forEach(function (record) {
      if (tagSeen[record.tag]) return;
      tagSeen[record.tag] = true;
      current.tagColorRecords.push(record);
    });
    // 文件夹按 id 合并：本地已有（含 fzc）保留用户本地名（重命名不丢），只新增源内缺失的
    var folderById = {};
    current.folders.forEach(function (folder) { folderById[folder.id] = true; });
    (zotero.folders || []).forEach(function (folder) {
      if (!folderById[folder.id]) { current.folders.push(folder); folderById[folder.id] = true; }
    });
    return { workspace: window.LitModel.normalizeWorkspace(current, uid), conflicts: conflicts, stats: stats };
  }

  /** 旧调用方（云附件迁移）保持返回工作区的签名 */
  function mergeZoteroSnapshot(currentValue, zoteroValue) {
    return mergeZoteroImport(currentValue, zoteroValue).workspace;
  }

  return { mergeZoteroImport, mergeZoteroSnapshot };
});

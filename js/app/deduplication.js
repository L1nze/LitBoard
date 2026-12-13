/* """重复文献对照与合并。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).deduplication = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, state, $, svgUse, uid, toast, save, remapAnnotationAttachments, renderAll, STATUS_LABEL, closeDrawer } = ports;

  // ---------- 库内查重与合并 ----------
  function mergeGroupIntoState(group) {
    var mergedSource = window.LitDedupe.merge(group);
    var attachmentMerge = window.LitDedupe.mergeAttachmentsDetailed({ attachments: mergedSource.attachments }, null);
    mergedSource.attachments = attachmentMerge.attachments;
    mergedSource.pdfAnnotations = remapAnnotationAttachments(mergedSource.pdfAnnotations, attachmentMerge.aliases).annotations;
    var merged = window.LitModel.normalizePaper(mergedSource, uid);
    var dropIds = {};
    group.forEach(function (p) { if (p.id !== merged.id) dropIds[p.id] = true; });
    var now = Date.now();
    merged.updatedAt = now;
    function redirectExcerpt(content, oldId, newId) {
      var value = String(content || '');
      var quoted = value.replace(new RegExp('(\\"paperId\\"\\s*:\\s*\\")' + oldId + '(\\")', 'g'), '$1' + newId + '$2');
      return quoted.replace(new RegExp('(&quot;paperId&quot;\\s*:\\s*&quot;)' + oldId + '(&quot;)', 'g'), '$1' + newId + '$2');
    }
    for (var i = 0; i < state.papers.length; i++) {
      if (state.papers[i].id === merged.id) { state.papers[i] = merged; break; }
    }
    state.papers.forEach(function (paper) {
      if (dropIds[paper.id]) {
        paper.deletedAt = now;
        paper.updatedAt = now;
      }
      if (!paper.relatedIds || !paper.relatedIds.length) return;
      var seen = {}, related = [];
      paper.relatedIds.forEach(function (id) {
        var next = dropIds[id] ? merged.id : id;
        if (next !== paper.id && !seen[next]) { seen[next] = true; related.push(next); }
      });
      paper.relatedIds = related;
    });
    state.notes.forEach(function (note) {
      if (dropIds[note.paperId]) {
        var oldNotePaperId = note.paperId;
        note.paperId = merged.id;
        note.content = redirectExcerpt(note.content, oldNotePaperId, merged.id);
        window.LitModel.touch(note);
      } else {
        Object.keys(dropIds).forEach(function (oldId) {
          var next = redirectExcerpt(note.content, oldId, merged.id);
          if (next !== note.content) { note.content = next; window.LitModel.touch(note); }
        });
      }
    });
    Object.keys(dropIds).forEach(function (id) { delete state.selected[id]; });
    if (ports.drawerId && dropIds[ports.drawerId]) closeDrawer();
    if (window.LitPdfSearch && LitPdfSearch.invalidate) {
      Object.keys(attachmentMerge.aliases).forEach(function (removedId) {
        if (removedId && removedId !== attachmentMerge.aliases[removedId]) {
          LitPdfSearch.invalidate(merged.id, removedId);
        }
      });
    }
  }

  function renderDedupeModal() {
    var groups = window.LitDedupe.findGroups(state.papers.filter(function (p) { return !p.deletedAt; }));
    var list = $('#dedupe-list');
    list.innerHTML = '';
    $('#dedupe-merge-all').hidden = groups.length === 0;
    $('#dedupe-summary').textContent = groups.length
      ? T('发现 ') + groups.length + T(' 组重复（按 PDF 内容或 DOI 精确匹配）。合并保留信息最完整的一条，其余条目的空缺字段、标签、笔记并入后删除。')
      : '';
    if (!groups.length) {
      list.innerHTML = T('<div class="dedupe-empty">未发现重复文献（按 PDF 内容 / DOI 精确匹配）</div>');
      return;
    }
    groups.forEach(function (group, gi) {
      var box = document.createElement('div');
      box.className = 'dedupe-group';
      var head = document.createElement('div');
      head.className = 'dedupe-group-head';
      var title = document.createElement('span');
      title.className = 'dedupe-group-title';
      title.textContent = T('第 ') + (gi + 1) + T(' 组 · ') + group.length + T(' 篇');
      var btn = document.createElement('button');
      btn.className = 'btn btn-primary';
      btn.textContent = T('合并这 ') + group.length + T(' 篇');
      btn.addEventListener('click', function () {
        mergeGroupIntoState(group);
        save(); renderAll();
        toast(T('✓ 已合并 ') + group.length + T(' 篇为 1 篇'));
        renderDedupeModal();
      });
      head.appendChild(title); head.appendChild(btn);
      box.appendChild(head);
      group.forEach(function (p, pi) {
        var row = document.createElement('div');
        row.className = 'dedupe-entry';
        var badge = document.createElement('span');
        badge.className = pi === 0 ? 'dedupe-keep-badge' : 'dedupe-drop-badge';
        badge.textContent = pi === 0 ? T('保留') : T('并入');
        var main = document.createElement('div');
        main.className = 'dedupe-entry-main';
        var t = document.createElement('div');
        t.className = 'dedupe-entry-title';
        t.textContent = p.title;
        var sub = document.createElement('div');
        sub.className = 'dedupe-entry-sub';
        var bits = [];
        if (p.year != null) bits.push(p.year);
        if (p.venue) bits.push(p.venue);
        if (p.doi) bits.push('DOI: ' + p.doi);
        bits.push(STATUS_LABEL[p.status] || p.status);
        if (p.notes) bits.push(svgUse('lb-i-note') + T('有笔记'));
        if (p.pdfPath || p.pdfFileName) bits.push(svgUse('lb-i-doc') + 'PDF');
        if (p.addedAt) bits.push(T('加入于 ') + new Date(p.addedAt).toLocaleDateString());
        sub.textContent = bits.join(' · ');
        main.appendChild(t); main.appendChild(sub);
        row.appendChild(badge); row.appendChild(main);
        box.appendChild(row);
      });
      list.appendChild(box);
    });
  }

  return { mergeGroupIntoState, renderDedupeModal };
});

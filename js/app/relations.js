/* """相关文献与作者合并。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).relations = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, state, $, $all, esc, toast, save, getById, renderAll } = ports;

  // ---------- 相关文献 ----------

  function renderRelated(paper) {
    var wrap = $('#d-related');
    if (!wrap) return;
    wrap.innerHTML = '';
    var shown = 0;
    (paper.relatedIds || []).forEach(function (rid) {
      var target = getById(rid);
      if (!target) return;
      shown++;
      var chip = document.createElement('span');
      chip.className = 'related-chip';
      var link = document.createElement('button');
      link.type = 'button';
      link.className = 'related-chip-link';
      link.dataset.relatedOpen = rid;
      link.title = target.title;
      link.textContent = target.title.slice(0, 40) + (target.title.length > 40 ? '…' : '');
      var remove = document.createElement('button');
      remove.type = 'button';
      remove.className = 'related-chip-x';
      remove.dataset.relatedRemove = rid;
      remove.title = T('移除关联');
      remove.textContent = '×';
      chip.appendChild(link);
      chip.appendChild(remove);
      wrap.appendChild(chip);
    });
    if (!shown) {
      var hint = document.createElement('span');
      hint.className = 'related-empty';
      hint.textContent = T('暂无关联');
      wrap.appendChild(hint);
    }
    var add = document.createElement('button');
    add.type = 'button';
    add.className = 'btn btn-ghost related-add';
    add.dataset.relatedAdd = '1';
    add.textContent = T('＋ 添加关联');
    wrap.appendChild(add);
  }

  function renderRelatedPicker(query) {
    var paper = getById(ports.relatedPickerPaperId);
    var list = $('#related-picker-list');
    list.innerHTML = '';
    if (!paper) return;
    var q = String(query || '').trim().toLowerCase();
    var related = {};
    (paper.relatedIds || []).forEach(function (rid) { related[rid] = true; });
    var matches = state.papers.filter(function (p) {
      if (p.id === paper.id || related[p.id] || p.deletedAt) return false;
      if (!q) return true;
      return (p.title + ' ' + (p.authors || []).join(' ')).toLowerCase().indexOf(q) !== -1;
    }).slice(0, 50);
    if (!matches.length) {
      list.innerHTML = T('<div class="detail-folder-empty">没有可关联的文献</div>');
      return;
    }
    matches.forEach(function (p) {
      var row = document.createElement('button');
      row.type = 'button';
      row.className = 'related-picker-row';
      row.dataset.relatedPick = p.id;
      row.innerHTML = '<span class="related-picker-title">' + esc(p.title) + '</span>' +
        '<span class="related-picker-meta">' + esc(ports.authorsShort(p.authors)) + (p.year ? ' · ' + p.year : '') + '</span>';
      list.appendChild(row);
    });
  }

  function linkRelated(sourceId, targetId) {
    var source = getById(sourceId), target = getById(targetId);
    if (!source || !target) return;
    source.relatedIds = source.relatedIds || [];
    target.relatedIds = target.relatedIds || [];
    if (source.relatedIds.indexOf(targetId) === -1) source.relatedIds.push(targetId);
    if (target.relatedIds.indexOf(sourceId) === -1) target.relatedIds.push(sourceId); // 双向互链
    save(); renderAll();
    if (ports.drawerId === sourceId) renderRelated(source);
  }

  function unlinkRelated(sourceId, targetId) {
    var source = getById(sourceId), target = getById(targetId);
    if (!source) return;
    source.relatedIds = (source.relatedIds || []).filter(function (id) { return id !== targetId; });
    if (target) target.relatedIds = (target.relatedIds || []).filter(function (id) { return id !== sourceId; });
    save(); renderAll();
    if (ports.drawerId === sourceId) renderRelated(source);
  }

  // ---------- 作者合并 ----------
  function renderAuthorsModal() {
    var groups = window.LitAuthors.findMergeGroups(state.papers);
    var list = $('#authors-list');
    list.innerHTML = '';
    $('#authors-merge-selected').hidden = groups.length === 0;
    if (!groups.length) {
      list.innerHTML = T('<div class="dedupe-empty">未发现需要合并的作者写法</div>');
      return;
    }
    groups.forEach(function (group, index) {
      var row = document.createElement('label');
      row.className = 'authors-group';
      var variantsText = group.variants.map(function (v) { return v.name + ' ×' + v.count; }).join('；');
      row.innerHTML = '<input type="checkbox" data-author-group="' + index + '" checked>' +
        '<span class="authors-group-body"><strong>' + esc(group.suggested) + '</strong>' +
        '<span class="authors-variants">' + esc(variantsText) + '</span></span>';
      list.appendChild(row);
    });
  }

  function mergeSelectedAuthors() {
    var groups = window.LitAuthors.findMergeGroups(state.papers);
    var selected = {};
    $all('#authors-list [data-author-group]:checked').forEach(function (box) {
      selected[Number(box.dataset.authorGroup)] = true;
    });
    var papersChanged = 0, occurrences = 0, groupCount = 0;
    groups.forEach(function (group, index) {
      if (!selected[index]) return;
      var fromNames = group.variants.map(function (v) { return v.name; })
        .filter(function (name) { return name !== group.suggested; });
      var result = window.LitAuthors.mergeAuthors(state.papers, fromNames, group.suggested);
      papersChanged += result.papersChanged;
      occurrences += result.occurrences;
      groupCount++;
    });
    if (!groupCount) return;
    save(); renderAll();
    renderAuthorsModal();
    toast(T('✓ 已合并 ') + groupCount + T(' 组：改写 ') + occurrences + T(' 处、涉及 ') + papersChanged + T(' 篇'));
  }

  return { renderRelated, renderRelatedPicker, linkRelated, unlinkRelated, renderAuthorsModal,
    mergeSelectedAuthors };
});

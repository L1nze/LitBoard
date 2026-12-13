/* """标签面板、编辑和引用事件。""" */
(function (root, bind) {
  if (typeof module === 'object' && module.exports) module.exports = { bind };
  if (root) (root.LitAppModules ||= {}).editorEvents = { bind };
})(typeof window === 'undefined' ? null : window, function bind(ports) {
  'use strict';
  const { T, TAG_LIST_COLLAPSED_KEY, TAG_LIST_HEIGHT_KEY, SHORTCUTS_KEY, desktop, state, $, $all,
   shortcutFromEvent, renderShortcutSettings, clamp, toast, copyToClipboard, save, searchByBibkeys, renderAll,
   TAG_PALETTE, setTagColor, renderTagManageList, renameTagEverywhere, deleteTagEverywhere, renderAuthorsModal,
   mergeSelectedAuthors, dlgConfirm, dlgPrompt, saveEditModal, stripHtml, renderCslCitation, mergeGroupIntoState,
   renderDedupeModal, openSyncSettings } = ports;

  // 标签管理
  var sidebarTags = $('#sidebar-tag-panel');
  var tagCollapseButton = $('#btn-tag-collapse');
  var tagResizeGrip = $('#tag-list-resize');
  var tagListHeight = 112;
  try { tagListHeight = Number(localStorage.getItem(TAG_LIST_HEIGHT_KEY)) || 112; } catch (error) {}
  function setTagListHeight(value, persist) {
    tagListHeight = clamp(Math.round(value), 56, 180);
    sidebarTags.style.setProperty('--tag-panel-height', tagListHeight + 'px');
    tagResizeGrip.setAttribute('aria-valuenow', String(tagListHeight));
    if (persist) {
      try { localStorage.setItem(TAG_LIST_HEIGHT_KEY, String(tagListHeight)); } catch (error) {}
    }
  }
  setTagListHeight(tagListHeight, false);
  var tagResizeStartY = 0, tagResizeStartHeight = 0;
  tagResizeGrip.addEventListener('pointerdown', function (event) {
    if (event.button !== 0) return;
    event.preventDefault();
    tagResizeStartY = event.clientY;
    tagResizeStartHeight = tagListHeight;
    tagResizeGrip.setPointerCapture(event.pointerId);
    document.body.classList.add('resizing-tags');
  });
  tagResizeGrip.addEventListener('pointermove', function (event) {
    if (!tagResizeGrip.hasPointerCapture(event.pointerId)) return;
    setTagListHeight(tagResizeStartHeight - (event.clientY - tagResizeStartY), false);
  });
  function finishTagResize(event) {
    if (!tagResizeGrip.hasPointerCapture(event.pointerId)) return;
    tagResizeGrip.releasePointerCapture(event.pointerId);
    document.body.classList.remove('resizing-tags');
    setTagListHeight(tagListHeight, true);
  }
  tagResizeGrip.addEventListener('pointerup', finishTagResize);
  tagResizeGrip.addEventListener('pointercancel', finishTagResize);
  tagResizeGrip.addEventListener('lostpointercapture', function () {
    document.body.classList.remove('resizing-tags');
  });
  tagResizeGrip.addEventListener('keydown', function (event) {
    if (event.key !== 'ArrowUp' && event.key !== 'ArrowDown') return;
    event.preventDefault();
    setTagListHeight(tagListHeight + (event.key === 'ArrowUp' ? 12 : -12), true);
  });
  var tagsCollapsed = false;
  try { tagsCollapsed = localStorage.getItem(TAG_LIST_COLLAPSED_KEY) === '1'; } catch (error) {}
  function setTagsCollapsed(collapsed, persist) {
    sidebarTags.classList.toggle('tag-list-collapsed', collapsed);
    tagCollapseButton.setAttribute('aria-expanded', String(!collapsed));
    if (persist) {
      try { localStorage.setItem(TAG_LIST_COLLAPSED_KEY, collapsed ? '1' : '0'); } catch (error) {}
    }
  }
  setTagsCollapsed(tagsCollapsed, false);
  tagCollapseButton.addEventListener('click', function () {
    setTagsCollapsed(!sidebarTags.classList.contains('tag-list-collapsed'), true);
  });
  $('#btn-manage-tags').addEventListener('click', function () {
    renderTagManageList();
    $('#tags-mask').hidden = false;
  });
  $('#tags-close').addEventListener('click', function () { $('#tags-mask').hidden = true; });
  $('#tags-merge-selected').addEventListener('click', function () {
    var selected = $all('#tag-manage-list [data-tag-select]:checked').map(function (box) {
      return box.dataset.tagSelect;
    });
    if (selected.length < 2) { toast(T('勾选至少两个标签')); return; }
    dlgPrompt(T('合并标签'), T('把选中的 ') + selected.length + T(' 个标签统一为：'), '', selected[0]).then(function (target) {
      if (target == null || !target.trim()) return;
      var changed = 0;
      selected.forEach(function (name) {
        if (name !== target.trim()) changed += renameTagEverywhere(name, target.trim());
      });
      save(); renderAll(); renderTagManageList();
      toast(T('✓ 已合并标签，影响 ') + changed + T(' 篇'));
    });
  });
  $('#tag-manage-list').addEventListener('click', function (e) {
    var colorBtn = e.target.closest('[data-tag-color]');
    if (colorBtn) {
      var tag = colorBtn.dataset.tagColor;
      var current = state.tagColors[tag] || '';
      var nextColor = TAG_PALETTE[(TAG_PALETTE.indexOf(current) + 1) % (TAG_PALETTE.length + 1)] || '';
      setTagColor(tag, nextColor);
      save(); renderAll(); renderTagManageList();
      return;
    }
    var renameBtn = e.target.closest('[data-tag-rename]');
    if (renameBtn) {
      var oldName = renameBtn.dataset.tagRename;
      dlgPrompt(T('重命名标签'), T('将标签「') + oldName + T('」重命名为：'), '', oldName).then(function (newName) {
        if (newName == null || !newName.trim() || newName.trim() === oldName) return;
        var n = renameTagEverywhere(oldName, newName.trim());
        save(); renderAll(); renderTagManageList();
        toast(T('✓ 已重命名，影响 ') + n + T(' 篇'));
      });
      return;
    }
    var deleteBtn = e.target.closest('[data-tag-delete]');
    if (deleteBtn) {
      var name = deleteBtn.dataset.tagDelete;
      dlgConfirm(T('移除标签'), T('从所有文献移除标签「') + name + T('」？（不会删除文献）'), T('移除'), true).then(function (ok) {
        if (!ok) return;
        var removed = deleteTagEverywhere(name);
        save(); renderAll(); renderTagManageList();
        toast(T('✓ 已移除标签，影响 ') + removed + T(' 篇'));
      });
    }
  });

  // 新建 / 编辑
  $('#edit-cancel').addEventListener('click', function () { $('#edit-mask').hidden = true; });
  $('#edit-save').addEventListener('click', saveEditModal);

  // 引用
  $('#cite-close').addEventListener('click', function () { $('#cite-mask').hidden = true; });
  $('#cite-csl-style').addEventListener('change', function (e) {
    try { localStorage.setItem('litboard.cslStyle', e.target.value); } catch (err) {}
    renderCslCitation(e.target.value);
  });
  $('#cite-csl-more').addEventListener('click', function () {
    if (!desktop || !desktop.fetchCslStyle) { toast(T('在线样式库需要桌面版')); return; }
    dlgPrompt(T('在线获取 CSL 样式'), T('输入样式 ID（如 elsevier-harvard、springer-lecture-notes；可到 zotero.org/styles 查询）：'), 'elsevier-harvard').then(function (id) {
      if (!id || !id.trim()) return;
      desktop.fetchCslStyle(id.trim()).then(function (xml) {
        renderCslCitation(xml);
        toast(T('✓ 已加载样式 ') + id.trim());
      }).catch(function (error) {
        toast(T('⚠ 样式获取失败：') + (error && error.message || error));
      });
    });
  });
  $('#cite-csl-copy').addEventListener('click', function () {
    var text = stripHtml($('#cite-csl-output').innerHTML).trim();
    if (!text) return;
    copyToClipboard(text).then(function () { toast(T('✓ 已复制 CSL 引用')); });
  });

  // 快捷键帮助与自定义
  $('#btn-shortcuts').addEventListener('click', function () { renderShortcutSettings(); $('#shortcuts-mask').hidden = false; });
  $('#shortcuts-close').addEventListener('click', function () { $('#shortcuts-mask').hidden = true; });
  $all('[data-shortcut]').forEach(function (input) {
    input.addEventListener('keydown', function (e) {
      e.preventDefault();
      e.stopPropagation();
      var value = shortcutFromEvent(e);
      if (!value) return;
      if (value.indexOf('+') === -1 && ['escape', '/', 'j', 'k', 'enter', 'x', 's', 'n', 'e', '?'].indexOf(value) !== -1) {
        toast(T('该按键已用于内置快捷操作'));
        return;
      }
      var name = input.dataset.shortcut;
      var other = name === 'pdfOnly' ? 'bibkey' : 'pdfOnly';
      if (state.shortcuts[other] === value) { toast(T('该快捷键已被特殊检索占用')); return; }
      state.shortcuts[name] = value;
      localStorage.setItem(SHORTCUTS_KEY, JSON.stringify(state.shortcuts));
      renderShortcutSettings();
    });
  });

  // bibkey 检索
  $('#bibkey-search-cancel').addEventListener('click', function () { $('#bibkey-search-mask').hidden = true; });
  $('#bibkey-search-ok').addEventListener('click', searchByBibkeys);
  $('#bibkey-search-input').addEventListener('keydown', function (e) {
    if (e.key === 'Enter') { e.preventDefault(); searchByBibkeys(); }
  });

  // 库内查重与合并
  $('#btn-dedupe').addEventListener('click', function () {
    $('#dedupe-mask').hidden = false;
    renderDedupeModal();
  });
  // 作者合并
  $('#btn-authors').addEventListener('click', function () {
    $('#authors-mask').hidden = false;
    renderAuthorsModal();
  });
  $('#authors-close').addEventListener('click', function () { $('#authors-mask').hidden = true; });
  $('#authors-merge-selected').addEventListener('click', mergeSelectedAuthors);

  // 同步状态 / 冲突报告
  $('#sync-indicator').addEventListener('click', function () { openSyncSettings(); });
  $('#dedupe-close').addEventListener('click', function () { $('#dedupe-mask').hidden = true; });
  $('#dedupe-merge-all').addEventListener('click', function () {
    var groups = window.LitDedupe.findGroups(state.papers.filter(function (p) { return !p.deletedAt; }));
    if (!groups.length) return;
    var total = groups.reduce(function (s, g) { return s + g.length; }, 0);
    dlgConfirm(T('合并全部重复组'), T('合并全部 ') + groups.length + T(' 组（共 ') + total + T(' 篇 → ') + groups.length + T(' 篇）？标签、笔记与空缺字段会并入保留条目。'), T('合并全部'), true).then(function (ok) {
      if (!ok) return;
      groups.forEach(mergeGroupIntoState);
      save(); renderAll();
      toast(T('✓ 已合并 ') + groups.length + T(' 组重复'));
      renderDedupeModal();
    });
  });

});

/* """文件夹创建、选择与键盘操作。""" */
(function (root, bind) {
  if (typeof module === 'object' && module.exports) module.exports = { bind };
  if (root) (root.LitAppModules ||= {}).folderEvents = { bind };
})(typeof window === 'undefined' ? null : window, function bind(ports) {
  'use strict';
  const { T, state, $, folderUid, toast, save, folderTree, folderChildren, toggleFolder, selectFolder,
   deleteFolder, deleteFolders, renameFolder, buildFolderCtxItems, buildFolderCtxItemsMulti,
   buildLibraryCtxItems, showCtxMenu, chooseFolderImport, openFolderCreator } = ports;

  $('#folder-create-cancel').addEventListener('click', function () {
    ports.creatingFolderParentId = '';
    $('#folder-create-form').hidden = true;
    $('#folder-create-parent').hidden = true;
    $('#folder-name-input').value = '';
    $('#folder-create-error').textContent = '';
  });
  $('#folder-name-input').addEventListener('keydown', function (e) {
    if (e.key === 'Escape') {
      e.preventDefault();
      $('#folder-create-cancel').click();
    }
  });
  $('#folder-create-form').addEventListener('submit', function (e) {
    e.preventDefault();
    var name = $('#folder-name-input').value.trim();
    if (!name) {
      $('#folder-create-error').textContent = T('请输入文件夹名称');
      $('#folder-name-input').focus();
      return;
    }
    if (state.folders.some(function (folder) {
      return (folder.parentId || '') === ports.creatingFolderParentId && folder.name.toLowerCase() === name.toLowerCase();
    })) {
      $('#folder-create-error').textContent = T('已存在同名文件夹');
      $('#folder-name-input').select();
      return;
    }
    var folder = { id: folderUid(), name: name.slice(0, 80), parentId: ports.creatingFolderParentId, sortIndex: folderChildren(ports.creatingFolderParentId).length };
    state.folders.push(folder);
    ports.creatingFolderParentId = '';
    state.activeFolderId = folder.id;
    $('#folder-create-form').hidden = true;
    $('#folder-create-parent').hidden = true;
    $('#folder-name-input').value = '';
    $('#folder-create-error').textContent = '';
    save(); selectFolder(folder.id);
    toast(T('已创建文件夹“') + folder.name + '”');
  });
  $('#library-nav').addEventListener('click', function (e) {
    var item = e.target.closest('[data-folder]');
    if (item) selectFolder(item.dataset.folder, { multi: e.ctrlKey || e.metaKey });
  });
  // 内置视图右键菜单（全部文献/未分类/最近阅读/回收站）；与文件夹树一致，右击先选中该项
  $('#library-nav').addEventListener('contextmenu', function (e) {
    var item = e.target.closest('.library-item[data-folder]');
    if (!item) return;
    e.preventDefault();
    var folderId = item.dataset.folder;
    if (state.activeFolderId !== folderId || state.activeFolderIds.length) selectFolder(folderId);
    showCtxMenu(e.clientX, e.clientY, buildLibraryCtxItems(folderId));
  });
  $('#folder-list').addEventListener('click', function (e) {
    var toggle = e.target.closest('[data-toggle-folder]');
    if (toggle) { toggleFolder(toggle.dataset.toggleFolder); return; }
    var item = e.target.closest('[data-folder]');
    if (item) { selectFolder(item.dataset.folder, { multi: e.ctrlKey || e.metaKey, range: e.shiftKey });  }
  });
  // 文件夹树键盘导航：↑↓ 移动选中、←→ 折叠/展开（或跳父级/子级）、Enter 选中、F2 重命名、Delete 删除
  $('#folder-list').addEventListener('keydown', function (e) {
    var entries = folderTree();
    if (!entries.length) return;
    var ids = entries.map(function (entry) { return entry.folder.id; });
    var idx = state.folderFocusId ? ids.indexOf(state.folderFocusId) : -1;
    var entry = idx === -1 ? null : entries[idx];
    var handled = true;
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      var step = e.key === 'ArrowDown' ? 1 : -1;
      var next = idx === -1 ? (step > 0 ? 0 : ids.length - 1)
        : Math.max(0, Math.min(ids.length - 1, idx + step));
      selectFolder(ids[next], { range: e.shiftKey, multi: e.ctrlKey || e.metaKey });
    } else if (e.key === 'ArrowRight') {
      if (entry && entry.hasChildren) {
        if (state.collapsedFolders[entry.folder.id]) toggleFolder(entry.folder.id);
        else if (idx + 1 < ids.length) selectFolder(ids[idx + 1]);
      } else handled = false;
    } else if (e.key === 'ArrowLeft') {
      if (entry) {
        if (entry.hasChildren && !state.collapsedFolders[entry.folder.id]) toggleFolder(entry.folder.id);
        else if (entry.folder.parentId && ids.indexOf(entry.folder.parentId) !== -1) selectFolder(entry.folder.parentId);
        else handled = false;
      } else handled = false;
    } else if (e.key === 'Enter') {
      if (entry) selectFolder(entry.folder.id); else handled = false;
    } else if (e.key === 'F2') {
      if (entry) renameFolder(entry.folder.id); else handled = false;
    } else if (e.key === 'Delete') {
      if (!entry) handled = false;
      else if (state.activeFolderIds.length > 1 && state.activeFolderIds.indexOf(entry.folder.id) !== -1) {
        deleteFolders(state.activeFolderIds.slice());
      } else deleteFolder(entry.folder.id);
    } else {
      handled = false;
    }
    if (handled) {
      e.preventDefault();
      var focusedRow = $('#folder-list .folder-item.focused');
      if (focusedRow && focusedRow.scrollIntoView) focusedRow.scrollIntoView({ block: 'nearest' });
    }
  });
  // 文件夹右键菜单（Zotero 式：新建/子文件夹/重命名/删除；多选时批量）
  $('#folder-list').addEventListener('contextmenu', function (e) {
    var row = e.target.closest('.folder-item[data-folder]');
    if (row) {
      var folder = state.folders.find(function (f) { return f.id === row.dataset.folder; });
      if (!folder) return;
      e.preventDefault();
      // 右击已在多选集合内的行 → 菜单对整组生效；集合外的行先单选（Zotero 行为）
      var selIds = state.activeFolderIds.length ? state.activeFolderIds.slice() : [state.activeFolderId];
      if (selIds.indexOf(folder.id) === -1) {
        selectFolder(folder.id);
        selIds = [folder.id];
      }
      if (selIds.length > 1) showCtxMenu(e.clientX, e.clientY, buildFolderCtxItemsMulti(selIds));
      else showCtxMenu(e.clientX, e.clientY, buildFolderCtxItems(folder));
    } else {
      e.preventDefault();
      showCtxMenu(e.clientX, e.clientY, [
        { label: T('新建文件夹'), icon: 'lb-i-folder-new', fn: function () { openFolderCreator(''); } },
        { label: T('导入文件夹…'), icon: 'lb-i-folder-import', fn: function () { chooseFolderImport(''); } }
      ]);
    }
  });
  $('#folder-empty').addEventListener('contextmenu', function (e) {
    e.preventDefault();
    showCtxMenu(e.clientX, e.clientY, [
      { label: T('新建文件夹'), icon: 'lb-i-folder-new', fn: function () { openFolderCreator(''); } },
      { label: T('导入文件夹…'), icon: 'lb-i-folder-import', fn: function () { chooseFolderImport(''); } }
    ]);
  });

});

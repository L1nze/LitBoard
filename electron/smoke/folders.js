/* """目录创建、移动与导入拖放冒烟。由主进程在隔离窗口执行。""" */
/* global document, MouseEvent, Event, DataTransfer, DragEvent, window */
'use strict';

/** 核验目录创建、移动与导入拖放。 */
module.exports = async function folders(input) {
  const { result } = input;
  document.querySelector('#btn-new-folder').click();
  result.folderCreateOpens = !document.querySelector('#folder-create-form').hidden;
  document.querySelector('#folder-create-cancel').click();
  // 内置视图右键菜单（全部文献/未分类/最近阅读/回收站）：集合级操作与文件夹菜单对齐，
  // 回收站换成「恢复全部 / 清空回收站」；菜单必须在点击后关闭（不留残影）
  result.libraryNavContextMenu = await (async function () {
    const nav = (id) => document.querySelector('#library-nav [data-folder="' + id + '"]');
    const openMenu = (id) => {
      nav(id).dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 30, clientY: 150 }));
      const el = document.querySelector('#ctx-menu');
      const text = el ? el.textContent : '';
      document.body.dispatchEvent(new MouseEvent('click', { bubbles: true }));
      return { text: text, closed: !document.querySelector('#ctx-menu') };
    };
    const all = openMenu('all');
    const recent = openMenu('recent');
    const trash = openMenu('trash');
    nav('all').click();
    return all.closed && recent.closed && trash.closed &&
      all.text.indexOf('导出 BibTeX') !== -1 && all.text.indexOf('构建引文网络') !== -1 &&
      all.text.indexOf('清空回收站') === -1 &&
      recent.text.indexOf('导出 PDF') !== -1 &&
      trash.text.indexOf('恢复全部') !== -1 && trash.text.indexOf('清空回收站') !== -1;
  })();
  result.folderCrudAndDragWorks = await (async function () {
    const query = (s) => document.querySelector(s);
    const waitFor = async (check) => {
      for (let i = 0; i < 60; i++) {
        if (await check()) return true;
        await new Promise(resolve => setTimeout(resolve, 50));
      }
      return false;
    };
    const ids = [];
    result.folderCrudStep = 'create';
    for (const name of ['smoke-folder-A', 'smoke-folder-B', 'smoke-folder-C']) {
      query('#btn-new-folder').click();
      query('#folder-name-input').value = name;
      query('#folder-create-form').dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
      const row = Array.from(document.querySelectorAll('#folder-list .folder-item')).find(el => el.querySelector('.folder-item-label').textContent === name);
      if (!row) return false;
      ids.push(row.dataset.folder);
    }
    const row = id => query('#folder-list .folder-item[data-folder="' + id + '"]');
    result.folderRowsCompact = ids.every(id => row(id).querySelector('.library-count') &&
      !row(id).querySelector('.folder-actions, .folder-add-child, .folder-delete'));
    row(ids[0]).dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 30, clientY: 120 }));
    result.folderImportContextAction = !!query('#ctx-menu') &&
      query('#ctx-menu').textContent.indexOf('在此导入文件夹') !== -1;
    result.folderContextActionsPresent = !!query('#ctx-menu') &&
      query('#ctx-menu').textContent.indexOf('新建子文件夹') !== -1 &&
      query('#ctx-menu').textContent.indexOf('删除文件夹') !== -1;
    document.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    const click = (id, opts) => row(id).querySelector('.folder-select').dispatchEvent(new MouseEvent('click', Object.assign({ bubbles: true }, opts)));
    const selected = () => ids.filter(id => row(id).getAttribute('aria-selected') === 'true');
    click(ids[0]); click(ids[1], { ctrlKey: true });
    result.folderCrudStep = 'ctrl-select';
    if (selected().length !== 2) return false;
    click(ids[0]); click(ids[2], { shiftKey: true });
    result.folderCrudStep = 'shift-select';
    if (selected().length !== 3) return false;
    const drag = (from, to, ratio) => {
      click(from);
      const transfer = new DataTransfer();
      row(from).dispatchEvent(new DragEvent('dragstart', { bubbles: true, dataTransfer: transfer }));
      const target = to ? row(to) : query('#library-nav [data-folder="all"]');
      const rect = target.getBoundingClientRect();
      const opts = { bubbles: true, cancelable: true, dataTransfer: transfer, clientX: rect.left + 20, clientY: rect.top + rect.height * ratio };
      target.dispatchEvent(new DragEvent('dragover', opts));
      target.dispatchEvent(new DragEvent('drop', opts));
      query('#folder-list').dispatchEvent(new DragEvent('dragend', { bubbles: true, dataTransfer: transfer }));
    };
    const persisted = async (id, parent) => {
      const data = await window.litboardDesktop.loadLibrary();
      return data.folders.some(f => f.id === id && !f.deletedAt && (f.parentId || '') === parent);
    };
    const pointer = new (input.FolderDrag)(ids, row, click);
    result.folderCrudStep = 'edge-to-center';
    if (!await pointer.edgeToCenter() || !await waitFor(() => persisted(ids[0], ids[2]))) return false;
    drag(ids[0], ids[1], 0.05);
    if (!await waitFor(() => persisted(ids[0], ''))) return false;
    result.folderCrudStep = 'row-gap';
    if (!pointer.sortInGap()) return false;
    drag(ids[0], ids[1], 0.05);
    result.folderCrudStep = 'group-and-subtree';
    if (!pointer.multiAndOuterEdge()) return false;
    drag(ids[1], ids[2], 0.05);
    drag(ids[0], ids[1], 0.05);
    drag(ids[1], ids[0], 0.5);
    result.folderCrudStep = 'drag-inside';
    if (!await waitFor(() => persisted(ids[1], ids[0]))) return false;
    result.folderCrudStep = 'spring-expand';
    if (!await pointer.expandFromCenter()) return false;
    drag(ids[1], null, 0.9);
    result.folderCrudStep = 'drag-root';
    if (!await waitFor(() => persisted(ids[1], ''))) return false;
    drag(ids[2], ids[0], 0.05);
    result.folderCrudStep = 'drag-sort';
    if (!await waitFor(async () => {
      const data = await window.litboardDesktop.loadLibrary();
      const a = data.folders.find(f => f.id === ids[0]);
      const c = data.folders.find(f => f.id === ids[2]);
      return a && c && c.sortIndex < a.sortIndex;
    })) return false;
    drag(ids[2], ids[0], 0.5);
    result.folderCrudStep = 'drag-child';
    if (!await waitFor(() => persisted(ids[2], ids[0]))) return false;
    drag(ids[1], ids[2], 0.5);
    result.folderCrudStep = 'drag-grandchild';
    if (!await waitFor(() => persisted(ids[1], ids[2]))) return false;
    for (const id of ids) {
      result.folderCrudStep = 'delete';
      if (!row(id)) continue; // 删除父集合必须一并删除两层子集合。
      row(id).dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 30, clientY: 120 }));
      const deleteAction = Array.from(document.querySelectorAll('#ctx-menu .menu-item'))
        .find(button => button.textContent === '删除文件夹');
      if (!deleteAction) return false;
      deleteAction.click();
      query('#dlg-ok').click();
      if (!await waitFor(() => !row(id))) return false;
      if (id === ids[0] && (row(ids[1]) || row(ids[2]))) return false;
    }
    if (!await waitFor(async () => {
      const data = await window.litboardDesktop.loadLibrary();
      return ids.every(id => data.folders.some(f => f.id === id && f.deletedAt));
    })) return false;
    query('#btn-undo').click();
    result.folderCrudStep = 'undo';
    if (!await waitFor(async () => {
      const data = await window.litboardDesktop.loadLibrary();
      const a = data.folders.find(f => f.id === ids[0] && !f.deletedAt);
      const c = data.folders.find(f => f.id === ids[2] && !f.deletedAt);
      const b = data.folders.find(f => f.id === ids[1] && !f.deletedAt);
      return a && c && b && c.parentId === a.id && b.parentId === c.id;
    })) return false;
    query('#btn-redo').click();
    result.folderCrudStep = 'redo';
    return waitFor(async () => {
      const data = await window.litboardDesktop.loadLibrary();
      return ids.every(id => data.folders.some(f => f.id === id && f.deletedAt));
    });
  })();
  // 拖入文件夹导入落区行为：合成 dragover（DataTransfer 带 Files 类型）应点亮列表空白
  // （根级导入）与文件夹行（导入到该文件夹内，行悬停时列表空白高亮退位），dragleave 收起
  result.folderImportDropHighlight = await (async function () {
    try {
      const list = document.querySelector('#folder-list');
      if (!list) return false;
      const dt = new DataTransfer();
      dt.items.add(new File(['x'], 'x.pdf'));
      const evOver = function (target) {
        target.dispatchEvent(new DragEvent('dragover', { dataTransfer: dt, bubbles: true, cancelable: true }));
      };
      evOver(list);
      const okList = list.classList.contains('folder-file-drop');
      const rootNav = document.querySelector('#library-nav [data-folder="all"]');
      evOver(rootNav);
      const okRoot = rootNav.classList.contains('folder-file-drop');
      const row = document.createElement('div');
      row.className = 'folder-item';
      row.dataset.folder = 'smoke-probe';
      list.appendChild(row);
      evOver(row);
      const okRow = row.classList.contains('folder-file-drop') && !list.classList.contains('folder-file-drop');
      list.dispatchEvent(new DragEvent('dragleave', {
        dataTransfer: dt, bubbles: true, clientX: -1000, clientY: -1000
      }));
      const okClear = !list.classList.contains('folder-file-drop') && !row.classList.contains('folder-file-drop');
      row.remove();
      return okList && okRoot && okRow && okClear;
    } catch (error) { return false; }
  })();
};

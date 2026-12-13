/* """列设置、宽度、排序与翻页事件。""" */
(function (root, bind) {
  if (typeof module === 'object' && module.exports) module.exports = { bind };
  if (root) (root.LitAppModules ||= {}).tableEvents = { bind };
})(typeof window === 'undefined' ? null : window, function bind(ports) {
  'use strict';
  const { T, TABLE_PAGE_SIZE, state, TABLE_COLUMNS, tableColumns, saveTableColumns, applyTableColumns, $, $all,
   filteredPapers, renderTable, refreshFolderJournalRanks, showCtxMenu } = ports;

  // 行单元格的列显隐在构建行时已内联（colAttr）；表头与列宽只在这里和启动时同步，
  // 不在 renderTable 的热路径上逐行扫描。
  function refreshTableColumns() {
    renderTable();
    applyTableColumns();
  }
  function showTableColumnsMenu(x, y, anchor) {
    var items = [{ header: T('显示列') }];
    TABLE_COLUMNS.filter(function (column) { return !column.fixed; }).forEach(function (column) {
      items.push({ label: (tableColumns[column.key].visible ? '✓  ' : '    ') + T(column.label), fn: function () {
        tableColumns[column.key].visible = !tableColumns[column.key].visible;
        saveTableColumns();
        refreshTableColumns();
      } });
    });
    items.push('sep');
    items.push({ label: T('恢复默认列'), fn: function () {
      TABLE_COLUMNS.forEach(function (column) {
        tableColumns[column.key] = { visible: !column.optional, width: column.width };
      });
      saveTableColumns();
      refreshTableColumns();
    } });
    showCtxMenu(x, y, items, anchor ? { anchor: anchor } : null);
  }
  $('#table-columns-btn').addEventListener('click', function (event) {
    event.stopPropagation();
    var rect = event.currentTarget.getBoundingClientRect();
    showTableColumnsMenu(rect.left, rect.top, rect);
  });
  applyTableColumns(); // 启动时按已保存的列偏好同步表头；列宽随后由 table-wrap 的尺寸观察者校正
  $('#lit-table thead').addEventListener('contextmenu', function (event) {
    if (!event.target.closest('th[data-column]')) return;
    event.preventDefault();
    showTableColumnsMenu(event.clientX, event.clientY);
  });
  var suppressHeaderClick = false;
  var suppressHeaderClickTimer = 0;
  $('#lit-table thead').addEventListener('click', function (event) {
    if (!suppressHeaderClick) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    suppressHeaderClick = false;
    clearTimeout(suppressHeaderClickTimer);
  }, true);
  $all('.lit-table th[data-column]').forEach(function (th) {
    if (th.dataset.column === 'attachment') return;
    var grip = document.createElement('span');
    grip.className = 'column-resizer';
    grip.setAttribute('aria-hidden', 'true');
    th.appendChild(grip);
    grip.addEventListener('pointerdown', function (event) {
      event.preventDefault();
      event.stopPropagation();
      suppressHeaderClick = true;
      clearTimeout(suppressHeaderClickTimer);
      var key = th.dataset.column;
      var startX = event.clientX;
      var startWidth = th.getBoundingClientRect().width;
      // 拖动期间视口宽度不变：几何读数一次取齐，move 内只写列宽（rAF 合帧）
      var wrapWidth = $('#table-wrap').clientWidth;
      var frame = 0, pendingWidth = startWidth;
      function applyWidth() {
        frame = 0;
        tableColumns[key].width = pendingWidth;
        applyTableColumns(true, wrapWidth);
      }
      grip.classList.add('dragging');
      document.body.classList.add('resizing-columns');
      function move(moveEvent) {
        pendingWidth = Math.max(key === 'title' ? 180 : 48,
          Math.min(800, Math.round(startWidth + moveEvent.clientX - startX)));
        if (frame) return;
        frame = requestAnimationFrame(applyWidth);
      }
      function stop() {
        if (frame) { cancelAnimationFrame(frame); applyWidth(); } // 挂起的末帧立即落定
        document.removeEventListener('pointermove', move);
        document.removeEventListener('pointerup', stop);
        document.removeEventListener('pointercancel', stop);
        grip.classList.remove('dragging');
        document.body.classList.remove('resizing-columns');
        saveTableColumns();
        // pointerup 后浏览器可能把 click 派给 th，而不是握柄；只吞这次收尾点击。
        suppressHeaderClickTimer = setTimeout(function () { suppressHeaderClick = false; }, 500);
      }
      document.addEventListener('pointermove', move);
      document.addEventListener('pointerup', stop);
      document.addEventListener('pointercancel', stop);
    });
  });

  // 表头排序
  $all('.lit-table th.sortable').forEach(function (th) {
    th.addEventListener('click', function (e) {
      if (e.target && e.target.closest && e.target.closest('.column-resizer')) return;
      // 分区列内嵌的「补查缺失分区」按钮：不触发排序（bind 里另有 stopPropagation 兜底双保险）
      if (e.target && e.target.closest && e.target.closest('#rank-refresh-all')) return;
      var key = th.dataset.sort;
      ports.searchSortOverride = !!state.filters.q;
      if (state.sort.key === key) state.sort.dir *= -1;
      else state.sort = { key: key, dir: key === 'title' || key === 'firstAuthor' || key === 'venue' ? 1 : -1 };
      state.tablePage = 0;
      renderTable();
    });
  });

  $('#table-page-prev').addEventListener('click', function () {
    if (state.tablePage <= 0) return;
    state.tablePage--;
    renderTable();
    setTimeout(function () { refreshFolderJournalRanks(state.activeFolderId); }, 0);
  });
  $('#table-page-next').addEventListener('click', function () {
    var list = filteredPapers();
    if ((state.tablePage + 1) * TABLE_PAGE_SIZE >= list.length) return;
    state.tablePage++;
    renderTable(list);
    setTimeout(function () { refreshFolderJournalRanks(state.activeFolderId); }, 0);
  });

});

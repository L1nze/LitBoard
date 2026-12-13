/* """侧栏布局、快捷键与面板尺寸。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).layout = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { PANE_SIZES_KEY, LEFT_SIDEBAR_COLLAPSED_KEY, RIGHT_SIDEBAR_COLLAPSED_KEY, FOLDER_TREE_KEY,
   HIDDEN_PURGED_KEY, SHORTCUTS_KEY, state, $, $all } = ports;

  function readCollapsedFolders() {
    try {
      var value = JSON.parse(localStorage.getItem(FOLDER_TREE_KEY) || '{}');
      return value && typeof value === 'object' ? value : {};
    } catch (e) { return {}; }
  }

  function readHiddenPurged() {
    try {
      var value = JSON.parse(localStorage.getItem(HIDDEN_PURGED_KEY) || '{}');
      if (value && typeof value === 'object' && !Array.isArray(value)) {
        var clean = {};
        Object.keys(value).forEach(function (id) { clean[id] = true; });
        return clean;
      }
    } catch (e) {}
    try {
      var staleIds = JSON.parse(localStorage.getItem(HIDDEN_PURGED_KEY) || '[]');
      var map = {};
      (Array.isArray(staleIds) ? staleIds : []).forEach(function (id) { map[id] = true; });
      return map;
    } catch (e) { return {}; }
  }
  function saveHiddenPurged() {
    try {
      var map = {};
      Object.keys(state.hiddenPurged).forEach(function (id) {
        if (state.hiddenPurged[id]) map[id] = state.hiddenPurged[id];
      });
      localStorage.setItem(HIDDEN_PURGED_KEY, JSON.stringify(map));
    } catch (e) {}
  }

  function readShortcutSettings() {
    try {
      var value = JSON.parse(localStorage.getItem(SHORTCUTS_KEY) || '{}');
      return {
        pdfOnly: typeof value.pdfOnly === 'string' && value.pdfOnly ? value.pdfOnly : 'p',
        bibkey: typeof value.bibkey === 'string' && value.bibkey ? value.bibkey : 'b'
      };
    } catch (e) { return { pdfOnly: 'p', bibkey: 'b' }; }
  }

  function shortcutFromEvent(e) {
    var key = String(e.key || '').toLowerCase();
    if (!key || ['control', 'shift', 'alt', 'meta'].indexOf(key) !== -1) return '';
    if (key === ' ') key = 'space';
    var parts = [];
    if (e.ctrlKey) parts.push('ctrl');
    if (e.metaKey) parts.push('meta');
    if (e.altKey) parts.push('alt');
    if (e.shiftKey) parts.push('shift');
    parts.push(key);
    return parts.join('+');
  }

  function shortcutLabel(value) {
    return String(value || '').split('+').map(function (part) {
      var labels = { ctrl: 'Ctrl', meta: 'Meta', alt: 'Alt', shift: 'Shift', space: 'Space' };
      return labels[part] || (part.length === 1 ? part.toUpperCase() : part);
    }).join(' + ');
  }

  function matchesShortcut(e, value) {
    return !e.repeat && shortcutFromEvent(e) === value;
  }

  function renderShortcutSettings() {
    $all('[data-shortcut]').forEach(function (input) {
      input.value = shortcutLabel(state.shortcuts[input.dataset.shortcut]);
    });
  }
  function saveCollapsedFolders() {
    localStorage.setItem(FOLDER_TREE_KEY, JSON.stringify(state.collapsedFolders));
  }

  function clamp(value, min, max) { return Math.max(min, Math.min(max, value)); }

  /* 两侧栏可调范围：拖拽钳制、持久化回读、ARIA 三处共用一份，免得改一处漏两处。
     右栏上限放宽到 800（详情/对话面板在宽屏下值得更宽）；实际能拖到多少还要过
     applyPaneSizes 的「中间栏至少留 430px」——与 CSS 网格下限保持一致。 */
  var PANE_LIMITS = { left: { min: 160, max: 360 }, right: { min: 300, max: 800 } };

  function readPaneSizes() {
    try {
      var value = JSON.parse(localStorage.getItem(PANE_SIZES_KEY) || '{}');
      return {
        left: clamp(Number(value.left) || 220, PANE_LIMITS.left.min, PANE_LIMITS.left.max),
        right: clamp(Number(value.right) || 370, PANE_LIMITS.right.min, PANE_LIMITS.right.max)
      };
    } catch (e) { return { left: 220, right: 370 }; }
  }

  /* geo（可选）= 拖拽期间缓存的几何读数 { railWidth, available }：pointerdown 时取一次，
   * move 内只写 CSS 变量，不再逐事件读 getComputedStyle/clientWidth（读写交错强制同步布局） */
  function applyPaneSizes(sizes, geo) {
    var workspace = $('.workspace');
    if (!workspace) return;
    var railWidth = geo ? geo.railWidth :
      (parseFloat(getComputedStyle(workspace).getPropertyValue('--rail-width')) || 42);
    var available = geo ? geo.available : Math.max(0, workspace.clientWidth - railWidth - 430);
    var left = clamp(sizes.left, PANE_LIMITS.left.min, PANE_LIMITS.left.max);
    var right = clamp(sizes.right, PANE_LIMITS.right.min, PANE_LIMITS.right.max);
    var leftCollapsed = workspace.classList.contains('left-collapsed');
    var rightCollapsed = workspace.classList.contains('rail-collapsed');
    var leftHidden = window.matchMedia('(max-width: 960px)').matches;
    var leftReserved = leftHidden ? 0 : leftCollapsed ? 28 : left;
    var rightReserved = rightCollapsed ? 0 : right;
    var minReserved = (leftHidden ? 0 : leftCollapsed ? 28 : PANE_LIMITS.left.min) +
      (rightCollapsed ? 0 : PANE_LIMITS.right.min);
    if (leftReserved + rightReserved > available && available >= minReserved) {
      if (!rightCollapsed && right > PANE_LIMITS.right.min) {
        right = Math.max(PANE_LIMITS.right.min, available - leftReserved);
      }
      if (!leftHidden && !leftCollapsed && left + (rightCollapsed ? 0 : right) > available) {
        left = Math.max(PANE_LIMITS.left.min, available - (rightCollapsed ? 0 : right));
      }
    }
    workspace.style.setProperty('--library-width', left + 'px');
    workspace.style.setProperty('--detail-width', right + 'px');
    workspace.dataset.leftWidth = left;
    workspace.dataset.rightWidth = right;
    ports.syncReadingRail(); // 阅读模式下拖宽侧栏时，PDF 让位宽度与把手位置实时跟随
    $('#resizer-left').setAttribute('aria-valuenow', left);
    $('#resizer-left').setAttribute('aria-valuemin', String(PANE_LIMITS.left.min));
    $('#resizer-left').setAttribute('aria-valuemax', String(PANE_LIMITS.left.max));
    $('#resizer-right').setAttribute('aria-valuenow', right);
    $('#resizer-right').setAttribute('aria-valuemin', String(PANE_LIMITS.right.min));
    $('#resizer-right').setAttribute('aria-valuemax', String(PANE_LIMITS.right.max));
  }

  function savePaneSizes() {
    var workspace = $('.workspace');
    if (!workspace) return;
    localStorage.setItem(PANE_SIZES_KEY, JSON.stringify({
      left: Number(workspace.dataset.leftWidth),
      right: Number(workspace.dataset.rightWidth)
    }));
  }

  function readCollapsedPreference(key) {
    try { return localStorage.getItem(key) === '1'; } catch (error) { return false; }
  }

  function setLeftSidebarCollapsed(collapsed, persist) {
    var workspace = $('.workspace');
    var collapseButton = $('#btn-left-sidebar-collapse');
    var openButton = $('#btn-left-sidebar-open');
    var sidebar = $('#library-sidebar');
    workspace.classList.toggle('left-collapsed', collapsed);
    sidebar.setAttribute('aria-hidden', String(collapsed));
    sidebar.inert = collapsed;
    openButton.hidden = !collapsed;
    collapseButton.setAttribute('aria-expanded', String(!collapsed));
    openButton.setAttribute('aria-expanded', String(collapsed));
    applyPaneSizes({
      left: Number(workspace.dataset.leftWidth) || 220,
      right: Number(workspace.dataset.rightWidth) || 370
    });
    if (persist) {
      try { localStorage.setItem(LEFT_SIDEBAR_COLLAPSED_KEY, collapsed ? '1' : '0'); } catch (error) {}
    }
  }

  function setRightSidebarCollapsed(collapsed, persist) {
    var workspace = $('.workspace');
    var sidebar = $('#detail-sidebar');
    workspace.classList.toggle('rail-collapsed', collapsed);
    sidebar.setAttribute('aria-hidden', String(collapsed));
    sidebar.inert = collapsed;
    applyPaneSizes({
      left: Number(workspace.dataset.leftWidth) || 220,
      right: Number(workspace.dataset.rightWidth) || 370
    });
    if (persist) {
      try { localStorage.setItem(RIGHT_SIDEBAR_COLLAPSED_KEY, collapsed ? '1' : '0'); } catch (error) {}
    }
  }

  function bindPaneResizer(id, side) {
    var handle = $('#' + id);
    var workspace = $('.workspace');
    var startX = 0, startWidth = 0, geo = null, frame = 0, pendingDelta = 0;
    function resizeTo(width, cachedGeo) {
      var sizes = {
        left: Number(workspace.dataset.leftWidth) || 220,
        right: Number(workspace.dataset.rightWidth) || 370
      };
      sizes[side] = width;
      applyPaneSizes(sizes, cachedGeo);
    }
    /* rAF 帧内只应用最后一次位移：pointermove 频率高于刷新率时合并，避免每事件一次
     * 「写 CSS 变量 → syncReadingRail 读回」的强制布局 */
    function applyPendingDelta() {
      frame = 0;
      resizeTo(startWidth + (side === 'left' ? pendingDelta : -pendingDelta), geo);
    }
    handle.addEventListener('pointerdown', function (e) {
      startX = e.clientX;
      startWidth = Number(workspace.dataset[side + 'Width']);
      var railWidth = parseFloat(getComputedStyle(workspace).getPropertyValue('--rail-width')) || 42;
      geo = { railWidth: railWidth, available: Math.max(0, workspace.clientWidth - railWidth - 430) };
      handle.setPointerCapture(e.pointerId);
      handle.classList.add('dragging');
      document.body.classList.add('resizing-panes');
    });
    handle.addEventListener('pointermove', function (e) {
      if (!handle.hasPointerCapture(e.pointerId)) return;
      pendingDelta = e.clientX - startX;
      if (frame) return;
      frame = requestAnimationFrame(applyPendingDelta);
    });
    function finish(e) {
      if (frame) { cancelAnimationFrame(frame); applyPendingDelta(); } // 挂起的末帧立即落定
      if (handle.hasPointerCapture(e.pointerId)) handle.releasePointerCapture(e.pointerId);
      handle.classList.remove('dragging');
      document.body.classList.remove('resizing-panes');
      geo = null;
      savePaneSizes();
    }
    handle.addEventListener('pointerup', finish);
    handle.addEventListener('pointercancel', finish);
    handle.addEventListener('dblclick', function () {
      resizeTo(side === 'left' ? 220 : 370);
      savePaneSizes();
    });
    handle.addEventListener('keydown', function (e) {
      if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return;
      e.preventDefault();
      var current = Number(workspace.dataset[side + 'Width']);
      var delta = e.key === 'ArrowRight' ? 10 : -10;
      resizeTo(current + (side === 'left' ? delta : -delta));
      savePaneSizes();
    });
  }

  return { readCollapsedFolders, readHiddenPurged, saveHiddenPurged, readShortcutSettings, shortcutFromEvent,
    matchesShortcut, renderShortcutSettings, saveCollapsedFolders, clamp, readPaneSizes, applyPaneSizes,
    readCollapsedPreference, setLeftSidebarCollapsed, setRightSidebarCollapsed, bindPaneResizer };
});

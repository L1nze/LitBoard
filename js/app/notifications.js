/* """弹窗尺寸、通知历史与顶栏菜单。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).notifications = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, $, rafThrottle, clamp, copyToClipboard } = ports;

  /* ---------- 弹窗拖拽改尺寸（右下角手柄） ----------
   * 弹窗由遮罩居中，所以尺寸按「指针到弹窗中心的距离 ×2」换算：直接累加指针位移会让
   * 手柄只走一半（居中布局把增量对半分给了两侧）。尺寸按弹窗键名存 localStorage
   * （与栏宽 PANE_SIZES_KEY 同一条思路：纯界面布局偏好，不进库、不参与同步）。 */
  var MODAL_SIZES_KEY = 'litboard.modalSizes';

  function readModalSizes() {
    try { return JSON.parse(localStorage.getItem(MODAL_SIZES_KEY) || '{}') || {}; } catch (e) { return {}; }
  }
  function writeModalSize(key, size) {
    var all = readModalSizes();
    if (size) all[key] = { w: Math.round(size.w), h: Math.round(size.h) };
    else delete all[key];
    try {
      if (Object.keys(all).length) localStorage.setItem(MODAL_SIZES_KEY, JSON.stringify(all));
      else localStorage.removeItem(MODAL_SIZES_KEY);
    } catch (e) {}
  }
  /* 可拖范围：遮罩给了 20px 内边距，四边各让出来，弹窗不会贴边也不会溢出屏幕 */
  function modalSizeBounds(minW, minH) {
    var maxW = Math.max(320, window.innerWidth - 40);
    var maxH = Math.max(240, window.innerHeight - 40);
    return { minW: Math.min(minW, maxW), minH: Math.min(minH, maxH), maxW: maxW, maxH: maxH };
  }
  /* size 为空 = 复位到 CSS 默认尺寸（清掉内联样式） */
  function applyModalSize(modal, size, minW, minH) {
    if (!modal) return;
    if (!size) { modal.style.width = ''; modal.style.height = ''; modal.style.maxHeight = ''; return; }
    var b = modalSizeBounds(minW, minH);
    var w = Math.round(clamp(size.w, b.minW, b.maxW));
    var h = Math.round(clamp(size.h, b.minH, b.maxH));
    modal.style.width = w + 'px';
    modal.style.height = h + 'px';
    modal.style.maxHeight = h + 'px'; // 覆盖 .sync-modal 自带的 max-height，否则拖不高
  }

  function bindModalResizer(modal, grip, key, minW, minH) {
    if (!modal || !grip) return;
    var centerX = 0, centerY = 0, dragId = null;
    function saveCurrentSize() {
      if (!modal.style.width) { writeModalSize(key, null); return; }
      writeModalSize(key, { w: parseInt(modal.style.width, 10), h: parseInt(modal.style.height, 10) });
    }
    function currentSize() {
      var rect = modal.getBoundingClientRect();
      return { w: rect.width, h: rect.height };
    }
    grip.addEventListener('pointerdown', function (e) {
      e.preventDefault();
      var rect = modal.getBoundingClientRect();
      centerX = rect.left + rect.width / 2;
      centerY = rect.top + rect.height / 2;
      dragId = e.pointerId;
      // 捕获失败（合成事件没有真实指针）不该让拖拽失效：下面的判定看 dragId，不看捕获
      try { grip.setPointerCapture(e.pointerId); } catch (err) {}
      grip.classList.add('dragging');
      document.body.classList.add('resizing-modal');
    });
    grip.addEventListener('pointermove', function (e) {
      if (dragId === null || e.pointerId !== dragId) return;
      applyModalSize(modal, {
        w: Math.abs(e.clientX - centerX) * 2,
        h: Math.abs(e.clientY - centerY) * 2
      }, minW, minH);
    });
    function finish(e) {
      if (dragId === null || e.pointerId !== dragId) return;
      dragId = null;
      try { if (grip.hasPointerCapture(e.pointerId)) grip.releasePointerCapture(e.pointerId); } catch (err) {}
      grip.classList.remove('dragging');
      document.body.classList.remove('resizing-modal');
      saveCurrentSize();
    }
    grip.addEventListener('pointerup', finish);
    grip.addEventListener('pointercancel', finish);
    grip.addEventListener('dblclick', function () {
      applyModalSize(modal, null, minW, minH);
      writeModalSize(key, null);
    });
    grip.addEventListener('keydown', function (e) {
      var step = e.shiftKey ? 40 : 16;
      var dx = e.key === 'ArrowRight' ? step : e.key === 'ArrowLeft' ? -step : 0;
      var dy = e.key === 'ArrowDown' ? step : e.key === 'ArrowUp' ? -step : 0;
      if (!dx && !dy) return;
      e.preventDefault();
      var size = currentSize();
      applyModalSize(modal, { w: size.w + dx, h: size.h + dy }, minW, minH);
      saveCurrentSize();
    });
    // 窗口变小后原尺寸可能已经超界：按新视口重新钳制（存的值不动，窗口变大再打开即恢复）
    // rAF 合并：连续 resize 事件每帧最多重算一次
    window.addEventListener('resize', rafThrottle(function () {
      if (modal.hidden || !modal.style.width) return;
      applyModalSize(modal, currentSize(), minW, minH);
    }));
  }

  function toast(msg, ms, action) {
    var el = document.createElement('div');
    el.className = 'toast';
    var span = document.createElement('span');
    span.textContent = msg;
    el.appendChild(span);
    var timer = ms === 0 ? null : setTimeout(remove, ms || 2600);
    function remove() { if (timer) clearTimeout(timer); el.remove(); }
    if (action && action.label && action.fn) {
      var btn = document.createElement('button');
      btn.className = 'toast-action';
      btn.textContent = action.label;
      btn.addEventListener('click', function () { remove(); action.fn(); });
      el.appendChild(btn);
    }
    $('#toast-wrap').appendChild(el);
    // M3 通知中心：⚠ 开头的失败提示进入可找回列表，不再转瞬即逝
    if (/^⚠/.test(String(msg))) recordIssue(msg);
    return remove;
  }

  /* ---- M3 通知中心：最近的问题与失败提示（本机 localStorage，保留 20 条，不上传） ---- */
  var ISSUES_KEY = 'litboard.issues';
  var unseenIssues = 0;

  function readIssues() {
    try {
      var value = JSON.parse(localStorage.getItem(ISSUES_KEY) || '[]');
      return Array.isArray(value) ? value.slice(0, 20) : [];
    } catch (e) { return []; }
  }

  function writeIssues(list) {
    try { localStorage.setItem(ISSUES_KEY, JSON.stringify(list.slice(0, 20))); } catch (e) {}
  }

  function recordIssue(msg) {
    var list = readIssues();
    if (list[0] && list[0].msg === msg && Date.now() - list[0].time < 3000) return; // 连续同文去重
    list.unshift({ time: Date.now(), msg: String(msg) });
    writeIssues(list);
    unseenIssues++;
    updateIssueBadge();
  }

  function updateIssueBadge() {
    var btn = $('#btn-issues');
    var badge = $('#issues-badge');
    if (!btn || !badge) return;
    btn.hidden = false;
    badge.hidden = unseenIssues === 0;
    badge.textContent = unseenIssues > 9 ? '9+' : String(unseenIssues);
  }

  function renderIssuesMenu() {
    var listEl = $('#issues-list');
    if (!listEl) return;
    var list = readIssues();
    listEl.innerHTML = '';
    if (!list.length) {
      listEl.innerHTML = T('<div class="issues-empty">没有记录</div>');
      return;
    }
    list.forEach(function (issue) {
      var item = document.createElement('button');
      item.type = 'button';
      item.className = 'menu-item issues-item';
      item.title = T('点击复制详情');
      var timeEl = document.createElement('span');
      timeEl.className = 'issues-time';
      timeEl.textContent = new Date(issue.time).toLocaleString();
      var msgEl = document.createElement('span');
      msgEl.className = 'issues-msg';
      msgEl.textContent = issue.msg;
      item.appendChild(timeEl);
      item.appendChild(msgEl);
      item.addEventListener('click', function () {
        copyToClipboard('[' + new Date(issue.time).toLocaleString() + '] ' + issue.msg);
        toast(T('✓ 问题详情已复制到剪贴板'));
      });
      listEl.appendChild(item);
    });
  }

  /* ---- 顶栏下拉菜单互斥 ----
   * 通知中心 / 导出 / 更多三个下拉同在一个 .menu-wrap 内，都是 right:0 + top:100%，
   * 同时展开会完全叠在一起。而每个开关的 click 都必须 stopPropagation（不挡冒泡的话，
   * document 级「点击外部即关闭」会在按钮自己的 handler 之前把刚展开的面板关掉，表现为
   * 「点了没反应」），于是「先开 A 再点 B」时 A 收不到 dismiss —— 两块面板一起留着。
   * 这里统一登记顶栏下拉：展开任何一个之前先收起其余。关闭仍走各自的 document click
   * （保留「点菜单项即收起」的语义）。 */
  var topbarMenus = [];
  function registerTopbarMenu(button, menu) {
    if (!button || !menu) return;
    topbarMenus = topbarMenus.filter(function (entry) { return entry.menu !== menu; });
    topbarMenus.push({ button: button, menu: menu });
  }
  /** 切换一个已登记的顶栏下拉，返回切换后是否展开；展开前先收起同族的其它下拉。 */
  function toggleTopbarMenu(menu) {
    var willOpen = menu.hidden;
    topbarMenus.forEach(function (entry) { if (entry.menu !== menu) entry.menu.hidden = true; });
    menu.hidden = !willOpen;
    return willOpen;
  }

  function setupIssuesMenu() {
    var btn = $('#btn-issues');
    var menu = $('#issues-menu');
    if (!btn || !menu) return;
    registerTopbarMenu(btn, menu);
    btn.addEventListener('click', function (e) {
      e.stopPropagation();
      if (toggleTopbarMenu(menu)) {
        unseenIssues = 0;
        updateIssueBadge();
        renderIssuesMenu();
      }
    });
    menu.addEventListener('click', function (e) { e.stopPropagation(); });
    document.addEventListener('click', function () { menu.hidden = true; });
    $('#issues-clear').addEventListener('click', function () {
      writeIssues([]);
      renderIssuesMenu();
      toast(T('已清空问题记录'));
    });
  }

  return { readModalSizes, applyModalSize, bindModalResizer, toast, readIssues, registerTopbarMenu,
    toggleTopbarMenu, setupIssuesMenu };
});

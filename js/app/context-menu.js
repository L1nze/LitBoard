/* """多级右键菜单与键盘操作。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).contextMenu = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, esc, svgUse, clamp } = ports;

  // ---------- 右键快捷菜单 ----------
  var ctxSubEl = null;

  function hideCtxSub() {
    if (ctxSubEl) { ctxSubEl.remove(); ctxSubEl = null; }
  }

  function hideCtxMenu() {
    hideCtxSub();
    if (ports.ctxMenuEl) { ports.ctxMenuEl.remove(); ports.ctxMenuEl = null; }
  }

  function showCtxSub(anchorBtn, children) {
    hideCtxSub();
    var el = document.createElement('div');
    el.className = 'ctx-menu ctx-submenu';

    var listContainer = document.createElement('div');
    listContainer.className = 'ctx-sub-list';

    function renderSubItems(query) {
      listContainer.innerHTML = '';
      var q = String(query || '').trim().toLowerCase();
      var filtered = children.filter(function (child) {
        if (!q) return true;
        var nameMatch = String(child.label || '').toLowerCase().indexOf(q) !== -1;
        var pathMatch = String(child.fullPath || '').toLowerCase().indexOf(q) !== -1;
        return nameMatch || pathMatch;
      });

      if (!filtered.length) {
        var empty = document.createElement('div');
        empty.className = 'ctx-sub-empty';
        empty.textContent = T('未找到匹配的文件夹');
        listContainer.appendChild(empty);
        return;
      }

      filtered.forEach(function (child) {
        var btn = document.createElement('button');
        btn.type = 'button';
        btn.className = 'menu-item' + (child.assigned ? ' is-assigned' : '');

        var titleText = child.assigned
          ? T('已在此文件夹（点击移出）：') + (child.fullPath || child.label)
          : T('加入：') + (child.fullPath || child.label);
        btn.title = titleText;

        if (!q && child.depth != null) {
          btn.style.paddingLeft = (8 + child.depth * 14) + 'px';
        }

        var inner = '';
        if (!q && child.depth > 0) {
          inner += '<span class="ctx-tree-branch" aria-hidden="true">└</span>';
        }
        if (child.icon) {
          inner += svgUse(child.icon);
        }
        inner += '<span class="ctx-folder-name">' + esc(child.label) + '</span>';

        if (q && child.parentPath) {
          inner += '<span class="ctx-folder-subpath" title="' + esc(child.parentPath) + '">' + esc(child.parentPath) + '</span>';
        }

        if (child.assigned) {
          inner += T('<span class="ctx-folder-check" aria-hidden="true" title="已包含选中文献">✓</span>');
        }

        btn.innerHTML = inner;
        btn.addEventListener('click', function () {
          hideCtxMenu();
          child.fn();
        });
        listContainer.appendChild(btn);
      });
    }

    if (children.length >= 6) {
      var searchWrap = document.createElement('div');
      searchWrap.className = 'ctx-search-wrap';
      var searchInput = document.createElement('input');
      searchInput.type = 'search';
      searchInput.className = 'ctx-search-input';
      searchInput.placeholder = T('搜索 ') + children.length + T(' 个文件夹…');
      searchInput.addEventListener('click', function (e) { e.stopPropagation(); });
      searchInput.addEventListener('input', function () {
        renderSubItems(searchInput.value);
      });
      searchInput.addEventListener('keydown', function (e) {
        if (e.key === 'Enter') {
          var firstBtn = listContainer.querySelector('.menu-item');
          if (firstBtn) {
            e.preventDefault();
            firstBtn.click();
          }
        } else if (e.key === 'ArrowDown') {
          var firstItem = listContainer.querySelector('.menu-item');
          if (firstItem) {
            e.preventDefault();
            firstItem.focus();
          }
        } else if (e.key === 'Escape') {
          hideCtxMenu();
        }
      });
      searchWrap.appendChild(searchInput);
      el.appendChild(searchWrap);
    }

    el.appendChild(listContainer);
    renderSubItems('');

    document.body.appendChild(el);
    var anchor = anchorBtn.getBoundingClientRect();
    var rect = el.getBoundingClientRect();
    var left = anchor.right - 4;
    if (left + rect.width > window.innerWidth - 8) {
      left = Math.max(8, anchor.left - rect.width + 4);
    }
    el.style.left = left + 'px';
    el.style.top = clamp(anchor.top, 8, Math.max(8, window.innerHeight - rect.height - 8)) + 'px';
    ctxSubEl = el;
  }

  /** 通用弹出菜单。opts.anchor（元素 rect）= 贴着该元素展开：空间不够时向上弹，
   *  对话面板底部的模型菜单靠它贴在按钮上方（否则会盖住输入框）。 */
  /** 为单选菜单显示描述与选中状态。 */
  function menuLabel(button, item) {
    button.appendChild(document.createTextNode(item.label));
    if (!item.description) return;
    button.setAttribute('role', 'menuitemradio');
    button.setAttribute('aria-checked', String(!!item.checked));
    var detail = document.createElement('small');
    detail.textContent = item.description;
    button.appendChild(detail);
  }

  /** 在三档权限间支持方向键与返回焦点。 */
  function focusRadioMenu(menu, trigger) {
    var buttons = Array.from(menu.querySelectorAll('[role="menuitemradio"]'));
    buttons.find(item => item.getAttribute('aria-checked') === 'true')?.focus();
    menu.addEventListener('keydown', function (event) {
      var pos = buttons.indexOf(document.activeElement);
      if (event.key === 'Escape') { hideCtxMenu(); trigger.focus(); }
      else if (event.key === 'ArrowDown') buttons[(pos + 1) % buttons.length].focus();
      else if (event.key === 'ArrowUp') buttons[(pos + buttons.length - 1) % buttons.length].focus();
      else return;
      event.preventDefault(); event.stopPropagation();
    });
  }

  function showCtxMenu(x, y, items, opts) {
    hideCtxMenu();
    var el = document.createElement('div');
    el.id = 'ctx-menu';
    el.className = 'ctx-menu';
    if (opts && opts.radio) { el.classList.add('permission-menu'); el.setAttribute('role', 'menu'); }
    items.forEach(function (item) {
      if (item === 'sep') {
        var sep = document.createElement('hr');
        sep.className = 'menu-sep';
        el.appendChild(sep);
        return;
      }
      if (item.header) {
        var head = document.createElement('div');
        head.className = 'ctx-menu-head';
        head.textContent = item.header;
        head.title = item.header;
        el.appendChild(head);
        return;
      }
      var btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'menu-item' + (item.danger ? ' danger' : '') + (item.children ? ' has-sub' : '');
      if (item.icon) btn.insertAdjacentHTML('afterbegin', svgUse(item.icon));
      else if (item.dot) {
        var dot = document.createElement('span');
        dot.className = 'ctx-dot ctx-dot-' + item.dot;
        dot.setAttribute('aria-hidden', 'true');
        btn.appendChild(dot);
      }
      menuLabel(btn, item);
      if (item.children) {
        var arrow = document.createElement('span');
        arrow.className = 'sub-arrow';
        arrow.textContent = '▸';
        btn.appendChild(arrow);
        btn.addEventListener('mouseenter', function () { showCtxSub(btn, item.children); });
        btn.addEventListener('click', function () {
          if (ctxSubEl) hideCtxSub(); else showCtxSub(btn, item.children);
        });
      } else {
        btn.addEventListener('mouseenter', hideCtxSub);
        btn.addEventListener('click', function () {
          hideCtxMenu();
          item.fn();
        });
      }
      el.appendChild(btn);
    });
    el.style.left = '0px';
    el.style.top = '0px';
    document.body.appendChild(el);
    var rect = el.getBoundingClientRect();
    var anchor = opts && opts.anchor;
    if (anchor) {
      // 贴着锚元素展开：默认在其上方（底部工具条），上方放不下才落到下方
      var above = anchor.top - rect.height - 6;
      if (above < 8) above = Math.min(anchor.bottom + 6, window.innerHeight - rect.height - 8);
      el.style.left = clamp(anchor.left, 8, Math.max(8, window.innerWidth - rect.width - 8)) + 'px';
      el.style.top = clamp(above, 8, Math.max(8, window.innerHeight - rect.height - 8)) + 'px';
      ports.ctxMenuEl = el;
      if (opts.radio) focusRadioMenu(el, opts.trigger);
      return;
    }
    el.style.left = clamp(x, 8, Math.max(8, window.innerWidth - rect.width - 8)) + 'px';
    el.style.top = clamp(y, 8, Math.max(8, window.innerHeight - rect.height - 8)) + 'px';
    ports.ctxMenuEl = el;
  }

  return { hideCtxMenu, showCtxMenu };
});

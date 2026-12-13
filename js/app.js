/* LitBoard 主程序：状态、渲染、交互 */
(function () {
  'use strict';
  var T = (window.LitI18n && window.LitI18n.t) || function (s) { return s == null ? '' : String(s); }; // i18n：中文源串为键，译文见 js/i18n-en.js
  /* 启动即翻译静态骨架：此时文档里只有界面元素、没有用户数据，
   * 整串精确替换不会误伤文献标题/笔记等内容；动态区域由 T() 直出。 */
  if (window.LitI18n) {
    document.documentElement.lang = window.LitI18n.getLang();
    window.LitI18n.applyStatic(document);
    if (window.litboardDesktop && window.litboardDesktop.setSetting) {
      // 镜像给主进程：原生对话框按同一语言出文案（失败无碍，仅少本地化）
      window.litboardDesktop.setSetting('uiLang', window.LitI18n.getLang()).catch(function () {});
    }
  }

  var STORE_KEY = 'litboard.papers.v1';
  var ONBOARD_DISMISS_KEY = 'litboard.onboardDismissed';
  var PANE_SIZES_KEY = 'litboard.paneSizes';
  var LEFT_SIDEBAR_COLLAPSED_KEY = 'litboard.leftSidebarCollapsed.v1';
  var RIGHT_SIDEBAR_COLLAPSED_KEY = 'litboard.rightSidebarCollapsed.v1';
  var FOLDER_TREE_KEY = 'litboard.folderTree.v1';
  var STATS_COLLAPSED_KEY = 'litboard.statsCollapsed.v1';
  var TAG_LIST_COLLAPSED_KEY = 'litboard.sidebarTagListCollapsed.v1';
  var TAG_LIST_HEIGHT_KEY = 'litboard.sidebarTagListHeight.v1';
  var HIDDEN_PURGED_KEY = 'litboard.hiddenPurged.v1';
  var SHORTCUTS_KEY = 'litboard.shortcuts.v1';
  var TABLE_PAGE_SIZE = 100;
  var workspaceStore = null;
  var desktop = window.litboardDesktop || null;
  var FONT_SCALE_KEY = 'litboard.fontScale';
  var FONT_SCALE_MIN = 0.8;
  var FONT_SCALE_MAX = 1.3;
  var fontScale = 1;

  function applyFontScale(value) {
    fontScale = Math.max(FONT_SCALE_MIN, Math.min(FONT_SCALE_MAX, Math.round(value * 10) / 10));
    if (desktop && desktop.setZoomFactor) desktop.setZoomFactor(fontScale);
    localStorage.setItem(FONT_SCALE_KEY, String(fontScale));
    var output = $('#sync-font-size-value');
    if (output) output.textContent = Math.round(fontScale * 100) + '%';
    var down = $('#sync-font-size-down');
    var up = $('#sync-font-size-up');
    if (down) down.disabled = fontScale <= FONT_SCALE_MIN;
    if (up) up.disabled = fontScale >= FONT_SCALE_MAX;
  }

  var savedFontScale = Number(localStorage.getItem(FONT_SCALE_KEY));
  applyFontScale(Number.isFinite(savedFontScale) && savedFontScale >= FONT_SCALE_MIN && savedFontScale <= FONT_SCALE_MAX
    ? savedFontScale : 1);

  var state = {
    papers: [],
    notes: [],           // Note 实体集合（v12；含 deletedAt 墓碑，供同步删除传播）
    folders: [],
    folderTombstones: [],
    savedSearches: [],
    savedSearchTombstones: [],
    tagColors: {},
    tagColorRecords: [],
    activeFolderId: 'all',
    collapsedFolders: {},
    expandedRows: {},    // paperId -> true，行展开状态（附件子行）
    selected: {},        // id -> true，批量选择
    focusId: null,       // 键盘导航聚焦的行
    selAnchor: null,     // Shift 区间选择的锚点行 id
    lastDeleted: null,   // 撤销删除用
    hiddenPurged: {},    // id -> true，彻底删除（永久墓碑；视图层一律排除）
    filters: { q: '', status: '', tag: '', year: null, pdfOnly: false, bibkeys: [] },
    resultView: 'papers',          // 阶段四：文献 | 批注 | 笔记 | 附件
    activeFolderIds: [],           // 阶段四：Ctrl+点击多选文件夹（含子文件夹）
    folderSelAnchor: null,         // 文件夹 Shift 区间选择的锚点（最近一次非 range 点击）
    folderFocusId: null,           // 文件夹树键盘导航的聚焦行
    shortcuts: { pdfOnly: 'p', bibkey: 'b' },
    tablePage: 0,
    sort: { key: 'addedAt', dir: -1 },
    ftEnabled: false,      // PDF 全文检索模式
    ftHits: {}             // paperId -> { pages, count }
  };

  var TABLE_COLUMNS_KEY = 'litboard.tableColumns';
  var TABLE_COLUMNS = [
    { key: 'attachment', label: 'PDF', width: 38, fixed: true },
    { key: 'title', label: '标题', width: 260, fixed: true },
    { key: 'status', label: '状态', width: 76 },
    { key: 'authors', label: '作者', width: 150 },
    { key: 'year', label: '年份', width: 64 },
    { key: 'venue', label: '期刊 / 会议', width: 180 },
    { key: 'rank', label: '分区', width: 150 },
    { key: 'rating', label: '评分', width: 80 },
    { key: 'tags', label: '标签', width: 160, optional: true },
    { key: 'addedAt', label: '添加时间', width: 108, optional: true },
    { key: 'updatedAt', label: '修改时间', width: 108, optional: true },
    { key: 'doi', label: 'DOI', width: 210, optional: true }
  ];
  var tableColumns = (function () {
    var saved = {};
    try { saved = JSON.parse(localStorage.getItem(TABLE_COLUMNS_KEY)) || {}; } catch (error) {}
    var result = {};
    TABLE_COLUMNS.forEach(function (column) {
      var value = saved[column.key] || {};
      result[column.key] = {
        visible: column.fixed || (typeof value.visible === 'boolean' ? value.visible : !column.optional),
        width: column.key === 'attachment' ? column.width :
          Math.max(column.key === 'title' ? 180 : 48, Math.min(800, Number(value.width) || column.width))
      };
    });
    return result;
  })();
  function visibleTableColumns() {
    return TABLE_COLUMNS.filter(function (column) { return tableColumns[column.key].visible; });
  }
  function saveTableColumns() {
    try { localStorage.setItem(TABLE_COLUMNS_KEY, JSON.stringify(tableColumns)); } catch (error) {}
  }
  function applyTableColumns(widthOnly, wrapWidth) {
    var total = 0;
    var headers = {};
    TABLE_COLUMNS.forEach(function (column) {
      var th = $('#lit-table th[data-column="' + column.key + '"]');
      if (!th) return;
      headers[column.key] = th;
      var preference = tableColumns[column.key];
      if (!widthOnly) th.hidden = !preference.visible;
      if (preference.visible) total += preference.width;
    });
    // wrapWidth：拖列宽期间由调用方缓存传入（拖动中视口不变，move 内只写不读）
    var spare = Math.max(0, (wrapWidth != null ? wrapWidth : $('#table-wrap').clientWidth) - total);
    var titleExtra = Math.round(spare * (tableColumns.venue.visible ? 0.6 : 1));
    TABLE_COLUMNS.forEach(function (column) {
      var extra = column.key === 'title' ? titleExtra : column.key === 'venue' ? spare - titleExtra : 0;
      headers[column.key].style.width = (tableColumns[column.key].width + extra) + 'px';
    });
    $('#lit-table').style.width = (total + spare) + 'px';
    if (widthOnly) return;
    $all('#table-body tr[data-id], #table-body tr.attachment-subrow').forEach(function (row) {
      Array.prototype.forEach.call(row.cells, function (cell) {
        cell.hidden = !tableColumns[cell.dataset.column].visible;
      });
    });
  }

  // ---------- 工具 ----------
  function $(sel) { return document.querySelector(sel); }
  function $all(sel) { return Array.prototype.slice.call(document.querySelectorAll(sel)); }
  function esc(s) {
    return String(s == null ? '' : s)
      .replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;');
  }
  // 引用 index.html 内的 SVG sprite（lb-i-*），用于 JS 动态生成的图标
  function svgUse(id, cls) {
    return '<svg class="ic' + (cls ? ' ' + cls : '') + '" aria-hidden="true"><use href="#' + id + '"/></svg>';
  }
  function setBtnLabel(btn, text) {
    var span = btn && btn.querySelector('.btn-label');
    if (span) span.textContent = text;
  }
  function uid() { return 'p' + Math.random().toString(36).slice(2, 10) + Date.now().toString(36); }
  function folderUid() { return 'fld' + Math.random().toString(36).slice(2, 10) + Date.now().toString(36); } // 'fld' 前缀与 Zotero 导入的 'fzc' 隔离
  function debounce(fn, ms) {
    var t, args, self;
    function run() {
      t = null;
      var callArgs = args, callSelf = self;
      args = self = null;
      fn.apply(callSelf, callArgs);
    }
    function wrapped() {
      args = arguments; self = this;
      clearTimeout(t); t = setTimeout(run, ms);
    }
    wrapped.flush = function () { if (t) { clearTimeout(t); run(); } };
    return wrapped;
  }
  /* 把高频回调（resize / 拖拽 move）合并到每帧一次：连续事件只在下一帧执行最后一次 */
  function rafThrottle(fn) {
    var queued = false;
    return function () {
      if (queued) return;
      queued = true;
      requestAnimationFrame(function () { queued = false; fn(); });
    };
  }

  const { readCollapsedFolders, readHiddenPurged, saveHiddenPurged, readShortcutSettings, shortcutFromEvent,
    matchesShortcut, renderShortcutSettings, saveCollapsedFolders, clamp, readPaneSizes, applyPaneSizes,
    readCollapsedPreference, setLeftSidebarCollapsed, setRightSidebarCollapsed, bindPaneResizer } = window.LitAppModules.layout.create({
    PANE_SIZES_KEY, LEFT_SIDEBAR_COLLAPSED_KEY, RIGHT_SIDEBAR_COLLAPSED_KEY, FOLDER_TREE_KEY, HIDDEN_PURGED_KEY,
    SHORTCUTS_KEY, state, $, $all,
    get syncReadingRail() { return syncReadingRail; }
  });

  const { readModalSizes, applyModalSize, bindModalResizer, toast, readIssues, registerTopbarMenu,
    toggleTopbarMenu, setupIssuesMenu } = window.LitAppModules.notifications.create({
    T, $, rafThrottle, clamp, copyToClipboard
  });

  function copyToClipboard(text) {
    if (desktop) return desktop.copyText(text);
    if (navigator.clipboard && navigator.clipboard.writeText) return navigator.clipboard.writeText(text);
    return dlgPrompt(T('复制以下内容'), '', '', text).then(function () {});
  }

  /** 统一删除入口：软删除（置墓碑），toast 可撤销；回收站中可恢复或彻底清除 */
  /** 删除/purge 时清理按文献驻留的运行时键：expandedRows（paperId→true）、
   *  pdfReadingElapsed（paperId:attachmentId→ms）与 itemOrganizeSeen（paperId→附件路径键）
   *  ——三者都只写不删，不清理则键随库膨胀；同时按篇失效全文检索缓存（pdfsearch.js 的
   *  invalidate 已存在；防御式调用，浏览器版/未加载时静默跳过） */
  function forgetPaperRuntimeState(id) {
    delete state.expandedRows[id];
    delete itemOrganizeSeen[id];
    var prefix = id + ':';
    Object.keys(pdfReadingElapsed).forEach(function (key) {
      if (key === id || key.indexOf(prefix) === 0) delete pdfReadingElapsed[key];
    });
    if (window.LitPdfSearch && typeof window.LitPdfSearch.invalidate === 'function') {
      window.LitPdfSearch.invalidate(id);
    }
  }
  function removePapers(ids, label) {
    var idSet = {};
    ids.forEach(function (id) { idSet[id] = true; });
    var now = Date.now();
    var removed = state.papers.filter(function (p) { return idSet[p.id] && !p.deletedAt; });
    if (!removed.length) return;
    var undoBefore = makeSnapshot({ papers: removed.map(function (p) { return p.id; }) });
    removed.forEach(function (p) {
      p.deletedAt = now;
      p.updatedAt = now;
      delete state.selected[p.id];
      forgetPaperRuntimeState(p.id);
    });
    commitUndo(T('移入回收站 ') + removed.length + T(' 篇'), undoBefore, { papers: removed.map(function (p) { return p.id; }) });
    state.lastDeleted = removed;
    save(); closeDrawer(); renderAll();
    toast(label || (T('已移入回收站 ') + removed.length + T(' 篇')), 6000, {
      label: T('撤销'), fn: function () {
        if (!state.lastDeleted) return;
        state.lastDeleted.forEach(function (p) { p.deletedAt = null; p.updatedAt = Date.now(); });
        var n = state.lastDeleted.length;
        state.lastDeleted = null;
        save(); renderAll();
        toast(T('已恢复 ') + n + T(' 篇'));
      }
    });
  }

  function confirmPapersToTrash(ids) {
    var papers = ids.map(getById).filter(function (p) { return p && !p.deletedAt; });
    if (!papers.length) return;
    dlgConfirm(T('移入回收站'), T('删除选中的 ') + papers.length + T(' 篇？可在提示条点「撤销」恢复，也可稍后在回收站找回。'), T('移入回收站'), true).then(function (ok) {
      if (ok) removePapers(papers.map(function (p) { return p.id; }));
    });
  }

  /** 仅供明确标为“从当前文件夹移出”的操作使用；删除文献始终进入回收站。 */
  function currentFolderLinkTarget() {
    if (state.activeFolderIds.length) return null;
    var folderId = currentImportFolderId();
    if (!folderId) return null;
    return state.folders.find(function (folder) { return folder.id === folderId; }) || null;
  }

  function removePapersFromFolder(papers, folder) {
    if (!folder) return 0;
    var linked = (papers || []).filter(function (paper) {
      return paper && !paper.deletedAt && (paper.folderIds || []).indexOf(folder.id) !== -1;
    });
    if (!linked.length) return 0;
    var ids = linked.map(function (paper) { return paper.id; });
    var undoBefore = makeSnapshot({ papers: ids });
    linked.forEach(function (paper) {
      paper.folderIds = (paper.folderIds || []).filter(function (id) { return id !== folder.id; });
      window.LitModel.touch(paper);
      delete state.selected[paper.id];
    });
    commitUndo(T('从文件夹「') + folder.name + T('」移出'), undoBefore, { papers: ids });
    if (drawerId && ids.indexOf(drawerId) !== -1) closeDrawer();
    save(); renderAll();
    toast(T('✓ 已从“') + folder.name + T('”移出 ') + linked.length + T(' 篇（文献与附件仍保留）'));
    return linked.length;
  }

  /** 恢复回收站条目 */
  function restorePapers(ids) {
    var idSet = {};
    ids.forEach(function (id) { idSet[id] = true; });
    var n = 0;
    var undoBefore = makeSnapshot({ papers: ids.slice() });
    state.papers.forEach(function (p) {
      if (idSet[p.id] && p.deletedAt) { p.deletedAt = null; p.updatedAt = Date.now(); n++; }
    });
    if (n) {
      commitUndo(T('恢复 ') + n + T(' 篇'), undoBefore, { papers: ids.slice() });
      save(); renderAll();
    }
    return n;
  }

  /** 彻底删除（不可恢复）：置永久墓碑（deletedAt 非空）并从视图层永久排除。
   *  墓碑随工作区持久化，坚果云同步通过既有墓碑机制把删除传播到其他设备；
   *  硬删（从 state.papers 移除）会导致同步合并时被远端旧版本复活。 */
  function purgePapers(ids) {
    var idSet = {};
    ids.forEach(function (id) { idSet[id] = true; });
    var now = Date.now();
    var purged = 0;
    state.papers.forEach(function (p) {
      if (!idSet[p.id]) return;
      p.deletedAt = now;
      p.updatedAt = now;
      state.hiddenPurged[p.id] = true;
      delete state.selected[p.id];
      forgetPaperRuntimeState(p.id);
      if (window.LitPdfSearch) window.LitPdfSearch.invalidate(p.id);
      purged++;
    });
    // 附属笔记一并立墓碑（随同步传播删除）；paperId='' 的主题笔记不受影响
    state.notes.forEach(function (note) {
      if (note.paperId && idSet[note.paperId] && !note.deletedAt) {
        note.deletedAt = now;
        note.updatedAt = now;
      }
    });
    state.papers.forEach(function (p) {
      // 附属笔记已全部墓碑化，兼容投影同步清空（与 normalizeWorkspace 的重投影口径一致）
      if (idSet[p.id]) p.notes = '';
      p.relatedIds = (p.relatedIds || []).filter(function (rid) { return !idSet[rid]; });
    });
    if (purged) { saveHiddenPurged(); save(); closeDrawer(); renderAll(); }
    return purged;
  }

  // ---------- 存储 ----------
  function initWorkspaceStore() {
    if (!window.LitWorkspaceStore) return;
    workspaceStore = window.LitWorkspaceStore.create({
      state: state, model: window.LitModel, uid: uid, T: T, toast: toast,
      storeKey: STORE_KEY, localStorage: localStorage, desktop: function () { return desktop; },
      clearQueryCache: function () {
        if (window.LitQuery && window.LitQuery.clearHaystackCache) window.LitQuery.clearHaystackCache();
      },
      scheduleSync: scheduleNutstoreSync,
      onSaved: scheduleBibAutoExport,
      resolveConflicts: resolveSaveConflicts,
      onLoad: function (ok, error) {
        libraryLoadFailed = !ok;
        if (ok && desktop) { window.litboardSqliteReady = true; scheduleBibAutoExport(state.papers); }
        if (!ok) toast(T('⚠ 本地数据库读取失败：') + (error && error.message || error));
      }
    });
  }
  function workspacePayload() {
    return workspaceStore.payload();
  }

  function findLocalEntity(collection, id) {
    if (collection === 'tagColorRecords') {
      return state.tagColorRecords.find(function (x) { return x.tag === id; }) || null;
    }
    if (collection === 'papers') return getById(id);
    if (collection === 'notes') {
      return state.notes.find(function (x) { return x.id === id; }) || null;
    }
    if (collection === 'folders') {
      return state.folders.concat(state.folderTombstones).find(function (x) { return x.id === id; }) || null;
    }
    return state.savedSearches.concat(state.savedSearchTombstones).find(function (x) { return x.id === id; }) || null;
  }

  function replaceLocalEntity(collection, id, entity) {
    function replaceIn(list, keyOf) {
      var idx = -1;
      for (var i = 0; i < list.length; i++) { if (keyOf(list[i]) === id) { idx = i; break; } }
      if (idx === -1) return false;
      list[idx] = entity;
      return true;
    }
    if (collection === 'papers') {
      if (!replaceIn(state.papers, function (x) { return x.id; })) return true; // 本地已无该实体：保留库内版本
      var norm = window.LitModel.normalizePaper(entity, uid);
      norm.id = entity.id;
      state.papers[state.papers.indexOf(entity)] = norm;
    } else if (collection === 'notes') {
      if (!replaceIn(state.notes, function (x) { return x.id; })) state.notes.push(entity);
      var normNote = window.LitModel.normalizeNote(entity);
      normNote.id = entity.id;
      state.notes[state.notes.indexOf(entity)] = normNote;
    } else if (collection === 'folders') {
      if (!replaceIn(state.folders, function (x) { return x.id; }) &&
          !replaceIn(state.folderTombstones, function (x) { return x.id; })) {
        if (entity.deletedAt) state.folderTombstones.push(entity);
        else state.folders.push(entity);
      }
    } else if (collection === 'savedSearches') {
      if (!replaceIn(state.savedSearches, function (x) { return x.id; }) &&
          !replaceIn(state.savedSearchTombstones, function (x) { return x.id; })) {
        if (entity.deletedAt) state.savedSearchTombstones.push(entity);
        else state.savedSearches.push(entity);
      }
    } else if (collection === 'tagColorRecords') {
      replaceIn(state.tagColorRecords, function (x) { return x.tag; });
      if (window.LitModel.tagColorsFromRecords) {
        state.tagColors = window.LitModel.tagColorsFromRecords(state.tagColorRecords);
      }
    }
    return true;
  }

  function previewConflictValue(v) {
    if (v === undefined || v === null) return T('（删除）');
    var s = typeof v === 'string' ? v : JSON.stringify(v);
    return String(s).replace(/\s+/g, ' ').slice(0, 60);
  }

  /**
   * 处理保存冲突：对每个冲突实体做三方合并（base = 最近确认内容）；
   * 不重叠字段自动合并；同一标量字段/同 id 子项同时变化时逐项弹对话框让用户选择。
   * 全部解决后返回 true（调用方会以最新 base 重新提交）。用户取消返回 false。
   */
  function resolveSaveConflicts(conflicts, baseSnapshot) {
    if (!window.LitMerge || !conflicts || !conflicts.length) return Promise.resolve(true);
    var chain = Promise.resolve(true);
    conflicts.forEach(function (conflict) {
      chain = chain.then(function (proceed) {
        if (!proceed) return false;
        var local = findLocalEntity(conflict.collection, conflict.id);
        if (!local) return true; // 本地没有该实体：保留库内版本即可
        var base = baseSnapshot && baseSnapshot[conflict.collection] && baseSnapshot[conflict.collection][conflict.id] || null;
        var remote = conflict.entity || {};
        var spec = conflict.collection === 'papers' ? window.LitMerge.PAPER_SPEC : window.LitMerge.PLAIN_SPEC;
        var mergedResult = window.LitMerge.mergeEntity(base, local, remote, spec);
        var merged = mergedResult.merged;
        if (!mergedResult.conflicts.length) {
          replaceLocalEntity(conflict.collection, conflict.id, merged);
          return true;
        }
        var pending = Promise.resolve(true);
        mergedResult.conflicts.forEach(function (fieldConflict, index) {
          pending = pending.then(function (ok) {
            if (!ok) return false;
            return dlgPick(
              T('保存冲突（') + (index + 1) + '/' + mergedResult.conflicts.length + '）：' +
                (conflict.title || conflict.id),
              T('字段「') + fieldConflict.label + T('」在界面与浏览器扩展（或外部写入）中同时被修改。选择保留哪一个：'),
              [
                { id: 'local', label: T('本地修改：') + previewConflictValue(fieldConflict.local) },
                { id: 'remote', label: T('扩展修改：') + previewConflictValue(fieldConflict.remote) }
              ]
            ).then(function (choice) {
              if (choice == null) return false; // 用户取消：中止本次保存
              window.LitMerge.applyChoice(merged, fieldConflict, choice);
              return true;
            });
          });
        });
        return pending.then(function (ok) {
          if (!ok) return false;
          replaceLocalEntity(conflict.collection, conflict.id, merged);
          return true;
        });
      });
    });
    return chain;
  }

  function save(skipNutstoreSync) {
    return workspaceStore.save(skipNutstoreSync);
  }
  /** 等待全部已排队的本地保存落库；resolve 布尔 = 是否全部成功 */
  function waitForLocalSave() {
    if (pendingFolderMoveSave) pendingFolderMoveSave();
    if (saveNotes && saveNotes.flush) saveNotes.flush();
    if (pdfNotePanel) pdfNotePanel.flush();
    if (epubNotePanel) epubNotePanel.flush();
    return workspaceStore.waitForIdle();
  }
  /** 整库更新使所有分区渲染缓存失效。 */
  var renderEpoch = 0;
  /** 刷新前提交编辑器内尚未交给工作区的修改。 */
  async function load() {
    if (workspaceStore.getBase() && !await waitForLocalSave()) return false;
    const loaded = await workspaceStore.load();
    if (loaded !== false) renderEpoch++;
    return loaded;
  }

  // ---------- 数据模型 ----------
  /* 笔记（v12）：Note 实体为权威，paper.notes 只是兼容投影。
   * 详情抽屉的 textarea 读写都走这里。 */
  function paperNote(paperId) {
    var found = null;
    state.notes.forEach(function (note) {
      if (note.deletedAt || note.paperId !== paperId) return;
      if (!found || note.createdAt < found.createdAt) found = note;
    });
    return found;
  }
  function paperNoteContent(p) {
    var note = paperNote(p.id);
    return note ? note.content : (p.notes || '');
  }
  function setPaperNoteContent(p, content) {
    var note = paperNote(p.id);
    if (note) {
      note.content = content;
      window.LitModel.touch(note);
    } else {
      state.notes.push(window.LitModel.normalizeNote({ paperId: p.id, content: content }));
    }
    // 维护内存中的兼容投影，让搜索/「有笔记」角标即时生效；持久层以 notes 集合为准
    p.notes = content;
  }

  /* ---- 多笔记支持 + 批注摘录（阶段三） ---- */
  function liveNotes() { return state.notes.filter(function (n) { return !n.deletedAt; }); }
  function notesForPaper(paperId) { return liveNotes().filter(function (n) { return n.paperId === paperId; }); }
  function topicNotes() { return liveNotes().filter(function (n) { return !n.paperId; }); }
  function findNote(id) { return liveNotes().find(function (n) { return n.id === id; }) || null; }
  function createNote(paperId, title) {
    var note = window.LitModel.normalizeNote({ paperId: paperId || '', title: title || '', content: '' });
    state.notes.push(note);
    return note;
  }
  function findAnnotationAnywhere(annotationId, paperId, attachmentId) {
    for (var i = 0; i < state.papers.length; i++) {
      var paper = state.papers[i];
      if (paperId && paper.id !== paperId) continue;
      var found = null;
      (paper.pdfAnnotations || []).forEach(function (a) {
        if (a.id === annotationId && (!attachmentId || a.attachmentId === attachmentId)) found = a;
      });
      if (found) return { paper: paper, annotation: found };
    }
    return null;
  }
  function annotationQuote(annotation) {
    if (annotation.type === 'snapshot') return annotation.text || T('[区域截图]');
    if (annotation.type === 'ink') return T('[手写笔迹]');
    return annotation.text || T('[无文字内容]');
  }
  function annotationToExcerptBlock(annotation, paper) {
    return window.LitExcerpt.buildExcerpt({
      paperId: paper.id, paperTitle: paper.title,
      attachmentId: annotation.attachmentId || '',
      annotationId: annotation.id,
      pageIndex: annotation.position.pageIndex,
      epubcfi: annotation.position.cfi || '',
      sourceUpdatedAt: annotation.updatedAt,
      quote: annotationQuote(annotation),
      comment: annotation.comment || ''
    });
  }
  /** 把一组批注以摘录块追加到笔记；返回写入条数。richtext 笔记用 HTML 摘录块（否则 sanitizeHtml 会剥掉 lbex 注释标记，出处丢失） */
  function addAnnotationsToNote(note, annotations, paper) {
    if (!note || !annotations || !annotations.length) return 0;
    var blocks;
    if (note.format === 'richtext' && window.LitNoteMl) {
      blocks = annotations.map(function (a) {
        return window.LitNoteMl.buildExcerptHtml({
          paperId: paper.id, paperTitle: paper.title,
          attachmentId: a.attachmentId || '',
          annotationId: a.id,
          pageIndex: a.position ? a.position.pageIndex : null,
          epubcfi: (a.position && a.position.cfi) || '',
          sourceUpdatedAt: a.updatedAt
        }, annotationQuote(a), a.comment || '', { plainText: true });
      });
    } else {
      blocks = annotations.map(function (a) { return annotationToExcerptBlock(a, paper); });
    }
    var base = (note.content || '').replace(/\s+$/, '');
    note.content = (base ? base + '\n\n' : '') + blocks.join('\n\n') + '\n';
    window.LitModel.touch(note);
    save();
    return annotations.length;
  }

  function newPaper(base) {
    var paper = window.LitModel.normalizePaper(Object.assign({
      id: uid(),
      key: '', entryType: 'article',
      title: '', authors: [], year: null, venue: '',
      doi: '', url: '', abstract: '',
      citations: null, citationSource: '', citationUpdatedAt: '', oaUrl: '', openalexId: '',
      tags: [], folderIds: [], status: 'unread', rating: 0, notes: '', pdfAnnotations: [],
      addedAt: Date.now()
    }, base || {}), uid);
    var merged = window.LitDedupe.mergeAttachmentsDetailed({ attachments: paper.attachments }, null);
    if (merged.attachments.length === paper.attachments.length) return paper;
    paper.attachments = merged.attachments;
    paper.pdfAnnotations = remapAnnotationAttachments(paper.pdfAnnotations, merged.aliases).annotations;
    var normalized = window.LitModel.normalizePaper(paper, uid);
    normalized.id = paper.id;
    return normalized;
  }

  function remapAnnotationAttachments(annotations, aliases) {
    var changed = false;
    var result = (annotations || []).map(function (annotation) {
      var canonicalId = annotation && aliases[annotation.attachmentId];
      if (!canonicalId || canonicalId === annotation.attachmentId) return annotation;
      changed = true;
      return Object.assign({}, annotation, { attachmentId: canonicalId });
    });
    return { annotations: result, changed: changed };
  }

  /** 去重导入；命中已有条目时 PDF 走 attachments 挂到原条目（Zotero 式）；返回 {added, merged, attached, matches} */
  function addPapers(list, options) {
    var folderId = options && options.folderId || '';
    if (!state.folders.some(function (folder) { return folder.id === folderId; })) folderId = '';
    list = window.LitModel.normalizeLibrary(list, uid);
    var initialCount = state.papers.length;
    // 整库一次建索引 O(n)，之后每条导入 O(1) 匹配
    var index = window.LitDedupe.createMatchIndex(state.papers);
    var researchWorks = options && options.researchWorks;
    var linked = new Map();
    if (researchWorks) state.papers.forEach(function (paper) {
      if (!paper.deletedAt) (paper.researchIds || []).forEach(function (id) { if (!linked.has(id)) linked.set(id, paper.id); });
    });
    var added = 0, merged = 0, attached = 0, matches = [];
    var removedAttachmentIndexes = [], importedPdfs = [];
    var addedIds = [];   // M9 二期：新建条目的 id（收藏桥回写 researchIds 用）
    var indexMap = [];   // 与输入 list 逐一对齐：{ kind: 'added'|'merged', id }（收藏桥回写 researchIds 用）
    list.forEach(function (base, position) {
      var work = researchWorks && researchWorks[position];
      var knownId = options && options.knownPaperIds && options.knownPaperIds[position];
      if (work) knownId = [work.id].concat(work.previousIds || []).map(id => linked.get(id)).find(Boolean) || knownId;
      var known = knownId && getById(knownId);
      var hit = known && !known.deletedAt ? { paper: known, reason: 'metadata' } : window.LitDedupe.findMatch(index, base);
      var existing = hit ? hit.paper : null;
      if (existing) {
        // 挂附件：incoming 的 PDF 并入原条目（指纹>路径>id 判重；原无主 PDF 时置首成为主 PDF）
        var beforeAttachments = existing.attachments || [];
        var attachmentMerge = window.LitDedupe.mergeAttachmentsDetailed(existing, base);
        var mergedAttachments = attachmentMerge.attachments;
        var attachmentsChanged = mergedAttachments.length !== beforeAttachments.length ||
          mergedAttachments.some(function (attachment, index) { return attachment !== beforeAttachments[index]; });
        importedPdfs.push.apply(importedPdfs, pdfRenameTargets(existing.id, attachmentMerge.added));
        var attachedNow = attachmentMerge.added.length > 0;
        var changed = false;
        matches.push({ id: existing.id, title: existing.title, folderIds: (existing.folderIds || []).slice(), reason: hit.reason, attachedPdf: attachedNow });
        // 只补空字段，不覆盖用户已有内容；pdf* 旧字段不直写，交给 normalizePaper 从主附件重投影
        ['abstract', 'doi', 'url', 'venue', 'volume', 'issue', 'pages', 'issn',
          'oaUrl', 'openalexId', 'key'].forEach(function (f) {
          if (!existing[f] && base[f]) { existing[f] = base[f]; changed = true; }
        });
        if (existing.year == null && base.year != null) { existing.year = base.year; changed = true; }
        if (existing.citations == null && base.citations != null) { existing.citations = base.citations; changed = true; }
        if ((!existing.authors || !existing.authors.length) && base.authors && base.authors.length) { existing.authors = base.authors; changed = true; }
        if (base.pdfAnnotations && base.pdfAnnotations.length) {
          existing.pdfAnnotations = remapAnnotationAttachments(
            window.LitDedupe.merge([existing, base]).pdfAnnotations, attachmentMerge.aliases
          ).annotations;
          changed = true;
        } else {
          var remappedAnnotations = remapAnnotationAttachments(existing.pdfAnnotations, attachmentMerge.aliases);
          if (remappedAnnotations.changed) {
            existing.pdfAnnotations = remappedAnnotations.annotations;
            changed = true;
          }
        }
        // 归属并集：options.folderId（传统单文件夹导入）+ base 自带 folderIds
        //（拖入文件夹导入按目录逐条预盖，让整棵树一次 addPapers/一次 save 落库）
        var incomingFolders = folderId ? [folderId] : [];
        (base.folderIds || []).forEach(function (fid) {
          if (fid && incomingFolders.indexOf(fid) === -1) incomingFolders.push(fid);
        });
        incomingFolders.forEach(function (fid) {
          if ((existing.folderIds || []).indexOf(fid) === -1) { existing.folderIds.push(fid); changed = true; }
        });
        if (attachmentsChanged) {
          existing.attachments = mergedAttachments;
          changed = true;
        }
        Object.keys(attachmentMerge.aliases).forEach(function (removedId) {
          var canonicalId = attachmentMerge.aliases[removedId];
          if (removedId && canonicalId && removedId !== canonicalId) {
            removedAttachmentIndexes.push({ paperId: existing.id, attachmentId: removedId });
          }
        });
        if (changed) {
          window.LitModel.touch(existing);
          var norm = window.LitModel.normalizePaper(existing, uid);
          norm.id = existing.id;
          state.papers[state.papers.indexOf(existing)] = norm;
          existing = norm;
        }
        if (attachedNow) attached++;
        window.LitDedupe.indexPaper(index, existing); // 补登记新获得的指纹/DOI
        merged++;
        indexMap.push({ kind: 'merged', id: existing.id });
      } else {
        var p = newPaper(base);
        if (folderId && p.folderIds.indexOf(folderId) === -1) p.folderIds.push(folderId);
        state.papers.push(p);
        window.LitDedupe.indexPaper(index, p);
        addedIds.push(p.id);
        importedPdfs.push.apply(importedPdfs, pdfRenameTargets(p.id, p.attachments));
        added++;
        indexMap.push({ kind: 'added', id: p.id });
      }
      if (work) linked.set(work.id, indexMap[position].id);
    });
    added = Math.max(0, state.papers.length - initialCount);
    merged = Math.max(0, list.length - added);
    save();
    if (window.LitPdfSearch && LitPdfSearch.invalidate) {
      removedAttachmentIndexes.forEach(function (item) {
        LitPdfSearch.invalidate(item.paperId, item.attachmentId);
      });
    }
    return { added: added, merged: merged, attached: attached, matches: matches, addedIds: addedIds, indexMap: indexMap, importedPdfs: importedPdfs };
  }

  function getById(id) {
    for (var i = 0; i < state.papers.length; i++) {
      if (state.papers[i].id === id) return state.papers[i];
    }
    return null;
  }

  /* ---- 会话级撤销/重做（阶段四尾巴） ----
   * 快照对（before/after）入栈；Undo 恢复 before、Redo 恢复 after；创建型操作以 __absent
   * 标记支持「撤销创建 = 删除」。覆盖：字段编辑、标签、文件夹移动/排序、软删除与恢复、
   * 批注新建/删除/标签。不覆盖：彻底删除（purge）、外部文件覆盖（PDF 写回/重命名）、远端同步写入。 */
  var history = null;
  function initHistory() {
    if (!window.LitHistory) return;
    history = window.LitHistory.create({
      state: state, payload: workspacePayload, normalizeWorkspace: window.LitModel.normalizeWorkspace, limit: 100
    });
  }
  function makeSnapshot(ids) {
    return history.snapshot(ids);
  }
  function commitUndo(label, before, ids) {
    history.commit(label, before, ids);
    updateUndoUi();
  }
  function undoOnce() {
    var result = history && history.undo();
    if (!result) return;
    save(); renderAll();
    if (drawerId && getById(drawerId)) openDrawer(drawerId);
    updateUndoUi();
    toast(T('↩ 已撤销：') + result.label);
  }
  function redoOnce() {
    var result = history && history.redo();
    if (!result) return;
    save(); renderAll();
    if (drawerId && getById(drawerId)) openDrawer(drawerId);
    updateUndoUi();
    toast(T('↪ 已重做：') + result.label);
  }
  function updateUndoUi() {
    if (!history) return;
    var status = history.status();
    var undo = $('#btn-undo'), redo = $('#btn-redo');
    if (undo) {
      undo.disabled = !status.undoLabel;
      undo.title = status.undoLabel ? T('撤销：') + status.undoLabel + '（Ctrl+Z）' : T('撤销（Ctrl+Z）');
    }
    if (redo) {
      redo.disabled = !status.redoLabel;
      redo.title = status.redoLabel ? T('重做：') + status.redoLabel + '（Ctrl+Y）' : T('重做（Ctrl+Y）');
    }
  }
  // ---------- 筛选 & 排序 ----------
  var querySyntaxError = false;
  var plainSearchMatches = {};   // paperId → LitQuery.rankPlainText()，供相关度排序与命中说明
  var searchSortOverride = false; // 用户点表头后，当前查询尊重显式列排序
  /* 排序用 collator 实例复用：localeCompare 每次调用都重解析 locale，万级文献排序时差一个数量级 */
  var SORT_COLLATOR = null;

  /* ---- filteredPapers 记忆化 ----
   * 同一次交互里 renderTable / syncCheckAll / selectRangeTo / moveFocus / Ctrl+A 都会取
   * 当前列表，j/k 导航曾经每键全库过滤+排序一遍。签名口径：
   * - workspaceRevision：save() 内 prepareForSave 同步 +1（js/app/workspace-store.js），
   *   内容性修改一律先 save 再 render，revision 相同 = papers/folders/notes 内容未变；
   * - 视图态（filters/排序/文件夹/全文开关与命中/隐藏墓碑/导入预览行数）单独进签名。
   * 命中即返回同一数组实例（调用方都先 slice 再改，无原地修改）。
   * 注意 querySyntaxError / plainSearchMatches 是过滤的副作用，随缓存一并复用——
   * 签名不变时它们与列表本就同源一致。 */
  var filteredPapersCache = { sig: '', list: null };
  function workspaceRevision() {
    return workspaceStore ? workspaceStore.getRevision() : -1;
  }
  function filteredPapers() {
    var f = state.filters;
    var sig = [
      renderEpoch, workspaceRevision(), state.papers.length,
      JSON.stringify(f),
      state.activeFolderId, state.activeFolderIds.join(','),
      state.sort.key, state.sort.dir, searchSortOverride ? 1 : 0,
      state.ftEnabled ? 1 : 0, ftHitsVersion,
      Object.keys(state.hiddenPurged).length,
      folderImportPreviewPapers.length
    ].join('|');
    if (filteredPapersCache.sig === sig && filteredPapersCache.list) return filteredPapersCache.list;
    var out = computeFilteredPapers();
    filteredPapersCache = { sig: sig, list: out };
    return out;
  }

  function computeFilteredPapers() {
    var f = state.filters;
    var inTrash = state.activeFolderId === 'trash';
    var isRecent = state.activeFolderId === 'recent';
    var q = window.LitQuery ? window.LitQuery.normalizeForSearch(f.q) : f.q.toLowerCase();
    var plainSearch = !!(f.q && !state.ftEnabled && window.LitQuery && window.LitQuery.isPlainText(f.q) && window.LitQuery.rankPlainText);
    var queryContext = null;
    if (q && !state.ftEnabled && window.LitQuery) {
      var notesByPaper = {};
      (state.notes || []).forEach(function (note) {
        if (!note || note.deletedAt || !note.paperId) return;
        (notesByPaper[note.paperId] = notesByPaper[note.paperId] || []).push(note);
      });
      queryContext = { notes: state.notes, folders: state.folders, notesByPaper: notesByPaper };
    }
    plainSearchMatches = {};
    var parsed = null;
    querySyntaxError = false;
    if (f.q && !state.ftEnabled && window.LitQuery && !plainSearch) {
      parsed = window.LitQuery.parse(f.q, queryContext);
      if (parsed.error) { parsed = null; querySyntaxError = true; }
    }
    // 阶段四：多选文件夹的后代集合（一次计算）
    var multiFolderSets = {};
    state.activeFolderIds.forEach(function (fid) { multiFolderSets[fid] = folderDescendantSet(fid); });
    var out = state.papers.concat(folderImportPreviewPapers).filter(function (p) {
      if (state.hiddenPurged[p.id]) return false; // 彻底删除的永久墓碑：任何视图（含回收站）都不显示
      if (inTrash ? !p.deletedAt : p.deletedAt) return false; // 回收站视图只看墓碑，其余视图排除
      if (isRecent && !p.lastReadAt) return false;
      if (state.activeFolderId === 'unfiled' && (p.folderIds || []).length) return false;
      if (!inTrash && !isRecent && state.activeFolderId !== 'all' && state.activeFolderId !== 'unfiled' &&
          (p.folderIds || []).indexOf(state.activeFolderId) === -1) return false;
      // 阶段四：多文件夹联合（任一命中，含子文件夹）
      if (!inTrash && state.activeFolderIds.length) {
        var inAny = state.activeFolderIds.some(function (fid) {
          var set = multiFolderSets[fid];
          return (p.folderIds || []).some(function (id) { return set[id]; });
        });
        if (!inAny) return false;
      }
      if (f.status && p.status !== f.status) return false;
      if (f.tag && (p.tags || []).indexOf(f.tag) === -1) return false;
      if (f.year != null && p.year !== f.year) return false;
      if (f.pdfOnly && !(p.pdfPath || p.pdfFileName || p.pdfCloudName || p.zoteroAttachmentKey)) return false;
      if (f.bibkeys && f.bibkeys.length && f.bibkeys.indexOf(String(p.key || '').toLowerCase()) === -1) return false;
      if (q) {
        if (state.ftEnabled) {
          if (!state.ftHits[p.id]) return false;
        } else if (plainSearch) {
          var ranked = window.LitQuery.rankPlainText(p, f.q, queryContext);
          if (!ranked.matched) return false;
          plainSearchMatches[p.id] = ranked;
        } else if (parsed) {
          if (!parsed.matcher(p)) return false;
        } else {
          var hay = window.LitQuery ? window.LitQuery.normalizeForSearch(
            [p.key, p.title, (p.authors || []).join(' '), p.venue, p.abstract, p.notes, (p.tags || []).join(' ')].join(' '))
            : [p.key, p.title, (p.authors || []).join(' '), p.venue, p.abstract, p.notes, (p.tags || []).join(' ')].join(' ').toLowerCase();
          if (hay.indexOf(q) === -1) return false;
        }
      }
      return true;
    });
    var key = state.sort.key, dir = state.sort.dir;
    var STATUS_ORDER = { unread: 0, reading: 1 };
    var sortCollator = SORT_COLLATOR || (SORT_COLLATOR = new Intl.Collator());
    var compareCurrentSort = function (a, b) {
      var va, vb;
      if (key === 'firstAuthor') { va = (a.authors || [])[0] || ''; vb = (b.authors || [])[0] || ''; }
      else if (key === 'status') { va = STATUS_ORDER[a.status] || 0; vb = STATUS_ORDER[b.status] || 0; }
      else if (key === 'tags') { va = (a.tags || []).join(', '); vb = (b.tags || []).join(', '); }
      else if (key === 'journalRank') { va = journalRankQuality(a); vb = journalRankQuality(b); }
      else { va = a[key]; vb = b[key]; }
      if (va == null && vb == null) return 0;
      if (va == null) return 1;   // 空值恒沉底
      if (vb == null) return -1;
      if (typeof va === 'string') return sortCollator.compare(va, vb) * dir;
      return (va - vb) * dir;
    };
    if (!searchSortOverride && state.ftEnabled && q) {
      out.sort(function (a, b) {
        var score = ((state.ftHits[b.id] && state.ftHits[b.id].count) || 0) -
          ((state.ftHits[a.id] && state.ftHits[a.id].count) || 0);
        return score || compareCurrentSort(a, b);
      });
    } else if (!searchSortOverride && plainSearch) {
      out.sort(function (a, b) {
        var score = ((plainSearchMatches[b.id] && plainSearchMatches[b.id].score) || 0) -
          ((plainSearchMatches[a.id] && plainSearchMatches[a.id].score) || 0);
        return score || compareCurrentSort(a, b);
      });
    } else {
      out.sort(compareCurrentSort);
    }
    // 最近阅读视图：按最后阅读时间倒序
    if (isRecent) {
      out.sort(function (a, b) { return (b.lastReadAt || 0) - (a.lastReadAt || 0); });
    }
    return out;
  }

  /** 阶段四：文件夹后代 id 集合（含自身，递归子文件夹）；先一次建父→子索引再走子树，
   *  避免每次递归内部再全量扫 state.folders 的 O(文件夹²) 行为 */
  function folderDescendantSet(folderId) {
    var childrenOf = {};
    state.folders.forEach(function (f) {
      var pid = f.parentId || '';
      (childrenOf[pid] = childrenOf[pid] || []).push(f.id);
    });
    var set = {};
    var walk = function (id) {
      if (set[id]) return;
      set[id] = true;
      (childrenOf[id] || []).forEach(walk);
    };
    walk(folderId);
    return set;
  }

  function hasActiveFilters() {
    var f = state.filters;
    return !!(f.q || f.status || f.tag || f.year != null || f.pdfOnly || (f.bibkeys && f.bibkeys.length) || state.ftEnabled);
  }

  function clearFilters() {
    state.filters = { q: '', status: '', tag: '', year: null, pdfOnly: false, bibkeys: [] };
    state.tablePage = 0;
    $('#search').value = '';
    searchSortOverride = false;
    $all('#status-seg .seg-btn').forEach(function (x) { x.classList.toggle('active', !x.dataset.status); });
  }

  function togglePdfAttachmentSearch() {
    var enable = !state.filters.pdfOnly;
    clearFilters();
    resetActiveFolder();
    state.filters.pdfOnly = enable;
    renderAll();
    toast(enable ? T('仅显示有 PDF 附件的条目') : T('已取消 PDF 附件检索'));
  }

  var ftSearchToken = 0;
  var ftHitsVersion = 0;
  const { setFtHits, runFtSearch, toggleFullTextSearch, performFullTextSearch, openFullTextHit, openBibkeySearch,
    searchByBibkeys } = window.LitAppModules.librarySearch.create({
    T, desktop, state, $, debounce, toast, clearFilters, renderAll, resetActiveFolder, openEpubViewer,
    openPdfViewer, openPdfAt,
    get ftSearchToken() { return ftSearchToken; },
    set ftSearchToken(value) { ftSearchToken = value; },
    get ftHitsVersion() { return ftHitsVersion; },
    set ftHitsVersion(value) { ftHitsVersion = value; }
  });

  // ---------- 渲染 ----------
  function renderAll() {
    renderFolders();
    renderStats();
    renderChart();
    renderTagChips();
    renderTable();
    renderBulkBar();
    if (drawerId) renderFolderAssignments(getById(drawerId));
    $('#btn-clear-filters').hidden = !hasActiveFilters();
    refreshAgentChips(); // R19：焦点/文件夹变了，AI 面板上下文 chips 跟着刷
  }

  /* 侧栏计数单遍缓存：头部四项 + 每文件夹计数。
   * 签名 = 各集合长度 + 最大 updatedAt/lastReadAt + purge 键数：内容性修改一律经
   * touch/touchWorkspaceChanges 抬 updatedAt，阅读进度只动 lastReadAt，彻底删除改
   * hiddenPurged 键数——签名不变则计数必然不变，renderAll 因此从 O(文件夹×文献)
   * 的逐文件夹全量扫描降为一次 O(文献) 遍历且跨渲染复用。 */
  var sidebarCountsCache = { sig: '', data: null };
  function sidebarCounts() {
    var visiblePapers = state.papers.concat(folderImportPreviewPapers);
    var maxUp = 0, maxRead = 0;
    for (var i = 0; i < visiblePapers.length; i++) {
      var p = visiblePapers[i];
      if (p.updatedAt > maxUp) maxUp = p.updatedAt;
      if (p.lastReadAt > maxRead) maxRead = p.lastReadAt;
    }
    var maxNote = 0;
    for (var j = 0; j < state.notes.length; j++) { if (state.notes[j].updatedAt > maxNote) maxNote = state.notes[j].updatedAt; }
    var maxFolder = 0;
    for (var k = 0; k < state.folders.length; k++) { if (state.folders[k].updatedAt > maxFolder) maxFolder = state.folders[k].updatedAt; }
    var sig = [visiblePapers.length, maxUp, maxRead, state.notes.length, maxNote,
      state.folders.length, maxFolder, Object.keys(state.hiddenPurged).length].join('|');
    if (sidebarCountsCache.sig === sig && sidebarCountsCache.data) return sidebarCountsCache.data;
    var byFolder = {}, all = 0, unfiled = 0, recent = 0, trash = 0;
    visiblePapers.forEach(function (paper) {
      if (paper.deletedAt) { if (!state.hiddenPurged[paper.id]) trash++; return; }
      all++;
      var fids = paper.folderIds || [];
      if (!fids.length) unfiled++;
      if (paper.lastReadAt) recent++;
      for (var m = 0; m < fids.length; m++) byFolder[fids[m]] = (byFolder[fids[m]] || 0) + 1;
    });
    sidebarCountsCache = { sig: sig, data: { byFolder: byFolder, all: all, unfiled: unfiled, recent: recent, trash: trash } };
    return sidebarCountsCache.data;
  }

  function folderPaperCount(folderId) {
    return sidebarCounts().byFolder[folderId] || 0;
  }

  /* ---- 渲染分区缓存（渲染性能）：stats / 年份柱图 / 标签 chips / 文件夹树的签名 ----
   * 与 sidebarCounts 同一思路：revision 由 save() 同步递增（内容性修改一律先 save 再
   * render），renderEpoch 覆盖 load/replace 的整体换库，papers.length/hiddenPurged 键数
   * 兜住「先渲染后保存」的少数路径；签名不变则该分区的数据必然不变。
   * 柱图与 chips 直接跳过整块 DOM 重建（既有监听器随 DOM 保留，不丢失）；
   * stats 只缓存计算结果（DOM 文本写入本身便宜，每次照写防外部改动残留）。 */
  function papersSignature() {
    return [renderEpoch, workspaceRevision(), state.papers.length,
      Object.keys(state.hiddenPurged).length].join('|');
  }

  function compareFolders(a, b) {
    return window.LitFolderTree.compareFolders(a, b);
  }

  function folderTree(includeCollapsed) {
    // 纯逻辑（排序/折叠/防环修复）在 js/foldertree.js，单一权威避免两处漂移
    return window.LitFolderTree.buildVisibleRows(state.folders, includeCollapsed ? null : state.collapsedFolders);
  }

  function folderChildren(folderId) {
    return state.folders
      .filter(function (folder) { return folder.parentId === folderId; })
      .sort(compareFolders);
  }

  function isFolderDescendant(ancestorId, folderId) {
    var byId = {};
    state.folders.forEach(function (folder) { byId[folder.id] = folder; });
    var current = byId[folderId], guard = 0;
    while (current && guard++ < state.folders.length + 1) {
      if (current.id === ancestorId) return true;
      current = current.parentId ? byId[current.parentId] : null;
    }
    return false;
  }

  /** 撤销要恢复被拖项及新旧同级组的原始顺序。 */
  function folderMoveSnapshotIds(ids, targetId, mode) {
    var dragged = new Set(ids);
    var parents = new Set(state.folders.filter(f => dragged.has(f.id)).map(f => f.parentId || ''));
    var target = state.folders.find(f => f.id === targetId);
    parents.add(mode === 'inside' ? targetId : (target && target.parentId || ''));
    return state.folders.filter(f => dragged.has(f.id) || f.id === targetId || parents.has(f.parentId || '')).map(f => f.id);
  }

  var pendingFolderMoveSave = null;

  /** 先绘制新顺序，关闭窗口或失去绘制机会时也能落盘。 */
  function queueFolderMoveSave() {
    if (pendingFolderMoveSave) return;
    function flush() {
      if (pendingFolderMoveSave !== flush) return;
      pendingFolderMoveSave = null;
      save();
    }
    pendingFolderMoveSave = flush;
    requestAnimationFrame(function () { requestAnimationFrame(flush); });
    setTimeout(flush, 200);
  }

  /** 移动文件夹并立即显示最终父级与顺序。 */
  function moveDraggedFolders(ids, targetId, mode) {
    var undoIds = { folders: folderMoveSnapshotIds(ids, targetId, mode) };
    var before = makeSnapshot(undoIds);
    var result = window.LitFolderTree.applyMove(state.folders, ids, targetId, mode);
    if (!result.changed) return;
    var nested = mode === 'inside';
    commitUndo(nested || mode === 'rootEnd' ? T('移动文件夹') : T('调整文件夹顺序'), before, undoIds);
    if (nested && state.collapsedFolders[targetId]) {
      delete state.collapsedFolders[targetId];
      saveCollapsedFolders();
    }
    renderFolders(true);
    var moved = new Set(ids);
    $all('#folder-list .folder-item').forEach(function (row) {
      if (!moved.has(row.dataset.folder)) return;
      row.classList.add('drop-flash');
      setTimeout(function () { row.classList.remove('drop-flash'); }, 600);
    });
    var target = nested && state.folders.find(f => f.id === targetId);
    toast(ids.length > 1 ? T('✓ 已移动 ') + ids.length + T(' 个文件夹') :
      (target ? T('✓ 已移入「') + target.name + '」' : (mode === 'rootEnd' ? T('✓ 已移到根级') : T('✓ 已调整顺序'))));
    queueFolderMoveSave();
  }

  function toggleFolder(folderId) {
    if (state.collapsedFolders[folderId]) delete state.collapsedFolders[folderId];
    else state.collapsedFolders[folderId] = true;
    saveCollapsedFolders();
    renderFolders();
  }

  function folderPath(folder) {
    var byId = {}, parts = [], current = folder, guard = 0;
    state.folders.forEach(function (item) { byId[item.id] = item; });
    while (current && guard++ < state.folders.length + 1) {
      parts.unshift(current.name);
      current = current.parentId ? byId[current.parentId] : null;
    }
    return parts.join(' / ');
  }

  function selectFolder(folderId, options) {
    var multi = options && options.multi;
    var range = options && options.range;
    if (range) {
      // Shift 区间：锚点 = 最近一次普通/Ctrl 点击（不随区间点击移动），
      // 区间取自当前可见行顺序（折叠节点不展开）；保持多选联合筛选语义
      var anchor = state.folderSelAnchor || state.activeFolderId;
      var visibleIds = folderTree().map(function (entry) { return entry.folder.id; });
      var span = window.LitFolderTree.rangeIds(visibleIds, anchor, folderId);
      if (!span.length) span = [folderId];
      if (span.length) {
        var previous = state.activeFolderIds.length ? state.activeFolderIds : [state.activeFolderId];
        state.activeFolderIds = multi ? previous.concat(span).filter(function (id, index, ids) {
          return visibleIds.indexOf(id) !== -1 && ids.indexOf(id) === index;
        }) : span;
        state.activeFolderId = state.activeFolderIds[0];
      }
    } else if (multi) {
      // 阶段四：Ctrl+点击加入/移出多选集合（联合筛选，含子文件夹）
      if (!state.activeFolderIds.length && state.folders.some(function (f) { return f.id === state.activeFolderId; })) {
        state.activeFolderIds = [state.activeFolderId];
      }
      var idx = state.activeFolderIds.indexOf(folderId);
      if (idx === -1) state.activeFolderIds.push(folderId);
      else state.activeFolderIds.splice(idx, 1);
      state.activeFolderId = state.activeFolderIds.length ? state.activeFolderIds[0] : 'all';
      state.folderSelAnchor = folderId;
    } else {
      state.activeFolderId = folderId;
      state.activeFolderIds = [];
      state.folderSelAnchor = folderId;
    }
    if (state.folders.some(function (f) { return f.id === folderId; })) state.folderFocusId = folderId;
    state.focusId = null;
    // 阶段四：切换文件夹保留筛选条件（不再清搜索框）
    state.selected = {};
    state.selAnchor = null;
    state.tablePage = 0;
    journalRankClearFrozen();          // 切换视图即取消冻结（新列表按新排序渲染）
    renderAll();
    refreshFolderJournalRanks(folderId);
    reportCurrentFolder();            // 同步给浏览器扩展（右键保存落点）
  }

  function reportCurrentFolder() {
    if (!desktop || !desktop.bridgeSetCurrentFolder) return;
    var folderId = currentImportFolderId();
    desktop.bridgeSetCurrentFolder(folderId);
  }

  /** activeFolderId 的直接重置点统一走这里，保持扩展侧「当前文件夹」同步 */
  function resetActiveFolder() {
    state.activeFolderId = 'all';
    reportCurrentFolder();
  }

  /* 普通计数刷新保留树结构；拖动提交在延迟保存前直接对齐新顺序。 */
  var renderFoldersCache = { sig: '' };
  function folderTreeSignature() {
    var maxFolder = 0;
    for (var i = 0; i < state.folders.length; i++) {
      if (state.folders[i].updatedAt > maxFolder) maxFolder = state.folders[i].updatedAt;
    }
    return [renderEpoch, workspaceRevision(), state.folders.length, maxFolder,
      JSON.stringify(state.collapsedFolders),
      state.activeFolderId, state.activeFolderIds.join(','), state.folderFocusId || ''].join('|');
  }
  /** 建立可复用的树行与其按钮。 */
  function createFolderRow(id) {
    var row = document.createElement('div');
    row.className = 'folder-item';
    row.dataset.folder = id;
    row.draggable = true;
    row.tabIndex = -1;
    row.setAttribute('role', 'treeitem');
    row.innerHTML = '<button type="button" class="folder-toggle">›</button><button type="button" class="folder-select">' +
      '<span class="folder-item-main"><span class="folder-glyph" aria-hidden="true">' + svgUse('lb-i-folder') +
      '</span><span class="folder-item-label"></span></span><span class="library-count"></span></button>';
    row.querySelector('.folder-toggle').dataset.toggleFolder = id;
    row.querySelector('.folder-select').dataset.folder = id;
    return row;
  }

  /** 更新选中、焦点与文献计数。 */
  function updateFolderRowState(row, counts) {
    var id = row.dataset.folder, active = state.activeFolderId === id;
    var multi = state.activeFolderIds.indexOf(id) !== -1;
    row.classList.toggle('active', active);
    row.classList.toggle('multi-active', multi);
    row.classList.toggle('focused', state.folderFocusId === id);
    row.setAttribute('aria-selected', String(active || multi));
    var count = row.querySelector('.library-count'), value = String(counts.byFolder[id] || 0);
    if (count.textContent !== value) count.textContent = value;
  }

  /** 同步树层级、标题与展开按钮。 */
  function updateFolderRow(row, entry, counts) {
    var folder = entry.folder, collapsed = !!state.collapsedFolders[folder.id];
    var expanded = String(entry.hasChildren && !collapsed);
    row.setAttribute('aria-level', String(entry.depth + 1));
    row.setAttribute('aria-expanded', expanded);
    row.style.setProperty('--folder-depth', entry.depth);
    row.classList.toggle('nested', entry.depth > 0);
    row.classList.toggle('collapsed', collapsed);
    var toggle = row.querySelector('.folder-toggle');
    toggle.disabled = !entry.hasChildren;
    toggle.classList.toggle('empty', !entry.hasChildren);
    toggle.setAttribute('aria-expanded', expanded);
    toggle.setAttribute('aria-label', entry.hasChildren ? (collapsed ? T('展开') : T('收起')) + ' ' + folder.name : T('无子文件夹'));
    row.querySelector('.folder-select').title = folder.name;
    var label = row.querySelector('.folder-item-label');
    if (label.textContent !== folder.name) label.textContent = folder.name;
    updateFolderRowState(row, counts);
  }

  /** 按条目身份对齐树行，展开时只插入新出现的子行。 */
  function syncFolderRows(list, entries, counts) {
    var visible = new Set(entries.map(entry => entry.folder.id)), existing = new Map();
    Array.from(list.children).forEach(function (row) {
      if (visible.has(row.dataset.folder)) existing.set(row.dataset.folder, row);
      else row.remove();
    });
    var cursor = list.firstElementChild;
    entries.forEach(function (entry) {
      var row = existing.get(entry.folder.id) || createFolderRow(entry.folder.id);
      updateFolderRow(row, entry, counts);
      if (row !== cursor) list.insertBefore(row, cursor);
      cursor = row.nextElementSibling;
    });
  }

  /** 同步侧栏计数和文件夹树，保持焦点与拖动源。 */
  function renderFolders(forceStructure) {
    var counts = sidebarCounts();
    $('#library-count-all').textContent = counts.all;
    $('#library-count-unfiled').textContent = counts.unfiled;
    $('#library-count-recent').textContent = counts.recent;
    $('#library-count-trash').textContent = counts.trash;
    $all('#library-nav [data-folder]').forEach(function (item) {
      item.classList.toggle('active', item.dataset.folder === state.activeFolderId);
    });
    var list = $('#folder-list'), sig = folderTreeSignature();
    $('#folder-empty').hidden = state.folders.length > 0;
    if (!forceStructure && renderFoldersCache.sig === sig && list.children.length) {
      Array.from(list.children).forEach(row => updateFolderRowState(row, counts));
      return;
    }
    var hadFocus = list.contains(document.activeElement);
    syncFolderRows(list, folderTree(), counts);
    renderFoldersCache.sig = sig;
    if (hadFocus && !list.classList.contains('folder-reordering')) {
      (list.querySelector('.folder-item.focused') || list).focus({ preventScroll: true });
    }
  }

  /** 与 Zotero 一致：删除整个集合子树，文献、附件及笔记保留。 */
  function deleteFolder(folderId) {
    return deleteFolders([folderId]);
  }

  function deleteFolders(folderIds) {
    var selected = state.folders.filter(function (folder) { return folderIds.indexOf(folder.id) !== -1; });
    if (!selected.length) return;
    var targetSet = window.LitFolderTree.collectSubtreeIds(state.folders, selected.map(function (f) { return f.id; }));
    var targets = state.folders.filter(function (folder) { return targetSet[folder.id]; });
    var names = selected.map(function (f) { return '「' + f.name + '」'; }).join('、');
    var childTotal = targets.length - selected.length;
    return dlgConfirm(T('删除 ') + targets.length + T(' 个文件夹'),
      T('删除文件夹 ') + names + T('？文献本身不会被删除。') +
        (childTotal ? T('共 ') + childTotal + T(' 个子文件夹将一并删除。') : ''),
      T('删除'), true).then(function (ok) {
      if (!ok) return;
      var affectedPaperIds = state.papers
        .filter(function (p) { return (p.folderIds || []).some(function (fid) { return targetSet[fid]; }); })
        .map(function (p) { return p.id; });
      var undoIds = targets.map(function (folder) { return folder.id; });
      var undoBefore = makeSnapshot({ folders: undoIds, papers: affectedPaperIds });
      var deletedAt = Date.now();
      state.folders = state.folders.filter(function (folder) { return !targetSet[folder.id]; });
      state.folderTombstones = state.folderTombstones.filter(function (folder) { return !targetSet[folder.id]; });
      targets.forEach(function (folder) {
        state.folderTombstones.push(Object.assign({}, folder, { deletedAt: deletedAt }));
      });
      state.papers.forEach(function (paper) {
        paper.folderIds = (paper.folderIds || []).filter(function (fid) { return !targetSet[fid]; });
      });
      commitUndo(T('删除文件夹'), undoBefore, { folders: undoIds, papers: affectedPaperIds });
      if (targetSet[state.activeFolderId]) resetActiveFolder();
      state.activeFolderIds = state.activeFolderIds.filter(function (fid) { return !targetSet[fid]; });
      if (state.folderSelAnchor && targetSet[state.folderSelAnchor]) state.folderSelAnchor = null;
      if (state.folderFocusId && targetSet[state.folderFocusId]) state.folderFocusId = null;
      renderAll();
      return save().then(function (saved) {
        if (saved) toast(T('已删除 ') + targets.length + T(' 个文件夹'));
      });
    });
  }

  function renameFolder(folderId) {
    var folder = state.folders.find(function (item) { return item.id === folderId; });
    if (!folder) return;
    dlgPrompt(T('重命名文件夹'), T('为“') + folder.name + T('”输入新名称：'), T('文件夹名称'), folder.name).then(function (name) {
      if (name == null) return;
      name = name.trim().slice(0, 80);
      if (!name) { toast(T('文件夹名称不能为空')); return; }
      if (name === folder.name) return;
      var parentId = folder.parentId || '';
      if (state.folders.some(function (f) {
        return f.id !== folderId && (f.parentId || '') === parentId && f.name.toLowerCase() === name.toLowerCase();
      })) {
        toast(T('该位置已存在同名文件夹')); return;
      }
      folder.name = name;
      window.LitModel.touch(folder);
      save(); renderAll();
      toast(T('✓ 已重命名为“') + name + '”');
    });
  }

  /** 文件夹下的文献（含所有子文件夹，去重、排除已删除） */
  function folderPapers(folderId) {
    var ids = {};
    state.folders.forEach(function (folder) {
      if (isFolderDescendant(folderId, folder.id)) ids[folder.id] = true;
    });
    var seen = {};
    return state.papers.filter(function (p) {
      if (p.deletedAt || seen[p.id]) return false;
      var hit = (p.folderIds || []).some(function (fid) { return !!ids[fid]; });
      if (hit) seen[p.id] = true;
      return hit;
    });
  }

  /** 内置视图（全部文献/未分类/最近阅读/回收站）的文献集合，口径与 filteredPapers 的
   *  视图分支一致：彻底删除的永久墓碑在任何视图（含回收站）都不出现。 */
  function libraryViewPapers(folderId) {
    return state.papers.filter(function (p) {
      if (state.hiddenPurged[p.id]) return false;
      if (folderId === 'trash') return !!p.deletedAt;
      if (p.deletedAt) return false;
      if (folderId === 'all') return true;
      if (folderId === 'unfiled') return !(p.folderIds || []).length;
      if (folderId === 'recent') return !!p.lastReadAt;
      return false;
    });
  }

  function libraryViewLabel(folderId) {
    if (folderId === 'all') return T('全部文献');
    if (folderId === 'unfiled') return T('未分类');
    if (folderId === 'recent') return T('最近阅读');
    return T('回收站');
  }

  /** 导出任意文献集合为 BibTeX；emptyMsg 由调用方给出更贴合语境的「没有文献」提示 */
  function exportPapersBib(papers, baseName, emptyMsg) {
    if (!papers.length) { toast(emptyMsg || T('没有可导出的文献')); return; }
    var base = (window.LitRename && window.LitRename.sanitize(baseName, 80)) || 'library';
    var out = papers.map(window.LitBib.paperToBibtex).join('\n\n');
    download(base + '.bib', out);
  }

  function exportFolderBib(folder) {
    exportPapersBib(folderPapers(folder.id), folder.name, T('该文件夹（含子文件夹）下没有文献'));
  }

  function buildFolderCtxItems(folder) {
    return [
      { header: folderPath(folder) },
      'sep',
      { label: T('新建文件夹'), icon: 'lb-i-folder-new', fn: function () { openFolderCreator(''); } },
      { label: T('新建子文件夹'), icon: 'lb-i-folder-new', fn: function () { openFolderCreator(folder.id); } },
      { label: T('在此导入文件夹…'), icon: 'lb-i-folder-import', fn: function () { chooseFolderImport(folder.id); } },
      'sep',
      { label: T('导出 PDF…'), icon: 'lb-i-tray-up', fn: function () { exportPdfs(folderPapers(folder.id)); } },
      { label: T('导出 BibTeX'), icon: 'lb-i-doc', fn: function () { exportFolderBib(folder); } },
      { label: T('构建引文网络'), icon: 'lb-i-layers', fn: function () { buildFolderGraph(folder); } },
      'sep',
      { label: T('重命名…'), icon: 'lb-i-pencil', fn: function () { renameFolder(folder.id); } },
      { label: T('删除文件夹'), icon: 'lb-i-trash', danger: true, fn: function () { deleteFolder(folder.id); } }
    ];
  }

  /** 右键多选集合时的批量菜单：删除对整组生效（Zotero 式） */
  function buildFolderCtxItemsMulti(folderIds) {
    var count = folderIds.length;
    return [
      { header: count + T(' 个文件夹') },
      'sep',
      { label: T('新建文件夹'), icon: 'lb-i-folder-new', fn: function () { openFolderCreator(''); } },
      { label: T('新建子文件夹'), icon: 'lb-i-folder-new', fn: function () { openFolderCreator(folderIds[0]); } },
      'sep',
      { label: T('删除 ') + count + T(' 个文件夹'), icon: 'lb-i-trash', danger: true,
        fn: function () { deleteFolders(folderIds); } }
    ];
  }

  /** 回收站「恢复全部」：清空墓碑标记，条目回到原文件夹 */
  function restoreAllTrash() {
    var ids = libraryViewPapers('trash').map(function (p) { return p.id; });
    if (!ids.length) { toast(T('回收站已经是空的')); return; }
    var n = restorePapers(ids);
    state.selected = {};
    renderAll();
    toast(T('✓ 已恢复 ') + n + T(' 篇'));
  }

  /** 清空回收站：站内全部条目彻底删除（永久墓碑，不可恢复） */
  function emptyTrash() {
    var ids = libraryViewPapers('trash').map(function (p) { return p.id; });
    if (!ids.length) { toast(T('回收站已经是空的')); return; }
    dlgConfirm(T('清空回收站'),
      T('彻底删除回收站中的 ') + ids.length + T(' 篇文献？此操作不可恢复！'),
      T('清空回收站'), true).then(function (ok) {
      if (!ok) return;
      var n = purgePapers(ids);
      toast(T('✓ 已清空回收站，彻底删除 ') + n + T(' 篇'));
    });
  }

  /** 内置视图右键菜单：集合级操作与文件夹菜单对齐；回收站换成恢复/清空 */
  function buildLibraryCtxItems(folderId) {
    var label = libraryViewLabel(folderId);
    var items = [{ header: label }, 'sep'];
    if (folderId === 'trash') {
      items.push({ label: T('恢复全部'), icon: 'lb-i-undo', fn: restoreAllTrash });
      items.push('sep');
      items.push({ label: T('清空回收站'), icon: 'lb-i-trash', danger: true, fn: emptyTrash });
      return items;
    }
    var papers = libraryViewPapers(folderId);
    items.push({ label: T('导出 PDF…'), icon: 'lb-i-tray-up', fn: function () { exportPdfs(papers); } });
    items.push({ label: T('导出 BibTeX'), icon: 'lb-i-doc', fn: function () { exportPapersBib(papers, label); } });
    items.push({ label: T('构建引文网络'), icon: 'lb-i-layers', fn: function () { openGraphForPapers(papers.slice(0, 200)); } });
    items.push('sep');
    items.push({ label: T('新建文件夹'), icon: 'lb-i-folder-new', fn: function () { openFolderCreator(''); } });
    items.push({ label: T('导入文件夹…'), icon: 'lb-i-folder-import', fn: function () { chooseFolderImport(''); } });
    return items;
  }

  var drawerFolderFilter = '';

  function folderAssignmentRow(paper, entry) {
    var folder = entry.folder;
    var row = document.createElement('label');
    row.className = 'detail-folder-option';
    row.style.setProperty('--depth', Math.min(entry.depth, 8));
    row.title = folderPath(folder);
    var input = document.createElement('input');
    input.type = 'checkbox';
    input.dataset.assignFolder = folder.id;
    input.checked = (paper.folderIds || []).indexOf(folder.id) !== -1;
    var glyph = document.createElement('span');
    glyph.className = 'detail-folder-glyph';
    glyph.innerHTML = svgUse(entry.depth ? 'lb-i-doc' : 'lb-i-folder');
    var name = document.createElement('span');
    name.className = 'folder-name';
    name.textContent = folder.name;
    var count = document.createElement('span');
    count.className = 'folder-count';
    count.textContent = folderPaperCount(folder.id);
    row.appendChild(input);
    row.appendChild(glyph);
    row.appendChild(name);
    row.appendChild(count);
    return row;
  }

  function renderFolderList(list, paper, query) {
    list.innerHTML = '';
    var q = String(query || '').trim().toLowerCase();
    var entries = folderTree(true);
    if (!q) {
      entries.forEach(function (entry) { list.appendChild(folderAssignmentRow(paper, entry)); });
      return;
    }
    // 命中项连同祖先链一起保留，保证层级上下文可见
    var matched = {};
    entries.forEach(function (entry) {
      var folder = entry.folder;
      if (folder.name.toLowerCase().indexOf(q) === -1 && folderPath(folder).toLowerCase().indexOf(q) === -1) return;
      var current = folder, guard = 0;
      while (current && guard++ < state.folders.length + 1) {
        matched[current.id] = true;
        current = current.parentId ? state.folders.find(function (f) { return f.id === current.parentId; }) : null;
      }
    });
    entries.forEach(function (entry) {
      if (!matched[entry.folder.id]) return;
      var row = folderAssignmentRow(paper, entry);
      if (entry.folder.name.toLowerCase().indexOf(q) === -1) row.classList.add('folder-filter-context');
      list.appendChild(row);
    });
  }

  function renderFolderAssignments(paper) {
    var wrap = $('#d-folders');
    wrap.innerHTML = '';
    if (!paper) return;
    var actionsHtml = T('<div class="detail-folder-actions"><button type="button" class="btn btn-ghost" id="d-folder-new">＋ 新建文件夹</button></div>');
    if (!state.folders.length) {
      wrap.innerHTML = T('<div class="detail-folder-empty">左侧新建文件夹后，可在这里分类。</div>') + actionsHtml;
      return;
    }
    // 已加入的文件夹（chips，点击 × 即移出）
    var chips = document.createElement('div');
    chips.className = 'detail-folder-chips';
    var assigned = (paper.folderIds || []).map(function (fid) {
      return state.folders.find(function (f) { return f.id === fid; });
    }).filter(Boolean);
    if (!assigned.length) {
      var hint = document.createElement('span');
      hint.className = 'detail-folder-chips-empty';
      hint.textContent = T('未加入任何文件夹');
      chips.appendChild(hint);
    }
    assigned.forEach(function (folder) {
      var chip = document.createElement('span');
      chip.className = 'detail-folder-chip';
      chip.title = folderPath(folder);
      var name = document.createElement('span');
      name.textContent = folder.name;
      var remove = document.createElement('button');
      remove.type = 'button';
      remove.className = 'detail-folder-chip-x';
      remove.dataset.unassignFolder = folder.id;
      remove.title = T('移出文件夹');
      remove.textContent = '×';
      chip.appendChild(name);
      chip.appendChild(remove);
      chips.appendChild(chip);
    });
    wrap.appendChild(chips);
    // 筛选框
    var search = document.createElement('input');
    search.type = 'search';
    search.className = 'detail-folder-filter';
    search.id = 'd-folder-filter';
    search.placeholder = T('筛选 ') + state.folders.length + T(' 个文件夹…');
    search.value = drawerFolderFilter;
    wrap.appendChild(search);
    // 层级列表
    var list = document.createElement('div');
    list.className = 'detail-folder-list';
    list.id = 'd-folder-list';
    wrap.appendChild(list);
    renderFolderList(list, paper, drawerFolderFilter);
    // 底部操作
    wrap.insertAdjacentHTML('beforeend', actionsHtml);
  }

  // ---------- 标签管理 ----------
  var TAG_PALETTE = ['#ffd400', '#5fbf77', '#5aa9ff', '#ff6b6b', '#b28dff', '#ff9f43', '#26c6da', '#8d99ae'];

  /* 标签频次按文献集合签名缓存：renderAll 高频路径与标签管理弹窗共用同一份统计 */
  var tagFrequencyCache = { sig: '', freq: null };
  function tagFrequency() {
    var sig = papersSignature();
    if (tagFrequencyCache.sig === sig && tagFrequencyCache.freq) return tagFrequencyCache.freq;
    var freq = {};
    state.papers.forEach(function (p) {
      if (p.deletedAt) return;
      (p.tags || []).forEach(function (tag) { freq[tag] = (freq[tag] || 0) + 1; });
    });
    tagFrequencyCache = { sig: sig, freq: freq };
    return freq;
  }

  function setTagColor(tag, color) {
    var normalized = String(color || '').toLowerCase();
    var record = state.tagColorRecords.find(function (item) { return item.tag === tag; });
    if (normalized) {
      state.tagColors[tag] = normalized;
      if (record) {
        record.color = normalized;
        record.deletedAt = null;
      } else {
        state.tagColorRecords.push({ tag: tag, color: normalized, deletedAt: null });
      }
      return;
    }
    var previous = state.tagColors[tag] || (record && record.color) || '';
    delete state.tagColors[tag];
    if (!previous) return;
    if (record) {
      record.deletedAt = Date.now();
    } else {
      state.tagColorRecords.push({ tag: tag, color: previous, deletedAt: Date.now() });
    }
  }

  function renderTagManageList() {
    var freq = tagFrequency();
    var list = $('#tag-manage-list');
    list.innerHTML = '';
    var tags = Object.keys(freq).sort(function (a, b) { return a.localeCompare(b); });
    if (!tags.length) {
      list.innerHTML = T('<div class="dedupe-empty">还没有标签</div>');
      $('#tags-merge-selected').hidden = true;
      return;
    }
    $('#tags-merge-selected').hidden = tags.length < 2;
    // 轻量层级：foo/bar 归到 foo 下并缩进展示
    var topLevel = {};
    tags.forEach(function (tag) {
      var prefix = tag.indexOf('/') !== -1 ? tag.split('/')[0] : '';
      if (prefix) (topLevel[prefix] = topLevel[prefix] || []).push(tag);
    });
    var displayed = {};
    function tagRow(tag, depth) {
      displayed[tag] = true;
      var row = document.createElement('div');
      row.className = 'tag-manage-row' + (depth ? ' nested' : '');
      var color = state.tagColors[tag] || '';
      row.innerHTML =
        '<input type="checkbox" data-tag-select="' + esc(tag) + '">' +
        '<button type="button" class="tag-color-dot" data-tag-color="' + esc(tag) + T('" title="更换颜色"') +
          (color ? ' style="background:' + esc(color) + '"' : '') + '></button>' +
        '<span class="tag-manage-name">' + esc(tag) + '</span>' +
        '<span class="tag-manage-count">' + freq[tag] + '</span>' +
        '<button type="button" class="attachment-action" data-tag-rename="' + esc(tag) + T('">重命名</button>') +
        '<button type="button" class="attachment-action danger" data-tag-delete="' + esc(tag) + T('">删除</button>');
      list.appendChild(row);
    }
    tags.forEach(function (tag) {
      if (displayed[tag]) return;
      if (tag.indexOf('/') !== -1) return; // 子标签随父级展示
      tagRow(tag, 0);
      (topLevel[tag] || []).forEach(function (child) { tagRow(child, 1); });
    });
    tags.forEach(function (tag) {  // 父级本身未被使用的孤儿子标签
      if (!displayed[tag]) tagRow(tag, tag.indexOf('/') !== -1 ? 1 : 0);
    });
  }

  function renameTagEverywhere(oldName, newName) {
    var target = String(newName || '').trim();
    if (!target || target === oldName) return 0;
    var changed = 0;
    state.papers.forEach(function (p) {
      var tags = p.tags || [];
      if (tags.indexOf(oldName) === -1) return;
      var set = {};
      p.tags = tags.map(function (t) { return t === oldName ? target : t; })
        .filter(function (t) { if (set[t]) return false; set[t] = true; return true; });
      changed++;
    });
    if (state.tagColors[oldName]) {
      var color = state.tagColors[oldName];
      setTagColor(target, color);
      setTagColor(oldName, '');
    }
    if (state.filters.tag === oldName) state.filters.tag = target;
    return changed;
  }

  function deleteTagEverywhere(name) {
    var changed = 0;
    state.papers.forEach(function (p) {
      var tags = p.tags || [];
      if (tags.indexOf(name) === -1) return;
      p.tags = tags.filter(function (t) { return t !== name; });
      changed++;
    });
    setTagColor(name, '');
    if (state.filters.tag === name) state.filters.tag = '';
    return changed;
  }

  // ---------- 附件（多附件） ----------
  function attachmentUid() { return 'at' + Math.random().toString(36).slice(2, 10) + Date.now().toString(36); }
  function primaryAttachment(paper) {
    var atts = paper && paper.attachments || [];
    for (var i = 0; i < atts.length; i++) if (atts[i].kind === 'pdf') return atts[i];
    return null;
  }

  function renderAttachments(paper) {
    var wrap = $('#d-attachments');
    if (!wrap) return;
    wrap.innerHTML = '';
    var atts = paper.attachments || [];
    if (!atts.length) {
      wrap.innerHTML = T('<div class="attachment-empty">暂无附件，可用右上角「PDF」按钮联网获取开放获取全文。</div>');
    }
    var primary = primaryAttachment(paper);
    atts.forEach(function (att) {
      var row = document.createElement('div');
      row.className = 'attachment-row';
      var icon = att.kind === 'pdf' ? svgUse('lb-i-doc') : (att.kind === 'supp' ? svgUse('lb-i-paperclip') : svgUse('lb-i-package'));
      var badge = !att.path
        ? (att.cloudName ? T('<span class="attachment-badge cloud">云端</span>') : T('<span class="attachment-badge missing">缺文件</span>'))
        : '';
      row.innerHTML = '<span class="attachment-icon" aria-hidden="true">' + icon + '</span>' +
        '<span class="attachment-name" title="' + esc(att.path || att.fileName || '') + '">' +
          esc(att.fileName || att.path || T('(未命名)')) + '</span>' +
        (primary === att ? T('<span class="attachment-badge primary">主 PDF</span>') : '') + badge;
      var actions = document.createElement('span');
      actions.className = 'attachment-actions';
      if (att.path && desktop) {
        actions.insertAdjacentHTML('beforeend',
          '<button type="button" class="attachment-action" data-att-action="open" data-att-id="' + att.id + T('">打开</button>') +
          '<button type="button" class="attachment-action" data-att-action="reveal" data-att-id="' + att.id + T('" title="在文件管理器中定位该文件">定位</button>'));
      }
      if (att.kind === 'pdf' && primary !== att) {
        actions.insertAdjacentHTML('beforeend',
          '<button type="button" class="attachment-action" data-att-action="primary" data-att-id="' + att.id + T('">设为主 PDF</button>'));
      }
      actions.insertAdjacentHTML('beforeend',
        '<button type="button" class="attachment-action danger" data-att-action="remove" data-att-id="' + att.id + T('" title="仅从库中移除记录，不删除本机文件">移除</button>'));
      row.appendChild(actions);
      wrap.appendChild(row);
    });
    var footer = document.createElement('div');
    footer.className = 'attachment-footer';
    if (desktop) {
      footer.insertAdjacentHTML('beforeend',
        '<button type="button" class="btn btn-ghost" data-att-action="add">' + svgUse('lb-i-plus') + T('添加附件</button>'));
      if (primary && primary.path) {
        footer.insertAdjacentHTML('beforeend',
          '<button type="button" class="btn btn-ghost" data-att-action="rename" data-att-id="' + primary.id + T('" title="按设置中的命名模板重命名主 PDF 文件">') + svgUse('lb-i-pencil') + T('按模板重命名</button>'));
      }
    }
    wrap.appendChild(footer);
  }

  // 统一附件打开入口（抽屉附件行 / 实体命中视图共用；右键菜单走 legacy pdfPath 不在此列）
  function openAttachment(paper, att) {
    if (!att) return;
    if (att.kind === 'pdf') { openPdfViewer(paper, att.id); return; }
    if (att.kind === 'epub') { openEpubViewer(paper, att.id); return; }
    if (att.kind === 'snapshot') {
      if (att.path) openSnapshotViewer(att.path, paper ? paper.title : '');
      else if (att.cloudName) toast(T('网页快照保存在云端，尚未下载到本机'));
      else toast(T('网页快照文件缺失'));
      return;
    }
    if (desktop && att.path) {
      desktop.openPath(att.path).then(function (err) { if (err) toast(T('⚠ 无法打开：') + err); });
    } else if (att.cloudName) {
      toast(T('此附件保存在云端，尚未下载到本机'));
    } else {
      toast(T('附件文件缺失'));
    }
  }

  var epubTabs = [];   // [{ key, paper, attachment, cfi, fontSize, theme }]
  const { epubState, keepEpubProgress, showEpubProgress, epubAttachment, persistEpubReadPos, stashEpubTab,
    epubOnRelocated, epubOnSelected, hideEpubSelPopover, renderEpubToc, applyEpubPrefs } = window.LitAppModules.epubPosition.create({
    T, desktop, $, $all, debounce,
    get epubTabs() { return epubTabs; },
    get epubTtsState() { return epubTtsState; },
    get epubTtsCollect() { return epubTtsCollect; },
    get epubTtsSpeakNext() { return epubTtsSpeakNext; },
    get epubTtsStop() { return epubTtsStop; },
    get refreshAgentChips() { return refreshAgentChips; }
  });

  function activateEpubTab(tab, cfiOverride, query) {
    ++pdfOpenRequest;
    pausePdfReadingTimer();
    // 收起 PDF overlay（若可见）
    if (!$('#pdf-overlay').hidden) {
      saveReadPos.flush();
      stashPdfTab();
      $('#pdf-overlay').hidden = true;
    }
    epubTtsStop();
    hideEpubSelPopover();
    var token = ++epubState.token;
    resetEpubSearch(query);
    setPdfPageLocked(true);
    $('#epub-overlay').hidden = false;
    if (epubState.api) { epubState.api.destroy(); epubState.api = null; }
    epubState.paper = tab.paper;
    epubState.attachment = tab.attachment;
    epubState.attachmentId = tab.attachment.id;
    epubState.cfi = '';
    epubState.tocItems = [];
    $('#epub-title').textContent = (tab.paper.title || tab.attachment.fileName || 'EPUB') +
      (tab.attachment.fileName ? ' · ' + tab.attachment.fileName : '');
    $('#epub-location').textContent = '';
    $('#epub-view').innerHTML = T('<div class="pdf-loading">正在打开 EPUB…</div>');
    keepEpubProgress();
    recordPaperRead(tab.paper);
    syncReadingDrawer(tab.paper);
    refreshAgentChips(); // R19：切标签 = 换了正在读的文献
    var target = cfiOverride != null ? cfiOverride : tab.cfi || undefined;
    var readBytes = desktop && (desktop.readFileBytes || desktop.readBytes);
    if (!readBytes) { toast(T('EPUB 阅读需要桌面版')); return; }
    readBytes.call(desktop, tab.attachment.path).then(function (bytes) {
      if (token !== epubState.token) return;
      var api = window.LitEpub.openEpub(bytes, {
        container: $('#epub-view'),
        onFind: focusEpubSearch,
        onRelocated: epubOnRelocated,
        onSelected: epubOnSelected
      });
      epubState.api = api;
      epubState.fontSize = tab.fontSize || 16;
      epubState.theme = tab.theme || 'light';
      applyEpubPrefs();
      return api.display(target).then(function () {
        // 后台生成精确位置表（spine ≤80 章才启用），完成后刷新进度显示
        api.enableLocations().then(function (ready) {
          if (ready && token === epubState.token) showEpubProgress();
        });
        return api.toc();
      }).then(function (items) {
        if (token !== epubState.token) return;
        renderEpubToc(items);
        if ($('#epub-search').value) performEpubSearch(null, Number.isInteger(target) ? target : 0);
        attachAllEpubRenditionAnnotations();
        renderEpubAnnotations();
        renderEpubNoteEditor();
      });
    }).catch(function (err) {
      if (token !== epubState.token) return;
      var info = window.LitEpub.classifyError(err);
      toast(T('⚠ EPUB 打开失败：') + info.message, 5000);
      $('#epub-view').innerHTML = T('<div class="pdf-loading">打开失败：') + (info.message || '') + '</div>';
    });
    renderPdfTabs();
  }

  function switchEpubTab(key, cfiOverride) {
    if (!$('#epub-overlay').hidden && epubState.paper && epubState.paper.id + ':' + epubState.attachmentId === key && !cfiOverride) return;
    stashEpubTab();
    persistEpubReadPos.flush();
    var tab = epubTabs.find(function (t) { return t.key === key; });
    if (tab) activateEpubTab(tab, cfiOverride);
  }

  function hideEpubOverlay() {
    ++epubState.token;
    resetEpubSearch('');
    epubTtsStop();
    hideEpubSelPopover();
    if (epubState.api) { epubState.api.destroy(); epubState.api = null; }
    $('#epub-view').innerHTML = '';
    $('#epub-toc').innerHTML = '';
    setPdfPageLocked(false);
    $('#epub-overlay').hidden = true;
    epubState.paper = null;
    epubState.attachment = null;
    epubState.attachmentId = '';
    epubTabs = [];
    renderPdfTabs();
    refreshAgentChips(); // R19：阅读层关了，上下文回落列表焦点
  }

  function closeEpubTab(key) {
    var idx = -1;
    for (var i = 0; i < epubTabs.length; i++) if (epubTabs[i].key === key) { idx = i; break; }
    if (idx === -1) return;
    var wasActive = epubState.paper && epubTabs[idx].key === (epubState.paper.id + ':' + epubState.attachmentId);
    if (wasActive) persistEpubReadPos.flush();
    epubTabs.splice(idx, 1);
    if (!epubTabs.length) { hideEpubOverlay(); return; }
    if (wasActive) activateEpubTab(epubTabs[Math.max(0, idx - 1)]);
    else renderPdfTabs();
  }

  function closeEpubViewer() {
    if ($('#epub-overlay').hidden) return;
    if (!epubState.paper) { hideEpubOverlay(); return; }
    closeEpubTab(epubState.paper.id + ':' + epubState.attachmentId);
  }

  function openEpubViewer(paper, attachmentId, cfi, query) {
    organizePaperAttachments(paper && paper.id);
    if (!window.LitEpub) { toast(T('EPUB 组件未加载')); return; }
    var attachment = epubAttachment(paper, attachmentId);
    if (!desktop || !attachment || !attachment.path) { toast(T('没有可阅读的本地 EPUB 附件')); return; }
    var tabKey = paper.id + ':' + attachment.id;
    if (!$('#epub-overlay').hidden && epubState.paper && epubState.paper.id + ':' + epubState.attachmentId === tabKey && cfi == null && !query) return;
    if (!$('#epub-overlay').hidden) { stashEpubTab(); persistEpubReadPos.flush(); }
    var tab = epubTabs.find(function (t) { return t.key === tabKey; });
    if (tab) { if (cfi != null) tab.cfi = cfi; activateEpubTab(tab, cfi, query); return; }
    if (epubTabs.length >= 8) { toast(T('最多同时打开 8 个阅读标签')); return; }
    tab = { key: tabKey, paper: paper, attachment: attachment, cfi: cfi || '' };
    epubTabs.push(tab);
    var openToken = ++epubState.token;
    if (desktop.getSetting) {
      desktop.getSetting('readpos:epub:' + paper.id + ':' + attachment.id).then(function (pos) {
        var decoded = window.LitEpub.decodeReadPos(pos);
        if (decoded && epubTabs.indexOf(tab) !== -1) {
          tab.cfi = cfi != null ? cfi : decoded.cfi;
          tab.fontSize = decoded.fontSize;
          tab.theme = decoded.theme;
        }
        if (openToken === epubState.token && epubTabs.includes(tab)) activateEpubTab(tab, cfi, query);
      }).catch(function () { if (openToken === epubState.token && epubTabs.includes(tab)) activateEpubTab(tab, cfi, query); });
    } else {
      activateEpubTab(tab, cfi, query);
    }
  }

  const { epubTtsState, epubTtsCollect, epubTtsSpeakNext, epubTtsStop, epubTtsToggle,
    attachEpubRenditionAnnotation, attachAllEpubRenditionAnnotations, detachEpubRenditionAnnotation,
    createEpubAnnotation, renderEpubAnnotations, focusEpubAnnotation } = window.LitAppModules.epubAnnotations.create({
    T, $, toast, save, makeSnapshot, commitUndo, epubState, hideEpubSelPopover, renderEpubNoteStale,
    annotationUid,
    get annotationsForAttachment() { return annotationsForAttachment; }
  });

  /* ---- 阅读器侧栏笔记：PDF / EPUB 共用 js/app/note-panel.js ---- */
  var epubNotePanel = null;
  var pdfNotePanel = null;
  var saveEpubAnnotationComment = debounce(function () { save(); }, 600);

  function currentEpubNote() {
    return epubNotePanel ? epubNotePanel.current() : null;
  }

  function renderEpubNoteEditor() {
    if (epubNotePanel) epubNotePanel.render();
  }

  function renderEpubNoteStale() {
    if (epubNotePanel) epubNotePanel.renderStale();
  }

  const { itemOrganizeSeen, organizePaperAttachments, addAttachmentsTo, attachDroppedFiles } = window.LitAppModules.attachmentImport.create({
    T, desktop, state, uid, toast, save, waitForLocalSave, getById, renderAll, attachmentUid, pdfRenameTargets,
    autoRenamePdfs, openDrawer, backfillPdfFingerprints,
    get drawerId() { return drawerId; },
    get indexPaperFulltext() { return indexPaperFulltext; }
  });

  var renameQueue = null;

  /** 取最新配置和条目，串行提交磁盘改名。 */
  function renameAttachment(paperId, attId) {
    if (!renameQueue) renameQueue = window.LitRename.createQueue(getById, function () {
      return integrationConfig && integrationConfig.renameTemplate;
    }, desktop.renameFile, save);
    return renameQueue.rename(paperId, attId);
  }

  function renameAttachmentByTemplate(paper, attId) {
    if (!desktop || !desktop.renameFile || !window.LitRename) { toast(T('重命名需要桌面版')); return; }
    var att = paper.attachments.find(function (a) { return a.id === attId; });
    if (!att || !att.path) { toast(T('该附件没有本地文件')); return; }
    return renameAttachment(paper.id, attId).then(function (result) {
      renderAll();
      if (drawerId === paper.id) openDrawer(paper.id);
      toast(result.unchanged ? T('文件名已符合模板') : T('✓ 已重命名为 ') + result.name);
    }).catch(function (e) { toast(T('⚠ 重命名失败：') + e.message); });
  }

  /** 按附件身份批量改名，自动任务仅报告失败。 */
  function renamePdfTargets(targets, manual) {
    if (!desktop || !desktop.renameFile || !window.LitRename) return Promise.resolve();
    var renamed = 0, errors = [];
    return Promise.all(targets.map(function (target) {
      return renameAttachment(target.paperId, target.attachmentId).then(function (result) {
        if (!result.unchanged) renamed++;
      }).catch(function (e) { errors.push(e.message); });
    })).then(function () {
      if (renamed) { renderAll(); if (drawerId) openDrawer(drawerId); }
      if (errors.length) toast(T('⚠ 重命名失败：') + errors[0]);
      else if (manual) toast(T('✓ 重命名完成：') + renamed + T(' 个已改名') + T('，其余已符合模板'));
    });
  }

  /** 收集本次新挂入的本地 PDF。 */
  function pdfRenameTargets(paperId, attachments) {
    return attachments.filter(function (a) { return a.kind === 'pdf' && a.path; })
      .map(function (a) { return { paperId: paperId, attachmentId: a.id }; });
  }

  function autoRenamePdfs(targets) {
    return integrationConfig && integrationConfig.autoRenameOnImport && targets.length
      ? renamePdfTargets(targets, false) : Promise.resolve();
  }

  function bulkRenamePdfs(papers) {
    if (!desktop || !desktop.renameFile || !window.LitRename) { toast(T('重命名需要桌面版')); return; }
    var targets = papers.flatMap(function (p) { return pdfRenameTargets(p.id, [primaryAttachment(p)].filter(Boolean)); });
    if (!targets.length) { toast(T('选中文献没有本地 PDF 附件')); return; }
    toast(T('正在按模板重命名 ') + targets.length + T(' 个 PDF…'));
    return renamePdfTargets(targets, true);
  }

  var relatedPickerPaperId = null;
  const { renderRelated, renderRelatedPicker, linkRelated, unlinkRelated, renderAuthorsModal,
    mergeSelectedAuthors } = window.LitAppModules.relations.create({
    T, state, $, $all, esc, toast, save, getById, renderAll,
    get relatedPickerPaperId() { return relatedPickerPaperId; },
    get authorsShort() { return authorsShort; },
    get drawerId() { return drawerId; }
  });

  // ---------- 批量选择 ----------
  function selectedIds() { return Object.keys(state.selected); }
  function renderBulkBar() {
    var ids = selectedIds();
    $('#bulk-bar').hidden = ids.length === 0;
    if (ids.length) $('#bulk-count').textContent = T('已选 ') + ids.length + T(' 篇');
    var inTrash = state.activeFolderId === 'trash';
    $all('#bulk-bar [data-normal-only]').forEach(function (b) { b.hidden = inTrash; });
    $all('#bulk-bar [data-trash-only]').forEach(function (b) { b.hidden = !inTrash; });
  }
  function syncCheckAll(list) {
    var all = $('#check-all');
    if (!all) return;
    if (!Object.keys(state.selected).length) {
      all.checked = false;
      all.indeterminate = false;
      return;
    }
    list = list || filteredPapers();
    var selCount = list.filter(function (p) { return state.selected[p.id]; }).length;
    all.checked = list.length > 0 && selCount === list.length;
    all.indeterminate = selCount > 0 && selCount < list.length;
  }
  /* list（可选）= 调用方已持有的当前列表（moveFocus/Ctrl+A 都先取过 filteredPapers，
   * 传下去避免 syncCheckAll 再算一遍；不传时内部取（有记忆化，代价低）） */
  function updateSelectionUi(list) {
    $all('#table-body tr').forEach(function (tr) {
      var on = !!state.selected[tr.dataset.id];
      tr.classList.toggle('selected', on);
      var box = tr.querySelector('[data-act="select"]');
      if (box) box.checked = on;
    });
    syncCheckAll(list);
    renderBulkBar();
  }
  function updateFocusUi() {
    $all('#table-body tr').forEach(function (tr) {
      tr.classList.toggle('focused', tr.dataset.id === state.focusId);
    });
  }
  function toggleSelectId(id) {
    if (state.selected[id]) delete state.selected[id]; else state.selected[id] = true;
    updateSelectionUi();
  }
  /** Shift 区间选择：从锚点行到目标行（按当前筛选/排序顺序）全部选中，替换原选择 */
  function selectRangeTo(targetId, additive) {
    var list = filteredPapers();
    var targetIdx = -1, anchorIdx = -1;
    for (var i = 0; i < list.length; i++) {
      if (list[i].id === targetId) targetIdx = i;
      if (list[i].id === state.selAnchor) anchorIdx = i;
    }
    if (!additive) state.selected = {};
    if (targetIdx === -1) return;
    if (anchorIdx === -1) { state.selected[targetId] = true; return; }
    var from = Math.min(anchorIdx, targetIdx), to = Math.max(anchorIdx, targetIdx);
    for (var j = from; j <= to; j++) state.selected[list[j].id] = true;
  }
  function moveFocus(delta, extend) {
    var list = filteredPapers();
    if (!list.length) return;
    var idx = -1;
    for (var i = 0; i < list.length; i++) { if (list[i].id === state.focusId) { idx = i; break; } }
    if (extend && !state.selAnchor && state.focusId) state.selAnchor = state.focusId;
    idx = idx === -1 ? (delta > 0 ? 0 : list.length - 1) : Math.max(0, Math.min(list.length - 1, idx + delta));
    state.focusId = list[idx].id;
    if (extend) {
      selectRangeTo(state.focusId);
      updateSelectionUi(list);
    }
    var targetPage = Math.floor(idx / TABLE_PAGE_SIZE);
    if (targetPage !== state.tablePage) {
      state.tablePage = targetPage;
      renderTable(list);
    }
    updateFocusUi();
    var tr = document.querySelector('#table-body tr[data-id="' + state.focusId + '"]');
    if (tr) tr.scrollIntoView({ block: 'nearest' });
  }

  var chartShowAllYears = false;
  var chartRecentStart = null;
  const { renderStats, renderChart, renderTagChips } = window.LitAppModules.statistics.create({
    T, state, $, clearFilters, setFtHits, renderAll, papersSignature, resetActiveFolder, tagFrequency,
    get ftSearchToken() { return ftSearchToken; },
    set ftSearchToken(value) { ftSearchToken = value; },
    get chartShowAllYears() { return chartShowAllYears; },
    get chartRecentStart() { return chartRecentStart; },
    set chartRecentStart(value) { chartRecentStart = value; }
  });

  var entityHitPage = 0;
  const { STATUS_LABEL, STATUS_NEXT, starsHtml, updateRowRatingCell, authorsShort, attachmentHtml,
    journalRankTier, journalRankQuality, isArxivPaper, rankXrValue, journalRankCellHtml, normHit,
    renderEntityHits } = window.LitAppModules.tableCells.create({
    T, state, $, esc, svgUse, filteredPapers, shouldRefreshJournalRank, journalRankIsPending,
    get entityHitPage() { return entityHitPage; },
    set entityHitPage(value) { entityHitPage = value; }
  });

  const { renderTable } = window.LitAppModules.paperTable.create({
    T, ONBOARD_DISMISS_KEY, TABLE_PAGE_SIZE, desktop, state, tableColumns, visibleTableColumns, $, $all, esc,
    svgUse, filteredPapers, hasActiveFilters, sidebarCounts, primaryAttachment, syncCheckAll, STATUS_LABEL,
    starsHtml, authorsShort, attachmentHtml, journalRankCellHtml, renderEntityHits, journalRankFrozenOrder,
    get plainSearchMatches() { return plainSearchMatches; },
    get searchSortOverride() { return searchSortOverride; },
    get drawerId() { return drawerId; }
  });

  // ---------- 通用对话框（替代原生 confirm / prompt） ----------
  var dialogs = null;
  function initDialogs() {
    if (!window.LitDialogs) return;
    dialogs = window.LitDialogs.create({ $: $, T: T });
  }
  function dlgCancel() { if (dialogs) dialogs.cancel(); }

  /* ---- Zotero 导入向导（js/app/zotero-wizard.js）：适配层 ---- */
  var zoteroWizard = null;
  function initZoteroWizard() {
    if (!window.LitZoteroWizard) return;
    zoteroWizard = window.LitZoteroWizard.create({
      T: T, $: $, $all: $all, esc: esc, toast: toast,
      desktop: function () { return desktop; },
      state: function () { return state; },
      mergeZoteroImport: mergeZoteroImport,
      applySyncedWorkspace: applySyncedWorkspace,
      download: download,
      stamp: stamp
    });
    zoteroWizard.bind();
  }

  /* ---- 远端同步对照（js/app/remote-plan.js）：适配层 ---- */
  var remotePlan = null;
  function initRemotePlan() {
    if (!window.LitRemotePlan) return;
    remotePlan = window.LitRemotePlan.create({
      T: T, $: $, esc: esc, toast: toast, debounce: debounce,
      desktop: function () { return desktop; },
      syncFormValue: syncFormValue,
      workspacePayload: workspacePayload,
      setSyncInlineStatus: setSyncInlineStatus,
      applySyncedWorkspace: applySyncedWorkspace,
      applyPortableConfigRuntime: applyPortableConfigRuntime,
      fillSyncForm: fillSyncForm,
      setSyncIndicator: setSyncIndicator,
      isSyncBusy: function () { return syncBusy; },
      setSyncBusy: function (value) { syncBusy = value; },
      scheduleSyncResume: scheduleSyncResume,
      download: download,
      stamp: stamp
    });
    remotePlan.bind();
  }
  function showSyncConflicts(conflicts) { if (remotePlan) remotePlan.showConflicts(conflicts); }
  function showRemotePlan(plan) { if (remotePlan) remotePlan.show(plan); }
  function closeRemotePlanDialog() { if (remotePlan) remotePlan.close(); }
  function handleSyncProgress(payload) {
    if (remotePlan) remotePlan.handleProgress(payload);
    // Zotero 云附件迁移在设置页直接跑（无对照弹窗），进度落到同步状态行
    if (payload && payload.scope === 'zotero-migrate' && payload.message) {
      var migrateStatus = $('#sync-status');
      if (migrateStatus) migrateStatus.textContent = payload.message;
    }
  }

  /* ---- 期刊分区（js/app/journal-rank.js）：适配层 ---- */
  var journalRank = null;
  function initJournalRank() {
    if (!window.LitJournalRank) return;
    journalRank = window.LitJournalRank.create({
      T: T, $: $, toast: toast, save: save, renderTable: renderTable,
      getById: getById, drawerId: function () { return drawerId; },
      filteredPapers: filteredPapers, state: state,
      desktop: function () { return desktop; },
      isArxivPaper: isArxivPaper,
      tablePageSize: TABLE_PAGE_SIZE,
      model: window.LitModel,
      journalRankTier: journalRankTier, rankXrValue: rankXrValue
    });
    journalRank.bind();
  }
  function renderJournalRank(paper, message) { if (journalRank) journalRank.renderRank(paper, message); }
  function refreshFolderJournalRanks(folderId) { if (journalRank) journalRank.refreshFolder(folderId); }
  function refreshJournalRank(silent) { if (journalRank) journalRank.refresh(silent); }
  function rankResultData(response) { return journalRank ? journalRank.resultData(response) : null; }
  function journalRankSummary(data) { return journalRank ? journalRank.summary(data) : ''; }
  function shouldRefreshJournalRank(paper) { return journalRank ? journalRank.shouldRefresh(paper) : false; }
  function journalRankIsPending(key) { return journalRank ? journalRank.isPending(key) : false; }
  function journalRankFrozenOrder() { return journalRank ? journalRank.frozenOrder() : null; }
  function journalRankClearFrozen() { if (journalRank) journalRank.clearFrozenOrder(); }

  /* ---- 查询构建器 / 批量编辑（js/app/query-builder.js）：适配层 ---- */
  var queryBuilder = null;
  function initQueryBuilder() {
    if (!window.LitQueryBuilder) return;
    queryBuilder = window.LitQueryBuilder.create({
      T: T, $: $, esc: esc, toast: toast, state: state,
      save: save, renderAll: renderAll,
      makeSnapshot: makeSnapshot, commitUndo: commitUndo,
      query: window.LitQuery, model: window.LitModel
    });
  }
  function openBulkEdit(papers) { if (queryBuilder) queryBuilder.openBulkEdit(papers); }

  /* ---- 笔记导出 Word（js/app/note-export.js）：适配层 ---- */
  var noteExport = null;
  function initNoteExport() {
    if (!window.LitNoteExport) return;
    noteExport = window.LitNoteExport.create({
      T: T, toast: toast, desktop: function () { return desktop; },
      state: state, getById: getById, stamp: stamp,
      docxLib: window.LitDocx, csldoc: window.LitCslDoc, csl: window.LitCsl,
      noteml: window.LitNoteMl, excerpt: window.LitExcerpt
    });
  }
  function exportNoteToWord(note) { if (noteExport) noteExport.exportWord(note); }

  /* ---- Word 写作面板（js/app/word-panel.js）：适配层 ---- */
  var wordPanel = null;
  function initWordPanel() {
    if (!window.LitWordPanel) return;
    wordPanel = window.LitWordPanel.create({
      T: T, $: $, toast: toast, dlgPrompt: dlgPrompt, dlgConfirm: dlgConfirm,
      desktop: function () { return desktop; }, state: state, normHit: normHit,
      csl: window.LitCsl, csldoc: window.LitCslDoc, docx: window.LitDocx,
      query: window.LitQuery,
      citeSplitName: window.LitCite && window.LitCite._splitName
    });
    wordPanel.bind();
  }

  /* ---- M1 弹窗栈：所有覆盖层注册进 LitModal（js/modal.js），Esc 只关最顶层。
   * close 一律走对应「取消/关闭」按钮或专用关闭函数，保证与鼠标操作同一状态清理路径。 ---- */
  function setupModalStack() {
    if (!window.LitModal) return;
    var m = window.LitModal;
    [['paste-mask', '#paste-cancel'], ['related-mask', '#related-cancel'], ['add-mask', '#add-cancel'],
      ['edit-mask', '#edit-cancel'], ['cite-mask', '#cite-close'], ['dedupe-mask', '#dedupe-close'],
      ['zotero-import-mask', '#zotero-wiz-cancel'], ['query-builder-mask', '#qb-cancel'],
      ['bulk-edit-mask', '#bulk-edit-cancel'], ['excerpt-mask', '#excerpt-cancel'],
      ['authors-mask', '#authors-close'], ['tags-mask', '#tags-close'], ['shortcuts-mask', '#shortcuts-close'],
      ['bibkey-search-mask', '#bibkey-search-cancel'], ['sync-mask', '#sync-close'],
      ['sync-conflict-mask', '#sync-conflict-close'], ['word-cite-mask', '#word-cite-cancel'],
      ['word-panel-mask', '#word-panel-close'], ['bridge-panel-mask', '#bridge-panel-close'],
      ['graph-mask', '#graph-close'], ['snapshot-mask', '#snapshot-close']
    ].forEach(function (pair) {
      var mask = $('#' + pair[0]);
      var btn = $(pair[1]);
      if (mask && btn) m.watch(mask, function () { btn.click(); });
    });
    // 同步对照弹窗：应用进行中关闭 = 转入后台（遮罩隐藏即转成功，无需回填）；守卫若拒绝才把栈状态回填
    var remotePlanMask = $('#sync-remote-plan-mask');
    if (remotePlanMask) m.watch(remotePlanMask, function () {
      closeRemotePlanDialog();
      if (!remotePlanMask.hidden) m.sync(remotePlanMask);
    });
    var importMask = $('#import-folder-mask');
    if (importMask) m.watch(importMask, function () { cancelImportFolder(); });
    var dlgMask = $('#dlg-mask');
    if (dlgMask) m.watch(dlgMask, function () { dlgCancel(); });
    // 笔记编辑器：脏守卫关闭；确认保留时把栈状态 sync 回真实可见性
    var noteMask = $('#note-edit-mask');
    if (noteMask) m.watch(noteMask, function () {
      if (window.LitNoteEditor && window.LitNoteEditor.requestClose) {
        window.LitNoteEditor.requestClose().then(function (closed) {
          if (!closed) m.sync(noteMask);
        });
      } else {
        noteMask.hidden = true;
      }
    });
    // 阅读器悬浮层先于阅读器注册即可；栈按显示时序而非注册顺序决定顶层
    var epubPopover = $('#epub-sel-popover');
    if (epubPopover) m.watch(epubPopover, function () { hideEpubSelPopover(); });
    var pdfPopover = $('#pdf-translation-popover');
    if (pdfPopover) m.watch(pdfPopover, function () { hidePdfTranslation(); });
    var epubOverlay = $('#epub-overlay');
    if (epubOverlay) m.watch(epubOverlay, function () { closeEpubViewer(); });
    var pdfOverlay = $('#pdf-overlay');
    if (pdfOverlay) m.watch(pdfOverlay, function () { closePdfViewer(); });
  }

  function dlgConfirm(title, body, okText, danger) { return dialogs.confirm(title, body, okText, danger); }
  function dlgPrompt(title, body, placeholder, value) { return dialogs.prompt(title, body, placeholder, value); }
  function dlgPick(title, body, items) { return dialogs.pick(title, body, items); }

  // ---------- 检索语法速查（主检索与 Word 引文弹窗共用） ----------
  var searchHelp = null;
  function initSearchHelp() {
    if (!window.LitSearchHelp) return;
    searchHelp = window.LitSearchHelp.create({ $: $, T: T, esc: esc, clamp: clamp });
    searchHelp.bind();
  }

  var ctxMenuEl = null;
  const { hideCtxMenu, showCtxMenu } = window.LitAppModules.contextMenu.create({
    T, esc, svgUse, clamp,
    get ctxMenuEl() { return ctxMenuEl; },
    set ctxMenuEl(value) { ctxMenuEl = value; }
  });

  const { buildPaperCtxItems, buildAttachmentCtxItems } = window.LitAppModules.paperActions.create({
    T, desktop, state, uid, toast, copyToClipboard, removePapers, currentFolderLinkTarget,
    removePapersFromFolder, restorePapers, purgePapers, save, makeSnapshot, commitUndo, renderAll, folderTree,
    folderPath, primaryAttachment, openAttachment, STATUS_LABEL, dlgConfirm, dlgPrompt, openDrawerAndReveal,
    openPdfViewer, bulkEnrich,
    get exportPdfs() { return exportPdfs; },
    get openEditModal() { return openEditModal; },
    get openCiteModal() { return openCiteModal; },
    get openGraphForPapers() { return openGraphForPapers; }
  });

  var autoWriteBack = false;
  const { scheduleAutoWriteBack, maybeImportPdfAnnotations } = window.LitAppModules.pdfWriteback.create({
    T, desktop, toast, save,
    get autoWriteBack() { return autoWriteBack; },
    get pdfState() { return pdfState; },
    get pdfAttachment() { return pdfAttachment; },
    get syncViewerAnnotations() { return syncViewerAnnotations; },
    get annotationsForAttachment() { return annotationsForAttachment; },
    get renderPdfAnnotations() { return renderPdfAnnotations; }
  });

  // ---------- 常驻详情栏 ----------
  var drawerId = null;
  var saveNotes = null;
  var drawerInlineEditing = false;
  var drawerEnriching = false;

  function setDrawerInlineEditControls(editing) {
    var editButton = $('#d-edit');
    editButton.innerHTML = svgUse(editing ? 'lb-i-x' : 'lb-i-pencil') + T(editing ? '取消' : '编辑');
    editButton.title = editing ? T('放弃未保存的修改') : T('编辑字段');
    $('#d-inline-save').hidden = !editing;
  }

  function renderDrawerEditableFields(p) {
    var title = $('#d-title');
    var meta = $('#d-meta');
    var abstract = $('#d-abstract');
    var extract = $('#d-extract');
    if (drawerInlineEditing) {
      title.innerHTML = '<input class="d-title-input" id="d-inline-title" type="text" value="' + esc(p.title || '') + '">';
      var rows = [
        [T('作者：'), 'authors', (p.authors || []).join('; '), T('多位作者以分号分隔')],
        [T('年份：'), 'year', p.year != null ? p.year : '', ''],
        [T('期刊：'), 'venue', p.venue || '', ''],
        ['bibkey: ', 'key', p.key || '', '']
      ];
      meta.innerHTML = rows.map(function (row) {
        var attrs = row[1] === 'year' ? ' inputmode="numeric"' : row[1] === 'key' ? ' spellcheck="false"' : '';
        return '<label class="d-meta-row d-inline-meta"><strong>' + esc(row[0]) + '</strong><input class="d-inline-input" data-inline-field="' +
          row[1] + '" type="text" value="' + esc(row[2]) + '" placeholder="' + esc(row[3]) + '"' + attrs + '></label>';
      }).join('');
      abstract.classList.remove('none');
      abstract.innerHTML = '<textarea class="d-inline-abstract" id="d-inline-abstract" placeholder="' + esc(T('暂无摘要')) + '">' + esc(p.abstract || '') + '</textarea>';
      extract.hidden = true;
      return;
    }
    title.textContent = p.title;
    var metaRows = [
      [T('作者：'), p.authors && p.authors.length ? p.authors.join(', ') : '—'],
      [T('年份：'), p.year != null ? p.year : '—'],
      [T('期刊：'), p.venue || '—'],
      ['bibkey: ', p.key || '—']
    ];
    meta.innerHTML = metaRows.map(function (row) {
      return '<span class="d-meta-row"><strong>' + esc(row[0]) + '</strong>' + esc(row[1]) + '</span>';
    }).join('');
    if (p.abstract) { abstract.textContent = p.abstract; abstract.classList.remove('none'); }
    else { abstract.textContent = T('（无摘要 — 试试「补全」按钮）'); abstract.classList.add('none'); }
    var n = window.LitEnrich.guessSampleSize(p.abstract);
    extract.textContent = n ? T('从摘要识别的样本量（供参考）：n = ') + n : '';
    extract.hidden = false;
  }

  function startDrawerInlineEdit() {
    var p = getById(drawerId);
    if (!p) return;
    drawerInlineEditing = true;
    renderDrawerEditableFields(p);
    setDrawerInlineEditControls(true);
    $('#d-inline-title').focus();
  }

  function cancelDrawerInlineEdit() {
    var p = getById(drawerId);
    drawerInlineEditing = false;
    if (p) renderDrawerEditableFields(p);
    setDrawerInlineEditControls(false);
  }

  function saveDrawerInlineEdit() {
    var p = getById(drawerId);
    if (!p) return;
    var title = $('#d-inline-title').value.trim();
    if (!title) { toast(T('标题不能为空')); $('#d-inline-title').focus(); return; }
    var fields = {};
    $all('[data-inline-field]').forEach(function (input) { fields[input.dataset.inlineField] = input.value; });
    var result = applyPaperEdits(p, {
      title: title,
      authors: parseAuthorInput(fields.authors),
      year: String(fields.year || '').trim() ? parseInt(fields.year, 10) : null,
      venue: String(fields.venue || '').trim(),
      abstract: $('#d-inline-abstract').value
    }, String(fields.key || '').trim());
    if (!result) return;
    drawerInlineEditing = false;
    openDrawer(drawerId);
    toast(T('✓ 已保存'));
    if (result.venueChanged) refreshFolderJournalRanks(state.activeFolderId);
  }

  /** 用户主动打开某条文献（点列表行 / Enter / 右键「打开详情」/ 相关文献链接）：
   * 右栏可能正停在 AI 对话面板，此时必须切回详情页——否则详情写进了隐藏面板，
   * 用户看到的是「点了没反应」。内部的「刷新当前抽屉」调用仍走 openDrawer（不动右栏），
   * 否则撤销、补全、编辑保存这类刷新会把正在对话的用户拽出 AI 面板。 */
  function openDrawerAndReveal(id) {
    if (window.LitAgentUi && window.LitAgentUi.switchPane) window.LitAgentUi.switchPane('detail');
    openDrawer(id);
    organizePaperAttachments(id);
  }

  function openDrawer(id) {
    var p = getById(id);
    if (!p) return;
    drawerId = id;
    drawerInlineEditing = false;
    setDrawerInlineEditControls(false);
    drawerFolderFilter = '';
    $('#drawer').hidden = false;
    $('#detail-empty').hidden = true;

    $('#d-status').value = p.status;
    renderDrawerEditableFields(p);
    renderJournalRank(p);

    var links = [];
    // DOI 以链接形态给出：链接文本就是 DOI 本体（看得见、选得中），点击打开 doi.org 主页
    if (p.doi) links.push('<a href="https://doi.org/' + esc(p.doi) + '" target="_blank" rel="noopener" title="'
      + esc(T('点击打开 doi.org 主页')) + '">DOI ' + esc(p.doi) + '</a>');
    if (p.oaUrl) links.push('<a href="' + esc(p.oaUrl) + T('" target="_blank" rel="noopener">开放获取全文</a>'));
    if (p.url) links.push('<a href="' + esc(p.url) + T('" target="_blank" rel="noopener">原始链接</a>'));
    if (p.openalexId) links.push('<a href="' + esc(p.openalexId) + '" target="_blank" rel="noopener">OpenAlex</a>');
    if (p.pdfPath && desktop) links.push(T('<button type="button" data-act="read-pdf" title="使用 LitBoard 内置阅读器打开">') + svgUse('lb-i-book') + T('内置 PDF 打开</button>'));
    if (p.pdfPath && desktop) links.push(T('<button type="button" data-act="open-pdf" title="使用系统默认 PDF 程序打开">') + svgUse('lb-i-external') + T('外部程序打开</button>'));
    if (p.title) links.push('<a href="https://scholar.google.com/scholar?q=' + encodeURIComponent(p.title) + T('" target="_blank" rel="noopener">Google 学术</a>'));
    $('#d-links').innerHTML = links.join('');

    renderDrawerRating(p.rating);

    $('#d-tags').value = (p.tags || []).join(', ');
    renderFolderAssignments(p);
    renderAttachments(p);
    renderRelated(p);
    $('#d-notes').value = paperNoteContent(p);
    $('#d-notes-saved').textContent = '';
    setNotesMode('edit');
    if (shouldRefreshJournalRank(p)) refreshJournalRank(true);
    // 表格行高亮立即跟随（无需整表重渲染）：行底色（focused/detail-active 类；
    // 旧选中竖条样式已按反馈移除，类保留作键盘导航标记）
    updateFocusUi();
    $all('#table-body tr').forEach(function (tr) {
      tr.classList.toggle('detail-active', tr.dataset.id === drawerId);
    });
  }

  /** 阅读标签切换时，详情内容必须跟随当前文献；不调用 openDrawerAndReveal，
   * 以免用户正在使用 AI / 批注页签时被强制切回详情页。 */
  function syncReadingDrawer(paper) {
    if (!paper || drawerId === paper.id) return;
    openDrawer(paper.id);
  }

  function setNotesMode(mode) {
    var preview = mode === 'preview';
    $('#d-notes').hidden = preview;
    $('#d-notes-preview').hidden = !preview;
    $('#d-notes-edit-tab').classList.toggle('active', !preview);
    $('#d-notes-preview-tab').classList.toggle('active', preview);
    $('#d-notes-edit-tab').setAttribute('aria-selected', String(!preview));
    $('#d-notes-preview-tab').setAttribute('aria-selected', String(preview));
    if (preview) {
      var value = $('#d-notes').value;
      var drawerNote = drawerId ? paperNote(drawerId) : null;
      if (!value.trim()) {
        $('#d-notes-preview').innerHTML = T('<p class="d-abstract none">暂无笔记</p>');
      } else if (drawerNote && drawerNote.format === 'richtext' && window.LitNoteMl) {
        $('#d-notes-preview').innerHTML = window.LitNoteMl.sanitizeHtml(value);
      } else {
        $('#d-notes-preview').innerHTML = window.LitMarkdown.render(value);
      }
    }
  }

  function renderDrawerRating(rating) {
    var html = '';
    for (var i = 1; i <= 5; i++) {
      html += '<span class="' + (i <= rating ? 'on' : 'off') + '" data-star="' + i + '">★</span>';
    }
    $('#d-rating').innerHTML = html;
  }

  function closeDrawer() {
    if (saveNotes && saveNotes.flush) saveNotes.flush();
    drawerId = null;
    $('#drawer').hidden = true;
    $('#detail-empty').hidden = false;
    // 定向清行高亮：之前整页 renderTable 只为移除一个类，代价是全量过滤+排序+重建
    $all('#table-body tr.detail-active').forEach(function (tr) {
      tr.classList.remove('detail-active');
    });
  }

  // ---------- 导入 ----------
  function currentImportFolderId() {
    return state.activeFolderId !== 'all' && state.activeFolderId !== 'unfiled' &&
      state.folders.some(function (folder) { return folder.id === state.activeFolderId; }) ? state.activeFolderId : '';
  }
  function importFolderLabel(folderId) {
    var folder = state.folders.find(function (item) { return item.id === folderId; });
    return folder ? T('，已归入“') + folderPath(folder) + '”' : '';
  }

  // ---------- 导入目标文件夹选择 ----------
  var pendingImportRun = null;
  var chosenImportFolderId = '';
  var importFolderCollapsed = {};

  function importFolderOptionRow(folderId, name, depth, count) {
    var label = document.createElement('label');
    label.className = 'detail-folder-option';
    label.style.setProperty('--depth', Math.min(depth || 0, 8));
    label.title = name;
    var input = document.createElement('input');
    input.type = 'radio';
    input.name = 'import-folder';
    input.value = folderId;
    input.checked = chosenImportFolderId === folderId;
    var glyphEl = document.createElement('span');
    if (folderId === '') {
      glyphEl.className = 'detail-folder-glyph';
      glyphEl.innerHTML = svgUse('lb-i-inbox');
    } else {
      glyphEl.className = 'detail-folder-glyph';
      glyphEl.innerHTML = svgUse('lb-i-folder');
    }
    var nameEl = document.createElement('span');
    nameEl.className = 'folder-name';
    nameEl.textContent = name;
    label.appendChild(input);
    label.appendChild(glyphEl);
    label.appendChild(nameEl);
    if (count != null) {
      var countEl = document.createElement('span');
      countEl.className = 'folder-count';
      countEl.textContent = count;
      label.appendChild(countEl);
    }
    return label;
  }

  function isImportFolderCollapsed(folderId) {
    if (Object.prototype.hasOwnProperty.call(importFolderCollapsed, folderId)) return importFolderCollapsed[folderId];
    return true; // 导入选择器默认折叠，避免一次全展开
  }

  function ensureImportFolderPathVisible(folderId) {
    var byId = {};
    state.folders.forEach(function (folder) { byId[folder.id] = folder; });
    var current = byId[folderId];
    if (!current) return;
    var guard = 0;
    while (current && current.parentId && guard++ < state.folders.length + 1) {
      importFolderCollapsed[current.parentId] = false;
      current = byId[current.parentId];
    }
  }

  /** 导入目标文件夹树节点：可折叠的多级选择 */
  function importFolderTreeRow(folderId, name, depth, count, collapsed) {
    var row = document.createElement('div');
    row.className = 'detail-folder-tree-row';
    row.style.setProperty('--depth', Math.min(depth || 0, 8));
    row.classList.toggle('collapsed', !!collapsed);
    var children = folderChildren(folderId);
    var toggle = document.createElement('button');
    toggle.type = 'button';
    toggle.className = 'detail-folder-toggle' + (children.length ? '' : ' empty');
    toggle.dataset.toggleImportFolder = folderId;
    toggle.disabled = !children.length;
    toggle.setAttribute('aria-label', children.length ? (collapsed ? T('展开') : T('收起')) + ' ' + name : T('无子文件夹'));
    toggle.setAttribute('aria-expanded', String(!collapsed));
    toggle.textContent = '▸';
    row.appendChild(toggle);
    var label = importFolderOptionRow(folderId, name, depth, count);
    label.style.paddingLeft = '6px';
    row.appendChild(label);
    return row;
  }

  function appendImportFolderTree(list, parentId, depth) {
    var children = folderChildren(parentId);
    children.forEach(function (folder) {
      var collapsed = isImportFolderCollapsed(folder.id);
      list.appendChild(importFolderTreeRow(folder.id, folder.name, depth, folderPaperCount(folder.id), collapsed));
      if (!collapsed) appendImportFolderTree(list, folder.id, depth + 1);
    });
  }

  function renderImportFolderChooser(defaultFolderId) {
    chosenImportFolderId = defaultFolderId || '';
    var list = $('#import-folder-list');
    if (!list) return;
    var q = String(($('#import-folder-filter').value) || '').trim().toLowerCase();
    list.innerHTML = '';
    var unfiledCount = state.papers.filter(function (p) { return !(p.folderIds || []).length; }).length;
    var entries = folderTree(true);
    if (!q) {
      if (chosenImportFolderId) ensureImportFolderPathVisible(chosenImportFolderId);
      list.appendChild(importFolderOptionRow('', T('未分类'), 0, unfiledCount));
      appendImportFolderTree(list, '', 0);
      return;
    }
    // 命中项连同祖先链一起保留，保证层级上下文可见
    var matched = {};
    entries.forEach(function (entry) {
      var folder = entry.folder;
      if (folder.name.toLowerCase().indexOf(q) === -1 && folderPath(folder).toLowerCase().indexOf(q) === -1) return;
      var current = folder, guard = 0;
      while (current && guard++ < state.folders.length + 1) {
        matched[current.id] = true;
        current = current.parentId ? state.folders.find(function (f) { return f.id === current.parentId; }) : null;
      }
    });
    var hasMatch = false;
    entries.forEach(function (entry) {
      if (!matched[entry.folder.id]) return;
      var row = importFolderOptionRow(entry.folder.id, entry.folder.name, entry.depth, folderPaperCount(entry.folder.id));
      if (entry.folder.name.toLowerCase().indexOf(q) === -1) row.classList.add('folder-filter-context');
      list.appendChild(row);
      hasMatch = true;
    });
    if (!hasMatch) {
      var empty = document.createElement('div');
      empty.className = 'detail-folder-empty';
      empty.textContent = T('没有匹配的文件夹');
      list.appendChild(empty);
    }
  }

  function promptImportFolder(run, defaultFolderId) {
    importFolderCollapsed = {};
    if ($('#import-folder-filter')) $('#import-folder-filter').value = '';
    renderImportFolderChooser(defaultFolderId);
    pendingImportRun = run;
    $('#import-folder-mask').hidden = false;
    var filter = $('#import-folder-filter');
    if (filter) setTimeout(function () { filter.focus(); }, 0);
  }

  function confirmImportFolder() {
    $('#import-folder-mask').hidden = true;
    var run = pendingImportRun;
    pendingImportRun = null;
    if (run) run(chosenImportFolderId);
  }

  function cancelImportFolder() {
    $('#import-folder-mask').hidden = true;
    pendingImportRun = null;
  }
  function paperLocationLabel(folderIds) {
    var paths = (folderIds || []).map(function (id) {
      var folder = state.folders.find(function (item) { return item.id === id; });
      return folder ? folderPath(folder) : '';
    }).filter(Boolean);
    return paths.length ? paths.join('、') : T('未分类');
  }
  function mergedPdfLocationText(matches) {
    var seen = {}, unique = [];
    (matches || []).forEach(function (match) {
      if (!match || seen[match.id]) return;
      seen[match.id] = true;
      unique.push(match);
    });
    if (!unique.length) return '';
    var shown = unique.slice(0, 3).map(function (match) {
      var tag = match.attachedPdf ? T('（已挂 PDF 附件）')
        : (match.reason === 'pdf' ? T('（PDF 内容相同）') : T('（元数据匹配）'));
      return '「' + String(match.title || T('(无标题)')).slice(0, 36) + '」' + tag + T('位于') + paperLocationLabel(match.folderIds);
    });
    return T('；已合并到原条目：') + shown.join('；') + (unique.length > shown.length ? T('；另有 ') + (unique.length - shown.length) + T(' 条') : '');
  }

  var backfillPdfFingerprintsQueue = Promise.resolve();
  function backfillPdfFingerprints(paperIds) {
    if (!desktop || !window.LitPdf.fingerprint) return Promise.resolve();
    var allowed = null;
    if (Array.isArray(paperIds)) {
      allowed = Object.create(null);
      paperIds.forEach(function (id) { if (id) allowed[id] = true; });
    }
    var run = backfillPdfFingerprintsQueue.then(function () {
      var targets = [];
      state.papers.forEach(function (paper) {
        if (paper.deletedAt || allowed && !allowed[paper.id]) return;
        (paper.attachments || []).forEach(function (att) {
          if (att && (att.kind === 'pdf' || att.kind === 'epub') && att.path && !att.fingerprint) {
            targets.push({ paperId: paper.id, attachmentId: att.id, path: att.path });
          }
        });
      });
      var cursor = 0;
      var resolved = [];
      function worker() {
        var target = targets[cursor++];
        if (!target) return Promise.resolve();
        return Promise.race([
          window.LitPdf.fingerprint(target.path),
          new Promise(function (resolve) { setTimeout(function () { resolve(''); }, 10000); })
        ]).then(function (fingerprint) {
          if (/^[a-f0-9]{64}$/i.test(String(fingerprint || ''))) {
            resolved.push(Object.assign({}, target, { fingerprint: String(fingerprint).toLowerCase() }));
          }
        }).catch(function () { /* 文件已移动或缺失时仍可继续导入 */ }).then(worker);
      }
      return Promise.all([worker(), worker(), worker()]).then(function () {
        if (!resolved.length) return;
        var byPaper = Object.create(null), removedIndexes = [], touched = false;
        resolved.forEach(function (result) {
          (byPaper[result.paperId] = byPaper[result.paperId] || []).push(result);
        });
        Object.keys(byPaper).forEach(function (paperId) {
          var paper = getById(paperId);
          if (!paper || paper.deletedAt) return;
          var merged = window.LitPdfImportFlow.applyFingerprints(paper, byPaper[paperId], window.LitDedupe);
          if (!merged.changed) return;
          touched = true;
          var next = Object.assign({}, paper, {
            attachments: merged.attachments,
            pdfAnnotations: remapAnnotationAttachments(paper.pdfAnnotations, merged.aliases).annotations
          });
          window.LitModel.touch(next);
          var normalized = window.LitModel.normalizePaper(next, uid);
          normalized.id = paper.id;
          state.papers[state.papers.indexOf(paper)] = normalized;
          Object.keys(merged.aliases).forEach(function (removedId) {
            if (removedId && removedId !== merged.aliases[removedId]) {
              removedIndexes.push({ paperId: paperId, attachmentId: removedId });
            }
          });
        });
        if (!touched) return;
        return save(true).then(function (saved) {
          if (!saved || !window.LitPdfSearch || !LitPdfSearch.invalidate) return;
          removedIndexes.forEach(function (item) { LitPdfSearch.invalidate(item.paperId, item.attachmentId); });
        });
      });
    });
    backfillPdfFingerprintsQueue = run.catch(function () {});
    return run;
  }
  /** 整库提交成功后再切换视图。 */
  async function restoreJsonWorkspace(workspace) {
    if (!await waitForLocalSave()) { toast(T('本地保存失败')); return; }
    const wasInert = document.body.inert;
    document.body.inert = true;
    try {
      await workspaceStore.replace(workspace);
      renderEpoch++;
      resetActiveFolder();
      closeDrawer();
      renderAll();
      toast(T('✓ 已从备份恢复 ') + state.papers.length + T(' 篇文献'));
    } catch (e) {
      toast(T('⚠ 整库恢复失败：') + (e && e.message || e));
    } finally { document.body.inert = wasInert; }
  }

  function importBibText(text, folderId) {
    var entries = window.LitBib.parse(text);
    if (!entries.length) { toast(T('没有解析到 BibTeX 条目')); return; }
    var papers = entries.map(window.LitBib.entryToPaper);
    var r = addPapers(papers, { folderId: folderId });
    toast(T('✓ 导入 ') + r.added + T(' 篇') + (r.merged ? T('，匹配已有 ') + r.merged + T(' 篇') : '') + importFolderLabel(folderId));
    renderAll();
  }

  function importRisText(text, folderId) {
    if (!window.LitRis) { toast(T('RIS 解析模块未加载')); return; }
    var papers = window.LitRis.parsePapers(text);
    if (!papers.length) { toast(T('没有解析到 RIS 条目')); return; }
    var r = addPapers(papers, { folderId: folderId });
    toast(T('✓ RIS 导入 ') + r.added + T(' 篇') + (r.merged ? T('，匹配已有 ') + r.merged + T(' 篇') : '') + importFolderLabel(folderId));
    renderAll();
  }

  function importJsonText(text) {
    var data;
    try { data = JSON.parse(text); } catch (e) { toast(T('JSON 解析失败')); return; }
    // 仅显式的文献库对象允许进入替换流程，普通数组不能推断为备份。
    if (Array.isArray(data?.papers) && data.papers.length &&
        data.papers.every(row => row && typeof row === 'object' && !Array.isArray(row) && (row.id || row.title))) {
      var workspace = window.LitModel.normalizeWorkspace(data, uid);
      if (!state.papers.length) {
        restoreJsonWorkspace(workspace);
        return;
      }
      dlgConfirm(T('恢复 JSON 备份'), T('恢复 JSON 备份将替换当前 ') + state.papers.length + T(' 篇文献。建议先导出当前数据。是否继续？'), T('替换并恢复'), true).then(function (ok) {
        if (ok) restoreJsonWorkspace(workspace);
      });
      return;
    }
    // 2) CSL-JSON（Zotero / citeproc 生态）→ 追加导入
    if (window.LitCslJson && window.LitCslJson.looksLikeCslJson(data) &&
        (!Array.isArray(data) || data.every(window.LitCslJson.looksLikeCslJson))) {
      var cslPapers = window.LitCslJson.parsePapers(data);
      if (!cslPapers.length) { toast(T('CSL-JSON 中没有可用条目')); return; }
      var r = addPapers(cslPapers, { folderId: currentImportFolderId() });
      toast(T('✓ CSL-JSON 导入 ') + r.added + T(' 篇') + (r.merged ? T('，匹配已有 ') + r.merged + T(' 篇') : ''));
      renderAll();
      return;
    }
    toast(T('JSON 中没有文献数据'));
  }

  /** 把解析出的新 PDF 拷进配置目录/synced-attachments，再交给 addPapers。
   *  已在库中或同批次出现的相同指纹只合并文件夹归属，不再制造第二份受管文件。
   *  4 worker 并发拷贝：各条目只改自己附件对象的 path/fileName，互不依赖；与解析段（3 worker）同量级，不给主进程压队列 */
  function storeImportedPdfFiles(papers, options) {
    if (!desktop || !desktop.storePdf) return Promise.resolve();
    // 复制前先确定最终条目 ID：同 DOI/指纹的不同 PDF 进入同一个物理目录。
    var paperIdByAttachment = window.LitPdfImportFlow.assignItemIds(
      papers, state.papers, window.LitDedupe, uid);
    return window.LitPdfImportFlow.storePdfAttachments(papers, state.papers, function (sourcePath, attachment) {
      if (options && typeof options.isCancelled === 'function' && options.isCancelled()) {
        return { error: T('已停止') };
      }
      return desktop.storePdf({ path: sourcePath, paperId: paperIdByAttachment.get(attachment) });
    }).catch(function (error) {
      throw new Error(T('PDF 复制失败：') + (error && error.message || error));
    });
  }

  /** PDF 导入落库后增量建全文索引：新建/被挂 PDF 的条目交给 reindex（stale 语义，
   *  已最新的附件不重复提取）；与调研侧 importStagedPdfs 的收尾同款，别处导入不建索引 */
  function queueImportedPdfIndex(result) {
    if (!window.LitPdfSearch || !LitPdfSearch.reindex) return;
    var affectedIds = {};
    ((result && result.addedIds) || []).concat(((result && result.matches) || []).map(function (m) { return m.id; }))
      .forEach(function (pid) { affectedIds[pid] = true; });
    var affected = state.papers.filter(function (p) { return affectedIds[p.id]; });
    if (affected.length) LitPdfSearch.reindex(affected, function () {}).catch(function () {});
  }

  function parsePdfEntries(entries, inputOf, assignPaper, options) {
    return window.LitPdfImportFlow.parseMany(entries, function (entry) {
      return window.LitPdf.pdfToPaper(inputOf(entry)).then(function (paper) {
        if (assignPaper) assignPaper(paper, entry);
        return paper;
      });
    }, {
      concurrency: 3,
      timeoutMs: 75000,
      isCancelled: options && options.isCancelled,
      onStart: options && options.onStart,
      onError: function (entry, error) {
        toast('⚠ ' + entry.name + T(' 解析失败：') +
          (error && error.message === 'timeout' ? T('解析超时（可能是网络请求挂起）') : (error && error.message || error)));
      }
    });
  }

  /** 完成改名后再读取附件、建索引和补元数据。 */
  async function finishImportedPdfs(result) {
    await autoRenamePdfs(result.importedPdfs || []);
    var ids = result.addedIds.concat(result.matches.map(function (m) { return m.id; }));
    backfillPdfFingerprints(ids).then(function () { renderAll(); queueImportedPdfIndex(result); }).catch(function () {});
    enrichImportedInBackground(result.addedIds.map(getById));
  }

  function finishPdfImport(papers, folderId) {
    if (!papers.length) return Promise.resolve(null);
    return storeImportedPdfFiles(papers).then(function () {
      var result = addPapers(papers, { folderId: folderId || '' });
      renderAll();
      return waitForLocalSave().then(function (saved) {
        if (!saved) throw new Error(T('导入结果未能保存到本地'));
        return finishImportedPdfs(result).then(function () { return result; });
      });
    });
  }

  function importPdfFiles(files, folderId) {
    toast(T('正在解析 ') + files.length + T(' 个 PDF…'));
    return parsePdfEntries(files, function (file) { return file; })
      .then(function (papers) { return finishPdfImport(papers, folderId); })
      .then(function (result) {
        if (!result) return;
        toast(T('✓ PDF 导入 ') + result.added + T(' 篇') + (result.merged ? T('，匹配已有 ') + result.merged + T(' 篇') : '') +
          (result.attached ? T('，其中 ') + result.attached + T(' 个 PDF 已挂到原条目') : '') +
          importFolderLabel(folderId) + mergedPdfLocationText(result.matches), result.matches.length ? 7000 : undefined);
        if (desktop && desktop.getScigreatRank) refreshFolderJournalRanks(folderId);
        return result;
      }).catch(function (error) {
        toast('⚠ ' + (error && error.message || error));
        return null;
      });
  }

  /* 目录树导入：PDF 走现有解析/去重，其他文档作为附件条目；原件始终保留。 */
  var folderImportBusy = false;
  var folderImportCancelled = false;
  var folderImportPreviewPapers = [];
  function chooseFolderImport(targetFolderId) {
    if (!desktop || !desktop.chooseDirectory || !desktop.scanFolder) {
      toast(T('导入文件夹需要桌面版'));
      return;
    }
    desktop.chooseDirectory({}).then(function (dirPath) {
      if (dirPath) return importDroppedFolder(dirPath, targetFolderId);
    }).catch(function (error) { toast('⚠ ' + (error && error.message || error)); });
  }
  async function importDroppedFolder(dirPath, targetFolderId) {
    if (!desktop || !desktop.scanFolder || !desktop.storeAttachment) {
      toast(T('导入文件夹需要桌面版'));
      return;
    }
    if (folderImportBusy) { toast(T('已有文件夹正在导入，请稍后再试')); return; }
    folderImportBusy = true;
    folderImportCancelled = false;
    $('#more-stop-folder-import').hidden = false;
    var createdFolderIds = [], persistStarted = false;
    try {
      if (!state.folders.some(function (folder) { return folder.id === targetFolderId; })) targetFolderId = '';
      var scan = await desktop.scanFolder({ path: dirPath });
      if (!scan || scan.error) throw new Error((scan && scan.error) || T('扫描失败'));
      if (folderImportCancelled) { toast(T('已停止导入')); return; }
      var plan = window.LitFolderImport.planFolderImport({
        scan: scan, folders: state.folders, targetFolderId: targetFolderId
      });
      if (!plan.files.length) { toast(T('文件夹中没有可导入的文档')); return; }

      var folderIdByKey = Object.create(null);
      var rootId = plan.root.id || folderUid();
      function nextSortIndex(parentId) {
        return state.folders.filter(function (f) { return (f.parentId || '') === parentId; }).length;
      }
      if (!plan.root.id) {
        state.folders.push({ id: rootId, name: plan.root.name,
          parentId: targetFolderId, sortIndex: nextSortIndex(targetFolderId) });
        createdFolderIds.push(rootId);
      }
      selectFolder(rootId);
      await new Promise(function (resolve) { setTimeout(resolve, 0); });
      for (var folderIndex = 0; folderIndex < plan.createList.length; folderIndex++) {
        var spec = plan.createList[folderIndex];
        var parentId = spec.parentKey ? (plan.reuseMap[spec.parentKey] || folderIdByKey[spec.parentKey]) : rootId;
        var id = folderUid();
        state.folders.push({ id: id, name: spec.name, parentId: parentId, sortIndex: nextSortIndex(parentId) });
        createdFolderIds.push(id);
        folderIdByKey[spec.key] = id;
        if (folderIndex % 8 === 7 || folderIndex === plan.createList.length - 1) {
          renderFolders();
          await new Promise(function (resolve) { setTimeout(resolve, 0); });
        }
      }
      if (folderImportCancelled) {
        state.folders = state.folders.filter(function (folder) { return createdFolderIds.indexOf(folder.id) === -1; });
        renderAll();
        toast(T('已停止导入'));
        return;
      }
      function folderFor(entry) {
        return entry.dirRel ? (plan.reuseMap[entry.dirRel] || folderIdByKey[entry.dirRel] || rootId) : rootId;
      }

      var failures = [], duplicates = [], drafts = [], seenKeys = Object.create(null);
      var attemptedPdfs = 0, attemptedOther = 0;
      var previewTimer = null;
      function showImportPreview(paper) {
        var preview = window.LitModel.normalizePaper(paper, uid);
        preview.folderImportPreview = true;
        folderImportPreviewPapers.push(preview);
        if (!previewTimer) previewTimer = setTimeout(function () {
          previewTimer = null;
          renderAll();
        }, 50);
      }
      var pdfPapers = await parsePdfEntries(plan.pdfs, function (entry) {
        return { name: entry.name, path: entry.abs };
      }, function (paper, entry) { paper.folderIds = [folderFor(entry)]; showImportPreview(paper); }, {
        isCancelled: function () { return folderImportCancelled; },
        onStart: function () { attemptedPdfs++; }
      });
      for (var missing = pdfPapers.length; missing < attemptedPdfs; missing++) failures.push('PDF');
      await storeImportedPdfFiles(pdfPapers);
      for (var i = 0; i < plan.otherFiles.length; i++) {
        if (folderImportCancelled) break;
        attemptedOther++;
        var entry = plan.otherFiles[i];
        var key = entry.sourceKey;
        var existing = key && state.papers.find(function (paper) {
          return !paper.deletedAt && paper.sourceMeta && paper.sourceMeta.folderImportKey === key;
        });
        if (existing || key && seenKeys[key]) {
          duplicates.push({ paper: existing || seenKeys[key], folderId: folderFor(entry) });
          continue;
        }
        var paperId = uid();
        try {
          var stored = await desktop.storeAttachment({ paperId: paperId, path: entry.abs, existing: [] });
          if (!stored || stored.error || !stored.path) {
            stored = await desktop.storeAttachment({ paperId: paperId, path: entry.abs, existing: [] });
          }
          if (!stored || stored.error || !stored.path) throw new Error(stored && stored.error || T('附件复制失败'));
          var paper = { id: paperId, entryType: 'misc',
            title: entry.name.replace(/\.[^.]+$/, '').trim() || entry.name,
            folderIds: [folderFor(entry)],
            sourceMeta: { folderImportKey: key, folderImportSize: entry.size },
            attachments: [{ id: attachmentUid(), kind: window.LitModel.attachmentKindForFile(entry.name) || 'other',
              fileName: entry.name, path: stored.path }] };
          drafts.push(paper);
          showImportPreview(paper);
          if (key) seenKeys[key] = paper;
        } catch (error) { failures.push(entry.rel + ': ' + (error && error.message || error)); }
      }
      duplicates.forEach(function (item) {
        if ((item.paper.folderIds || []).indexOf(item.folderId) === -1) item.paper.folderIds.push(item.folderId);
      });
      folderImportPreviewPapers = [];
      if (previewTimer) { clearTimeout(previewTimer); previewTimer = null; }
      persistStarted = true;
      var result = pdfPapers.length || drafts.length ? addPapers(pdfPapers.concat(drafts), {}) : null;
      if (!result) save();
      renderAll();
      if (!await waitForLocalSave()) throw new Error(T('导入结果未能保存到本地'));
      selectFolder(rootId);
      var duplicateCount = duplicates.length + (result ? result.merged : 0);
      var importedCount = result ? result.added : 0;
      toast(T('✓ 文件夹导入完成：发现 {found} 个文件；新增 {added} 个、重复 {duplicates} 个、失败 {failed} 个；新建文件夹 {created} 个、复用 {reused} 个', {
        found: plan.files.length, added: importedCount, duplicates: duplicateCount,
        failed: failures.length, created: plan.createdCount, reused: plan.reusedCount
      }) + (folderImportCancelled ? T('；已停止，未处理 {n} 个', { n: plan.files.length - attemptedPdfs - attemptedOther }) : '') +
        (plan.skippedUnsupported ? T('；跳过不支持的文件 {n} 个', { n: plan.skippedUnsupported }) : '') +
        (scan.hiddenSkipped ? T('；跳过隐藏项 {n} 个', { n: scan.hiddenSkipped }) : '') +
        (scan.unreadable && scan.unreadable.length ? T('；无法读取 {n} 项', { n: scan.unreadable.length }) : ''), 9000);
      // 纯 EPUB/文档批次也建全文索引：queueImportedPdfIndex 内部按附件类型分流
      // （extractEpubPages 就绪，other 类附件不产生检索单元），指纹回填对 EPUB 同样适用
      if (result) await finishImportedPdfs(result);
      if (desktop && desktop.getScigreatRank) refreshFolderJournalRanks(rootId);
      return result;
    } catch (error) {
      if (!persistStarted) {
        state.folders = state.folders.filter(function (folder) { return createdFolderIds.indexOf(folder.id) === -1; });
      }
      toast('⚠ ' + (error && error.message || error));
    } finally {
      if (previewTimer) clearTimeout(previewTimer);
      folderImportPreviewPapers = [];
      renderAll();
      folderImportBusy = false;
      $('#more-stop-folder-import').hidden = true;
    }
  }

  async function importLooseDocuments(files, folderId) {
    if (!desktop || !desktop.storeAttachment) { toast(T('导入文件需要桌面版')); return; }
    var supported = window.LitFolderImport.supportedExtensions;
    var entries = (files || []).filter(function (file) {
      return supported.some(function (ext) { return file.name.toLowerCase().endsWith(ext); });
    });
    if (!entries.length) { toast(T('没有可导入的文档')); return; }
    try {
      var pdfEntries = entries.filter(function (file) { return /\.pdf$/i.test(file.name); });
      var pdfPapers = await parsePdfEntries(pdfEntries, function (entry) { return entry; }, function (paper) {
        paper.folderIds = folderId ? [folderId] : [];
      });
      await storeImportedPdfFiles(pdfPapers);
      var drafts = [], duplicates = [], failures = pdfEntries.length - pdfPapers.length;
      var seen = Object.create(null);
      for (var i = 0; i < entries.length; i++) {
        var entry = entries[i];
        if (/\.pdf$/i.test(entry.name)) continue;
        var key = 'loose:' + entry.name.toLowerCase() + ':' + Number(entry.size || 0);
        var existing = state.papers.find(function (paper) {
          return !paper.deletedAt && paper.sourceMeta && paper.sourceMeta.folderImportKey === key;
        });
        if (existing || seen[key]) { duplicates.push(existing || seen[key]); continue; }
        var paperId = uid();
        try {
          var stored = await desktop.storeAttachment({ paperId: paperId, path: entry.path, existing: [] });
          if (!stored || stored.error || !stored.path) throw new Error(stored && stored.error || T('附件复制失败'));
          var paper = { id: paperId, entryType: 'misc',
            title: entry.name.replace(/\.[^.]+$/, '').trim() || entry.name,
            folderIds: folderId ? [folderId] : [], sourceMeta: { folderImportKey: key },
            attachments: [{ id: attachmentUid(), kind: window.LitModel.attachmentKindForFile(entry.name) || 'other',
              fileName: entry.name, path: stored.path }] };
          drafts.push(paper);
          seen[key] = paper;
        } catch (error) { failures++; }
      }
      duplicates.forEach(function (paper) {
        if (folderId && (paper.folderIds || []).indexOf(folderId) === -1) paper.folderIds.push(folderId);
      });
      var result = pdfPapers.length || drafts.length ? addPapers(pdfPapers.concat(drafts), {}) : null;
      if (!result && duplicates.length) save();
      renderAll();
      if (!await waitForLocalSave()) throw new Error(T('导入结果未能保存到本地'));
      toast(T('✓ 文档导入完成：新增 {added} 个、重复 {duplicates} 个、失败 {failed} 个', {
        added: result ? result.added : 0,
        duplicates: duplicates.length + (result ? result.merged : 0), failed: failures
      }));
      if (result) await finishImportedPdfs(result);
    } catch (error) { toast('⚠ ' + (error && error.message || error)); }
  }

  function handleFiles(fileList, folderId) {
    var files = Array.prototype.slice.call(fileList);
    var pdfs = files.filter(function (f) { return /\.pdf$/i.test(f.name); });
    var bibs = files.filter(function (f) { return /\.(bib|bibtex|txt)$/i.test(f.name); });
    var riss = files.filter(function (f) { return /\.ris$/i.test(f.name); });
    var xmls = files.filter(function (f) { return /\.xml$/i.test(f.name); });
    var jsons = files.filter(function (f) { return /\.json$/i.test(f.name); });
    if (!pdfs.length && !bibs.length && !riss.length && !xmls.length && !jsons.length) {
      toast(T('支持 .bib / .ris / .pdf / .json 文件'));
      return;
    }
    bibs.forEach(function (f) {
      f.text().then(function (text) { importBibText(text, folderId); }).catch(function () { toast(T('⚠ 读取 ') + f.name + T(' 失败')); });
    });
    riss.forEach(function (f) {
      f.text().then(function (text) { importRisText(text, folderId); }).catch(function () { toast(T('⚠ 读取 ') + f.name + T(' 失败')); });
    });
    xmls.forEach(function (f) {
      f.text().then(function (text) {
        if (/<records[\s>]/i.test(text)) toast(T('暂不支持 EndNote XML：请在 EndNote 中「导出为 RIS」后再导入'));
        else toast(T('无法识别的 XML 格式（支持 .bib / .ris / .json / .pdf）'));
      }).catch(function () { toast(T('⚠ 读取 ') + f.name + T(' 失败')); });
    });
    jsons.forEach(function (f) {
      f.text().then(importJsonText).catch(function () { toast(T('⚠ 读取 ') + f.name + T(' 失败')); });
    });
    if (pdfs.length) importPdfFiles(pdfs, folderId);
  }

  function handleDesktopFiles(files, folderId) {
    var pdfs = [];
    files.forEach(function (f) {
      if (f.error) { toast(T('⚠ 读取 ') + f.name + T(' 失败：') + f.error); return; }
      if (f.extension === '.pdf') pdfs.push({ name: f.name, path: f.path });
      else if (f.extension === '.json') importJsonText(f.text || '');
      else if (f.extension === '.ris') importRisText(f.text || '', folderId);
      else if (f.extension === '.xml') {
        if (/<records[\s>]/i.test(f.text || '')) toast(T('暂不支持 EndNote XML：请在 EndNote 中「导出为 RIS」后再导入'));
        else toast(T('无法识别的 XML 格式（支持 .bib / .ris / .json / .pdf）'));
      }
      else if (/^\.(bib|bibtex|txt)$/i.test(f.extension)) importBibText(f.text || '', folderId);
    });
    if (pdfs.length) importPdfFiles(pdfs, folderId);
  }

  // ---------- 补全 ----------
  /* 顶栏「一键补全」是开关式交互（同期刊分区补查）：点一下开始，跑时点一下暂停，
   * 暂停中点一下继续；旁边的 ✕ 按钮随时中断。每篇查过（无论命中与否）都记入
   * 24h 台账（localStorage），所以中断/重启后再点 = 从上次没查过的地方接着来，
   * 不会把刚查过的整批重查一遍；台账里全查过时会询问是否强制重查。
   * 批量菜单对选中条目的补全是显式指令：不做台账跳过（强制重查）。 */
  var enrichLedger = window.LitEnrich.createAttemptLedger({
    get: function () {
      try { return JSON.parse(localStorage.getItem('litboard.enrichAttempts') || '{}'); }
      catch (e) { return null; }
    },
    set: function (map) {
      try { localStorage.setItem('litboard.enrichAttempts', JSON.stringify(map)); } catch (e) { /* 只在内存记账 */ }
    }
  });

  var enrichRun = null; // { ctl:{paused,aborted,wake}, targets, done, ok }

  function setEnrichUi() {
    var btn = $('#btn-enrich');
    var stop = $('#btn-enrich-stop');
    if (!btn) return;
    var icon = btn.querySelector('use');
    var run = enrichRun;
    if (!run) {
      btn.disabled = false;
      setBtnLabel(btn, T('一键补全'));
      btn.title = T('用 OpenAlex、Semantic Scholar、Crossref 补全元数据（跳过近 24h 查过的，从上次进度继续）');
      if (icon) icon.setAttribute('href', '#lb-i-sparkle');
      if (stop) stop.hidden = true;
      return;
    }
    setBtnLabel(btn, (run.ctl.paused ? T('已暂停 ') : T('补全中 ')) + run.done + '/' + run.targets.length);
    btn.title = run.ctl.paused ? T('补全已暂停，点击继续') : T('点击暂停补全');
    if (icon) icon.setAttribute('href', run.ctl.paused ? '#lb-i-play' : '#lb-i-pause');
    if (stop) stop.hidden = false;
  }

  /** 筛选手动可补全的条目。 */
  function needsManualMetadata(paper) {
    return !paper.deletedAt && (paper.citations == null || !paper.venue || !paper.authors?.length ||
      !String(paper.abstract || '').trim() || !!(paper.doi && window.LitModel.abstractPreviewStatus(paper)));
  }

  function startEnrichRun(targets, startToastPrefix) {
    targets = targets.filter(needsManualMetadata).map(function (p) { return Object.assign({}, p); });
    if (!targets.length) { toast(T('所有文献信息已完整 ✓')); return; }
    // ctl.signal 进 enrichBatch 链：✕ 中断时在飞 HTTP 请求也经跨进程通道一并中止，
    // 不再留它们跑满 15s 主进程超时兜底（白白占用 API 限流配额）
    var controller = typeof AbortController === 'function' ? new AbortController() : null;
    enrichRun = { ctl: { paused: false, aborted: false, fillMissing: true, signal: controller && controller.signal }, targets: targets, done: 0, ok: 0 };
    enrichRun.abortHttp = controller ? function () { controller.abort(); } : function () {};
    setEnrichUi();
    if (startToastPrefix) toast(startToastPrefix + targets.length + T(' 篇…（顶栏按钮可暂停，✕ 中断）'));
    var run = enrichRun;
    window.LitEnrich.enrichBatch(targets, function (done, total, paper, patch) {
      enrichLedger.mark(paper.id);
      if (enrichRun !== run) return; // 已被新一轮取代（理论到不了：新一轮前必先置空）
      run.done = done;
      if (patch && applyPatch(paper, patch)) run.ok++;
      setEnrichUi();
      if (done % 5 === 0 || done === total) { save(); renderAll(); }
    }, run.ctl).then(function () {
      var finished = enrichRun === run ? run : null;
      enrichRun = null;
      setEnrichUi();
      save(); renderAll();
      if (finished) {
        toast(finished.ctl.aborted
          ? T('已中断补全：') + finished.done + '/' + finished.targets.length + T('，命中的 ') + finished.ok + T(' 篇已保留，再点「一键补全」从断点继续')
          : T('✓ 补全完成：') + finished.ok + '/' + finished.targets.length + T(' 篇命中'));
      }
      if (drawerId) openDrawer(drawerId);
    });
  }

  function enrichAll() {
    var run = enrichRun;
    if (run) {
      run.ctl.paused = !run.ctl.paused;
      run.ctl.wake();
      setEnrichUi();
      if (run.ctl.paused) save(); // 暂停瞬间把在飞请求拿到的结果落盘，别随进程丢掉
      toast(run.ctl.paused
        ? T('已暂停补全：') + run.done + '/' + run.targets.length + T('（再点一下继续）')
        : T('继续补全：') + run.done + '/' + run.targets.length);
      return;
    }
    var incomplete = state.papers.filter(needsManualMetadata);
    if (!incomplete.length) { toast(T('所有文献信息已完整 ✓')); return; }
    var targets = incomplete.filter(function (p) { return !enrichLedger.isRecent(p.id); });
    if (!targets.length) {
      dlgConfirm(T('重新补全'), T('这 ') + incomplete.length + T(' 篇在近 24 小时内都尝试过联网补全（未全部命中）。要忽略记录、强制重新查询吗？'), T('强制重查')).then(function (yes) {
        if (!yes || enrichRun) return; // 等待确认期间可能已开了别的补全任务
        incomplete.forEach(function (p) { enrichLedger.clear(p.id); });
        startEnrichRun(incomplete);
      });
      return;
    }
    startEnrichRun(targets);
  }

  function abortEnrich() {
    var run = enrichRun;
    if (!run) return;
    run.ctl.aborted = true;
    run.ctl.paused = false;
    run.ctl.wake();
    if (run.abortHttp) run.abortHttp();
  }

  /* 导入收尾的静默后台富化：对本批「无 DOI 且无 venue/年份」的新条目跑联网补全。
   * - 复用 enrichLedger 24h 台账（近期查过未命中的自动跳过，不会无限重试）；
   * - 不占用顶栏「一键补全」按钮状态、无任何提示（命中结果随 save+renderAll 静默出现）；
   * - 用户此刻正开着显式补全任务时不抢跑（两批并发只会互相放大限流）。 */
  function enrichImportedInBackground(papers) {
    if (!window.LitEnrich || !window.LitEnrich.enrichBatch || enrichRun) return;
    var targets = (papers || []).filter(function (p) {
      return p && !p.deletedAt && !p.doi && !p.venue && p.year == null && !enrichLedger.isRecent(p.id);
    }).map(function (p) { return Object.assign({}, p); });
    if (!targets.length) return Promise.resolve();
    var touched = false;
    var enrichedIds = [];
    return window.LitEnrich.enrichBatch(targets, function (done, total, paper, patch) {
      enrichLedger.mark(paper.id);
      if (patch && applyPatch(paper, patch)) {
        touched = true;
        enrichedIds.push(paper.id);
        if (done % 5 === 0 || done === total) { save(); renderAll(); }
      }
    }, { paused: false, aborted: false }).then(function () {
      if (touched) {
        save(); renderAll();
        if (integrationConfig && integrationConfig.autoRenameOnImport && enrichedIds.length) {
          return autoRenamePdfs(enrichedIds.map(getById).filter(Boolean).flatMap(function (p) {
            return pdfRenameTargets(p.id, p.attachments);
          }));
        }
      }
    }).catch(function () { /* 静默：导入主流程已成功，后台补全失败不打扰 */ });
  }

  /** 在当前条目逐字段写回，核对摘要的请求快照。 */
  function applyPatch(snapshot, patch) {
    var paper = getById(snapshot.id);
    if (!paper || paper.deletedAt || paper.doi !== snapshot.doi) return null;
    var changed = window.LitModel.fillMissingAuthors(paper, patch.authorsFromApi);
    if (paper.citations == null && patch.citations != null) {
      paper.citations = patch.citations;
      paper.citationSource = patch.citationSource || patch.source || '';
      paper.citationUpdatedAt = patch.enrichedAt || new Date().toISOString();
      changed = true;
    }
    var exact = patch.matchedDoi && patch.matchedDoi.toLowerCase() === String(paper.doi).toLowerCase();
    if (paper.abstract === snapshot.abstract && patch.abstract && (!String(paper.abstract || '').trim() ||
        (exact && window.LitModel.canCompleteAbstract(paper, patch.abstract)))) {
      paper.abstract = patch.abstract;
      if (paper.sourceMeta) delete paper.sourceMeta.abstractPreview;
      changed = true;
    }
    if (patch.year != null && paper.year == null) { paper.year = patch.year; changed = true; }
    ['venue', 'doi', 'volume', 'issue', 'pages', 'publisher', 'issn', 'isbn', 'oaUrl', 'openalexId'].forEach(function (key) {
      if (!paper[key] && patch[key]) { paper[key] = patch[key]; changed = true; }
    });
    if (!changed) return paper;
    window.LitModel.touch(paper);
    var norm = window.LitModel.normalizePaper(paper, uid);
    state.papers[state.papers.indexOf(paper)] = norm;
    return norm;
  }

  const { download, stamp, exportJson, exportCsv, exportBib, exportRis, exportCslJson, exportDocx, exportPdfs } = window.LitAppModules.exports.create({
    T, desktop, state, toast, primaryAttachment, STATUS_LABEL
  });

  const { quickAdd, openEditModal, parseAuthorInput, saveEditModal, applyPaperEdits } = window.LitAppModules.paperEditor.create({
    T, state, $, uid, toast, save, addPapers, getById, makeSnapshot, commitUndo, renderAll,
    organizePaperAttachments, refreshFolderJournalRanks, openDrawer,
    get drawerId() { return drawerId; }
  });

  const { stripHtml, renderCslCitation, openCiteModal } = window.LitAppModules.citation.create({
    T, $, toast, copyToClipboard, getById
  });

  var pdfTabs = [];              // [{ paper, attachment, page, scale, layout, rotation, scrollTop }]
  var pdfOpenRequest = 0;
  var pdfThumbsObserver = null;
  var pdfOutlineRows = [];
  const { pdfState, PDF_SIDE_WIDTH_KEY, PDF_SIDE_COLLAPSED_KEY, pdfReadingElapsed, pausePdfReadingTimer,
    startPdfReadingTimer, persistReadPos, saveReadPos, pdfAttachment, syncViewerAnnotations,
    annotationsForAttachment, stashPdfTab, setPdfPageLocked, renderPdfTabs } = window.LitAppModules.pdfTabsView.create({
    T, desktop, $, debounce, save, renderAll, primaryAttachment, epubState, persistEpubReadPos, stashEpubTab,
    switchEpubTab, closeEpubTab, epubTtsStop, switchPdfTab, closePdfTab,
    get epubTabs() { return epubTabs; },
    get drawerId() { return drawerId; },
    get pdfTabs() { return pdfTabs; },
    get pdfOpenRequest() { return pdfOpenRequest; },
    set pdfOpenRequest(value) { pdfOpenRequest = value; },
    get hidePdfTranslation() { return hidePdfTranslation; }
  });

  function activatePdfTab(tab) {
    ++pdfOpenRequest;
    pausePdfReadingTimer();
    setPdfPageLocked(true);
    if (!$('#epub-overlay').hidden) { stashEpubTab(); persistEpubReadPos.flush(); epubTtsStop(); hideEpubSelPopover(); $('#epub-overlay').hidden = true; }
    $('#pdf-overlay').hidden = false;
    if (pdfState.handle) { pdfState.handle.cancel(); pdfState.handle = null; }
    pdfState.paper = tab.paper;
    pdfState.attachment = tab.attachment || pdfAttachment(tab.paper, '');
    pdfState.attachmentId = pdfState.attachment ? pdfState.attachment.id : '';
    pdfState.currentPage = tab.page || 1;
    pdfState.pageCount = 0;
    pdfState.scale = tab.scale || 1.35;
    pdfState.layout = tab.layout || 'single';
    pdfState.rotation = tab.rotation || 0;
    pdfState.searchResults = [];
    pdfState.searchMatches = [];
    pdfState.searchIndex = -1;
    $('#pdf-title').textContent = (tab.paper.title || tab.paper.pdfFileName || 'PDF') +
      (pdfState.attachment && pdfState.attachment.fileName ? ' · ' + pdfState.attachment.fileName : '');
    recordPaperRead(tab.paper);
    syncReadingDrawer(tab.paper);
    refreshAgentChips(); // R19：切标签 = 换了正在读的文献
    renderPdfAnnotations();
    renderPdfNoteEditor();
    renderPdfViewer();
    renderPdfTabs();
    if (tab.scrollTop) {
      var restoringHandle = pdfState.handle;
      restoringHandle.promise.then(function () {
        if (pdfState.handle === restoringHandle && tab.scrollTop) $('#pdf-scroll').scrollTop = tab.scrollTop;
      }).catch(function () {});
    }
  }

  function switchPdfTab(key) {
    ++pdfOpenRequest;
    if (!$('#pdf-overlay').hidden && pdfState.paper && pdfState.attachmentId &&
        pdfState.paper.id + ':' + pdfState.attachmentId === key) return;
    stashPdfTab();
    var tab = pdfTabs.find(function (t) { return t.key === key; });
    if (tab) activatePdfTab(tab);
  }

  function hidePdfOverlay() {
    ++pdfOpenRequest;
    pausePdfReadingTimer();
    savePdfAnnotationComment.flush();
    if (pdfState.handle) { pdfState.handle.cancel(); pdfState.handle = null; }
    if (pdfThumbsObserver) { pdfThumbsObserver.disconnect(); pdfThumbsObserver = null; }
    $('#pdf-scroll').querySelectorAll('canvas').forEach(function (c) { c.width = 0; c.height = 0; });
    $('#pdf-thumbs').querySelectorAll('canvas').forEach(function (c) { c.width = 0; c.height = 0; });
    $('#pdf-scroll').innerHTML = '';
    $('#pdf-outline').innerHTML = '';
    $('#pdf-thumbs').innerHTML = '';
    pdfOutlineRows = [];
    hidePdfTranslation();
    setPdfPageLocked(false);
    $('#pdf-overlay').hidden = true;
    pdfState.paper = null;
    pdfState.attachment = null;
    pdfState.attachmentId = '';
    pdfState.pageCount = 0;
    pdfTabs = [];
    renderPdfTabs();
    refreshAgentChips(); // R19：阅读层关了，上下文回落列表焦点
  }

  function closePdfTab(key) {
    var idx = -1;
    for (var i = 0; i < pdfTabs.length; i++) if (pdfTabs[i].key === key) { idx = i; break; }
    if (idx === -1) return;
    var wasActive = pdfState.paper && pdfTabs[idx].key === (pdfState.paper.id + ':' + pdfState.attachmentId);
    if (wasActive) persistReadPos(pdfState.paper.id);
    pdfTabs.splice(idx, 1);
    if (!pdfTabs.length) {
      if (epubTabs.length) {
        pausePdfReadingTimer();
        // PDF 标签清空但还有 EPUB 标签：收起 PDF overlay，切到 EPUB
        if (pdfState.handle) { pdfState.handle.cancel(); pdfState.handle = null; }
        hidePdfTranslation();
        $('#pdf-scroll').innerHTML = '';
        $('#pdf-overlay').hidden = true;
        pdfState.paper = null;
        pdfState.attachment = null;
        pdfState.attachmentId = '';
        activateEpubTab(epubTabs[epubTabs.length - 1]);
        return;
      }
      hidePdfOverlay();
      return;
    }
    if (wasActive) activatePdfTab(pdfTabs[Math.max(0, idx - 1)]);
    else renderPdfTabs();
  }

  /* 阶段四：记录阅读时间（不进内容签名，不触发同步脏写；轻量落盘） */
  function recordPaperRead(paper) {
    if (!paper || !desktop || !desktop.recordRead) return;
    var now = Date.now();
    if (paper.lastReadAt && now - Number(paper.lastReadAt) < 60000) return;
    paper.lastReadAt = now;
    desktop.recordRead({ paperId: paper.id, at: now }).catch(function () {});
  }

  function openPdfViewer(paper, attachmentId) {
    organizePaperAttachments(paper && paper.id);
    var attachment = pdfAttachment(paper, attachmentId);
    if (!desktop || !attachment || !attachment.path) { toast(T('没有可阅读的本地 PDF 附件')); return; }
    var request = ++pdfOpenRequest;
    var tabKey = paper.id + ':' + attachment.id;
    if (!$('#pdf-overlay').hidden && pdfState.paper && pdfState.paper.id + ':' + pdfState.attachmentId === tabKey) return;
    if (!$('#pdf-overlay').hidden) stashPdfTab();
    recordPaperRead(paper);
    var tab = pdfTabs.find(function (t) { return t.key === tabKey; });
    if (tab) { activatePdfTab(tab); return; }
    if (pdfTabs.length >= 8) { toast(T('最多同时打开 8 个 PDF')); return; }
    tab = { key: tabKey, paper: paper, attachment: attachment };
    pdfTabs.push(tab);
    renderPdfTabs();
    function activateIfCurrent() {
      if (request === pdfOpenRequest && pdfTabs.indexOf(tab) !== -1) activatePdfTab(tab);
    }
    if (desktop.getSetting) {
      desktop.getSetting('readpos:' + paper.id + ':' + attachment.id).then(function (pos) {
        if (!pos) return desktop.getSetting('readpos:' + paper.id);
        return pos;
      }).catch(function () { return null; }).then(function (pos) {
        if (pos && pdfTabs.indexOf(tab) !== -1) {
          tab.page = pos.page || 1;
          tab.scale = pos.scale || 1.35;
          tab.layout = pos.layout || 'single';
          tab.rotation = pos.rotation || 0;
          tab.scrollTop = pos.scrollTop || 0;
        }
        activateIfCurrent();
      });
    } else {
      activateIfCurrent();
    }
  }

  var savePdfAnnotationComment = debounce(function () { save(); }, 600);
  var runPdfSearch = debounce(function () { performPdfSearch(false); }, 350);
  var pdfSelectionFrame = 0;
  // Ctrl+滚轮缩放两段式：每个滚轮刻度立即走 zoomPreview——只改 CSS（旧位图拉伸、
  // 文本/链接/批注层 transform 等比跟随），零重绘零光栅，手势期间跟手不卡帧；
  // 停顿 160ms 后 settle 走一次完整 relayout 出清晰位图。旧实现每 80ms 一档
  // 全量重排 + 主线程同步光栅，连续缩放必然掉帧。
  function previewPdfWheelZoom(direction) {
    var next = Math.max(0.6, Math.min(3, Math.round((pdfState.scale + direction * 0.1) * 100) / 100));
    if (next === pdfState.scale) return;
    pdfState.scale = next;
    updatePdfViewUi();
    var current = pdfState.handle;
    if (current && current.zoomPreview) current.zoomPreview(next); // 文档未就绪时静默失败，settle 兜底
  }
  var settlePdfWheelZoom = debounce(function () {
    applyPdfViewChange(); // 预览已就位，此处补一次原位重排出清晰页
  }, 160);
  function applyPdfWheelZoom(direction) {
    previewPdfWheelZoom(direction);
    settlePdfWheelZoom();
  }
  function annotationUid() { return 'a' + Math.random().toString(36).slice(2, 10) + Date.now().toString(36); }

  function updatePdfPageUi(page, total) {
    pdfState.currentPage = page || 1;
    pdfState.pageCount = total || pdfState.pageCount || 0;
    $('#pdf-page-number').value = pdfState.currentPage;
    $('#pdf-page-number').max = Math.max(1, pdfState.pageCount);
    $('#pdf-page-total').textContent = '/ ' + pdfState.pageCount;
    $('#pdf-page-prev').disabled = pdfState.currentPage <= 1;
    $('#pdf-page-next').disabled = pdfState.currentPage >= pdfState.pageCount;
    markPdfThumb(pdfState.currentPage);
    markPdfOutline(pdfState.currentPage);
    saveReadPos();
    refreshAgentChips(); // R19：chip 上的「第 N 页」跟随翻页
  }

  var ocrBusy = false;
  const { hideOcrBanner, detectScannedPdf, ocrPdfPages } = window.LitAppModules.pdfOcr.create({
    T, desktop, $, toast, primaryAttachment, pdfState,
    get ocrBusy() { return ocrBusy; },
    set ocrBusy(value) { ocrBusy = value; }
  });

  const { markPdfOutline, renderPdfOutline, markPdfThumb, renderPdfThumbs, setPdfSideVisible, selectPdfSideTab } = window.LitAppModules.pdfSidebar.create({
    T, $, $all, pdfState, PDF_SIDE_COLLAPSED_KEY,
    get pdfThumbsObserver() { return pdfThumbsObserver; },
    set pdfThumbsObserver(value) { pdfThumbsObserver = value; },
    get pdfOutlineRows() { return pdfOutlineRows; },
    set pdfOutlineRows(value) { pdfOutlineRows = value; },
    get goToPdfPage() { return goToPdfPage; }
  });

  const { updatePdfViewUi, applyPdfViewChange, renderPdfViewer, renderPdfAnnotations, revealPdfAnnotation,
    focusPdfAnnotation } = window.LitAppModules.pdfView.create({
    T, $, esc, maybeImportPdfAnnotations, pdfState, startPdfReadingTimer, saveReadPos, annotationsForAttachment,
    updatePdfPageUi, detectScannedPdf, renderPdfOutline, renderPdfThumbs,
    get pdfThumbsObserver() { return pdfThumbsObserver; },
    set pdfThumbsObserver(value) { pdfThumbsObserver = value; },
    get pdfOutlineRows() { return pdfOutlineRows; },
    set pdfOutlineRows(value) { pdfOutlineRows = value; },
    get onPdfSheetRendered() { return onPdfSheetRendered; },
    get performPdfSearch() { return performPdfSearch; }
  });

  var excerptDlg = null; // { paper, colorFilter, tagFilter, checked: {id:bool} }
  const { initReaderNotePanels, currentPdfNote, renderPdfNoteEditor, openExcerptDialog, renderExcerptDialog,
    confirmExcerptDialog } = window.LitAppModules.excerpts.create({
    T, $, esc, debounce, toast, save, notesForPaper, topicNotes, findNote, createNote, findAnnotationAnywhere,
    annotationQuote, addAnnotationsToNote, epubState, renderEpubNoteEditor, exportNoteToWord, dlgPrompt,
    pdfState, annotationsForAttachment, openNoteEditor,
    get epubNotePanel() { return epubNotePanel; },
    set epubNotePanel(value) { epubNotePanel = value; },
    get pdfNotePanel() { return pdfNotePanel; },
    set pdfNotePanel(value) { pdfNotePanel = value; },
    get excerptDlg() { return excerptDlg; },
    set excerptDlg(value) { excerptDlg = value; }
  });

  /* ---- litboard:// 出处定位（应用内点击 + 系统协议拉起）；EPUB 批注走 epubcfi 分支 ---- */
  function openPdfAt(target) {
    if (!target || !target.paperId) return;
    var paper = getById(target.paperId);
    if (!paper) { toast(T('文献不存在（可能已删除）：') + target.paperId); return; }
    if (target.epubcfi) {
      var epubAtt = epubAttachment(paper, target.attachmentId || '');
      if (!epubAtt) { toast('《' + paper.title + T('》没有可定位的 EPUB 附件')); return; }
      openEpubViewer(paper, epubAtt.id, target.epubcfi);
      if (target.annotationId) {
        var triesAnn = 0;
        var timerAnn = setInterval(function () {
          triesAnn++;
          var ready = epubState.paper === paper && epubState.attachmentId === epubAtt.id && epubState.api;
          if (!ready && triesAnn <= 60) return;
          clearInterval(timerAnn);
          if (ready && annotationsForAttachment(paper, epubAtt).some(function (a) { return a.id === target.annotationId; })) {
            renderEpubAnnotations(target.annotationId);
          }
        }, 100);
      }
      return;
    }
    var attachment = pdfAttachment(paper, target.attachmentId || '');
    if (target.attachmentId && !attachment) { toast(T('指定附件不存在或已移除：') + target.attachmentId); return; }
    if (!attachment || !attachment.path) { toast('《' + paper.title + T('》指定附件没有本地 PDF 文件')); return; }
    openPdfViewer(paper, attachment.id);
    var tries = 0;
    var timer = setInterval(function () {
      tries++;
      var ready = pdfState.paper === paper && pdfState.attachmentId === attachment.id && pdfState.handle;
      if (!ready && tries <= 60) return;
      clearInterval(timer);
      if (!ready) return;
      if (target.annotationId) {
        var found = annotationsForAttachment(paper, attachment).some(function (a) { return a.id === target.annotationId; });
        if (found) {
          focusPdfAnnotation(target.annotationId);
        } else {
          if (target.page) goToPdfPage(target.page);
          toast(T('来源批注已删除') + (target.page ? T('（已定位到所在页）') : ''));
        }
      } else if (target.page) {
        goToPdfPage(target.page);
      }
    }, 100);
  }

  function parseLitboardHref(href) {
    try {
      var url = new URL(String(href || ''));
      if (url.protocol !== 'litboard:') return null;
      if (url.hostname.toLowerCase() !== 'open') return null;
      var match = /^\/paper\/([A-Za-z0-9_-]{1,120})$/.exec(url.pathname);
      if (!match) return null;
      var validId = function (value) { return /^[A-Za-z0-9_-]{1,120}$/.test(String(value || '')) ? String(value) : ''; };
      var page = Number(url.searchParams.get('page'));
      return {
        paperId: match[1],
        attachmentId: validId(url.searchParams.get('attachment')),
        annotationId: validId(url.searchParams.get('annotation')),
        epubcfi: String(url.searchParams.get('epubcfi') || '').slice(0, 2000),
        page: Number.isFinite(page) && page > 0 ? Math.trunc(page) : 0
      };
    } catch (e) { return null; }
  }

  /** 用系统关联的程序打开已登记的输出文件。 */
  function openOutputLink(url) {
    if (desktop && desktop.agentOpenOutput) desktop.agentOpenOutput(url).catch(error => toast(T('打开文件失败：') + String(error.message || error)));
  }

  function handleLitboardClick(event) {
    var anchor = event.target && event.target.closest ? event.target.closest('a[href^="litboard://"]') : null;
    if (!anchor) return;
    event.preventDefault();
    var href = anchor.getAttribute('href');
    if (window.LitAgentOutputs.parse(href)) { openOutputLink(href); return; }
    var target = parseLitboardHref(href);
    if (target) openPdfAt(target);
  }

  /* ---- 富文本编辑器入口（阶段三下半） ---- */
  function openNoteEditor(note) {
    if (!window.LitNoteEditor) { toast(T('编辑器未加载')); return; }
    if (!note) { toast(T('请先选择或新建一篇笔记')); return; }
    window.LitNoteEditor.open({
      note: note,
      papers: state.papers.filter(function (p) { return !p.deletedAt; }),
      onSave: function (saved) {
        window.LitModel.touch(saved);
        save();
        renderPdfNoteEditor();
        toast(T('✓ 笔记已保存（富文本）'));
      },
      prompt: dlgPrompt,
      pick: dlgPick,
      confirmDiscard: dlgConfirm,
      pickImage: function () {
        if (!desktop || !desktop.chooseFiles) return Promise.resolve(null);
        return desktop.chooseFiles({ filters: [{ name: T('图片'), extensions: ['png', 'jpg', 'jpeg', 'gif', 'svg', 'webp'] }] })
          .then(function (files) { return files && files[0] ? { path: files[0] } : null; });
      },
      citationLabel: function (paper) {
        return (paper.authors && paper.authors.length ? String(paper.authors[0]).split(',')[0] : T('匿名')) +
          (paper.year ? ', ' + paper.year : '') + ' · ' + String(paper.title || '').slice(0, 40);
      }
    });
  }

  /* ---- 可视化查询构建器（阶段四余项；生成文本与搜索框共享同一求值逻辑） ---- */
  // 阶段四尾巴：撤销/重做入口（按钮 + Ctrl+Z / Ctrl+Y / Ctrl+Shift+Z）
  $('#btn-undo').addEventListener('click', undoOnce);
  $('#btn-redo').addEventListener('click', redoOnce);
  document.addEventListener('keydown', function (e) {
    if (!(e.ctrlKey || e.metaKey)) return;
    var key = String(e.key || '').toLowerCase();
    if (key !== 'z' && key !== 'y') return;
    var target = e.target;
    var tag = target && target.tagName ? target.tagName : '';
    var inEditable = tag === 'INPUT' || tag === 'TEXTAREA' || (target && target.isContentEditable);
    if (inEditable) return; // 输入框内交给原生撤销
    if (key === 'y' || e.shiftKey) { e.preventDefault(); redoOnce(); }
    else { e.preventDefault(); undoOnce(); }
  });
  updateUndoUi();

  /* ---- 阶段六切片：PDF 朗读（本机 speechSynthesis）+ 网页快照安全阅读 ---- */
  /* 网页快照安全阅读：禁脚本（sandbox 空值）、禁远端资源（CSP default-src none） */
  function openSnapshotViewer(filePath, title) {
    var readBytes = desktop && (desktop.readFileBytes || desktop.readBytes);
    if (!readBytes) { toast(T('快照阅读需要桌面版')); return; }
    readBytes.call(desktop, filePath).then(function (bytes) {
      var html = new TextDecoder('utf-8').decode(bytes);
      var csp = '<meta http-equiv="Content-Security-Policy" content="default-src \'none\'; style-src \'unsafe-inline\'; img-src data: blob:; font-src data:;">';
      html = /<head[^>]*>/i.test(html) ? html.replace(/<head[^>]*>/i, function (m) { return m + csp; }) : csp + html;
      $('#snapshot-title').textContent = title || '';
      $('#snapshot-frame').srcdoc = html;
      $('#snapshot-mask').hidden = false;
    }).catch(function (e) { toast(T('⚠ 快照读取失败：') + (e && e.message || e)); });
  }

  // EPUB 阅读器工具栏（阶段六）
  $('#epub-close').addEventListener('click', closeEpubViewer);
  $('#epub-external').addEventListener('click', function () {
    if (epubState.attachment && desktop) desktop.openPath(epubState.attachment.path).then(function (err) { if (err) toast(T('⚠ 无法打开：') + err); });
  });
  $('#epub-toc-toggle').addEventListener('click', function () {
    var side = $('#epub-side');
    side.hidden = !side.hidden;
    this.setAttribute('aria-pressed', String(!side.hidden));
  });
  $('#epub-prev').addEventListener('click', function () { if (epubState.api) epubState.api.prev(); });

  var epubSearchState = { query: '', matches: [], index: -1, seq: 0 };
  function updateEpubSearchUi() {
    var countEl = $('#epub-search-count');
    var prevEl = $('#epub-search-prev');
    var nextEl = $('#epub-search-next');
    var hasQuery = !!epubSearchState.query;
    var total = epubSearchState.matches.length;
    if (prevEl) prevEl.hidden = !total;
    if (nextEl) nextEl.hidden = !total;
    if (countEl) {
      countEl.hidden = !hasQuery;
      countEl.textContent = total ? ((epubSearchState.index + 1) + '/' + total) : T('无结果');
    }
  }
  function goToEpubSearchResult(delta) {
    if (!epubState.api || !epubSearchState.matches.length) return;
    var total = epubSearchState.matches.length;
    epubSearchState.index = (epubSearchState.index + delta + total) % total;
    updateEpubSearchUi();
    epubState.api.highlightSearchMatch(epubSearchState.matches[epubSearchState.index]);
  }
  /** 关闭或切书时作废上一轮搜索及定时器。 */
  function resetEpubSearch(query) {
    clearTimeout(epubSearchTimer);
    ++epubSearchState.seq;
    epubSearchState.matches = [];
    epubSearchState.index = -1;
    epubSearchState.query = '';
    $('#epub-search').value = query || '';
    updateEpubSearchUi();
  }

  function performEpubSearch(rawQuery, startIndex) {
    var q = String(rawQuery != null ? rawQuery : ($('#epub-search') && $('#epub-search').value) || '').trim();
    epubSearchState.query = q;
    epubSearchState.matches = [];
    epubSearchState.index = -1;
    var seq = ++epubSearchState.seq;
    var api = epubState.api;
    if (api) api.clearSearchHighlight();
    if (!q || !api) {
      updateEpubSearchUi();
      return;
    }
    return api.search(q, { startIndex: startIndex }).then(function (hits) {
      if (seq !== epubSearchState.seq) return;
      epubSearchState.matches = hits || [];
      epubSearchState.index = epubSearchState.matches.length ? 0 : -1;
      updateEpubSearchUi();
      if (epubSearchState.index >= 0) return api.highlightSearchMatch(epubSearchState.matches[0]);
    }).catch(function () {
      if (seq !== epubSearchState.seq) return;
      epubSearchState.matches = [];
      epubSearchState.index = -1;
      updateEpubSearchUi();
    });
  }
  var epubSearchTimer = null;
  if ($('#epub-search')) {
    $('#epub-search').addEventListener('input', function () {
      clearTimeout(epubSearchTimer);
      epubSearchTimer = setTimeout(function () { performEpubSearch(); }, 220);
    });
    $('#epub-search').addEventListener('keydown', function (e) {
      if (e.key === 'Enter') {
        e.preventDefault();
        if (epubSearchState.matches.length) goToEpubSearchResult(e.shiftKey ? -1 : 1);
        else performEpubSearch();
      } else if (e.key === 'Escape') {
        this.value = '';
        performEpubSearch('');
      }
    });
  }
  if ($('#epub-search-prev')) $('#epub-search-prev').addEventListener('click', function () { goToEpubSearchResult(-1); });
  if ($('#epub-search-next')) $('#epub-search-next').addEventListener('click', function () { goToEpubSearchResult(1); });
  function focusEpubSearch(e) {
    if ((e.ctrlKey || e.metaKey) && String(e.key || '').toLowerCase() === 'f' && !$('#epub-overlay').hidden && $('#epub-search')) {
      e.preventDefault();
      $('#epub-search').focus();
      $('#epub-search').select();
    }
  }
  document.addEventListener('keydown', focusEpubSearch);
  $('#epub-next').addEventListener('click', function () { if (epubState.api) epubState.api.next(); });
  $('#epub-font-minus').addEventListener('click', function () {
    epubState.fontSize = window.LitEpub.stepFontSize(epubState.fontSize, -1);
    applyEpubPrefs();
    stashEpubTab();
  });
  $('#epub-font-plus').addEventListener('click', function () {
    epubState.fontSize = window.LitEpub.stepFontSize(epubState.fontSize, 1);
    applyEpubPrefs();
    stashEpubTab();
  });
  $('#epub-theme').addEventListener('click', function () {
    epubState.theme = window.LitEpub.stepTheme(epubState.theme, 1);
    applyEpubPrefs();
    stashEpubTab();
    toast(T('主题：') + { light: T('明亮'), sepia: T('羊皮纸'), dark: T('暗黑') }[epubState.theme]);
  });
  $('#epub-tts').addEventListener('click', epubTtsToggle);
  $('#epub-annotations-toggle').addEventListener('click', function () {
    var panel = $('#epub-annotations');
    panel.hidden = !panel.hidden;
    this.setAttribute('aria-pressed', String(!panel.hidden));
  });
  $('#epub-sel-close').addEventListener('click', hideEpubSelPopover);
  // 进度条点击跳转（locations 就绪精确跳转，否则退 spine 章节）
  $('#epub-progress').addEventListener('click', function (e) {
    if (!epubState.api) return;
    var rect = this.getBoundingClientRect();
    var pct = (e.clientX - rect.left) / Math.max(1, rect.width) * 100;
    epubState.api.seek(pct);
  });
  // EPUB 批注（阶段六切片 3）
  $('#epub-add-highlight').addEventListener('click', function () { createEpubAnnotation('highlight'); });
  $('#epub-add-note').addEventListener('click', function () {
    if (!epubState.pendingSelection) return;
    dlgPrompt(T('添加批注'), T('批注内容'), '').then(function (comment) {
      if (comment == null) return;
      createEpubAnnotation('note', comment.trim());
    });
  });
  $('#epub-annotation-colors').addEventListener('click', function (e) {
    var color = e.target.closest('[data-epub-color]');
    if (!color) return;
    epubState.annotationColor = color.dataset.epubColor;
    $all('#epub-annotation-colors .pdf-color').forEach(function (button) { button.classList.toggle('active', button === color); });
  });
  $('#epub-annotation-list').addEventListener('click', function (e) {
    var removeButton = e.target.closest('[data-delete-annotation]');
    if (removeButton) {
      var id = removeButton.dataset.deleteAnnotation;
      var annotations = epubState.paper && epubState.paper.pdfAnnotations || [];
      var index = annotations.findIndex(function (item) { return item.id === id; });
      if (index === -1) return;
      var removed = annotations[index];
      var undoBefore = makeSnapshot({ papers: [epubState.paper.id] });
      annotations.splice(index, 1);
      detachEpubRenditionAnnotation(removed);
      commitUndo(T('删除批注'), undoBefore, { papers: [epubState.paper.id] });
      save(); renderEpubAnnotations();
      toast(T('已删除批注（笔记中的摘录不受影响）'), 5000, { label: T('撤销'), fn: function () {
        if (!epubState.paper) return;
        epubState.paper.pdfAnnotations.splice(Math.min(index, epubState.paper.pdfAnnotations.length), 0, removed);
        epubState.paper.pdfAnnotations = window.LitModel.normalizePdfAnnotations(epubState.paper.pdfAnnotations);
        attachEpubRenditionAnnotation(removed);
        save(); renderEpubAnnotations(removed.id);
      } });
      return;
    }
    var toNoteButton = e.target.closest('[data-annotation-to-note]');
    if (toNoteButton) {
      if (!epubState.paper) return;
      var annId = toNoteButton.dataset.annotationToNote;
      var source = epubState.paper.pdfAnnotations.find(function (item) { return item.id === annId; });
      if (!source) return;
      var note = currentEpubNote() || createNote(epubState.paper.id, '');
      var added = addAnnotationsToNote(note, [source], epubState.paper);
      if (added) {
        if (epubNotePanel) epubNotePanel.setCurrentId(note.id);
        renderEpubNoteEditor();
        toast(T('✓ 已加入「') + (note.title || T('笔记')) + T('」（可在预览中点 ↩ 定位）'));
      }
      return;
    }
    var tagChip = e.target.closest('[data-annotation-tag-remove]');
    if (tagChip) {
      if (!epubState.paper) return;
      var tagAnn = epubState.paper.pdfAnnotations.find(function (item) { return item.id === tagChip.dataset.annotationTagRemove; });
      if (!tagAnn) return;
      var undoBeforeTag = makeSnapshot({ papers: [epubState.paper.id] });
      tagAnn.tags = (tagAnn.tags || []).filter(function (tag) { return tag !== tagChip.dataset.tag; });
      tagAnn.updatedAt = Date.now();
      epubState.paper.pdfAnnotations = window.LitModel.normalizePdfAnnotations(epubState.paper.pdfAnnotations);
      commitUndo(T('批注移除标签'), undoBeforeTag, { papers: [epubState.paper.id] });
      save(); renderEpubAnnotations(tagAnn.id);
      return;
    }
    if (e.target.closest('textarea') || e.target.closest('input')) return;
    var item = e.target.closest('[data-annotation-id]');
    if (item) focusEpubAnnotation(item.dataset.annotationId);
  });
  $('#epub-annotation-list').addEventListener('keydown', function (e) {
    var input = e.target.closest('[data-annotation-tag-input]');
    if (!input || e.key !== 'Enter') return;
    e.preventDefault();
    if (!epubState.paper) return;
    var tagAnn = epubState.paper.pdfAnnotations.find(function (item) { return item.id === input.dataset.annotationTagInput; });
    var tag = input.value.trim();
    if (!tagAnn || !tag) return;
    var undoBefore = makeSnapshot({ papers: [epubState.paper.id] });
    tagAnn.tags = (tagAnn.tags || []).concat([tag]);
    tagAnn.updatedAt = Date.now();
    epubState.paper.pdfAnnotations = window.LitModel.normalizePdfAnnotations(epubState.paper.pdfAnnotations);
    commitUndo(T('批注加标签'), undoBefore, { papers: [epubState.paper.id] });
    save(); renderEpubAnnotations(tagAnn.id);
  });
  $('#epub-annotation-list').addEventListener('input', function (e) {
    var input = e.target.closest('[data-annotation-comment]');
    if (!input || !epubState.paper) return;
    var annotation = epubState.paper.pdfAnnotations.find(function (item) { return item.id === input.dataset.annotationComment; });
    if (!annotation) return;
    annotation.comment = input.value;
    annotation.updatedAt = Date.now();
    saveEpubAnnotationComment();
  });
  $('#epub-annotations-to-note').addEventListener('click', function () {
    if (epubState.paper) openExcerptDialog(epubState.paper);
  });
  $('#epub-annotations-all-note').addEventListener('click', function () {
    if (!epubState.paper) return;
    var annotations = annotationsForAttachment(epubState.paper, epubState.attachment);
    if (!annotations.length) { toast(T('本篇还没有批注')); return; }
    var note = createNote(epubState.paper.id, '《' + epubState.paper.title + T('》批注笔记'));
    var n = addAnnotationsToNote(note, annotations.slice(), epubState.paper);
    if (epubNotePanel) epubNotePanel.setCurrentId(note.id);
    renderEpubNoteEditor();
    toast(T('✓ 已生成批注笔记（') + n + T(' 条摘录）'));
  });
  window.addEventListener('resize', function () {
    if (!$('#epub-overlay').hidden && epubState.api) epubState.api.resize();
  });
  $('#snapshot-close').addEventListener('click', function () {
    $('#snapshot-mask').hidden = true;
    $('#snapshot-frame').srcdoc = '';
  });

  const { createPdfAnnotation, positionPdfTranslation, hidePdfTranslation, setTranslatorAutoTranslate,
    showPdfTranslationSelection, translatePdfSelection } = window.LitAppModules.pdfSelection.create({
    T, desktop, $, toast, save, makeSnapshot, commitUndo, scheduleAutoWriteBack, pdfState, syncViewerAnnotations,
    annotationUid, renderPdfAnnotations,
    get TRANSLATOR_NAMES() { return TRANSLATOR_NAMES; },
    get readingViewport() { return readingViewport; },
    get refreshAgentChips() { return refreshAgentChips; }
  });

  const { closePdfViewer, pdfSearchPanelOpen, zoomPdf, togglePdfLayout, rotatePdf, fitPdfWidth, goToPdfPage,
    onPdfSheetRendered, goToPdfSearchResult, bindPdfSearchOption, performPdfSearch } = window.LitAppModules.pdfFind.create({
    T, $, $all, pdfState, saveReadPos, hidePdfOverlay, closePdfTab, updatePdfPageUi, applyPdfViewChange
  });

  const { mergeGroupIntoState, renderDedupeModal } = window.LitAppModules.deduplication.create({
    T, state, $, svgUse, uid, toast, save, remapAnnotationAttachments, renderAll, STATUS_LABEL, closeDrawer,
    get drawerId() { return drawerId; }
  });

  // ---------- 批量补全 ----------
  function bulkEnrich(papers) {
    if (enrichRun) { toast(T('正在补全中…（顶栏按钮可暂停，✕ 中断）')); return; }
    if (!papers.length) return;
    startEnrichRun(papers, T('正在补全选中的 '));
  }

  // ---------- 示例数据 ----------
  var DEMO = [
    { title: 'Attention Is All You Need', authors: ['Ashish Vaswani', 'Noam Shazeer', 'Niki Parmar'], year: 2017, venue: 'NeurIPS', doi: '10.48550/arXiv.1706.03762', tags: [T('深度学习'), T('经典')], status: 'reading', rating: 5, entryType: 'inproceedings' },
    { title: 'Deep Residual Learning for Image Recognition', authors: ['Kaiming He', 'Xiangyu Zhang', 'Shaoqing Ren', 'Jian Sun'], year: 2016, venue: 'CVPR', doi: '10.1109/CVPR.2016.90', tags: [T('深度学习'), T('经典')], status: 'reading', rating: 5, entryType: 'inproceedings' },
    { title: 'Highly accurate protein structure prediction with AlphaFold', authors: ['John Jumper', 'Richard Evans'], year: 2021, venue: 'Nature', doi: '10.1038/s41586-021-03819-2', tags: ['AI for Science'], status: 'reading', rating: 0 },
    { title: 'Language Models are Few-Shot Learners', authors: ['Tom B. Brown', 'Benjamin Mann'], year: 2020, venue: 'NeurIPS', doi: '10.48550/arXiv.2005.14165', tags: [T('深度学习'), 'LLM'], status: 'unread', rating: 0, entryType: 'inproceedings' },
    { title: 'A survey on evaluation of large language models', authors: ['Yupeng Chang', 'Xu Wang'], year: 2024, venue: 'ACM TIST', doi: '10.1145/3641289', tags: ['LLM', T('综述')], status: 'unread', rating: 0 }
  ];

  function loadDemo() {
    var r = addPapers(DEMO);
    toast(T('✓ 已载入 ') + r.added + T(' 篇示例，点「一键补全」试试联网获取摘要和被引数'));
    renderAll();
  }

  // ---------- 坚果云 / Zotero 同步 ----------
  var syncBusy = false;
  var libraryLoadFailed = false; // 本地库最近一次读取失败时置位：阻止联网同步，防止把空库传上云端
  var autoSyncEnabled = true; // 「内容变化时自动同步」开关；关闭后仅手动「立即同步」/对照应用触发
  var integrationConfig = null;
  var dataPathInfo = null;
  var nutstoreSyncTimer = null;
  var TRANSLATOR_HELP = {
    volc: {
      name: T('火山翻译（免费接口）'),
      free: true,
      url: 'https://translate.volcengine.com',
      label: T('火山翻译网页版'),
      note: T('字节跳动火山翻译网页端接口，国内直连、无需凭据，默认服务商。')
    },
    tencent: {
      name: T('腾讯交互翻译（免费接口）'),
      free: true,
      url: 'https://transmart.qq.com',
      label: T('腾讯交互翻译官网'),
      note: T('腾讯 TranSmart 交互翻译网页端接口，国内直连、无需凭据。')
    },
    google: {
      name: T('谷歌翻译（免费接口）'),
      free: true,
      url: 'https://translate.google.com',
      label: T('谷歌翻译网页版'),
      note: T('网页版免费接口，长文本自动按句分块；大陆网络需自行配置代理。')
    },
    cnki: {
      name: T('CNKI 学术翻译（免费接口）'),
      free: true,
      url: 'https://dict.cnki.net',
      label: T('CNKI 学术翻译网页版'),
      note: T('中国知网学术翻译，学术术语友好、自动中英互译；单次约 800 字自动分块，被限流时到网页版过一次人机验证。')
    },
    mymemory: {
      name: T('MyMemory 翻译记忆库（免费接口）'),
      free: true,
      url: 'https://mymemory.translated.net',
      label: T('MyMemory 官网'),
      note: T('翻译记忆库匹配，匿名每日约 5000 字符配额，超配额请明日再用或换其他服务商。')
    },
    qwen: {
      name: 'Qwen / DashScope',
      url: 'https://help.aliyun.com/zh/model-studio/get-api-key',
      label: T('阿里云百炼控制台'),
      note: T('申请 DashScope API Key；默认模型为 qwen-mt-plus。')
    },
    aliyun: {
      name: T('阿里云机器翻译'),
      url: 'https://help.aliyun.com/zh/machine-translation/getting-started/activate-machine-translation-for-developers',
      label: T('机器翻译开通文档'),
      note: T('先开通机器翻译，再创建 AccessKey，凭据格式为 AccessKey ID@AccessKey Secret。')
    },
    openai: {
      name: 'OpenAI',
      url: 'https://platform.openai.com/api-keys',
      label: 'OpenAI API keys',
      note: T('创建 API Key；默认模型为 gpt-4o-mini。')
    },
    deepseek: {
      name: 'DeepSeek',
      url: 'https://platform.deepseek.com/api_keys',
      label: 'DeepSeek API keys',
      note: T('创建 API Key；默认模型为 deepseek-chat。')
    }
  };
  var TRANSLATOR_NAMES = {
    volc: T('火山翻译'),
    tencent: T('腾讯交互翻译'),
    google: T('谷歌翻译'),
    cnki: T('CNKI 学术翻译'),
    mymemory: 'MyMemory',
    qwen: 'Qwen',
    aliyun: T('阿里云机器翻译'),
    openai: 'OpenAI',
    deepseek: 'DeepSeek'
  };

  /* 云端对照弹窗开着（有待决议计划）期间，自动同步不得插队：后台同步一旦落库，
   * 应用前快照守卫必拦（用户看到「点了应用没反应」，原因还藏在遮罩下的状态行里）；
   * 若同步自己撞出冲突，带回的新计划会把整窗重渲、清掉用户正在做的选择。
   * 手动「立即同步」是显式意图，不走此闸。 */
  function remotePlanDialogOpen() {
    var mask = $('#sync-remote-plan-mask');
    return !!mask && !mask.hidden;
  }

  var bibAutoExportTimer = null, bibPendingPapers = null, bibPathEditing = false;
  var bibWriteChain = Promise.resolve(true);

  /** 串行写入，后发快照最后落盘。 */
  function writeBibSnapshot(target, papers, explicit) {
    var content = papers.filter(function (p) { return p && !p.deletedAt; })
      .map(function (p) { return window.LitBib.paperToBibtex(p); }).join('\n\n') + '\n';
    bibWriteChain = bibWriteChain.then(function () {
      return desktop.writeBib({ filePath: target, content: content });
    }).then(function (res) {
      if (!res || res.error) throw new Error(res && res.error || T('未知错误'));
      if (explicit) toast(T('✓ 已导出 .bib 到 ') + target);
      return true;
    }).catch(function (e) {
      toast(T('⚠ .bib 同步失败：') + e.message);
      return false;
    });
    return bibWriteChain;
  }

  /** 手动导出以当前表单的路径为准。 */
  function exportBibToConfiguredPath(explicit) {
    if (!desktop || !desktop.writeBib || !window.litboardSqliteReady || libraryLoadFailed) return Promise.resolve(false);
    var target = $('#sync-bib-export-path').value.trim();
    if (!target) { toast(T('请先选择自动同步 .bib 路径')); return Promise.resolve(false); }
    return writeBibSnapshot(target, state.papers, explicit);
  }

  /** 冲刷已确认的库快照，并等待写入完成。 */
  function flushBibAutoExport() {
    clearTimeout(bibAutoExportTimer);
    bibAutoExportTimer = null;
    var target = integrationConfig && integrationConfig.bibExportPath;
    if (bibPathEditing || !target || libraryLoadFailed) { bibPendingPapers = null; return bibWriteChain.then(function () { return true; }); }
    if (!bibPendingPapers) return bibWriteChain;
    var papers = bibPendingPapers;
    bibPendingPapers = null;
    return writeBibSnapshot(target, papers, false);
  }

  /** 数据成功落库后合并连续导出请求。 */
  function scheduleBibAutoExport(papers) {
    clearTimeout(bibAutoExportTimer);
    bibPendingPapers = null;
    if (!desktop || !desktop.writeBib || libraryLoadFailed || !window.litboardSqliteReady) return;
    if (bibPathEditing || !integrationConfig || !integrationConfig.bibExportPath) return;
    bibPendingPapers = papers;
    bibAutoExportTimer = setTimeout(flushBibAutoExport, 1500);
  }

  /** 关闭前依次等改名、SQLite 与 BibTeX。 */
  async function flushBeforeClose() {
    await flushSyncAutoSave();
    if (renameQueue) await renameQueue.idle();
    if (!await waitForLocalSave()) return T('部分修改未成功写入数据库。仍要退出会丢失这些未落库的修改（本机草稿与最近一次完整数据仍在磁盘上）。');
    if (await flushBibAutoExport()) return '';
    scheduleBibAutoExport(state.papers);
    return T('文献库已保存，但 .bib 文件写入失败。仍要退出吗？');
  }

  function scheduleNutstoreSync(force) {
    if (!desktop || !desktop.getIntegrationConfig) return;
    // 库未加载成功（含启动读取失败）：不排队联网同步，空工作区上传会清空云端
    if (libraryLoadFailed) return;
    // 关闭自动同步时忽略变化触发的调度；force 仅供进行中的同步收尾重排队
    if (!force && !autoSyncEnabled) return;
    clearTimeout(nutstoreSyncTimer);
    nutstoreSyncTimer = setTimeout(function () {
      nutstoreSyncTimer = null;
      if (syncBusy) { scheduleNutstoreSync(force); return; }
      if (remotePlanDialogOpen()) {
        // 对照弹窗开着：推迟重试（30s），编辑触发的同步意图不丢，弹窗关后自然续跑
        nutstoreSyncTimer = setTimeout(function () { nutstoreSyncTimer = null; scheduleNutstoreSync(force); }, 30000);
        return;
      }
      desktop.getIntegrationConfig().then(function (config) {
        integrationConfig = config;
        return performSync(config, true);
      }).catch(function () {});
    }, 1200);
  }

  var syncResumeTimer = null;
  /** 限流暂停后的到点续传（一次性）：属于完成被打断的同步，不受自动同步开关限制；
   *  应用重启后由 15 分钟周期同步兜底。上限 35 分钟防时钟漂移导致的长期定时器。 */
  function scheduleSyncResume(resumeAt) {
    if (!desktop || !desktop.getIntegrationConfig) return;
    clearTimeout(syncResumeTimer);
    var delay = Math.max(5000, Math.min(Number(resumeAt) - Date.now() + 5000, 35 * 60 * 1000));
    syncResumeTimer = setTimeout(function () {
      syncResumeTimer = null;
      if (syncBusy || remotePlanDialogOpen()) { scheduleSyncResume(resumeAt + 60000); return; }
      desktop.getIntegrationConfig().then(function (config) {
        integrationConfig = config;
        return performSync(config, true);
      }).catch(function () {});
    }, delay);
  }

  var syncFormLoaded = false;
  const { syncFormValue, secretInputValue, markRetainedKey, updateRankProviderFields, fillSyncForm,
    refreshEmbedUsageLine } = window.LitAppModules.settingsForm.create({
    T, desktop, state, $, $all, toast, copyToClipboard, scheduleBibAutoExport,
    get integrationConfig() { return integrationConfig; },
    set integrationConfig(value) { integrationConfig = value; },
    get bibPathEditing() { return bibPathEditing; },
    set bibPathEditing(value) { bibPathEditing = value; },
    get syncFormLoaded() { return syncFormLoaded; },
    set syncFormLoaded(value) { syncFormLoaded = value; },
    get refreshEmbedSourceHint() { return refreshEmbedSourceHint; },
    get agentProvidersDraft() { return agentProvidersDraft; },
    get agentProvidersActiveId() { return agentProvidersActiveId; },
    get loadAgentProviders() { return loadAgentProviders; },
    get agentProvidersForForm() { return agentProvidersForForm; },
    get updateTranslatorFields() { return updateTranslatorFields; }
  });

  var agentProvidersDraft = null;     // 未打开过设置时为 null：此时不提交清单，免得清空配置
  var agentProvidersActiveId = '';    // 当前生效的服务商（对话面板底部显示的就是它）
  var agentProviderSelected = '';     // 详情区正在编辑的服务商
  const { refreshEmbedSourceHint, refreshAgentDialectHint, AGENT_PRESET_HINTS, agentCfgMod, agentPresetOptions,
    loadAgentProviders, agentProviderDraft, agentProvidersForForm, afterAgentProvidersSaved, agentKeyPlaceholder,
    agentProviderLabelOf, renderAgentProviderList, renderAgentModelList } = window.LitAppModules.providerList.create({
    T, $, esc, secretInputValue,
    get integrationConfig() { return integrationConfig; },
    get agentProvidersDraft() { return agentProvidersDraft; },
    set agentProvidersDraft(value) { agentProvidersDraft = value; },
    get agentProvidersActiveId() { return agentProvidersActiveId; },
    set agentProvidersActiveId(value) { agentProvidersActiveId = value; },
    get agentProviderSelected() { return agentProviderSelected; },
    set agentProviderSelected(value) { agentProviderSelected = value; },
    get renderAgentProviderDetail() { return renderAgentProviderDetail; },
    get selectAgentModel() { return selectAgentModel; },
    get removeAgentModel() { return removeAgentModel; }
  });

  const { renderAgentProviderDetail, selectAgentModel, removeAgentModel, addAgentProvider } = window.LitAppModules.providerDetail.create({
    T, desktop, $, esc, toast, dlgConfirm, markRetainedKey, refreshAgentDialectHint, AGENT_PRESET_HINTS,
    agentCfgMod, agentPresetOptions, agentProviderDraft, agentKeyPlaceholder, agentProviderLabelOf,
    renderAgentProviderList, renderAgentModelList,
    get agentProvidersDraft() { return agentProvidersDraft; },
    set agentProvidersDraft(value) { agentProvidersDraft = value; },
    get agentProvidersActiveId() { return agentProvidersActiveId; },
    set agentProvidersActiveId(value) { agentProvidersActiveId = value; },
    get agentProviderSelected() { return agentProviderSelected; },
    set agentProviderSelected(value) { agentProviderSelected = value; },
    get setSyncInlineStatus() { return setSyncInlineStatus; },
    get queueSyncAutoSave() { return queueSyncAutoSave; },
    get flushSyncAutoSave() { return flushSyncAutoSave; }
  });

  const { bindAgentSettings } = window.LitAppModules.agentSettings.create({
    T, desktop, $, toast, dlgConfirm, secretInputValue, refreshEmbedUsageLine, refreshEmbedSourceHint,
    addAgentProvider, applyResearchProposals,
    get setSyncInlineStatus() { return setSyncInlineStatus; },
    get queueSyncAutoSave() { return queueSyncAutoSave; }
  });

  const { syncReadingRail, readingViewport, watchReadingRail, currentReadingContext, currentPdfSelectionContext,
    currentEpubSelectionContext, refreshAgentChips } = window.LitAppModules.readerContext.create({
    RIGHT_SIDEBAR_COLLAPSED_KEY, $, rafThrottle, epubState, pdfState
  });

  function initAgentUi() {
    if (!window.LitAgentUi || !desktop || !desktop.agentChat) return;
    LitAgentUi.init({
      desktop: desktop,
      getPapers: function () { return state.papers; },
      getPaperById: function (id) {
        return state.papers.filter(function (p) { return p.id === id; })[0] || null;
      },
      getPapersInFolder: function (folderId) {
        return state.papers.filter(function (p) {
          return !p.deletedAt && (p.folderIds || []).indexOf(folderId) !== -1;
        });
      },
      /* 正在读的文献与位置（PDF 页码 / EPUB 进度）；无阅读层时返回 null */
      getCurrentReading: function () { return currentReadingContext(); },
      /* 阅读器当前划词选区（PDF 文字 + 页码 / EPUB 文字 + CFI·章节·进度）；无选区时 null。
       * 两个阅读层互斥可见，各 getter 自守卫，按序取第一个命中的即可 */
      getCurrentSelection: function () { return currentPdfSelectionContext() || currentEpubSelectionContext(); },
      getCurrentPaper: function () {
        // R2：阅读层可见时以「正在读的那篇」为准（PDF/EPUB 标签切到谁就是谁），
        // 否则回落列表焦点——先开 A 再开 B 又切回 A 时，提问「这篇」必须指向 A，
        // 而不是列表焦点里最后点过的 B
        var reading = currentReadingContext();
        var id = (reading && reading.paper && reading.paper.id) ||
          state.focusId || Object.keys(state.selected)[0] || '';
        if (!id) return null;
        return state.papers.filter(function (p) { return p.id === id; })[0] || null;
      },
      collectionFolder: function (requested) {
        var id = collectionFolderId(requested, false);
        return { id, name: state.folders.find(folder => folder.id === id)?.name || T('未归档') };
      },
      getCurrentFolder: function () {
        var fid = state.activeFolderId;
        if (!fid || fid === 'all' || fid === 'unfiled' || fid === 'trash' || fid === 'recent') return null;
        var folder = state.folders.filter(function (f) { return f.id === fid; })[0];
        return folder ? folder.name : null;
      },
      prompt: function (title, value) { return dlgPrompt(title, '', '', value); },
      confirm: function (title, body) { return dlgConfirm(title, body); },
      showCtxMenu: showCtxMenu,
      toast: toast,
      /* 对话面板底部「管理模型…」：直接打开 设置 → 集成与服务 → AI 助手（服务商与模型） */
      openAgentSettings: function () { openSyncSettings('agent'); },
      /* M9 二期：收藏桥 / PDF 收入（供 agent 写类工具共用） */
      collectWorks: collectWorks,
      flushLocalFiles: waitForLocalSave,
      adoptFileAttachment: adoptFileAttachment,
      reviewFileEdit: function (preview, sessionTitle, stopped) {
        var title = preview.operation === 'create' ? T('审阅新建文件') : T('审阅文件修改');
        return dialogs.reviewFile(title, [sessionTitle, preview.title, preview.path].filter(Boolean).join('\n'), preview.diff, stopped);
      },
      importStagedPdfs: importStagedPdfs,
      /* M9 三期：引文网络面板（agent build_graph 工具的展示与快照出口）。
       * 组件按需加载（ensureGraphLibs）：首次调用注入 vis/graphgen/graphview 后再展示；
       * reopen 保持同步语义——库未加载 = 从未开过图，交给调用方走重建路径。 */
      openGraphPanel: function (data, title) {
        ensureGraphLibs().then(function () {
          window.LitGraphView.showData(data, title);
        }).catch(function (error) {
          toast('⚠ ' + (error && error.message || error));
        });
      },
      reopenGraphPanel: function () {
        return !!(window.LitGraphView && LitGraphView.reopen && LitGraphView.reopen());
      },
      saveGraphHtmlToSession: function (data, sessionId) {
        return ensureGraphLibs().then(function () {
          return window.LitGraphView.saveHtmlToSession(data, sessionId);
        }).catch(function () { return { file: '' }; });
      },
      /* M9-4：网页快照挂载（主进程已落盘 + 已入 pdf_fts，这里补附件记录并走 save 管线） */
      attachSnapshot: attachSnapshotFromResearch,
      /* M9-5（R11）：页面渲染生产端——MuPDF 离屏渲染指定页为 PNG（agent render_pdf_pages
       *  工具用）；agentui 只在 vision 模型时启用。
       *  R1：工具层传的已是 1 基物理页，renderPageToPng 也按 1 基消费——适配器不得再 +1
       *  （曾把请求的第 1 页渲染成第 2 页，末页则直接超界） */
      renderPageImage: function (input) {
        if (!window.LitPdf || !LitPdf.renderPageToPng || !input || !input.path) return Promise.resolve(null);
        return LitPdf.renderPageToPng(input.path, Math.max(1, Math.floor(Number(input.pageIndex) || 1)), input.scale);
      },
      /* 多页一次开文档（agent 视觉工具用）：逐页调用会为每页重读整份 PDF 并重新解析，
       *  大 PDF 上就是「渲染截图时整个界面卡住」——文档只开一次的批量口子在这里 */
      renderPagesImage: function (input) {
        if (!window.LitPdf || !LitPdf.renderPagesToPng || !input || !input.path) return Promise.resolve([]);
        return LitPdf.renderPagesToPng(input.path, input.pages, input.scale);
      },
      /* R19 临时全文链：按路径抽取 PDF 全文文本（agent read_work_fulltext 用；临时文件
       *  抽取完主进程即删）。与全文索引同一条 LitPdf.extractText 管线（MuPDF），
       *  页数/单页长度上限与 pdfsearch.extractPages 一致；带「第 N 页」标记供引用页码 */
      extractPdfTextByPath: function (filePath, options) {
        if (!window.LitPdf || !LitPdf.extractText || !desktop.readFileBytes || !filePath) return Promise.resolve(null);
        return Promise.resolve(window.LitPdf.load()).then(function () {
          return desktop.readFileBytes(filePath);
        }).then(function (bytes) {
          return LitPdf.extractText(filePath, new Uint8Array(bytes));
        }).then(function (result) {
          if (!result || !Array.isArray(result.pages)) return null;
          var pageTruncated = false;
          var extractedText = result.pages.slice(0, 400).map(function (text, idx) {
            var page = String(text || '');
            if (page.length > 200000) { pageTruncated = true; page = page.slice(0, 200000); }
            return page ? '【第 ' + (idx + 1) + ' 页】\n' + page : '';
          }).filter(Boolean).join('\n\n');
          if (options && options.withMetadata) return { text: extractedText.slice(0, 1000000), totalPages: result.pages.length, extractionTruncated: pageTruncated || result.pages.length > 400 || extractedText.length > 1000000 };
          return extractedText.slice(0, 1000000);
        });
      }
    });
  }

  const { ensureGraphLibs, openGraphForPapers, buildFolderGraph } = window.LitAppModules.graphPanel.create({
    T, desktop, state, toast
  });

  /* ===== M9 二期：调研库 → 正式库 收藏桥 ===== */

  function validFolderId(fid) {
    return fid && state.folders.some(function (f) { return f.id === fid; }) ? fid : '';
  }

  /** 已审批的收藏目标不随当前界面切换。 */
  function collectionFolderId(id, fixed) {
    if (!fixed) return validFolderId(id) || validFolderId(state.activeFolderId) || '';
    if (id && !validFolderId(id)) throw new Error(T('目标文件夹已不存在'));
    return id || '';
  }

  /** 调研行 → 正式库草稿（authors 取名字数组；researchIds 由调用方在入库后回写） */
  function workToDraft(w) {
    var types = { article: 'article', 'journal-article': 'article', review: 'article', preprint: 'preprint',
      'posted-content': 'preprint', book: 'book', 'book-chapter': 'incollection', 'proceedings-article': 'inproceedings',
      report: 'report', dataset: 'misc', 'master-thesis': 'mastersthesis', 'doctoral-thesis': 'phdthesis', dissertation: 'misc' };
    var sourceMeta = {};
    ['cnkiId', 'wanfangId', 'cqvipId', 'pubscholarId'].forEach(function (key) { if (w[key]) sourceMeta[key] = w[key]; });
    var fallback = Object.keys(sourceMeta).length ? 'misc' : 'article';
    return {
      title: w.title || '', date: w.pubdate || '', year: w.year || null, doi: w.doi || '',
      venue: w.sourceName || '', abstract: w.abstract || '',
      url: w.pageUrl || '', oaUrl: w.oaUrl || '', language: w.lang || '', sourceMeta: sourceMeta,
      entryType: Object.hasOwn(types, w.type) ? types[w.type] : fallback, originalType: w.type || '', key: '',
      authors: (w.authors || []).map(function (a) { return a && a.name ? a.name : String(a || ''); }).filter(Boolean)
    };
  }

  /** 回写调研身份，补存新来源编号和已核实的学位。 */
  function applyResearchIds(idList, researchId, draft) {
    var touched = false;
    idList.forEach(function (pid) {
      var paper = getById(pid);
      if (!paper) return;
      var ids = Array.isArray(paper.researchIds) ? paper.researchIds : [];
      var changed = ids.indexOf(researchId) === -1;
      if (changed) paper.researchIds = ids.concat([researchId]);
      Object.entries(draft && draft.sourceMeta || {}).forEach(function (pair) {
        if (!paper.sourceMeta) paper.sourceMeta = {};
        if (!paper.sourceMeta[pair[0]]) { paper.sourceMeta[pair[0]] = pair[1]; changed = true; }
      });
      if (draft && /^(master-thesis|doctoral-thesis|dissertation)$/.test(draft.originalType) &&
          ['misc', 'article', draft.entryType].includes(paper.entryType) &&
          ['', 'article', 'dissertation', draft.originalType].includes(paper.originalType || '') &&
          (paper.originalType !== draft.originalType || paper.entryType !== draft.entryType)) {
        paper.originalType = draft.originalType;
        paper.entryType = draft.entryType;
        changed = true;
      }
      if (changed) { window.LitModel.touch(paper); touched = true; }
    });
    return touched;
  }

  /**
   * M9-4：网页快照挂载（agent fetch_page 的 paperId 路径）。
   * 主进程已落盘 snapshot 目录 + 写入 pdf_fts；这里补附件记录、走 save 管线并刷新检索缓存。
   */
  async function attachSnapshotFromResearch(paperId, attachment) {
    var paper = getById(paperId);
    if (!paper || paper.deletedAt || !attachment || !attachment.id) return false;
    var attachments = Array.isArray(paper.attachments) ? paper.attachments : [];
    if (attachments.some(function (a) { return a && a.id === attachment.id; })) return false;
    attachments.push({
      id: attachment.id, kind: 'snapshot', fileName: attachment.fileName || '网页快照',
      path: attachment.path || '', fingerprint: attachment.fingerprint || ''
    });
    paper.attachments = attachments;
    window.LitModel.touch(paper);
    var norm = window.LitModel.normalizePaper(paper, uid);
    norm.id = paper.id;
    state.papers[state.papers.indexOf(paper)] = norm;
    if (!await save()) return false;
    // R07：只刷新渲染层 meta 缓存（主进程已 await 写完索引）——**不能**走
    // pdfSearchInvalidate({paperId})，那会连该文献 PDF 附件的已有索引一起删掉
    if (window.LitPdfSearch) LitPdfSearch.resetCache();
    renderAll();
    toast(T('✓ 网页快照已挂载，可全文检索'));
    return true;
  }

  /** 将主进程已提交的附件并入视图并触发同步。 */
  async function adoptFileAttachment(paperId, item) {
    var paper = getById(paperId);
    if (!paper || paper.deletedAt) return false;
    var existing = paper.attachments.find(function (att) { return att.id === item.id; });
    if (existing) { existing.syncSignature = ''; existing.fingerprint = ''; }
    else paper.attachments = paper.attachments.concat(item);
    window.LitModel.touch(paper);
    var saved = await save();
    renderAll();
    var current = drawerId === paperId && getById(paperId);
    if (current && !current.deletedAt) renderAttachments(current);
    return saved;
  }

  /** 去重收藏并返回每篇对应的正式库身份。 */
  async function collectConfirmedWorks(works, target) {
    var drafts = works.map(workToDraft);
    var r = addPapers(drafts, { folderId: target, researchWorks: works });
    var items = [];
    var touched = false;
    works.forEach(function (w, i) {
      var entry = r.indexMap[i];
      if (!entry) return;
      items.push({ workId: w.id, paperId: entry.id });
      touched = applyResearchIds([entry.id], w.id, drafts[i]) || touched;
    });
    if (touched) save();
    if (!await waitForLocalSave()) throw new Error(T('导入结果未能保存到本地'));
    renderAll();
    return { added: r.added, merged: r.merged, attached: r.attached, items: items };
  }

  /** 经既有收藏确认执行并复核取消状态。 */
  function collectWorks(workIds, folderId, opts) {
    if (!desktop || !desktop.researchGetWorks) return Promise.reject(new Error(T('需要桌面版')));
    var ids = (Array.isArray(workIds) ? workIds : []).map(String).filter(Boolean).slice(0, 50);
    if (!ids.length) return Promise.resolve({ added: 0, merged: 0 });
    return desktop.researchGetWorks(ids).then(function (works) {
      works = (works || []).filter(Boolean);
      if (!works.length) return { added: 0, merged: 0 };
      var target = collectionFolderId(folderId, opts && opts.approvalHandled);
      var folderName = target
        ? ((state.folders.filter(function (f) { return f.id === target; })[0] || {}).name || '')
        : T('未归档');
      var approval = opts && opts.approvalHandled ? Promise.resolve(true) : dlgConfirm(T('收藏到文献库'),
        T('将 ') + works.length + T(' 篇文献收藏到「') + folderName + T('」；已存在的自动去重合并。'),
        T('收藏'));
      return approval.then(function (yes) {
        if (!yes) return { canceled: true, added: 0, merged: 0 };
        if (opts && typeof opts.isCancelled === 'function' && opts.isCancelled()) {
          return { canceled: true, stopped: true, added: 0, merged: 0 };
        }
        return collectConfirmedWorks(works, target);
      });
    });
  }

  /** 调研暂存 PDF 先补内容指纹，复制前即可命中同文件，避免建出重复条目。 */
  function fingerprintStagedDrafts(pairs, isCancelled) {
    if (!window.LitPdf || !LitPdf.fingerprint) return Promise.resolve();
    var cursor = 0;
    function worker() {
      if (isCancelled && isCancelled()) return Promise.resolve();
      var pair = pairs[cursor++];
      if (!pair) return Promise.resolve();
      var attachment = pair.draft.attachments[0];
      return LitPdf.fingerprint(attachment.path).then(function (fingerprint) {
        if (/^[a-f0-9]{64}$/i.test(String(fingerprint || ''))) attachment.fingerprint = fingerprint.toLowerCase();
      }).catch(function () {}).then(worker);
    }
    return Promise.all([worker(), worker(), worker()]);
  }

  /** 查回去重后实际保留的 PDF 附件链接。 */
  function stagedPdfLinks(pairs, indexMap) {
    var files = [];
    pairs.forEach(function (pair, index) {
      var paper = indexMap[index] && getById(indexMap[index].id);
      var source = pair.draft.attachments[0];
      var att = paper && paper.attachments.find(a => a.kind === 'pdf' &&
        (a.id === source.id || a.path === source.path || (source.fingerprint && a.fingerprint === source.fingerprint)));
      if (att) files.push({ name: att.fileName, link: window.LitAgentOutputs.paperLink(paper.id, att.id) });
    });
    return files;
  }

  /** PDF 第二步：已暂存进受管目录的 PDF → 建/并条目挂附件（researchIds 同样回写）。
   *  opts.isCancelled：确认框与复制/哈希后的异步边界都需复核取消信号。 */
  function importStagedPdfs(storedList, folderId, opts) {
    if (!desktop || !desktop.researchGetWorks) return Promise.reject(new Error(T('需要桌面版')));
    var stored = (Array.isArray(storedList) ? storedList : []).filter(function (s) { return s && s.path; });
    if (!stored.length) return Promise.resolve({ added: 0, merged: 0 });
    var workIds = stored.map(function (s) { return s.workId; }).filter(Boolean);
    return desktop.researchGetWorks(workIds).then(function (works) {
      var workOf = {};
      (works || []).forEach(function (w) { [w.id].concat(w.previousIds || []).forEach(function (id) { workOf[id] = w; }); });
      // R06：draft 与 workId 的对应关系在构建时固定——收入后按输入序回写 researchIds，
      // 不按标题反查（同标题不同 workId 的研究会错误串联）
      var pairs = [];
      stored.forEach(function (s) {
        var w = workOf[s.workId];
        if (!w) return;
        var draft = workToDraft(w);
        draft.attachments = [{ id: attachmentUid(), kind: 'pdf', fileName: s.fileName || (s.path.split(/[\\/]/).pop()), path: s.path }];
        pairs.push({ draft: draft, work: w });
      });
      if (!pairs.length) return { added: 0, merged: 0 };
      var target = collectionFolderId(folderId, opts && opts.approvalHandled);
      var approval = opts && opts.approvalHandled ? Promise.resolve(true) : dlgConfirm(T('收入 PDF 到文献库'),
        T('将 ') + pairs.length + T(' 个 PDF 收入文献库（创建或合并条目并挂载附件）。'),
        T('收入'));
      return approval.then(function (yes) {
        if (!yes) return { canceled: true, added: 0, merged: 0 };
        if (opts && typeof opts.isCancelled === 'function' && opts.isCancelled()) {
          return { canceled: true, stopped: true, added: 0, merged: 0 };
        }
        return fingerprintStagedDrafts(pairs, opts && opts.isCancelled).then(function () {
          if (opts && typeof opts.isCancelled === 'function' && opts.isCancelled()) {
            return { canceled: true, stopped: true, added: 0, merged: 0 };
          }
          return storeImportedPdfFiles(pairs.map(function (pair) { return pair.draft; }), opts);
        }).catch(function (error) {
          if (opts && typeof opts.isCancelled === 'function' && opts.isCancelled()) {
            return { canceled: true, stopped: true, added: 0, merged: 0 };
          }
          throw error;
        }).then(function (staged) {
          if (staged && staged.canceled) return staged;
          if (opts && typeof opts.isCancelled === 'function' && opts.isCancelled()) {
            return { canceled: true, stopped: true, added: 0, merged: 0 };
          }
          var r = addPapers(pairs.map(pair => pair.draft), { folderId: collectionFolderId(target, true), researchWorks: pairs.map(pair => pair.work) });
          return waitForLocalSave().then(function (saved) {
            if (!saved) throw new Error(T('导入结果未能保存到本地'));
            var touched = false;
            pairs.forEach(function (pair, i) {
              var entry = (r.indexMap || [])[i];
              if (!entry) return;
              touched = applyResearchIds([entry.id], pair.work.id, pair.draft) || touched;
            });
            return touched ? save() : true;
          }).then(function (saved) {
            if (!saved) throw new Error(T('导入结果未能保存到本地'));
            return autoRenamePdfs(r.importedPdfs || []).then(function () {
              return backfillPdfFingerprints((r.addedIds || []).concat((r.matches || []).map(function (m) { return m.id; })));
            });
          }).then(function () {
            renderAll();
            // 新挂载的 PDF 排队建全文索引（reindex 只处理缺失或指纹变化的附件）。
            if (window.LitPdfSearch && LitPdfSearch.reindex) {
              var affectedIds = {};
              (r.addedIds || []).concat((r.matches || []).map(function (m) { return m.id; }))
                .forEach(function (pid) { affectedIds[pid] = true; });
              var affected = state.papers.filter(function (p) { return affectedIds[p.id]; });
              if (affected.length) LitPdfSearch.reindex(affected, function () {}).catch(function () {});
            }
            return { added: r.added || 0, merged: r.merged || 0, attached: r.attached || 0, files: stagedPdfLinks(pairs, r.indexMap || []) };
          });
        });
      });
    });
  }

  /** 补登记：应用主进程提案（paper.researchIds），返回应用条数 */
  function applyResearchProposals(proposals) {
    var list = Array.isArray(proposals) ? proposals : [];
    var touched = false;
    list.forEach(function (p) {
      if (p && p.paperId && p.researchId) touched = applyResearchIds([p.paperId], p.researchId) || touched;
    });
    if (touched) { save(); renderAll(); }
    return touched ? list.length : 0;
  }

  const { fillDataPathForm, updateTranslatorFields, setSyncInlineStatus, activateSyncGroup, openWordPanel,
    openBridgePanel, closeBridgePanel } = window.LitAppModules.settingsSections.create({
    T, desktop, $, $all, toast, TRANSLATOR_HELP, markRetainedKey,
    get wordPanel() { return wordPanel; },
    get integrationConfig() { return integrationConfig; },
    get dataPathInfo() { return dataPathInfo; },
    set dataPathInfo(value) { dataPathInfo = value; },
    get refreshBridgeStatus() { return refreshBridgeStatus; }
  });

  var appUpdateState = null;
  const { applyAppUpdate, describeUpdateStatus, checkForAppUpdate, renderTopbarVersion } = window.LitAppModules.updatePanel.create({
    T, desktop, $, toast,
    get appUpdateState() { return appUpdateState; },
    set appUpdateState(value) { appUpdateState = value; }
  });

  var bridgeTokenCache = '';
  const { openSyncSettings, chooseDataPath, applyDataPathChanges, saveSyncSettings, queueSyncAutoSave,
    flushSyncAutoSave, cancelSyncAutoSave, closeSyncSettings, refreshBridgeStatus } = window.LitAppModules.settingsDialog.create({
    T, desktop, state, $, readModalSizes, applyModalSize, toast, waitForLocalSave, refreshJournalRank,
    scheduleBibAutoExport, scheduleNutstoreSync, syncFormValue, fillSyncForm, afterAgentProvidersSaved,
    fillDataPathForm, setSyncInlineStatus, activateSyncGroup, currentTheme,
    get remotePlan() { return remotePlan; },
    get drawerId() { return drawerId; },
    get syncBusy() { return syncBusy; },
    get autoSyncEnabled() { return autoSyncEnabled; },
    set autoSyncEnabled(value) { autoSyncEnabled = value; },
    get integrationConfig() { return integrationConfig; },
    set integrationConfig(value) { integrationConfig = value; },
    get dataPathInfo() { return dataPathInfo; },
    get bibAutoExportTimer() { return bibAutoExportTimer; },
    get bibPendingPapers() { return bibPendingPapers; },
    set bibPendingPapers(value) { bibPendingPapers = value; },
    get bibPathEditing() { return bibPathEditing; },
    set bibPathEditing(value) { bibPathEditing = value; },
    get syncFormLoaded() { return syncFormLoaded; },
    get bridgeTokenCache() { return bridgeTokenCache; },
    set bridgeTokenCache(value) { bridgeTokenCache = value; },
    get refreshBackupStatus() { return refreshBackupStatus; },
    get refreshPdfIndexStats() { return refreshPdfIndexStats; }
  });

  const { refreshBackupStatus, chooseBackupDir, runBackupNow, restoreFromBackup, openBackupDir,
    refreshPdfIndexStats } = window.LitAppModules.backupPanel.create({
    T, desktop, state, $, dlgConfirm, dlgPick
  });

  function applySyncedWorkspace(value, skipNutstoreSync) {
    var saved = workspaceStore.applyIncoming(value, skipNutstoreSync); renderAll();
    if (drawerId && getById(drawerId)) openDrawer(drawerId);
    return saved;
  }

  const { mergeZoteroImport, mergeZoteroSnapshot } = window.LitAppModules.zoteroMerge.create({
    uid
  });

  const { setSyncIndicator, applyPortableConfigRuntime, performSync } = window.LitAppModules.syncRun.create({
    T, desktop, $, svgUse, toast, workspacePayload, showSyncConflicts, showRemotePlan, scheduleNutstoreSync,
    scheduleSyncResume, fillSyncForm, setSyncInlineStatus, applySyncedWorkspace,
    get workspaceStore() { return workspaceStore; },
    get remotePlan() { return remotePlan; },
    get autoWriteBack() { return autoWriteBack; },
    set autoWriteBack(value) { autoWriteBack = value; },
    get syncBusy() { return syncBusy; },
    set syncBusy(value) { syncBusy = value; },
    get libraryLoadFailed() { return libraryLoadFailed; },
    get integrationConfig() { return integrationConfig; },
    set integrationConfig(value) { integrationConfig = value; }
  });

  var creatingFolderParentId = '';
  function openFolderCreator(parentId) {
    creatingFolderParentId = parentId || '';
    var parent = state.folders.find(function (folder) { return folder.id === creatingFolderParentId; });
    $('#folder-create-parent').hidden = !parent;
    $('#folder-create-parent').textContent = parent ? T('新建于：') + folderPath(parent) : '';
    $('#folder-create-form').hidden = false;
    $('#folder-create-error').textContent = '';
    $('#folder-name-input').focus();
  }

  /* ---- 主题与界面语言（js/app/theme.js）：适配层 ---- */
  var theme = null;
  function initTheme() {
    if (!window.LitTheme) return;
    theme = window.LitTheme.create({
      T: T, $: $, svgUse: svgUse, toast: toast, showCtxMenu: showCtxMenu,
      renderAll: renderAll, renderPdfTabs: renderPdfTabs,
      desktop: function () { return desktop; },
      i18n: window.LitI18n
    });
  }
  function currentTheme() { return theme ? theme.current() : (localStorage.getItem('litboard.theme') || 'auto'); }
  function applyTheme(t) { if (theme) theme.apply(t); }
  function setTheme(t) { if (theme) theme.set(t); }
  function cycleTheme() { if (theme) theme.cycle(); }
  function showThemeMenu() { if (theme) theme.showMenu(); }
  function applyLanguage(value) { if (theme) theme.applyLanguage(value); }

  // ---------- 无边框窗口控制 ----------
  function setMaximizedUi(maximized) {
    document.body.classList.toggle('win-maximized', maximized);
    var maxBtn = $('#win-max');
    if (!maxBtn) return;
    var iconMax = maxBtn.querySelector('.win-icon-max');
    var iconRestore = maxBtn.querySelector('.win-icon-restore');
    if (iconMax) iconMax.hidden = maximized;
    if (iconRestore) iconRestore.hidden = !maximized;
    maxBtn.title = maximized ? T('还原') : T('最大化');
  }
  function initWindowControls() {
    if (!desktop || !desktop.windowMinimize) return;
    var controls = $('#window-controls');
    if (!controls) return;
    controls.hidden = false;
    $('#win-min').addEventListener('click', function () { desktop.windowMinimize(); });
    $('#win-max').addEventListener('click', function () { desktop.windowToggleMaximize(); });
    $('#win-close').addEventListener('click', function () { desktop.windowClose(); });
    if (desktop.windowIsMaximized) {
      desktop.windowIsMaximized().then(setMaximizedUi).catch(function () {});
    }
    if (desktop.onWindowMaximizeChanged) desktop.onWindowMaximizeChanged(setMaximizedUi);
    if (desktop.onSyncProgress) desktop.onSyncProgress(handleSyncProgress);
    // 双击拖拽区切换最大化（Windows 习惯）
    $('.topbar').addEventListener('dblclick', function (event) {
      if (event.target.closest('button, input, .menu, .window-controls')) return;
      desktop.windowToggleMaximize();
    });
  }

  // ---------- 事件绑定 ----------
  /** 依照原界面顺序初始化各组事件。 */
  function bindEvents() {
    bindSettings();
    bindIntegrations();
    const folderDrag = bindFolderTree();
    bindImports();
    bindDrops(folderDrag);
    bindExportActions();
    bindReaderActions();
    bindSearchActions();
    bindTableRows();
    bindBulkActions();
    bindGlobalShortcuts();
    bindDrawerFields();
    bindDrawerNotes();
    bindDrawerCommands();
  }

  /** 装配设置页和首选项。 */
  function bindSettings() {
    window.LitAppModules.settingsEvents.bind({
      T, desktop, applyFontScale, applyTableColumns, $, debounce, applyPaneSizes, setLeftSidebarCollapsed,
      setRightSidebarCollapsed, bindPaneResizer, readModalSizes, applyModalSize, bindModalResizer, toast,
      registerTopbarMenu, toggleTopbarMenu, initRemotePlan, setTranslatorAutoTranslate,
      exportBibToConfiguredPath, updateRankProviderFields, bindAgentSettings, updateTranslatorFields,
      activateSyncGroup, openWordPanel, openBridgePanel, closeBridgePanel, applyAppUpdate, checkForAppUpdate,
      openSyncSettings, chooseDataPath, applyDataPathChanges, queueSyncAutoSave, closeSyncSettings,
      refreshBridgeStatus, chooseBackupDir, runBackupNow, restoreFromBackup, openBackupDir, openFolderCreator,
      setTheme, applyLanguage,
      get fontScale() { return fontScale; },
      get syncBusy() { return syncBusy; },
      get appUpdateState() { return appUpdateState; }
    });
  }

  /** 装配集成服务。 */
  function bindIntegrations() {
    window.LitAppModules.integrationEvents.bind({
      T, desktop, state, $, toast, copyToClipboard, initZoteroWizard, showRemotePlan, initJournalRank,
      rankResultData, journalRankSummary, initQueryBuilder, initNoteExport, initWordPanel, dlgConfirm,
      TRANSLATOR_NAMES, scheduleSyncResume, syncFormValue, secretInputValue, setSyncInlineStatus,
      saveSyncSettings, queueSyncAutoSave, cancelSyncAutoSave, refreshPdfIndexStats, applySyncedWorkspace,
      mergeZoteroSnapshot, performSync,
      get syncBusy() { return syncBusy; },
      set syncBusy(value) { syncBusy = value; },
      get bridgeTokenCache() { return bridgeTokenCache; }
    });
  }

  /** 装配文件夹与目录拖动。 */
  function bindFolderTree() {
    window.LitAppModules.folderEvents.bind({
      T, state, $, folderUid, toast, save, folderTree, folderChildren, toggleFolder, selectFolder, deleteFolder,
      deleteFolders, renameFolder, buildFolderCtxItems, buildFolderCtxItemsMulti, buildLibraryCtxItems,
      showCtxMenu, chooseFolderImport, openFolderCreator,
      get creatingFolderParentId() { return creatingFolderParentId; },
      set creatingFolderParentId(value) { creatingFolderParentId = value; }
    });
    return window.LitFolderDrag.bind({
      list: $('#folder-list'),
      roots: [$('#folder-empty'), $('#library-nav [data-folder="all"]')],
      selected: () => state.activeFolderIds,
      folders: () => state.folders,
      expand: function (id) { if (state.collapsedFolders[id]) toggleFolder(id); },
      move: moveDraggedFolders
    });
  }

  /** 绑定导入和粘贴。 */
  function bindImports() {
    // 导入
    var pendingImportFolderId = '';
    var pendingPasteFolderId = '';
    $('#btn-import').addEventListener('click', function () {
      pendingImportFolderId = currentImportFolderId();
      if (desktop) {
        desktop.chooseImportFiles().then(function (files) {
          promptImportFolder(function (folderId) { handleDesktopFiles(files, folderId); }, pendingImportFolderId);
        }).catch(function (e) {
          toast(T('⚠ 选择文件失败：') + (e && e.message || e));
        });
      } else $('#file-input').click();
    });
    $('#file-input').addEventListener('change', function (e) {
      if (e.target.files.length) {
        var files = Array.prototype.slice.call(e.target.files);
        promptImportFolder(function (folderId) { handleFiles(files, folderId); }, pendingImportFolderId);
      }
      pendingImportFolderId = '';
      e.target.value = '';
    });
    $('#btn-demo').addEventListener('click', loadDemo);
    // M3 首次使用清单：四步引导（可跳过；跳过后空库只显示一行简版提示）
    $('#onboard-import').addEventListener('click', function () { $('#btn-import').click(); });
    $('#onboard-bridge').addEventListener('click', openBridgePanel);
    $('#onboard-skip').addEventListener('click', function () {
      try { localStorage.setItem(ONBOARD_DISMISS_KEY, '1'); } catch (e) {}
      renderTable();
    });

    // 导入目标文件夹选择
    $('#import-folder-ok').addEventListener('click', confirmImportFolder);
    $('#import-folder-cancel').addEventListener('click', cancelImportFolder);
    $('#import-folder-list').addEventListener('change', function (e) {
      if (e.target.name === 'import-folder') chosenImportFolderId = e.target.value;
    });
    $('#import-folder-list').addEventListener('click', function (e) {
      var toggle = e.target.closest('[data-toggle-import-folder]');
      if (!toggle) return;
      e.preventDefault();
      e.stopPropagation();
      var folderId = toggle.dataset.toggleImportFolder;
      importFolderCollapsed[folderId] = !isImportFolderCollapsed(folderId);
      renderImportFolderChooser(chosenImportFolderId);
    });

    $('#import-folder-filter').addEventListener('input', function () {
      renderImportFolderChooser(chosenImportFolderId);
    });
    $('#import-folder-filter').addEventListener('keydown', function (e) {
      if (e.key === 'Enter') { e.preventDefault(); confirmImportFolder(); }
    });

    // 粘贴 BibTeX
    $('#btn-paste').addEventListener('click', function () {
      pendingPasteFolderId = currentImportFolderId();
      $('#paste-mask').hidden = false;
      $('#paste-area').focus();
    });
    // 菜单按当前单选文件夹导入；右键菜单可指定具体落点。
    $('#more-import-folder').addEventListener('click', function () {
      chooseFolderImport(currentImportFolderId());
    });
    $('#more-stop-folder-import').addEventListener('click', function () {
      folderImportCancelled = true;
      toast(T('正在停止导入，已处理的文件会保留'));
    });
    $('#paste-cancel').addEventListener('click', function () { $('#paste-mask').hidden = true; });
    $('#paste-ok').addEventListener('click', function () {
      var text = $('#paste-area').value.trim();
      $('#paste-mask').hidden = true;
      $('#paste-area').value = '';
      if (text) promptImportFolder(function (folderId) { importBibText(text, folderId); }, pendingPasteFolderId);
      pendingPasteFolderId = '';
    });
  }

  /** 协调文件、文献和目录拖放。 */
  function bindDrops(folderDrag) {
    // 外部文件只接受明确的目标：文献行添附件，文件夹树导入目录/文档。
    var fileDropTr = null;
    function dragHasFiles(e) {
      var types = e.dataTransfer && e.dataTransfer.types;
      return !!(types && Array.prototype.indexOf.call(types, 'Files') !== -1);
    }
    function setFileDropTr(tr) {
      if (fileDropTr === tr) return;
      if (fileDropTr) fileDropTr.classList.remove('file-drop-target');
      fileDropTr = tr || null;
      if (fileDropTr) fileDropTr.classList.add('file-drop-target');
    }
    document.addEventListener('dragleave', function (e) {
      if (!dragHasFiles(e)) return;
      if (!fileDropTr || fileDropTr.contains(e.relatedTarget)) return;
      setFileDropTr(null);
    });
    document.addEventListener('dragover', function (e) {
      if (!dragHasFiles(e)) return;
      e.preventDefault();
      if (e.dataTransfer) e.dataTransfer.dropEffect = 'copy';
      var tr = (!desktop || !e.target.closest) ? null : e.target.closest('#table-body tr[data-id]');
      var paper = tr ? getById(tr.dataset.id) : null;
      if (paper && paper.deletedAt) { tr = null; paper = null; }
      setFileDropTr(tr);
      if (tr) {
        e.dataTransfer.dropEffect = 'copy';
      }
    });
    document.addEventListener('drop', function (e) {
      if (!dragHasFiles(e)) return;
      e.preventDefault();
      var tr = e.target.closest ? e.target.closest('#table-body tr[data-id]') : null;
      setFileDropTr(null);
      var paper = tr ? getById(tr.dataset.id) : null;
      if (paper && !paper.deletedAt && e.dataTransfer.files.length) {
        var clearBusy = toast(T('正在处理拖入的文件…'), 0);
        attachDroppedFiles(paper, Array.prototype.slice.call(e.dataTransfer.files)).catch(function (error) {
          toast('⚠ ' + (error && error.message || error));
        }).finally(clearBusy);
      } else {
        var clearImportBusy = toast(T('正在处理拖入的文件…'), 0);
        importExternalDrop(e, currentImportFolderId()).catch(function (error) {
          toast('⚠ ' + (error && error.message || error));
        }).finally(clearImportBusy);
      }
    });

    // OS 文件夹拖入左侧栏：悬停文件夹行 = 导入到该文件夹内部；列表空白/空态 = 根级导入
    //（拖入的文件夹本身建为对应位置的 LitBoard 文件夹，目录树走 folders 实体，见 importDroppedFolder）。
    // 与内部文件夹排序和条目归类互不干扰；stopPropagation
    // 截停本区域的 OS 文件拖放，防止 document 级落区把同一 drop 再处理一遍。
    var sidebarFileRow = null;
    function clearSidebarFileDrop() {
      if (sidebarFileRow) { sidebarFileRow.classList.remove('folder-file-drop'); sidebarFileRow = null; }
      $('#folder-list').classList.remove('folder-file-drop');
      $('#folder-empty').classList.remove('folder-file-drop');
      $('#library-nav [data-folder="all"]').classList.remove('folder-file-drop');
    }
    function sidebarFileDragOver(e) {
      if (folderDrag.active || dragPayloadIds) return;
      if (!dragHasFiles(e)) return;
      e.preventDefault();
      e.stopPropagation();
      var row = e.target.closest ? e.target.closest('.folder-item[data-folder]') : null;
      if (sidebarFileRow !== row) {
        if (sidebarFileRow) sidebarFileRow.classList.remove('folder-file-drop');
        sidebarFileRow = row || null;
        if (sidebarFileRow) sidebarFileRow.classList.add('folder-file-drop');
      }
      var inList = !row && !!(e.target.closest && e.target.closest('#folder-list'));
      var inEmpty = !row && !!(e.target.closest && e.target.closest('#folder-empty'));
      var inRoot = !row && !!(e.target.closest && e.target.closest('#library-nav [data-folder="all"]'));
      $('#folder-list').classList.toggle('folder-file-drop', inList);
      $('#folder-empty').classList.toggle('folder-file-drop', inEmpty);
      $('#library-nav [data-folder="all"]').classList.toggle('folder-file-drop', inRoot);
      if (e.dataTransfer) e.dataTransfer.dropEffect = 'copy';
    }
    function sidebarFileDragLeave(e) {
      if (!dragHasFiles(e)) return;
      // 拖拽期间 relatedTarget 不可靠（常 null），改用坐标判定是否真的离开该元素
      var bounds = e.currentTarget.getBoundingClientRect();
      if (e.clientX >= bounds.left && e.clientX <= bounds.right &&
          e.clientY >= bounds.top && e.clientY <= bounds.bottom) return;
      clearSidebarFileDrop();
    }
    async function pathFromDroppedDirectory(rootEntry) {
      var queue = [rootEntry], visited = 0;
      while (queue.length && visited++ < 5000) {
        var entry = queue.shift();
        if (entry.isFile && entry.file) {
          var file = await new Promise(function (resolve) { entry.file(resolve, function () { resolve(null); }); });
          var filePath = '';
          try { if (file) filePath = desktop.getPathForFile(file) || ''; } catch (error) { filePath = ''; }
          var rootRel = String(rootEntry.fullPath || '');
          var leafRel = String(entry.fullPath || '');
          if (filePath && rootRel && leafRel.indexOf(rootRel + '/') === 0) {
            var segments = leafRel.slice(rootRel.length + 1).split('/');
            var rootPath = filePath;
            segments.forEach(function () { rootPath = rootPath.replace(/[\\/][^\\/]+$/, ''); });
            return rootPath;
          }
        } else if (entry.isDirectory && entry.createReader) {
          var reader = entry.createReader();
          while (visited + queue.length < 5000) {
            var children = await new Promise(function (resolve) {
              reader.readEntries(resolve, function () { resolve([]); });
            });
            if (!children.length) break;
            queue.push.apply(queue, children);
          }
        }
      }
      return '';
    }
    async function importExternalDrop(e, targetFolderId) {
      if (!desktop || !desktop.getPathForFile || !desktop.scanFolder) {
        toast(T('导入文件夹需要桌面版'));
        return;
      }
      if (folderImportBusy) { toast(T('已有文件夹正在导入，请稍后再试')); return; }
      folderImportCancelled = false;
      // 同一 drop 中的多个根目录只处理一次；目录的 File 可能位于 dataTransfer.files 而非 getAsFile()。
      var dirPaths = [], looseFiles = [], directoryEntries = [], unresolvable = 0;
      var transferredFiles = Array.prototype.slice.call(e.dataTransfer.files || []);
      var items = Array.prototype.slice.call(e.dataTransfer.items || []);
      items.forEach(function (item, index) {
        if (!item || item.kind !== 'file') return;
        var entry = item.webkitGetAsEntry ? item.webkitGetAsEntry() : null;
        var file = (item.getAsFile && item.getAsFile()) ||
          transferredFiles.find(function (candidate) { return entry && candidate.name === entry.name; }) ||
          (!entry && transferredFiles[index]);
        if (!file) {
          if (entry && entry.isDirectory) directoryEntries.push(entry);
          else unresolvable++;
          return;
        }
        var path = '';
        try { path = desktop.getPathForFile(file) || ''; } catch (error) { path = ''; }
        if (!path) {
          if (entry && entry.isDirectory) directoryEntries.push(entry);
          else unresolvable++;
          return;
        }
        if (entry && entry.isDirectory) dirPaths.push(path);
        else looseFiles.push({ name: file.name, path: path, size: file.size });
      });
      if (!items.length) transferredFiles.forEach(function (file) {
        var path = '';
        try { path = desktop.getPathForFile(file) || ''; } catch (error) { path = ''; }
        if (path) looseFiles.push({ name: file.name, path: path, size: file.size });
        else unresolvable++;
      });
      for (var j = 0; j < directoryEntries.length; j++) {
        var resolved = await pathFromDroppedDirectory(directoryEntries[j]);
        if (resolved) dirPaths.push(resolved);
        else unresolvable++;
      }
      if (!dirPaths.length && !looseFiles.length) {
        toast(unresolvable ? T('无法读取拖入项的路径，请改用「更多 → 导入文件夹…」')
          : T('无法读取拖入项'));
        return;
      }
      var chain = Promise.resolve();
      window.LitFolderImport.collapseRootPaths(dirPaths).forEach(function (path) {
        chain = chain.then(function () {
          if (!folderImportCancelled) return importDroppedFolder(path, targetFolderId);
        });
      });
      if (looseFiles.length) chain = chain.then(function () {
        if (!folderImportCancelled) return importLooseDocuments(looseFiles, targetFolderId);
      });
      return chain;
    }
    function sidebarFileDrop(e) {
      if (folderDrag.active || dragPayloadIds || !dragHasFiles(e)) return;
      e.preventDefault();
      e.stopPropagation();
      var row = e.target.closest ? e.target.closest('.folder-item[data-folder]') : null;
      clearSidebarFileDrop();
      var clearBusy = toast(T('正在处理拖入的文件…'), 0);
      importExternalDrop(e, row ? row.dataset.folder : '').catch(function (error) {
        toast('⚠ ' + (error && error.message || error));
      }).finally(clearBusy);
    }
    ['#folder-list', '#folder-empty', '#library-nav [data-folder="all"]'].forEach(function (sel) {
      var el = $(sel);
      if (!el) return;
      el.addEventListener('dragover', sidebarFileDragOver);
      el.addEventListener('dragleave', sidebarFileDragLeave);
      el.addEventListener('drop', sidebarFileDrop);
    });

    // 拖动表格行到左侧文件夹归类
    var dragPayloadIds = null;
    var dragSourceFolderId = '';
    var DRAG_TYPE = 'application/x-litboard-papers';
    $('#table-body').addEventListener('dragstart', function (e) {
      var tr = e.target.closest('tr[data-id]');
      if (!tr || !e.dataTransfer) return;
      var id = tr.dataset.id;
      var ids = state.selected[id] ? selectedIds() : [id];
      e.dataTransfer.setData(DRAG_TYPE, JSON.stringify(ids));
      e.dataTransfer.effectAllowed = 'copyMove';
      dragPayloadIds = ids;
      var sourceFolder = currentFolderLinkTarget();
      dragSourceFolderId = sourceFolder ? sourceFolder.id : '';
      tr.classList.add('dragging');
    });
    $('#table-body').addEventListener('dragend', function () {
      dragPayloadIds = null;
      dragSourceFolderId = '';
      $all('.lit-table tr.dragging').forEach(function (tr) { tr.classList.remove('dragging'); });
      $all('.drag-over').forEach(function (el) { el.classList.remove('drag-over'); });
    });
    document.addEventListener('dragenter', function (e) {
      var target = e.target.closest('#folder-list [data-folder]') || e.target.closest('#library-nav [data-folder="unfiled"]');
      if (!target || !dragPayloadIds) return;
      e.preventDefault();
      target.classList.add('drag-over');
    });
    document.addEventListener('dragover', function (e) {
      var target = e.target.closest('#folder-list [data-folder]') || e.target.closest('#library-nav [data-folder="unfiled"]');
      if (!target || !dragPayloadIds) return;
      e.preventDefault();
      e.dataTransfer.dropEffect = e.shiftKey && dragSourceFolderId ? 'move' : 'copy';
      $all('.drag-over').forEach(function (el) { if (el !== target) el.classList.remove('drag-over'); });
      target.classList.add('drag-over');
    });
    document.addEventListener('drop', function (e) {
      var target = e.target.closest('#folder-list [data-folder]') || e.target.closest('#library-nav [data-folder="unfiled"]');
      if (!target) return;
      e.preventDefault();
      var ids = dragPayloadIds;
      if (!ids && e.dataTransfer) {
        try { ids = JSON.parse(e.dataTransfer.getData(DRAG_TYPE)); } catch (err) { ids = null; }
      }
      $all('.drag-over').forEach(function (el) { el.classList.remove('drag-over'); });
      dragPayloadIds = null;
      if (!ids || !ids.length) return;
      var papers = ids.map(getById).filter(Boolean);
      if (!papers.length) return;
      var sourceFolderId = dragSourceFolderId;
      dragSourceFolderId = '';
      if (target.dataset.folder === 'unfiled') {
        papers.forEach(function (paper) { paper.folderIds = []; });
        save(); renderAll();
        toast(T('✓ 已移出 ') + papers.length + T(' 篇的文件夹'));
        return;
      }
      var folder = state.folders.find(function (item) { return item.id === target.dataset.folder; });
      if (!folder) return;
      var moving = e.shiftKey && sourceFolderId && sourceFolderId !== folder.id;
      var changedPapers = papers.filter(function (paper) {
        return (paper.folderIds || []).indexOf(folder.id) === -1 ||
          moving && (paper.folderIds || []).indexOf(sourceFolderId) !== -1;
      });
      if (!changedPapers.length) return;
      var undoIds = changedPapers.map(function (paper) { return paper.id; });
      var undoBefore = makeSnapshot({ papers: undoIds });
      papers.forEach(function (paper) {
        if ((paper.folderIds || []).indexOf(folder.id) === -1) paper.folderIds.push(folder.id);
        if (moving) paper.folderIds = paper.folderIds.filter(function (id) { return id !== sourceFolderId; });
        window.LitModel.touch(paper);
      });
      commitUndo(moving ? T('移动文献') : T('加入文件夹'), undoBefore, { papers: undoIds });
      save(); renderAll();
      toast(moving ? T('✓ 已将 ') + papers.length + T(' 篇移至「') + folder.name + '」'
        : T('✓ 已将 ') + papers.length + T(' 篇加入「') + folder.name + '」');
    });
  }

  /** 绑定导出与快捷新建。 */
  function bindExportActions() {
    // 补全 / 导出菜单
    $('#btn-enrich').addEventListener('click', enrichAll);
    $('#btn-enrich-stop').addEventListener('click', abortEnrich);
    registerTopbarMenu($('#btn-export'), $('#export-menu'));
    $('#btn-export').addEventListener('click', function (e) {
      e.stopPropagation();
      toggleTopbarMenu($('#export-menu'));
    });
    document.addEventListener('click', function () { $('#export-menu').hidden = true; });
    $('#btn-export-json').addEventListener('click', exportJson);
    $('#btn-export-csv').addEventListener('click', exportCsv);
    $('#btn-export-bib').addEventListener('click', exportBib);
    $('#btn-export-ris').addEventListener('click', exportRis);
    $('#btn-export-csljson').addEventListener('click', exportCslJson);
    $('#btn-export-docx').addEventListener('click', exportDocx);

    // 快速添加
    $('#btn-add').addEventListener('click', function () {
      $('#add-mask').hidden = false;
      $('#add-status').textContent = T('支持 DOI、arXiv 编号或文献标题；联网获取后可再编辑。');
      $('#add-id').focus();
    });
    $('#add-cancel').addEventListener('click', function () { $('#add-mask').hidden = true; });
    $('#add-fetch').addEventListener('click', function () { quickAdd($('#add-id').value); });
    $('#add-id').addEventListener('keydown', function (e) { if (e.key === 'Enter') quickAdd(this.value); });
    $('#add-manual').addEventListener('click', function () { $('#add-mask').hidden = true; openEditModal(null); });
  }

  /** 装配编辑器与阅读工具栏。 */
  function bindReaderActions() {
    window.LitAppModules.editorEvents.bind({
      T, TAG_LIST_COLLAPSED_KEY, TAG_LIST_HEIGHT_KEY, SHORTCUTS_KEY, desktop, state, $, $all, shortcutFromEvent,
      renderShortcutSettings, clamp, toast, copyToClipboard, save, searchByBibkeys, renderAll, TAG_PALETTE,
      setTagColor, renderTagManageList, renameTagEverywhere, deleteTagEverywhere, renderAuthorsModal,
      mergeSelectedAuthors, dlgConfirm, dlgPrompt, saveEditModal, stripHtml, renderCslCitation,
      mergeGroupIntoState, renderDedupeModal, openSyncSettings
    });

    window.LitAppModules.pdfEvents.bind({
      T, desktop, $, $all, toast, save, createNote, addAnnotationsToNote, makeSnapshot, commitUndo, dlgPrompt,
      scheduleAutoWriteBack, pdfState, syncViewerAnnotations, annotationsForAttachment, savePdfAnnotationComment,
      runPdfSearch, applyPdfWheelZoom, renderPdfAnnotations, revealPdfAnnotation, focusPdfAnnotation,
      currentPdfNote, renderPdfNoteEditor, openExcerptDialog, renderExcerptDialog, confirmExcerptDialog,
      openPdfAt, openOutputLink, handleLitboardClick, createPdfAnnotation, positionPdfTranslation,
      hidePdfTranslation, setTranslatorAutoTranslate, showPdfTranslationSelection, translatePdfSelection,
      closePdfViewer, pdfSearchPanelOpen, zoomPdf, togglePdfLayout, rotatePdf, fitPdfWidth, goToPdfPage,
      goToPdfSearchResult, bindPdfSearchOption, openSyncSettings,
      get pdfNotePanel() { return pdfNotePanel; },
      get pdfSelectionFrame() { return pdfSelectionFrame; },
      set pdfSelectionFrame(value) { pdfSelectionFrame = value; },
      get excerptDlg() { return excerptDlg; },
      set excerptDlg(value) { excerptDlg = value; },
      get theme() { return theme; }
    });

    window.LitAppModules.pdfLayoutEvents.bind({
      T, $, clamp, dlgConfirm, pdfState, PDF_SIDE_WIDTH_KEY, PDF_SIDE_COLLAPSED_KEY, hideOcrBanner, ocrPdfPages,
      setPdfSideVisible, selectPdfSideTab,
      get ocrBusy() { return ocrBusy; }
    });
  }

  /** 装配查询与表头事件。 */
  function bindSearchActions() {
    window.LitAppModules.searchEvents.bind({
      T, STATS_COLLAPSED_KEY, state, $, $all, debounce, toast, removePapers, findNote, getById, clearFilters,
      setFtHits, runFtSearch, toggleFullTextSearch, performFullTextSearch, renderAll, openAttachment,
      renderChart, renderEntityHits, renderTable, dlgCancel, closeRemotePlanDialog, dlgConfirm, initSearchHelp,
      openPdfAt, openNoteEditor, closeSyncSettings, cycleTheme, showThemeMenu,
      get querySyntaxError() { return querySyntaxError; },
      get searchSortOverride() { return searchSortOverride; },
      set searchSortOverride(value) { searchSortOverride = value; },
      get chartShowAllYears() { return chartShowAllYears; },
      set chartShowAllYears(value) { chartShowAllYears = value; },
      get chartRecentStart() { return chartRecentStart; },
      get entityHitPage() { return entityHitPage; },
      set entityHitPage(value) { entityHitPage = value; },
      get dialogs() { return dialogs; }
    });

    window.LitAppModules.tableEvents.bind({
      T, TABLE_PAGE_SIZE, state, TABLE_COLUMNS, tableColumns, saveTableColumns, applyTableColumns, $, $all,
      filteredPapers, renderTable, refreshFolderJournalRanks, showCtxMenu,
      get searchSortOverride() { return searchSortOverride; },
      set searchSortOverride(value) { searchSortOverride = value; }
    });
  }

  /** 绑定文献行选择与菜单。 */
  function bindTableRows() {
    // 表格行：展开折叠 / 状态切换 / 打开抽屉 / 附件交互
    $('#table-body').addEventListener('click', function (e) {
      var expBtn = e.target.closest('[data-act="toggle-expand"]');
      if (expBtn) {
        e.stopPropagation();
        var expId = expBtn.dataset.id;
        if (state.expandedRows[expId]) {
          delete state.expandedRows[expId];
        } else {
          state.expandedRows[expId] = true;
        }
        renderTable();
        return;
      }

      var subTr = e.target.closest('tr.attachment-subrow');
      if (subTr) {
        var parentPaper = getById(subTr.dataset.parentId);
        if (!parentPaper) return;
        var attId = subTr.dataset.attId;
        var att = (parentPaper.attachments || []).find(function (a) { return a.id === attId; });
        if (!att) return;
        var subAct = e.target.closest('[data-subact]');
        if (subAct) {
          var act = subAct.dataset.subact;
          if (act === 'open') {
            openAttachment(parentPaper, att);
            return;
          }
          if (act === 'reveal') {
            if (att.path && desktop) desktop.revealInFolder(att.path).then(function (err) { if (err) toast(T('⚠ 无法定位：') + err); });
            return;
          }
        }
        state.selAnchor = parentPaper.id;
        state.focusId = parentPaper.id;
        openDrawerAndReveal(parentPaper.id);
        return;
      }

      var tr = e.target.closest('tr.lit-row') || e.target.closest('tr');
      if (!tr) return;
      var p = getById(tr.dataset.id);
      if (!p) return;
      var selBox = e.target.closest('[data-act="select"]');
      if (selBox) {
        if (e.shiftKey) {
          state.selAnchor = state.selAnchor || p.id;
          selectRangeTo(p.id);
        } else {
          if (selBox.checked) state.selected[p.id] = true; else delete state.selected[p.id];
          state.selAnchor = p.id;
        }
        state.focusId = p.id;
        updateSelectionUi();
        return;
      }
      var statusBtn = e.target.closest('[data-act="status"]');
      if (statusBtn) {
        p.status = STATUS_NEXT[p.status];
        save(); renderAll();
        return;
      }
      var ftOpen = e.target.closest('[data-act="ft-open"]');
      if (ftOpen) {
        openFullTextHit(p, state.ftHits[p.id]);
        return;
      }
      // Windows 风格选择：Ctrl 切换单选，Shift 区间多选，均不打开抽屉
      if (e.shiftKey) {
        state.selAnchor = state.selAnchor || p.id;
        selectRangeTo(p.id, e.ctrlKey || e.metaKey);
        state.focusId = p.id;
        updateSelectionUi();
        return;
      }
      if (e.ctrlKey || e.metaKey) {
        state.selAnchor = p.id;
        toggleSelectId(p.id);
        state.focusId = p.id;
        return;
      }
      state.selected = {};
      state.selected[p.id] = true;
      state.selAnchor = p.id;
      state.focusId = p.id;
      openDrawerAndReveal(p.id);
      updateSelectionUi();
    });
    // 双击表格行：双击附件子行打开该附件；双击文献行打开其主 PDF
    $('#table-body').addEventListener('dblclick', function (e) {
      var subTr = e.target.closest('tr.attachment-subrow');
      if (subTr) {
        var parentPaper = getById(subTr.dataset.parentId);
        if (!parentPaper) return;
        var att = (parentPaper.attachments || []).find(function (a) { return a.id === subTr.dataset.attId; });
        if (att) openAttachment(parentPaper, att);
        return;
      }
      var tr = e.target.closest('tr.lit-row');
      if (tr && !e.target.closest('[data-act]')) {
        var p = getById(tr.dataset.id);
        if (p) {
          var primary = primaryAttachment(p) || (p.attachments && p.attachments[0]);
          if (primary) openAttachment(p, primary);
        }
      }
    });
    // 表格行右键快捷菜单
    $('#table-body').addEventListener('contextmenu', function (e) {
      var subTr = e.target.closest('tr.attachment-subrow');
      if (subTr) {
        var parentPaper = getById(subTr.dataset.parentId);
        if (!parentPaper) return;
        var att = (parentPaper.attachments || []).find(function (a) { return a.id === subTr.dataset.attId; });
        if (!att) return;
        e.preventDefault();
        showCtxMenu(e.clientX, e.clientY, buildAttachmentCtxItems(parentPaper, att));
        return;
      }
      var tr = e.target.closest('tr.lit-row') || e.target.closest('tr');
      if (!tr) return;
      var target = getById(tr.dataset.id);
      if (!target) return;
      e.preventDefault();
      // 右键未选中行 → 单选该行；已选中则沿用当前多选
      if (!state.selected[target.id]) {
        state.selected = {};
        state.selected[target.id] = true;
        state.selAnchor = target.id;
        state.focusId = target.id;
        updateSelectionUi();
      }
      var papers = selectedIds().map(getById).filter(Boolean);
      if (!papers.length) papers = [target];
      showCtxMenu(e.clientX, e.clientY, buildPaperCtxItems(target, papers));
    });
    document.addEventListener('click', function (e) {
      // 对话面板底部的模型徽标用 click 打开菜单（不是 contextmenu）：同一个 click 会冒泡到这里，
      // 不排除它就会「开了立刻关」——看上去像点了没反应
      if (ctxMenuEl && !e.target.closest('.ctx-menu') && !e.target.closest('#agent-model-btn')) hideCtxMenu();
    });
    document.addEventListener('keydown', function (e) {
      if (e.key === 'Escape') hideCtxMenu();
    });
  }

  /** 绑定全选和批量操作。 */
  function bindBulkActions() {
    var checkAllBox = $('#check-all');
    if (checkAllBox) {
      checkAllBox.addEventListener('change', function () {
        var list = filteredPapers();
        var on = this.checked;
        list.forEach(function (p) { if (on) state.selected[p.id] = true; else delete state.selected[p.id]; });
        if (!on) state.selAnchor = null;
        updateSelectionUi();
      });
    }
    $('#bulk-clear-sel').addEventListener('click', function () {
      state.selected = {}; state.selAnchor = null; updateSelectionUi();
    });
    $('#bulk-bar').addEventListener('click', function (e) {
      var b = e.target.closest('[data-bulk]'); if (!b) return;
      var act = b.dataset.bulk;
      var ids = selectedIds(); if (!ids.length) return;
      var papers = ids.map(getById).filter(Boolean);
      if (act === 'edit-fields') {
        openBulkEdit(papers);
      } else if (act === 'tag') {
        dlgPrompt(T('添加标签'), T('给选中的 ') + papers.length + T(' 篇添加标签（逗号分隔）'), T('如：综述, 机器学习')).then(function (t) {
          if (t == null) return;
          var tags = t.split(/[,，;；]/).map(function (x) { return x.trim(); }).filter(Boolean);
          if (!tags.length) return;
          var undoBefore = makeSnapshot({ papers: papers.map(function (p) { return p.id; }) });
          papers.forEach(function (p) {
            var set = {};
            (p.tags || []).forEach(function (x) { set[x] = true; });
            tags.forEach(function (x) { set[x] = true; });
            p.tags = Object.keys(set);
          });
          papers.forEach(function (paper) { paper.tags = window.LitModel.cleanTags(paper.tags); });
          commitUndo(T('批量加标签'), undoBefore, { papers: papers.map(function (p) { return p.id; }) });
          save(); renderAll(); toast(T('✓ 已为 ') + papers.length + T(' 篇加标签'));
        });
      } else if (act === 'folder') {
        if (!state.folders.length) { toast(T('请先在左侧新建文件夹')); return; }
        dlgPick(T('加入文件夹'), T('将选中的 ') + papers.length + T(' 篇加入：'), state.folders.slice().sort(function (a, b) {
          return folderPath(a).localeCompare(folderPath(b), 'zh');
        }).map(function (folder) { return { id: folder.id, label: folderPath(folder) }; })).then(function (folderId) {
          if (folderId == null) return;
          var target = state.folders.find(function (f) { return f.id === folderId; });
          if (!target) return;
          var undoBefore = makeSnapshot({ papers: papers.map(function (p) { return p.id; }) });
          papers.forEach(function (paper) {
            if ((paper.folderIds || []).indexOf(target.id) === -1) paper.folderIds.push(target.id);
          });
          commitUndo(T('加入文件夹「') + target.name + '」', undoBefore, { papers: papers.map(function (p) { return p.id; }) });
          save(); renderAll(); toast(T('✓ 已将 ') + papers.length + T(' 篇加入“') + target.name + '”');
        });
      } else if (act === 'enrich') {
        bulkEnrich(papers);
      } else if (act === 'rename') {
        bulkRenamePdfs(papers);
      } else if (act === 'export-bib') {
        download('litboard-selected-' + stamp() + '.bib', papers.map(window.LitBib.paperToBibtex).join('\n\n'));
      } else if (act === 'export-ris') {
        download('litboard-selected-' + stamp() + '.ris', window.LitCite.ris(papers), 'application/x-research-info-systems');
      } else if (act === 'delete') {
        confirmPapersToTrash(ids);
      } else if (act === 'restore') {
        var restored = restorePapers(ids);
        state.selected = {};
        renderAll();
        toast(T('✓ 已恢复 ') + restored + T(' 篇'));
      } else if (act === 'purge') {
        dlgConfirm(T('彻底删除'), T('彻底删除选中的 ') + papers.length + T(' 篇？此操作不可恢复！'), T('彻底删除'), true).then(function (ok) {
          if (!ok) return;
          var purged = purgePapers(ids);
          state.selected = {};
          renderAll();
          toast(T('已彻底删除 ') + purged + T(' 篇'));
        });
      }
    });

    // 常驻详情栏
  }

  /** 绑定快捷键与浮层。 */
  function bindGlobalShortcuts() {
    $('#d-close').addEventListener('click', closeDrawer);
    $('#d-links').addEventListener('click', function (e) {
      var p = getById(drawerId); if (!p) return;
      if (e.target.closest('[data-act="read-pdf"]')) { openPdfViewer(p); return; }
      var openButton = e.target.closest('[data-act="open-pdf"]');
      if (!openButton || !desktop || !p.pdfPath) return;
      desktop.openPath(p.pdfPath).then(function (errorMessage) {
        if (errorMessage) toast(T('⚠ 无法打开 PDF：') + errorMessage);
      });
    });
    // M1 弹窗栈：注册覆盖层（Esc 只关最顶层）
    setupModalStack();
    // M3 通知中心：有历史问题时显示入口
    setupIssuesMenu();
    if ($('#btn-issues') && readIssues().length) $('#btn-issues').hidden = false;
    document.addEventListener('keydown', function (e) {
      if (!$('#pdf-overlay').hidden && (e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'f') {
        e.preventDefault(); pdfSearchPanelOpen(true); return;
      }
      if (e.key === 'Escape') {
        // 检索语法速查浮层：非模态，先于弹窗栈收起
        if (searchHelp && searchHelp.isOpen()) { searchHelp.close(); return; }
        // 窄窗搜索浮层先收起，再走弹窗栈（M1：只关最顶层）
        if (!$('#pdf-overlay').hidden && document.querySelector('.pdf-tools.pdf-search-open')) {
          pdfSearchPanelOpen(false);
          return;
        }
        if (window.LitModal && window.LitModal.closeTop()) return;
        closeDrawer();
        return;
      }
      var tag = (e.target.tagName || '').toLowerCase();
      if (tag === 'input' || tag === 'textarea' || tag === 'select' || e.target.isContentEditable) return;
      if (!$('#pdf-overlay').hidden) {
        if (e.key === 'ArrowRight' || e.key === 'PageDown') { e.preventDefault(); goToPdfPage(pdfState.currentPage + 1); }
        else if (e.key === 'ArrowLeft' || e.key === 'PageUp') { e.preventDefault(); goToPdfPage(pdfState.currentPage - 1); }
        else if (e.key === '+' || e.key === '=') { e.preventDefault(); zoomPdf(0.2); }
        else if (e.key === '-') { e.preventDefault(); zoomPdf(-0.2); }
        else if (e.key === '0') { e.preventDefault(); fitPdfWidth(); }
        return;
      }
      if (!$('#epub-overlay').hidden) {
        if (e.key === 'ArrowRight' || e.key === 'PageDown') { e.preventDefault(); if (epubState.api) epubState.api.next(); }
        else if (e.key === 'ArrowLeft' || e.key === 'PageUp') { e.preventDefault(); if (epubState.api) epubState.api.prev(); }
        return;
      }
      // 有弹窗/阅读器打开时，除 Esc 外不响应导航键
      var blocking = ['pdf-overlay', 'epub-overlay', 'edit-mask', 'add-mask', 'cite-mask', 'paste-mask', 'shortcuts-mask', 'bibkey-search-mask', 'dedupe-mask', 'zotero-import-mask', 'excerpt-mask', 'note-edit-mask', 'query-builder-mask', 'bulk-edit-mask', 'snapshot-mask', 'sync-mask', 'sync-remote-plan-mask', 'import-folder-mask', 'authors-mask', 'related-mask', 'tags-mask', 'sync-conflict-mask', 'dlg-mask', 'word-panel-mask', 'bridge-panel-mask', 'graph-mask', 'word-cite-mask'];
      for (var i = 0; i < blocking.length; i++) { if (!$('#' + blocking[i]).hidden) return; }
      if (matchesShortcut(e, state.shortcuts.pdfOnly)) { e.preventDefault(); togglePdfAttachmentSearch(); return; }
      if (matchesShortcut(e, state.shortcuts.bibkey)) { e.preventDefault(); openBibkeySearch(); return; }
      if ((e.metaKey || e.ctrlKey) && (e.key === 'a' || e.key === 'A')) {
        e.preventDefault();
        var allList = filteredPapers();
        allList.forEach(function (p) { state.selected[p.id] = true; });
        updateSelectionUi(allList);
        return;
      }
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      switch (e.key) {
        case 'Delete': {
          if (e.target.closest('#folder-list, #library-nav') || state.activeFolderId === 'trash' || state.resultView !== 'papers') break;
          var deleteIds = selectedIds();
          if (!deleteIds.length && state.focusId) deleteIds = [state.focusId];
          if (deleteIds.length) { e.preventDefault(); confirmPapersToTrash(deleteIds); }
          break;
        }
        case '/': e.preventDefault(); $('#search').focus(); break;
        case 'j': e.preventDefault(); moveFocus(1, e.shiftKey); break;
        case 'k': e.preventDefault(); moveFocus(-1, e.shiftKey); break;
        case 'ArrowDown': if (e.shiftKey) { e.preventDefault(); moveFocus(1, true); } break;
        case 'ArrowUp': if (e.shiftKey) { e.preventDefault(); moveFocus(-1, true); } break;
        case 'ArrowRight': {
          if (state.focusId) {
            var fpR = getById(state.focusId);
            if (fpR && fpR.attachments && fpR.attachments.length) {
              e.preventDefault();
              state.expandedRows[fpR.id] = true;
              renderTable();
            }
          }
          break;
        }
        case 'ArrowLeft': {
          if (state.focusId && state.expandedRows[state.focusId]) {
            e.preventDefault();
            delete state.expandedRows[state.focusId];
            renderTable();
          }
          break;
        }
        case 'Enter': if (state.focusId) openDrawerAndReveal(state.focusId); break;
        case 'x': if (state.focusId) toggleSelectId(state.focusId); break;
        case 's': {
          if (state.focusId) { var fp = getById(state.focusId); if (fp) { fp.status = STATUS_NEXT[fp.status]; save(); renderAll(); } }
          break;
        }
        case 'n': $('#btn-add').click(); break;
        case 'e': if ($('#drawer').hidden) enrichAll(); break;
        case '?': $('#shortcuts-mask').hidden = false; break;
      }
    });
  }

  /** 绑定详情字段与附件操作。 */
  function bindDrawerFields() {
    $('#d-status').addEventListener('change', function (e) {
      var p = getById(drawerId); if (!p) return;
      p.status = e.target.value;
      save(); renderAll();
    });
    $('#d-rating').addEventListener('click', function (e) {
      var star = e.target.closest('[data-star]'); if (!star) return;
      var p = getById(drawerId); if (!p) return;
      var v = parseInt(star.dataset.star, 10);
      p.rating = (p.rating === v) ? 0 : v; // 点同一颗星取消
      renderDrawerRating(p.rating);
      save();
      updateRowRatingCell(p); // 定向更新该行单元格，不整表重建
    });
    $('#d-tags').addEventListener('change', function (e) {
      var p = getById(drawerId); if (!p) return;
      p.tags = window.LitModel.cleanTags(e.target.value.split(/[,，;；]/));
      save(); renderAll();
    });
    // 附件区操作（事件委托）
    $('#d-attachments').addEventListener('click', function (e) {
      var btn = e.target.closest('[data-att-action]');
      if (!btn) return;
      var p = getById(drawerId); if (!p) return;
      var action = btn.dataset.attAction;
      if (action === 'add') { addAttachmentsTo(p); return; }
      if (action === 'rename') { renameAttachmentByTemplate(p, btn.dataset.attId); return; }
      var att = (p.attachments || []).find(function (a) { return a.id === btn.dataset.attId; });
      if (!att) return;
      if (action === 'open') {
        openAttachment(p, att);
      } else if (action === 'reveal') {
        desktop.revealInFolder(att.path).then(function (err) { if (err) toast(T('⚠ 无法定位：') + err); });
      } else if (action === 'primary') {
        p.attachments = [att].concat(p.attachments.filter(function (a) { return a !== att; }));
        var norm = window.LitModel.normalizePaper(p, uid);
        norm.id = p.id;
        state.papers[state.papers.indexOf(p)] = norm;
        save(); renderAll(); openDrawer(p.id);
        toast(T('✓ 已设为主 PDF'));
      } else if (action === 'remove') {
        dlgConfirm(T('移除附件'), T('从库中移除附件「') + (att.fileName || att.path) + T('」？本机文件不会被删除。'), T('移除'), true).then(function (ok) {
          if (!ok) return;
          p.attachments = p.attachments.filter(function (a) { return a !== att; });
          var norm2 = window.LitModel.normalizePaper(p, uid);
          norm2.id = p.id;
          state.papers[state.papers.indexOf(p)] = norm2;
          save(); renderAll(); openDrawer(p.id);
        });
      }
    });
    // 相关文献（事件委托）
    $('#d-related').addEventListener('click', function (e) {
      var p = getById(drawerId); if (!p) return;
      var openBtn = e.target.closest('[data-related-open]');
      if (openBtn) { openDrawerAndReveal(openBtn.dataset.relatedOpen); return; }
      var removeBtn = e.target.closest('[data-related-remove]');
      if (removeBtn) { unlinkRelated(p.id, removeBtn.dataset.relatedRemove); return; }
      if (e.target.closest('[data-related-add]')) {
        relatedPickerPaperId = p.id;
        $('#related-filter').value = '';
        renderRelatedPicker('');
        $('#related-mask').hidden = false;
        setTimeout(function () { $('#related-filter').focus(); }, 0);
      }
    });
    $('#related-filter').addEventListener('input', function (e) { renderRelatedPicker(e.target.value); });
    $('#related-cancel').addEventListener('click', function () { $('#related-mask').hidden = true; });
    $('#related-picker-list').addEventListener('click', function (e) {
      var row = e.target.closest('[data-related-pick]');
      if (!row) return;
      linkRelated(relatedPickerPaperId, row.dataset.relatedPick);
      renderRelatedPicker($('#related-filter').value);
      toast(T('✓ 已建立关联（双向）'));
    });
    $('#d-notes-edit-tab').addEventListener('click', function () { setNotesMode('edit'); });
    $('#d-notes-preview-tab').addEventListener('click', function () { setNotesMode('preview'); });
    $('#d-folders').addEventListener('change', function (e) {
      var input = e.target.closest('[data-assign-folder]');
      var p = getById(drawerId);
      if (!input || !p) return;
      var folderId = input.dataset.assignFolder;
      var ids = (p.folderIds || []).slice();
      var index = ids.indexOf(folderId);
      if (input.checked && index === -1) ids.push(folderId);
      if (!input.checked && index !== -1) ids.splice(index, 1);
      p.folderIds = ids;
      save(); renderAll();
    });
    // 详情栏文件夹区：筛选 / 移出 chip / 新建文件夹
    $('#d-folders').addEventListener('input', function (e) {
      if (e.target.id !== 'd-folder-filter') return;
      drawerFolderFilter = e.target.value;
      var p = getById(drawerId); if (!p) return;
      renderFolderList($('#d-folder-list'), p, drawerFolderFilter);
    });
    $('#d-folders').addEventListener('click', function (e) {
      var p = getById(drawerId); if (!p) return;
      var unassign = e.target.closest('[data-unassign-folder]');
      if (unassign) {
        p.folderIds = (p.folderIds || []).filter(function (id) { return id !== unassign.dataset.unassignFolder; });
        save(); renderAll();
        return;
      }
      var create = e.target.closest('#d-folder-new');
      if (!create) return;
      dlgPrompt(T('新建文件夹'), '', T('文件夹名称')).then(function (name) {
        if (name == null) return;
        name = name.trim().slice(0, 80);
        if (!name) { toast(T('文件夹名称不能为空')); return; }
        var parentId = state.activeFolderId !== 'all' && state.activeFolderId !== 'unfiled'
          ? state.activeFolderId : '';
        if (state.folders.some(function (f) { return f.parentId === parentId && f.name === name; })) {
          toast(T('该位置已存在同名文件夹')); return;
        }
        var folder = { id: folderUid(), name: name, parentId: parentId, sortIndex: folderChildren(parentId).length };
        state.folders.push(folder);
        if ((p.folderIds || []).indexOf(folder.id) === -1) p.folderIds.push(folder.id);
        drawerFolderFilter = '';
        save(); renderAll();
        toast(T('✓ 已创建文件夹「') + name + T('」并加入本文献'));
      });
    });
  }

  /** 绑定详情笔记和保存时机。 */
  function bindDrawerNotes() {
    saveNotes = debounce(function (paperId) {
      var p = getById(paperId); if (!p) return;
      save();
      if (drawerId === paperId) $('#d-notes-saved').textContent = T('已保存 ✓');
      renderTable();
    }, 500);
    $('#d-notes').addEventListener('input', function (e) {
      var p = getById(drawerId); if (!p) return;
      setPaperNoteContent(p, e.target.value);
      $('#d-notes-saved').textContent = T('输入中…');
      saveNotes(p.id);
    });
    window.addEventListener('beforeunload', function () { if (saveNotes) saveNotes.flush(); });
  }

  /** 绑定详情菜单与元数据补全。 */
  function bindDrawerCommands() {
    function enrichDrawerPaper(force) {
      var p = getById(drawerId); if (!p) return;
      if (drawerEnriching) return;
      if (!needsManualMetadata(p)) { toast(T('所有文献信息已完整 ✓')); return; }
      // 接 24h 台账：命中近期「查过未命中」记录时先确认再强制重查，单条补全不再无限重复全链路
      if (!force && enrichLedger.isRecent(p.id)) {
        dlgConfirm(T('补全元数据'),
          T('该文献近 24 小时内已查过未命中。要忽略记录、强制重新查询吗？'),
          T('强制重查')).then(function (yes) {
          if (yes) enrichDrawerPaper(true);
        });
        return;
      }
      drawerEnriching = true;
      toast(T('查询中…'));
      var snapshot = Object.assign({}, p);
      window.LitEnrich.enrichPaper(snapshot, { fillMissing: true }).then(function (patch) {
        enrichLedger.mark(p.id); // 查过即入账（含未命中）：与批量补全同口径
        if (patch) {
          var updated = applyPatch(snapshot, patch);
          if (!updated) return;
          save(); renderAll();
          if (drawerId === updated.id) openDrawer(updated.id);
          toast(T('✓ 已补全（来源：') + (patch.source || 'API') + '）');
        } else {
          toast(T('三个数据源均未找到该文献（可检查 DOI 或标题）'));
        }
      }).catch(function (err) {
        toast(T('⚠ 查询失败：') + (err && err.message || T('网络错误')));
      }).finally(function () {
        drawerEnriching = false;
      });
    }
    $('#d-fetch-pdf').addEventListener('click', function () {
      var p = getById(drawerId); if (!p) return;
      fetchPdfForPaper(p);
    });
    function copyDrawerBib() {
      var p = getById(drawerId); if (!p) return;
      copyToClipboard(window.LitBib.paperToBibtex(p)).then(function () { toast(T('✓ BibTeX 已复制')); });
    }
    $('#d-edit').addEventListener('click', function () {
      if (drawerInlineEditing) cancelDrawerInlineEdit();
      else startDrawerInlineEdit();
    });
    $('#d-inline-save').addEventListener('click', saveDrawerInlineEdit);
    $('#drawer').addEventListener('keydown', function (e) {
      if (!drawerInlineEditing) return;
      if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); cancelDrawerInlineEdit(); }
      else if ((e.ctrlKey || e.metaKey) && e.key === 'Enter') { e.preventDefault(); saveDrawerInlineEdit(); }
    });
    $('#d-cite').addEventListener('click', function () {
      var p = getById(drawerId); if (!p) return;
      openCiteModal(p);
    });
    function deleteDrawerPaper() {
      var p = getById(drawerId); if (!p) return;
      dlgConfirm(T('移入回收站'), T('删除「') + p.title.slice(0, 40) + T('…」？可在提示条点「撤销」恢复。'), T('移入回收站'), true).then(function (ok) {
        if (ok) removePapers([p.id]);
      });
    }
    $('#d-more').addEventListener('click', function (e) {
      e.stopPropagation();
      var rect = e.currentTarget.getBoundingClientRect();
      showCtxMenu(rect.right - 190, rect.bottom + 4, [
        { label: T('补全元数据'), icon: 'lb-i-sparkle', fn: enrichDrawerPaper },
        { label: T('复制 BibTeX'), icon: 'lb-i-doc', fn: copyDrawerBib },
        'sep',
        { label: T('删除文献'), icon: 'lb-i-trash', danger: true, fn: deleteDrawerPaper }
      ]);
    });
  }

  const { indexPaperFulltext, fetchPdfForPaper, autoFetchPdfAfterBridgeSave } = window.LitAppModules.pdfAcquisition.create({
    T, desktop, state, $, setBtnLabel, uid, toast, save, renderAll, dlgPick, openDrawer
  });

  // ---------- 启动 ----------
  function start() {
    initTheme();
    applyTheme(currentTheme());
    if (theme) theme.applyPdfTheme();
    initWindowControls();
    state.collapsedFolders = readCollapsedFolders();
    state.shortcuts = readShortcutSettings();
    setLeftSidebarCollapsed(readCollapsedPreference(LEFT_SIDEBAR_COLLAPSED_KEY), false);
    applyPaneSizes(readPaneSizes());
    initWorkspaceStore();
    initHistory();
    initDialogs();
    initReaderNotePanels();
    bindEvents();
    initAgentUi();
    setRightSidebarCollapsed(readCollapsedPreference(RIGHT_SIDEBAR_COLLAPSED_KEY), false);
    /* 阅读模式右栏可达性：PDF/EPUB 全屏层打开时，右栏（详情/AI/批注）浮到层上，
     * 阅读层右侧让出同等宽度（css body.reading-open；AI 对话由此可达）。
     * hidden/class 都会被各处直接赋值，统一 MutationObserver 同步，不逐点插桩。 */
    watchReadingRail();
    // M9 三期：引文网络面板——vis/graphgen/graphview 改为按需加载（ensureGraphLibs，
    // 首次构建时注入并补 init 绑定），不再占用启动首屏；此处在启动期无事可做
    // 阶段三：Markdown 图片相对路径（note-assets/）拼接基准 = 配置目录
    if (desktop && desktop.getDataPaths && window.LitMarkdown && window.LitMarkdown.setAssetBase) {
      desktop.getDataPaths().then(function (paths) {
        if (paths && paths.configDir) {
          window.LitMarkdown.setAssetBase('file:///' + String(paths.configDir).replace(/\\/g, '/'));
        }
      }).catch(function () {});
    }
    if (desktop && desktop.getIntegrationConfig) {
      desktop.getIntegrationConfig().then(function (config) {
        integrationConfig = config;
        scheduleBibAutoExport(state.papers);
      }).catch(function () {});
      if (desktop.getSetting) {
        desktop.getSetting('autoWriteBack').then(function (value) {
          autoWriteBack = value === true;
        }).catch(function () {});
        desktop.getSetting('autoSyncEnabled').then(function (value) {
          autoSyncEnabled = value !== false; // 旧库无此设置时保持原有自动同步行为
        }).catch(function () {});
        desktop.getSetting('translatorAutoTranslate').then(function (value) {
          setTranslatorAutoTranslate(value === true, false);
        }).catch(function () {});
      }
      // 浏览器扩展保存入库 → 刷新视图并提示；顺带后台补全 PDF（未带时）与全文索引
      if (desktop.onLibraryUpdated) {
        desktop.onLibraryUpdated(function (info) {
          load().then(function (ok) {
            if (ok === false) return;
            renderAll();
            toast(info.duplicated
              ? T('已从浏览器合并：') + String(info.title || '').slice(0, 36)
              : T('✓ 已从浏览器保存：') + String(info.title || '').slice(0, 36) + (info.pdfAttached ? T('（含 PDF）') : ''));
            autoFetchPdfAfterBridgeSave(info);
          });
        });
      }
      // 定时自动同步（15 分钟；编辑后另有 1.2s 防抖同步）。两者都受
      // 「内容变化时自动同步」开关控制，关闭后仅手动「立即同步」联网。
      setInterval(function () {
        if (autoSyncEnabled && !syncBusy && !remotePlanDialogOpen() && integrationConfig && integrationConfig.nutstoreUser && integrationConfig.hasNutstorePassword) {
          performSync(integrationConfig, true);
        }
      }, 15 * 60 * 1000);
      // 退出前收尾（will-quit 兜底路径；常规窗口关闭走下方 onCloseRequest）：
      // 等本地保存落库后再 ack。退出时不再发起网络同步——受主进程 5s 兜底限制大概率被截断，
      // 反而制造无谓冲突；常规同步由 15 分钟定时 + 编辑后防抖覆盖。
      if (desktop.onBeforeQuit) {
        desktop.onBeforeQuit(function () {
          var acked = false;
          var ack = function () {
            if (acked) return;
            acked = true;
            desktop.quitAck();
          };
          setTimeout(ack, 4000);
          flushBeforeClose().then(ack, ack);
        });
      }
      // M1 关闭收尾：主进程拦截窗口 close 后发来请求；等本地保存「已持久化」再放行。
      // 保存失败 → 保留窗口，由用户决定是否放弃未保存修改强制退出。
      if (desktop.onCloseRequest) {
        desktop.onCloseRequest(function () {
          flushBeforeClose().then(function (message) {
            if (!message) { desktop.closeAck({ ok: true }); return; }
            dlgConfirm(T('本地保存失败'), message,
              T('仍要退出'), true).then(function (force) {
              desktop.closeAck({ ok: !!force });
            });
          }, function () {
            desktop.closeAck({ ok: false });
          });
        });
      }
    }
    load().then(function () {
      state.hiddenPurged = readHiddenPurged();
      // 修剪失效的隐藏标记：id 已不存在，或该条目已恢复为活跃（备份恢复等）→ 取消隐藏
      var stillPurged = {};
      state.papers.forEach(function (p) {
        if (state.hiddenPurged[p.id] && p.deletedAt) stillPurged[p.id] = true;
      });
      state.hiddenPurged = stillPurged;
      if (Object.keys(readHiddenPurged()).length !== Object.keys(stillPurged).length) saveHiddenPurged();
      // 回收站固定保留 30 天；不再将这个低频维护策略暴露为设置项。
      var retention = 30;
      var cutoff = Date.now() - retention * 86400000;
      var stale = state.papers.filter(function (p) { return p.deletedAt && p.deletedAt < cutoff; })
        .map(function (p) { return p.id; });
      if (stale.length) {
        purgePapers(stale);
        toast(T('回收站已自动清理 ') + stale.length + T(' 篇（超过 ') + retention + T(' 天）'));
      }
      renderAll();
      renderPdfTabs();
      reportCurrentFolder(); // 启动时同步一次当前文件夹给浏览器扩展
      window.litboardReadyAt = performance.now();
      renderTopbarVersion();
      // 语言切换后重设版本号与更新按钮文案（两者都是动态写入，applyStatic 管不到；
      // describeUpdateStatus 的 toast 按版本去重，重放最近状态不会重复提醒）
      if (window.LitI18n && window.LitI18n.onChange) {
        window.LitI18n.onChange(function () {
          renderTopbarVersion();
          if (appUpdateState) describeUpdateStatus(appUpdateState, false);
        });
      }
      // 主进程启动后 8s 自动检查并在后台预下载；这里订阅状态并取一次当前快照
      //（覆盖「重启时安装包早已就绪」的场景——那时没有新事件，只能主动查）。
      if (desktop && desktop.onAppUpdateStatus) {
        desktop.onAppUpdateStatus(function (status) { describeUpdateStatus(status, false); });
        desktop.getAppUpdateStatus().then(function (status) {
          describeUpdateStatus(status, false);
        }).catch(function () {});
      }
    });
  }
  if (desktop && desktop.isSmokeTest) window.litboardSmokeImportFolder = importDroppedFolder;
  start();
})();

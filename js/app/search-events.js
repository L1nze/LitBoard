/* """弹窗、检索与统计筛选事件。""" */
(function (root, bind) {
  if (typeof module === 'object' && module.exports) module.exports = { bind };
  if (root) (root.LitAppModules ||= {}).searchEvents = { bind };
})(typeof window === 'undefined' ? null : window, function bind(ports) {
  'use strict';
  const { T, STATS_COLLAPSED_KEY, state, $, $all, debounce, toast, removePapers, findNote, getById, clearFilters,
   setFtHits, runFtSearch, toggleFullTextSearch, performFullTextSearch, renderAll, openAttachment, renderChart,
   renderEntityHits, renderTable, dlgCancel, closeRemotePlanDialog, dlgConfirm, initSearchHelp, openPdfAt,
   openNoteEditor, closeSyncSettings, cycleTheme, showThemeMenu } = ports;

  // 点遮罩空白处关闭（表单类弹窗除外，避免误触丢失输入）
  ['add-mask', 'bibkey-search-mask', 'zotero-import-mask', 'excerpt-mask', 'note-edit-mask', 'query-builder-mask', 'bulk-edit-mask'].forEach(function (id) {
    $('#' + id).addEventListener('click', function (e) { if (e.target === this) this.hidden = true; });
  });
  // 纯信息类弹窗：点遮罩空白处关闭，一律走对应关闭按钮，保证状态清理与点按钮一致
  [['dedupe-mask', '#dedupe-close'], ['authors-mask', '#authors-close'], ['tags-mask', '#tags-close'],
    ['shortcuts-mask', '#shortcuts-close'], ['sync-conflict-mask', '#sync-conflict-close'],
    ['cite-mask', '#cite-close'], ['related-mask', '#related-cancel'], ['snapshot-mask', '#snapshot-close'],
    ['graph-mask', '#graph-close']
  ].forEach(function (pair) {
    var infoMask = $('#' + pair[0]);
    var infoBtn = $(pair[1]);
    if (infoMask && infoBtn) infoMask.addEventListener('mousedown', function (e) { if (e.target === infoMask) infoBtn.click(); });
  });
  // 设置弹窗关闭前先落盘待保存的改动
  $('#sync-mask').addEventListener('click', function (e) { if (e.target === this) closeSyncSettings(); });
  // 同步对照弹窗走统一关闭入口：应用进行中不允许关
  $('#sync-remote-plan-mask').addEventListener('click', function (e) {
    if (e.target === this) closeRemotePlanDialog();
  });

  // 通用对话框
  $('#dlg-cancel').addEventListener('click', dlgCancel);
  $('#dlg-mask').addEventListener('click', function (e) { if (e.target === this) dlgCancel(); });
  $('#dlg-ok').addEventListener('click', function () { if (ports.dialogs) ports.dialogs.submit(); });
  $('#dlg-input').addEventListener('keydown', function (e) {
    if (e.key === 'Enter') { e.preventDefault(); $('#dlg-ok').click(); }
  });
  $('#btn-clear').addEventListener('click', function () {
    if (!state.papers.length) { toast(T('文献库已为空')); return; }
    dlgConfirm(T('清空全部文献'), T('确定清空全部 ') + state.papers.length + T(' 篇文献？可在提示条点「撤销」恢复，也建议先导出 JSON 备份。'), T('清空全部'), true).then(function (ok) {
      if (!ok) return;
      removePapers(state.papers.map(function (p) { return p.id; }), T('已清空 ') + state.papers.length + T(' 篇'));
    });
  });
  $('#btn-theme').addEventListener('click', function (e) {
    // 挡住冒泡：同一次 click 会让 document 级「点击 ctx 菜单外部即关闭」把刚弹出的
    // 主题菜单立刻关掉，表现为点按钮毫无反应（与 #btn-export 的 stopPropagation 同理）
    e.stopPropagation();
    if (e.shiftKey) cycleTheme();
    else showThemeMenu();
  });

  initSearchHelp();

  // 搜索 / 筛选
  $('#search').addEventListener('input', debounce(function (e) {
    state.filters.q = e.target.value.trim();
    ports.searchSortOverride = false;
    state.tablePage = 0;
    if (state.ftEnabled) { setFtHits({}); performFullTextSearch(); }
    renderAll();
    var hint = $('#search-hint');
    if (ports.querySyntaxError && state.filters.q) {
      hint.textContent = T('检索语法有误，已按普通子串搜索（点搜索框旁的 ? 查看语法速查）');
      hint.hidden = false;
    } else {
      hint.hidden = true;
    }
  }, 60));
  $('#btn-ft').addEventListener('click', toggleFullTextSearch);

  // 统计面板整体收起/展开（记住状态）；收起后只剩一行摘要，点摘要展开
  function setStatsCollapsed(collapsed, persist) {
    $('#stats-row').classList.toggle('stats-collapsed', collapsed);
    var strip = $('#stats-strip');
    strip.hidden = !collapsed;
    strip.setAttribute('aria-expanded', String(!collapsed));
    if (persist) {
      try { localStorage.setItem(STATS_COLLAPSED_KEY, collapsed ? '1' : '0'); } catch (err) {}
    }
  }
  $('#btn-stats-collapse').addEventListener('click', function () { setStatsCollapsed(true, true); });
  $('#stats-strip').addEventListener('click', function () { setStatsCollapsed(false, true); });
  $('#chart-range').addEventListener('click', function () {
    ports.chartShowAllYears = !ports.chartShowAllYears;
    if (!ports.chartShowAllYears && state.filters.year != null && state.filters.year < ports.chartRecentStart) {
      state.filters.year = null;
      state.tablePage = 0;
      renderAll();
    } else renderChart();
  });
  try { setStatsCollapsed(localStorage.getItem(STATS_COLLAPSED_KEY) === '1', false); } catch (err) { setStatsCollapsed(false, false); }

  // 完整度 tile 的缺字段计数 → 一键填入对应 missing: 查询
  function applyStatQuery(text) {
    $('#search').value = text;
    state.filters.q = text;
    state.tablePage = 0;
    setFtHits({});
    if (state.ftEnabled) runFtSearch();
    renderAll();
  }
  $('#stat-missing-doi').addEventListener('click', function () { applyStatQuery('missing:doi'); });
  $('#stat-missing-abstract').addEventListener('click', function () { applyStatQuery('missing:abstract'); });

  $all('#status-seg .seg-btn').forEach(function (b) {
    b.addEventListener('click', function () {
      $all('#status-seg .seg-btn').forEach(function (x) { x.classList.remove('active'); });
      b.classList.add('active');
      state.filters.status = b.dataset.status;
      state.tablePage = 0;
      renderAll();
    });
  });
  // 阶段四：结果实体视图切换
  $all('#result-view .seg-btn').forEach(function (btn) {
    btn.addEventListener('click', function () {
      state.resultView = btn.dataset.resultView || 'papers';
      $all('#result-view .seg-btn').forEach(function (x) { x.classList.toggle('active', x === btn); });
      state.tablePage = 0;
      renderTable();
    });
  });
  // 阶段四：实体命中行点击（批注→定位 / 笔记→编辑器 / 附件→打开）
  $('#entity-hits').addEventListener('click', function (e) {
    var pageBtn = e.target.closest('[data-hit-page]');
    if (pageBtn && !pageBtn.disabled) {
      ports.entityHitPage = Math.max(0, ports.entityHitPage + (pageBtn.dataset.hitPage === 'next' ? 1 : -1));
      renderEntityHits();
      return;
    }
    var row = e.target.closest('[data-hit-paper],[data-hit-note],[data-hit-attach]');
    if (!row) return;
    if (row.dataset.hitAnnotation) {
      openPdfAt({ paperId: row.dataset.hitPaper, attachmentId: row.dataset.hitAttachment, annotationId: row.dataset.hitAnnotation, page: 0, epubcfi: row.dataset.hitCfi || '' });
    } else if (row.dataset.hitNote) {
      var note = findNote(row.dataset.hitNote);
      if (note) openNoteEditor(note);
    } else if (row.dataset.hitAttach) {
      var paper = getById(row.dataset.hitPaper);
      var attachment = paper && (paper.attachments || []).find(function (item) { return item.id === row.dataset.hitAttachment; });
      openAttachment(paper, attachment);
    }
  });
  $('#btn-clear-filters').addEventListener('click', function () {
    clearFilters();
    renderAll();
  });

});

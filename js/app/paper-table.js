/* """文献表分页与附件子行。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).paperTable = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, ONBOARD_DISMISS_KEY, TABLE_PAGE_SIZE, desktop, state, tableColumns, visibleTableColumns, $, $all,
   esc, svgUse, filteredPapers, hasActiveFilters, sidebarCounts, primaryAttachment, syncCheckAll, STATUS_LABEL,
   starsHtml, authorsShort, attachmentHtml, journalRankCellHtml, renderEntityHits, journalRankFrozenOrder } = ports;

  /* 非标题字段命中原因（替代原 .search-match-reason 子行，直接并入标题 tooltip 减少 DOM 节点） */
  function paperTitleWithReason(p, searchMatch) {
    if (searchMatch && searchMatch.field && searchMatch.field !== 'title' && searchMatch.snippet) {
      var fieldLabels = {
        tags: T('标签'), key: T('引用键'), authors: T('作者'), venue: T('期刊'),
        abstract: T('摘要'), notes: T('笔记')
      };
      return p.title + '\n' + T('命中') + (fieldLabels[searchMatch.field] || searchMatch.field) + '：' + searchMatch.snippet;
    }
    return p.title || '';
  }

  function shortLocalDate(ts) {
    if (!ts) return '';
    var d = new Date(ts);
    if (isNaN(d.getTime())) return '';
    return d.getFullYear() + '/' + (d.getMonth() + 1) + '/' + d.getDate();
  }

  function colAttr(key) {
    return ' data-column="' + key + '"' + (tableColumns[key] && !tableColumns[key].visible ? ' hidden' : '');
  }

  function renderTable(list) {
    // 阶段四：非文献视图渲染命中列表
    var entityBox = $('#entity-hits');
    if (state.resultView !== 'papers') {
      if (entityBox) entityBox.hidden = false;
      $('#table-wrap').hidden = true;
      renderEntityHits();
      return;
    }
    if (entityBox) entityBox.hidden = true;
    $('#table-wrap').hidden = false;
    list = list || filteredPapers();
    // 分区补查期间冻结当前行顺序：数据更新不会让行立即跳位
    var journalRankFrozen = journalRankFrozenOrder();
    if (journalRankFrozen) {
      var pos = {};
      journalRankFrozen.forEach(function (id, i) { pos[id] = i; });
      var frozen = list.slice().sort(function (a, b) {
        var pa = pos[a.id], pb = pos[b.id];
        if (pa != null && pb != null) return pa - pb;
        if (pa != null) return -1;
        if (pb != null) return 1;
        return 0;
      });
      list = frozen;
    }
    var tbody = $('#table-body');
    var pageCount = Math.max(1, Math.ceil(list.length / TABLE_PAGE_SIZE));
    state.tablePage = Math.max(0, Math.min(state.tablePage, pageCount - 1));
    var start = state.tablePage * TABLE_PAGE_SIZE;
    var pageItems = list.slice(start, start + TABLE_PAGE_SIZE);
    var counts = sidebarCounts();
    var visibleCount = counts.all + counts.trash;
    $('#empty-state').style.display = visibleCount ? 'none' : '';
    // M3：跳过引导后，空库只显示一行简版提示（信息仍在，不再展开四步清单）
    var onboardDismissed = false;
    try { onboardDismissed = localStorage.getItem(ONBOARD_DISMISS_KEY) === '1'; } catch (e) {}
    $('#onboard-steps').hidden = onboardDismissed;
    $('#onboard-actions').hidden = onboardDismissed;
    $('#onboard-short').hidden = !onboardDismissed;
    var folderViewActive = state.activeFolderIds.length > 0 ||
      (!!state.activeFolderId && state.activeFolderId !== 'all');
    $('#table-foot').textContent = visibleCount
      ? T('共 ') + visibleCount + T(' 篇') + (hasActiveFilters() || folderViewActive ? T('，当前显示 ') + list.length + T(' 篇') : '')
      : '';

    $('#table-pagination').hidden = list.length <= TABLE_PAGE_SIZE;
    $('#table-page-info').textContent = list.length ? (start + 1) + '-' + (start + pageItems.length) + ' / ' + list.length : '0 / 0';
    $('#table-page-prev').disabled = state.tablePage === 0;
    $('#table-page-next').disabled = state.tablePage >= pageCount - 1;

    // 排序指示
    var relevanceSorted = !ports.searchSortOverride && !!state.filters.q &&
      (state.ftEnabled || (window.LitQuery && window.LitQuery.isPlainText(state.filters.q)));
    $all('.lit-table th.sortable').forEach(function (th) {
      th.classList.toggle('sorted', !relevanceSorted && th.dataset.sort === state.sort.key);
      th.classList.toggle('desc', !relevanceSorted && th.dataset.sort === state.sort.key && state.sort.dir === -1);
    });

    var rows = [];
    pageItems.forEach(function (p) {
      if (p.folderImportPreview) {
        rows.push('<tr class="lit-row" aria-busy="true"><td class="col-attachment">…</td>' +
          '<td class="col-title"><div class="t-title">' + esc(p.title) + '</div></td>' +
          '<td colspan="5">' + T('正在导入…') + '</td></tr>');
        return;
      }
      var atts = (p.attachments || []);
      var hasAtts = atts.length > 0;
      var isExpanded = !!state.expandedRows[p.id];
      var expandHtml = hasAtts
        ? '<button type="button" class="row-expand-btn' + (isExpanded ? ' expanded' : '') + '" data-act="toggle-expand" data-id="' + p.id + '" title="' + (isExpanded ? T('折叠附件') : T('展开附件')) + '" aria-label="' + (isExpanded ? T('折叠附件') : T('展开附件')) + '"><svg class="ic" aria-hidden="true"><use href="#lb-i-chev-r"/></svg></button>'
        : '<span class="row-expand-spacer" aria-hidden="true"></span>';

      var ftHit = state.ftEnabled && state.ftHits[p.id];
      var searchMatch = ports.plainSearchMatches[p.id];
      var titleTooltip = paperTitleWithReason(p, searchMatch);
      var noteMark = p.notes ? '<span class="row-note-mark" title="' + T('有笔记') + '">' + svgUse('lb-i-note') + '</span>' : '';
      var ftBadge = '';
      if (ftHit) {
        var shownPages = ftHit.pages.slice(0, 3).map(function (i) { return i + 1; }).join(',');
        var more = ftHit.pages.length > 3 ? '…' : '';
        ftBadge = T('<button type="button" class="ft-badge" data-act="ft-open" title="在 PDF 阅读器中打开到命中页">') + svgUse('lb-i-ft') + T('全文 ×') + ftHit.count +
          T('（第 ') + shownPages + T(' 页') + more + '）</button>';
      }
      var tagsText = (p.tags || []).join(', ');
      var cls = 'lit-row' + (state.selected[p.id] ? ' selected' : '') + (p.id === state.focusId ? ' focused' : '') +
        (p.id === ports.drawerId ? ' detail-active' : '');
      rows.push('<tr class="' + cls.trim() + '" data-id="' + p.id + T('" draggable="true" title="拖动到左侧文件夹可归类">') +
        '<td class="col-attachment"' + colAttr('attachment') + '>' + attachmentHtml(p) + '</td>' +
        '<td class="col-title"' + colAttr('title') + '><div class="t-title-row">' + expandHtml + '<div class="t-title" title="' + esc(titleTooltip) + '">' + esc(p.title) + '</div>' + ftBadge + noteMark + '</div></td>' +
        '<td class="cell-status"' + colAttr('status') + '><span class="status-dot status-' + esc(p.status || 'unread') + '"></span>' + esc(STATUS_LABEL[p.status] || p.status || '—') + '</td>' +
        '<td class="cell-authors"' + colAttr('authors') + '>' + esc(authorsShort(p.authors)) + '</td>' +
        '<td class="num"' + colAttr('year') + '>' + (p.year != null ? p.year : '—') + '</td>' +
        '<td class="col-venue"' + colAttr('venue') + '><div class="t-venue" title="' + esc(p.venue || '') + '">' + esc(p.venue || '—') + '</div></td>' +
        '<td class="cell-rank"' + colAttr('rank') + '>' + journalRankCellHtml(p) + '</td>' +
        '<td' + colAttr('rating') + '>' + (p.rating ? starsHtml(p.rating) : '<span class="stars"><span class="off">—</span></span>') + '</td>' +
        '<td class="cell-truncate"' + colAttr('tags') + (tagsText ? ' title="' + esc(tagsText) + '"' : '') + '>' + esc(tagsText || '—') + '</td>' +
        '<td class="cell-truncate"' + colAttr('addedAt') + '>' + esc(shortLocalDate(p.addedAt) || '—') + '</td>' +
        '<td class="cell-truncate"' + colAttr('updatedAt') + '>' + esc(shortLocalDate(p.updatedAt) || '—') + '</td>' +
        '<td class="cell-truncate"' + colAttr('doi') + (p.doi ? ' title="' + esc(p.doi) + '"' : '') + '>' + esc(p.doi || '—') + '</td>' +
        '</tr>');

      if (isExpanded && hasAtts) {
        var primary = primaryAttachment(p);
        atts.forEach(function (att) {
          var iconId = att.kind === 'pdf' ? 'lb-i-doc' : (att.kind === 'epub' ? 'lb-i-book' : (att.kind === 'snapshot' ? 'lb-i-camera' : (att.kind === 'supp' ? 'lb-i-paperclip' : 'lb-i-package')));
          var kindLabel = { pdf: T('PDF 文档'), epub: T('EPUB 电子书'), snapshot: T('网页快照'), supp: T('补充材料'), other: T('附件') }[att.kind] || T('附件');
          var attName = att.fileName || (att.path ? att.path.split(/[/\\]/).pop() : '') || kindLabel;
          var badges = [];
          if (primary === att) badges.push(T('<span class="attachment-badge primary">主 PDF</span>'));
          if (!att.path && att.cloudName) badges.push(T('<span class="attachment-badge cloud">云端</span>'));
          else if (!att.path) badges.push(T('<span class="attachment-badge missing">缺文件</span>'));

          var acts = [];
          if (att.path && desktop) {
            acts.push(T('<button type="button" class="btn btn-ghost btn-xs subrow-act-btn" data-subact="open" title="打开此附件">打开</button>'));
            acts.push(T('<button type="button" class="btn btn-ghost btn-xs subrow-act-btn" data-subact="reveal" title="在系统文件管理器中定位">定位</button>'));
          }

          rows.push('<tr class="lit-subrow attachment-subrow" data-parent-id="' + p.id + '" data-att-id="' + att.id + T('" title="双击打开附件">') +
            '<td class="col-attachment"' + colAttr('attachment') + '><span class="subrow-tree-glyph" aria-hidden="true">↳</span></td>' +
            '<td class="col-title"' + colAttr('title') + '>' +
              '<div class="attachment-subrow-content">' +
                '<span class="attachment-subrow-icon" aria-hidden="true">' + svgUse(iconId) + '</span>' +
                '<span class="attachment-subrow-name" title="' + esc(att.path || att.fileName || '') + '">' + esc(attName) + '</span>' +
                badges.join('') +
                '<span class="attachment-subrow-actions">' + acts.join('') + '</span>' +
              '</div>' +
            '</td>' +
            '<td' + colAttr('status') + '>—</td>' +
            '<td class="cell-authors"' + colAttr('authors') + '><span class="subrow-kind">' + esc(kindLabel) + '</span></td>' +
            '<td class="num"' + colAttr('year') + '>—</td>' +
            '<td' + colAttr('venue') + '>—</td>' +
            '<td class="cell-rank"' + colAttr('rank') + '>—</td>' +
            '<td' + colAttr('rating') + '>—</td>' +
            '<td class="cell-truncate"' + colAttr('tags') + '>—</td>' +
            '<td class="cell-truncate"' + colAttr('addedAt') + '>—</td>' +
            '<td class="cell-truncate"' + colAttr('updatedAt') + '>—</td>' +
            '<td class="cell-truncate"' + colAttr('doi') + '>—</td>' +
            '</tr>');
        });
      }
    });
    // 筛选后零结果：空库（无任何文献）仍走 onboard 空态，这里只提示「筛选无命中」
    var filterActive = hasActiveFilters() || (state.activeFolderId && state.activeFolderId !== 'all');
    if (!rows.length && filterActive) {
      rows.push('<tr class="lit-row"><td colspan="' + visibleTableColumns().length + '">' +
        T('<p class="field-hint">当前筛选下没有匹配的条目。</p>') + '</td></tr>');
    }
    tbody.innerHTML = rows.join('');
    syncCheckAll(list);
  }

  return { renderTable };
});

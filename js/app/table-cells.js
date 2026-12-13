/* """文献表单元格与实体结果。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).tableCells = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, state, $, esc, svgUse, filteredPapers, shouldRefreshJournalRank, journalRankIsPending } = ports;

  var STATUS_LABEL = { unread: T('未读'), reading: T('在读') };
  var STATUS_NEXT = { unread: 'reading', reading: 'unread' };

  function starsHtml(n) {
    var s = '';
    for (var i = 1; i <= 5; i++) s += '<span class="' + (i <= n ? 'on' : 'off') + '">★</span>';
    return '<span class="stars">' + s + '</span>';
  }

  /** 就地刷新某行评分单元格：详情栏点星不再整表 renderTable（全量过滤+排序只为
   *  一颗星重画，代价不成比例）；行不在当前页时无操作，翻页自然按新值渲染。 */
  function updateRowRatingCell(paper) {
    if (!paper) return;
    var row = document.querySelector('#table-body tr[data-id="' + paper.id + '"]');
    if (!row) return;
    var cell = null;
    Array.prototype.forEach.call(row.cells, function (c) {
      if (c.dataset && c.dataset.column === 'rating') cell = c;
    });
    if (cell) {
      cell.innerHTML = paper.rating ? starsHtml(paper.rating) : '<span class="stars"><span class="off">—</span></span>';
    }
  }

  function authorsShort(authors) {
    if (!authors || !authors.length) return '—';
    if (authors.length === 1) return authors[0];
    // 多作者只显示第一作者姓氏 + 等（"Jia, Yikai" → "Jia 等"）
    var family = String(authors[0]).split(',')[0].trim();
    return (family || authors[0]) + T(' 等');
  }

  function attachmentHtml(p) {
    if (p.pdfPath) {
      return T('<span class="attachment-state attachment-local" title="有本地 PDF 附件（双击行打开）" aria-label="有本地 PDF 附件">') + svgUse('lb-i-doc') + '</span>';
    }
    if (p.pdfCloudName) {
      return T('<span class="attachment-state attachment-cloud" title="LitBoard 云端 PDF，尚未下载到本机" aria-label="LitBoard 云端 PDF，尚未下载到本机">') + svgUse('lb-i-file-down') + '</span>';
    }
    if (p.zoteroAttachmentKey) {
      return T('<span class="attachment-state attachment-cloud" title="Zotero 迁移附件，尚未落地到本机" aria-label="Zotero 迁移附件，尚未落地到本机">') + svgUse('lb-i-file-down') + '</span>';
    }
    if (p.pdfFileName) {
      return T('<span class="attachment-state attachment-cloud" title="PDF 附件记录存在，但本机文件缺失" aria-label="PDF 附件记录存在，但本机文件缺失">') + svgUse('lb-i-file-down') + '</span>';
    }
    if (p.oaUrl) {
      return T('<span class="attachment-state attachment-online" title="有在线 PDF 链接" aria-label="有在线 PDF 链接">') + svgUse('lb-i-external') + '</span>';
    }
    return T('<span class="attachment-state attachment-none" title="无 PDF 附件" aria-label="无 PDF 附件">—</span>');
  }

  function journalRankTier(value) {
    var match = String(value || '').match(/[1-4]/);
    return match ? 'rank-' + ({ '1': 'one', '2': 'two', '3': 'three', '4': 'four' })[match[0]] : '';
  }
  function journalRankQuality(paper) {
    var rank = paper && paper.journalRank;
    if (!rank) return -1;
    var tier = journalRankTier(rank.xr);
    var score = { 'rank-one': 40, 'rank-two': 30, 'rank-three': 20, 'rank-four': 10 }[tier] || 0;
    if (rank.beihe) score += 50;
    if (rank.xrTop) score += 100;
    return score + Math.min(Number(rank.imf) || 0, 9.9) / 10;
  }
  function isArxivPaper(paper) {
    if (!paper) return false;
    var doi = String(paper.doi || '').toLowerCase();
    if (doi.indexOf('arxiv') !== -1 || doi.indexOf('10.48550') !== -1) return true;
    if (String(paper.entryType || '').toLowerCase() === 'preprint') return true;
    var venue = String(paper.venue || '').toLowerCase();
    return venue === 'arxiv' || venue.indexOf('arxiv preprint') !== -1 || venue.indexOf('arxiv.org') !== -1;
  }
  function rankXrLabel(value) {
    var s = String(value || '');
    return /^新锐/.test(s) ? s : T('新锐 ') + s;
  }
  function rankXrValue(value) {
    var s = String(value || '');
    return s.replace(/^新锐\s*/, '');
  }
  function journalRankCellHtml(paper) {
    var rank = paper.journalRank;
    if (rank) {
      var chips = [];
      if (rank.beihe) chips.push(T('<span class="rank-chip rank-core" title="北大核心">北核</span>'));
      if (rank.xr) chips.push('<span class="rank-chip ' + journalRankTier(rank.xr) + '">' + esc(rankXrLabel(rank.xr)) + '</span>');
      if (rank.xrTop) chips.push('<span class="rank-chip rank-top">Top</span>');
      if (rank.jcr) chips.push(T('<span class="rank-chip rank-jcr" title="JCR 分区">JCR ') + esc(rank.jcr) + '</span>');
      if (rank.imf != null) chips.push('<span class="rank-chip rank-if">IF ' + esc(rank.imf) + '</span>');
      return chips.length ? chips.join('') : T('<span class="rank-cell-empty" title="已查询过，未有分区数据">—</span>');
    }
    if (isArxivPaper(paper)) {
      return T('<span class="rank-cell-arxiv" title="arXiv 预印本，不属于期刊，无分区数据">预印本</span>');
    }
    var venueKey = String(paper.venue || '').trim().toLowerCase();
    if (!paper.venue) {
      return T('<span class="rank-cell-empty" title="该文献未填写期刊名，补全元数据后会自动查询分区">—<span class="rank-cell-hint">无期刊名</span></span>');
    }
    if (journalRankIsPending(venueKey)) {
      return T('<span class="rank-cell-pending" title="正在查询期刊分区…">…</span>');
    }
    if (shouldRefreshJournalRank(paper)) {
      return T('<span class="rank-cell-empty" title="尚未查询过；切换文件夹后会自动查询">—</span>');
    }
    return T('<span class="rank-cell-empty" title="近 7 天内已查询过，未查找到该期刊分区数据">—</span>');
  }

  /* ---------- 阶段四：结果实体视图（文献/批注/笔记/附件）与命中上下文 ---------- */
  function normHit(value) {
    return window.LitQuery ? window.LitQuery.normalizeForSearch(value) : String(value == null ? '' : value).toLowerCase();
  }
  function highlightHit(value, q) {
    var raw = String(value == null ? '' : value);
    if (!q) return esc(raw);
    var idx = raw.toLowerCase().indexOf(q.toLowerCase());
    if (idx === -1) return esc(raw); // 规范化命中但位置不可映射时退化为不高亮
    return esc(raw.slice(0, idx)) + '<mark>' + esc(raw.slice(idx, idx + q.length)) + '</mark>' + esc(raw.slice(idx + q.length));
  }

  var ENTITY_HIT_PAGE_SIZE = 100;
  var entityHitPageKey = '';

  function renderEntityHits() {
    var box = $('#entity-hits');
    if (!box) return;
    var qRaw = state.filters.q.trim();
    var view = state.resultView;
    var savedQuery = state.filters.q;
    state.filters.q = '';
    var papers = filteredPapers();
    state.filters.q = savedQuery;
    var scope = view === 'annotations' ? 'annotation' : (view === 'notes' ? 'note' : 'attachment');
    var result = window.LitQuery && window.LitQuery.searchEntities
      ? window.LitQuery.searchEntities(qRaw, { papers: papers, notes: state.notes, folders: state.folders }, { scope: scope })
      : { total: 0, items: [] };
    if (result.error) {
      box.innerHTML = '<p class="field-hint">' + esc(T('搜索语法有误：') + result.error) + '</p>';
      return;
    }
    // M3：ID 索引替代逐项全库 find；切换查询/视图时回到第一页
    var paperById = {};
    papers.forEach(function (item) { paperById[item.id] = item; });
    var pageKey = view + '|' + qRaw;
    if (pageKey !== entityHitPageKey) { entityHitPageKey = pageKey; ports.entityHitPage = 0; }
    var totalPages = Math.max(1, Math.ceil(result.items.length / ENTITY_HIT_PAGE_SIZE));
    ports.entityHitPage = Math.min(ports.entityHitPage, totalPages - 1);
    var q = qRaw && window.LitQuery && window.LitQuery.isPlainText(qRaw) ? normHit(qRaw) : '';
    var rows = result.items.slice(ports.entityHitPage * ENTITY_HIT_PAGE_SIZE, (ports.entityHitPage + 1) * ENTITY_HIT_PAGE_SIZE).map(function (hit) {
      var entity = hit.entity || {};
      var paper = paperById[hit.paperId];
      var paperTitle = paper ? paper.title : T('主题笔记');
      if (scope === 'annotation') return {
        icon: '<span class="pdf-color" style="background:' + esc(entity.color || '#ffd400') + '"></span>',
        title: highlightHit(entity.text || ({ snapshot: T('区域截图'), ink: T('手写笔迹') })[entity.type] || T('批注'), q),
        meta: esc(paperTitle) + T(' · 第 ') + ((entity.position && entity.position.pageIndex || 0) + 1) + T('页') + (entity.comment ? ' · ' + esc(entity.comment.slice(0, 40)) : ''),
        attrs: 'data-hit-paper="' + esc(hit.paperId) + '" data-hit-attachment="' + esc(hit.attachmentId) + '" data-hit-annotation="' + esc(hit.entityId) + '" data-hit-cfi="' + esc((hit.target && hit.target.epubcfi) || '') + '"'
      };
      if (scope === 'note') {
        var snippet = entity.format === 'richtext' && window.LitNoteMl ? window.LitNoteMl.stripTags(entity.content).slice(0, 80) : String(entity.content || '').slice(0, 80);
        return { icon: svgUse('lb-i-note'), title: esc(entity.title || T('（无标题笔记）')),
          meta: esc(paperTitle) + ' · ' + highlightHit(snippet, q), attrs: 'data-hit-note="' + esc(hit.entityId) + '"' };
      }
      var kindLabel = { pdf: 'PDF', epub: 'EPUB', snapshot: T('网页快照'), supp: T('补充材料'), other: T('附件') }[entity.kind] || T('附件');
      return { icon: svgUse('lb-i-paperclip'), title: esc(entity.fileName || T('(未命名)')),
        meta: esc(paperTitle) + ' · ' + kindLabel + (entity.path ? '' : T(' · 未落地')),
        attrs: 'data-hit-paper="' + esc(hit.paperId) + '" data-hit-attachment="' + esc(hit.entityId) + '" data-hit-attach="' + esc(entity.path || '') + '"' };
    });
    var scopeLabel = ({ annotations: T('批注'), notes: T('笔记'), attachments: T('附件') })[view] || '';
    var header = '<div class="entity-hits-head">' + result.total + T(' 条') + scopeLabel +
      (qRaw ? T('（关键词：') + esc(qRaw) + '）' : '');
    if (totalPages > 1) {
      header += T(' · 第 ') + (ports.entityHitPage + 1) + '/' + totalPages + T(' 页') +
        '<span class="entity-hits-pager">' +
        '<button class="btn btn-ghost btn-xs" data-hit-page="prev"' + (ports.entityHitPage === 0 ? ' disabled' : '') + T('>上一页</button>') +
        '<button class="btn btn-ghost btn-xs" data-hit-page="next"' + (ports.entityHitPage >= totalPages - 1 ? ' disabled' : '') + T('>下一页</button>') +
        '</span>';
    }
    header += '</div>';
    if (!rows.length) {
      box.innerHTML = header + T('<p class="field-hint">当前筛选下没有匹配的条目。</p>');
      return;
    }
    box.innerHTML = header + rows.map(function (row) {
      return '<div class="entity-hit-row" ' + row.attrs + ' tabindex="0">' +
        '<span class="entity-hit-icon">' + row.icon + '</span>' +
        '<span class="entity-hit-title">' + row.title + '</span>' +
        '<span class="entity-hit-meta">' + row.meta + '</span></div>';
    }).join('');
  }

  return { STATUS_LABEL, STATUS_NEXT, starsHtml, updateRowRatingCell, authorsShort, attachmentHtml,
    journalRankTier, journalRankQuality, isArxivPaper, rankXrValue, journalRankCellHtml, normHit,
    renderEntityHits };
});

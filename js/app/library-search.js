/* """全文查询、检索词和命中结果。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).librarySearch = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, desktop, state, $, debounce, toast, clearFilters, renderAll, resetActiveFolder, openEpubViewer,
   openPdfViewer, openPdfAt } = ports;

  // ---------- PDF 全文检索（跨库，桌面版） ----------
  /* 全文命中集的版本号：ftHits 赋值点都走 setFtHits（filteredPapers 缓存签名依赖它——
   * 同一 token 内命中集从空到有，签名必须跟着变） */
  function setFtHits(value) {
    state.ftHits = value;
    ports.ftHitsVersion++;
  }
  var runFtSearch = debounce(function () { performFullTextSearch(); }, 80);

  function toggleFullTextSearch() {
    if (!desktop) { toast(T('PDF 全文检索需要桌面版')); return; }
    state.ftEnabled = !state.ftEnabled;
    $('#btn-ft').classList.toggle('active', state.ftEnabled);
    if (!state.ftEnabled) {
      ports.ftSearchToken++;
      setFtHits({});
      var statusEl = $('#ft-status');
      statusEl.hidden = true;
      statusEl.textContent = '';
      renderAll();
      toast(T('已关闭 PDF 全文检索'));
      return;
    }
    toast(T('PDF 全文检索已开启：在搜索框输入关键词后检索 PDF 正文'));
    if ($('#search').value.trim()) performFullTextSearch();
    else renderAll();
  }

  function performFullTextSearch() {
    var query = $('#search').value.trim();
    var token = ++ports.ftSearchToken;
    if (!state.ftEnabled || !query) {
      setFtHits({});
      $('#ft-status').hidden = true;
      renderAll();
      return;
    }
    if (!window.LitPdfSearch) return;
    var candidates = state.papers.filter(function (p) {
      return !p.deletedAt && ((p.attachments || []).some(function (attachment) {
        return (attachment.kind === 'pdf' || attachment.kind === 'epub') && attachment.path;
      }) || !!p.pdfPath);
    });
    var statusEl = $('#ft-status');
    statusEl.hidden = false;
    statusEl.textContent = candidates.length
      ? T('全文检索中…（') + candidates.length + T(' 篇，首次较慢）')
      : T('库内没有带本地全文文件（PDF/EPUB）的文献');
    window.LitPdfSearch.search(query, candidates, function (progress) {
      if (token !== ports.ftSearchToken) return;
      statusEl.textContent = T('全文检索中 ') + progress.done + '/' + progress.total + '…';
    }).then(function (hits) {
      if (token !== ports.ftSearchToken) return;
      var hitsById = {};
      var totalMatches = 0;
      hits.forEach(function (hit) {
        var current = hitsById[hit.paper.id];
        if (!current) current = hitsById[hit.paper.id] = { paper: hit.paper, pages: [], count: 0, attachmentId: hit.attachmentId || '', attachments: [] };
        current.attachments.push(hit);
        if (!current.pages.length) { current.pages = hit.pages; current.attachmentId = hit.attachmentId || ''; }
        current.count += hit.count;
        totalMatches += hit.count;
      });
      state.tablePage = 0;
      setFtHits(hitsById);
      var matchedPapers = Object.keys(hitsById).length;
      statusEl.textContent = matchedPapers
        ? T('命中 ') + matchedPapers + T(' 篇 · ') + totalMatches + T(' 个命中页') +
          (hits.some(function (hit) { return hit.truncated; }) ? T('（只显示前 2000 个命中页，请缩小关键词）') : '')
        : T('全文中未找到「') + query + '」';
      renderAll();
    }).catch(function () {
      if (token !== ports.ftSearchToken) return;
      statusEl.textContent = T('全文检索失败');
    });
  }

  function openFullTextHit(paper, hit) {
    var query = state.filters.q;
    if (query) $('#pdf-search').value = query;
    if (hit && hit.attachmentId) {
      var hitAtt = (paper.attachments || []).filter(function (a) { return a && a.id === hit.attachmentId; })[0];
      if (hitAtt && hitAtt.kind === 'epub') {
        // EPUB 命中：打开对应章节并在书内搜索高亮
        openEpubViewer(paper, hitAtt.id, (hit.pages && hit.pages[0]) || 0, query);
        return;
      }
      openPdfAt({ paperId: paper.id, attachmentId: hit.attachmentId, page: (hit.pages && hit.pages[0] || 0) + 1 });
    } else openPdfViewer(paper);
  }

  function openBibkeySearch() {
    $('#bibkey-search-mask').hidden = false;
    $('#bibkey-search-status').textContent = '';
    // 列出库内已有 bibkey 供自动补全（多选场景用户可能记不全拼写）
    var suggestions = [];
    state.papers.forEach(function (paper) {
      var key = String(paper.key || '').trim();
      if (key && suggestions.indexOf(key) === -1) suggestions.push(key);
    });
    suggestions.sort();
    $('#bibkey-suggest').innerHTML = suggestions.map(function (key) {
      return '<option value="' + key.replace(/"/g, '&quot;') + '"></option>';
    }).join('');
    $('#bibkey-search-input').focus();
    $('#bibkey-search-input').select();
  }

  function searchByBibkeys() {
    var keys = $('#bibkey-search-input').value.split(/[,，\s]+/).map(function (key) {
      return key.trim().toLowerCase();
    }).filter(Boolean);
    var unique = [];
    keys.forEach(function (key) { if (unique.indexOf(key) === -1) unique.push(key); });
    if (!unique.length) { $('#bibkey-search-status').textContent = T('请输入至少一个 bibkey'); return; }
    var available = {};
    state.papers.forEach(function (paper) { available[String(paper.key || '').toLowerCase()] = true; });
    var missing = unique.filter(function (key) { return !available[key]; });
    clearFilters();
    resetActiveFolder();
    state.filters.bibkeys = unique;
    $('#bibkey-search-mask').hidden = true;
    renderAll();
    var found = unique.length - missing.length;
    if (found) {
      toast(T('找到 ') + found + T(' 篇') + (missing.length ? T('；未找到：') + missing.join(', ') : ''));
    } else {
      toast(T('未找到任何匹配的 bibkey：') + unique.join(', '), 6000);
    }
  }

  return { setFtHits, runFtSearch, toggleFullTextSearch, performFullTextSearch, openFullTextHit,
    openBibkeySearch, searchByBibkeys };
});

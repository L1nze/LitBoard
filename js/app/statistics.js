/* """统计、年份图与标签筛选。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).statistics = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, state, $, clearFilters, setFtHits, renderAll, papersSignature, resetActiveFolder, tagFrequency } = ports;

  /* 统计条：全库扫描的结果按文献集合签名缓存（renderAll 高频路径不再逐次全库遍历） */
  var renderStatsCache = { sig: '', data: null };
  function computeStatsData() {
    var livePapers = state.papers.filter(function (p) { return !p.deletedAt; });
    var total = livePapers.length;
    var monthAgo = Date.now() - 30 * 24 * 60 * 60 * 1000;
    var thisMonth = 0, localPdf = 0, completeFields = 0, missingDoi = 0, missingAbstract = 0;
    livePapers.forEach(function (p) {
      if (p.addedAt >= monthAgo) thisMonth++;
      if (p.pdfPath) localPdf++;
      if (p.authors && p.authors.length) completeFields++;
      if (p.year != null) completeFields++;
      if (p.venue) completeFields++;
      if (p.doi) completeFields++; else missingDoi++;
      if (p.abstract) completeFields++; else missingAbstract++;
    });
    var years = livePapers.map(function (p) { return p.year; }).filter(function (y) { return y != null; });
    return { total: total, thisMonth: thisMonth, localPdf: localPdf, completeFields: completeFields,
      missingDoi: missingDoi, missingAbstract: missingAbstract,
      minYear: years.length ? Math.min.apply(null, years) : null,
      maxYear: years.length ? Math.max.apply(null, years) : null };
  }
  function renderStats() {
    // 「近 30 天」随墙钟滑动：签名带上天级时间桶，跨天最多多算一次
    var sig = papersSignature() + '|' + Math.floor(Date.now() / 86400000);
    if (renderStatsCache.sig !== sig || !renderStatsCache.data) {
      renderStatsCache = { sig: sig, data: computeStatsData() };
    }
    var d = renderStatsCache.data;
    var total = d.total;
    $('#stat-total').textContent = total;
    var pdfPct = total ? Math.round(d.localPdf / total * 100) + '%' : '0%';
    $('#stat-pdf').textContent = pdfPct;
    $('#stat-pdf-hint').textContent = total ? d.localPdf + ' / ' + total + T(' 篇已落地') : T('暂无文献');
    $('#stat-completeness').textContent = total ? Math.round(d.completeFields / (total * 5) * 100) + '%' : '0%';
    var doiBtn = $('#stat-missing-doi');
    var absBtn = $('#stat-missing-abstract');
    doiBtn.hidden = !total || !d.missingDoi;
    doiBtn.textContent = T('缺 DOI ') + d.missingDoi;
    absBtn.hidden = !total || !d.missingAbstract;
    absBtn.textContent = T('缺摘要 ') + d.missingAbstract;
    $('#stat-total-hint').textContent = d.minYear != null ? d.minYear + ' – ' + d.maxYear : ' ';
    var stripText = $('#stats-strip-text');
    if (stripText) {
      var parts = [total + T(' 篇')];
      if (total) parts.push(T('本地 PDF ') + pdfPct);
      if (d.thisMonth) parts.push(T('近 30 天 +') + d.thisMonth);
      stripText.textContent = parts.join(' · ');
    }
  }

  /* 柱图整块缓存：签名 = 文献集合 + 显示范围开关 + 年份筛选（影响柱子 dimmed 类）。
   * 命中时直接跳过重建——已渲染柱子的 mouseenter/click 监听器随 DOM 保留，
   * 闭包捕获的年份数据仍与缓存签名一致，不会丢事件也不会指向旧数据。 */
  var renderChartCache = { sig: '' };
  function renderChart() {
    var chartSig = papersSignature() + '|' + (ports.chartShowAllYears ? 1 : 0) + '|' +
      (state.filters.year == null ? '' : state.filters.year);
    if (renderChartCache.sig === chartSig) return;
    renderChartCache.sig = chartSig;
    var body = $('#year-chart');
    body.innerHTML = '';
    var old = $('.ybar-x'); if (old) old.remove();

    var counts = {};
    state.papers.forEach(function (p) { if (!p.deletedAt && !state.hiddenPurged[p.id] && p.year != null) counts[p.year] = (counts[p.year] || 0) + 1; });
    var years = Object.keys(counts).map(Number).sort(function (a, b) { return a - b; });
    if (!years.length) {
      body.innerHTML = T('<div class="chart-empty">导入文献后显示年份分布</div>');
      $('#chart-peak').textContent = '';
      $('#chart-range').hidden = true;
      return;
    }
    var minY = years[0], maxY = years[years.length - 1];
    var recentStart = maxY - 19;
    ports.chartRecentStart = recentStart;
    var showAll = ports.chartShowAllYears;
    $('#chart-range').hidden = minY >= recentStart;
    $('#chart-range').textContent = showAll ? T('只看近 20 年') : T('查看全部年份');
    $('#chart-range').setAttribute('aria-pressed', String(showAll));
    var seq = [];
    if (showAll && maxY - minY > 50) seq = years; // 全时段跨度太大时只画有数据的年份
    else for (var y = showAll ? minY : Math.max(minY, recentStart); y <= maxY; y++) seq.push(y);
    var maxCount = Math.max.apply(null, seq.map(function (y) { return counts[y] || 0; }));
    var peakYear = seq.reduce(function (best, y) { return (counts[y] || 0) > (counts[best] || 0) ? y : best; }, seq[0]);
    $('#chart-peak').textContent = T('峰值 ') + peakYear + T(' 年 · ') + counts[peakYear] + T(' 篇');

    var tooltip = $('#chart-tooltip');
    if (!showAll && minY < recentStart) {
      var earlierCount = years.filter(function (y) { return y < recentStart; })
        .reduce(function (sum, y) { return sum + counts[y]; }, 0);
      var earlierBar = document.createElement('div');
      earlierBar.className = 'ybar earlier';
      earlierBar.style.height = '16px';
      earlierBar.setAttribute('aria-label', recentStart + T(' 年前 · ') + earlierCount + T(' 篇'));
      earlierBar.addEventListener('mouseenter', function () {
        tooltip.textContent = T('更早') + ' · ' + earlierCount + T(' 篇');
        tooltip.hidden = false;
        var cardRect = earlierBar.closest('.chart-card').getBoundingClientRect();
        var r = earlierBar.getBoundingClientRect();
        tooltip.style.left = (r.left - cardRect.left + r.width / 2) + 'px';
        tooltip.style.top = (r.top - cardRect.top - 6) + 'px';
      });
      earlierBar.addEventListener('mouseleave', function () { tooltip.hidden = true; });
      body.appendChild(earlierBar);
    }
    seq.forEach(function (y) {
      var c = counts[y] || 0;
      var bar = document.createElement('div');
      bar.className = 'ybar' + (state.filters.year != null && state.filters.year !== y ? ' dimmed' : '');
      bar.style.height = c ? Math.max(4, Math.round(c / maxCount * 100)) + '%' : '2px';
      if (!c) bar.style.background = 'var(--gridline)';
      bar.setAttribute('aria-label', y + T(' 年 ') + c + T(' 篇'));
      bar.dataset.year = y;
      bar.addEventListener('mouseenter', function () {
        tooltip.textContent = y + T(' 年 · ') + c + T(' 篇');
        tooltip.hidden = false;
        var cardRect = bar.closest('.chart-card').getBoundingClientRect();
        var r = bar.getBoundingClientRect();
        tooltip.style.left = (r.left - cardRect.left + r.width / 2) + 'px';
        tooltip.style.top = (r.top - cardRect.top - 6) + 'px';
      });
      bar.addEventListener('mouseleave', function () { tooltip.hidden = true; });
      bar.addEventListener('click', function () {
        if (state.filters.year === y) {
          state.filters.year = null;
        } else {
          // 柱图统计整个正式库；点击后列表也切到同一范围，避免旧筛选遮住这几篇。
          clearFilters();
          resetActiveFolder();
          state.activeFolderIds = [];
          state.activeSavedSearchId = '';
          state.activeSavedSearchIds = [];
          state.ftEnabled = false;
          ports.ftSearchToken++;
          setFtHits({});
          $('#btn-ft').classList.remove('active');
          $('#ft-status').hidden = true;
          state.filters.year = y;
        }
        state.tablePage = 0;
        renderAll();
      });
      body.appendChild(bar);
    });

    // x 轴刻度：首尾年份 + 中间一个
    var axis = document.createElement('div');
    axis.className = 'ybar-x';
    if (!showAll && minY < recentStart) {
      var earlierLabel = document.createElement('span');
      earlierLabel.textContent = T('更早');
      axis.appendChild(earlierLabel);
    }
    var mid = seq[Math.floor(seq.length / 2)];
    seq.forEach(function (y) {
      var s = document.createElement('span');
      if ((y === seq[0] && (showAll || minY >= recentStart)) ||
          y === maxY || (seq.length > 4 && y === mid)) s.textContent = y;
      axis.appendChild(s);
    });
    body.parentNode.appendChild(axis);

    $('#chart-note').textContent = state.filters.year != null
      ? T('已筛选 ') + state.filters.year + T(' 年，点击同一柱取消')
      : T('点击柱子可按年份筛选');
  }

  /* 标签 chips 整块缓存：签名 = 文献集合 + 当前标签筛选（active 类）；命中跳过重建，
   * chip 的 click 监听器随 DOM 保留（闭包捕获的标签与频次仍与签名一致） */
  var renderTagChipsCache = { sig: '' };
  function renderTagChips() {
    var chipsSig = papersSignature() + '|' + (state.filters.tag || '');
    if (renderTagChipsCache.sig === chipsSig) return;
    renderTagChipsCache.sig = chipsSig;
    var wrap = $('#tag-chips');
    var freq = tagFrequency();
    var tags = Object.keys(freq).sort(function (a, b) { return freq[b] - freq[a]; }).slice(0, 12);
    wrap.innerHTML = '';
    $('#tag-list-resize').hidden = tags.length === 0;
    $('#sidebar-tag-panel').classList.toggle('no-tags', tags.length === 0);
    tags.forEach(function (t) {
      var b = document.createElement('button');
      b.className = 'chip' + (state.filters.tag === t ? ' active' : '');
      if (state.tagColors[t]) b.style.setProperty('--tag-color', state.tagColors[t]);
      b.textContent = t + ' ' + freq[t];
      b.title = t + ' ' + freq[t];
      b.addEventListener('click', function () {
        state.filters.tag = (state.filters.tag === t) ? '' : t;
        state.tablePage = 0;
        renderAll();
      });
      wrap.appendChild(b);
    });
  }

  return { renderStats, renderChart, renderTagChips };
});

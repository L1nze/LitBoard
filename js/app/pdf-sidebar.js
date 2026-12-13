/* """PDF 大纲与缩略图。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).pdfSidebar = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, $, $all, pdfState, PDF_SIDE_COLLAPSED_KEY } = ports;

  // ---------- 大纲 / 缩略图 ----------
  function markPdfOutline(page) {
    var active = null;
    var previous = $('#pdf-outline .pdf-outline-row.active');
    ports.pdfOutlineRows.forEach(function (entry) {
      entry.row.classList.remove('active');
      if (entry.page <= page && !entry.row.closest('.pdf-outline-children[hidden]') &&
          (!active || entry.page >= active.page)) active = entry;
    });
    if (active) {
      active.row.classList.add('active');
      if (active.row !== previous && !$('#pdf-side').hidden && $('#pdf-side').dataset.tab === 'outline') {
        active.row.scrollIntoView({ block: 'nearest', inline: 'nearest' });
      }
    }
  }

  function renderPdfOutline(doc) {
    var wrap = $('#pdf-outline');
    wrap.innerHTML = '';
    ports.pdfOutlineRows = [];
    if (!doc) return;
    doc.getOutline().then(function (outline) {
      if (!pdfState.handle || pdfState.handle.doc !== doc) return;
      if (!outline || !outline.length) {
        wrap.innerHTML = T('<div class="pdf-side-empty">本文档没有大纲</div>');
        return;
      }
      function addItems(items, parent) {
        items.forEach(function (item) {
          var node = document.createElement('div');
          node.className = 'pdf-outline-node';
          var rowWrap = document.createElement('div');
          rowWrap.className = 'pdf-outline-row';
          var toggle = document.createElement('button');
          toggle.type = 'button';
          toggle.className = 'pdf-outline-toggle';
          toggle.textContent = item.down && item.down.length ? '›' : '';
          toggle.disabled = !item.down || !item.down.length;
          var row = document.createElement('button');
          row.type = 'button';
          row.className = 'pdf-outline-item';
          row.title = item.title || '';
          row.textContent = item.title || T('(未命名)');
          row.addEventListener('click', function () {
            if (Number.isFinite(Number(item.page)) && Number(item.page) >= 0) ports.goToPdfPage(Number(item.page) + 1);
          });
          rowWrap.appendChild(toggle);
          rowWrap.appendChild(row);
          node.appendChild(rowWrap);
          parent.appendChild(node);
          if (Number.isInteger(item.page) && item.page >= 0) ports.pdfOutlineRows.push({ row: rowWrap, page: item.page + 1 });
          if (item.down && item.down.length) {
            var children = document.createElement('div');
            children.className = 'pdf-outline-children';
            children.hidden = item.open === false;
            toggle.setAttribute('aria-expanded', String(!children.hidden));
            toggle.setAttribute('aria-label', T('展开或收起大纲章节'));
            toggle.addEventListener('click', function () {
              children.hidden = !children.hidden;
              toggle.setAttribute('aria-expanded', String(!children.hidden));
              markPdfOutline(pdfState.currentPage);
            });
            node.appendChild(children);
            addItems(item.down, children);
          }
        });
      }
      addItems(outline, wrap);
      markPdfOutline(pdfState.currentPage);
    }).catch(function () {
      if (pdfState.handle && pdfState.handle.doc === doc) wrap.innerHTML = T('<div class="pdf-side-empty">大纲读取失败</div>');
    });
  }

  function markPdfThumb(page) {
    $all('#pdf-thumbs .pdf-thumb').forEach(function (el) {
      el.classList.toggle('active', Number(el.dataset.page) === page);
    });
    if (!$('#pdf-side').hidden && $('#pdf-side').dataset.tab === 'thumbs') {
      var active = $('#pdf-thumbs .pdf-thumb.active');
      if (active) active.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    }
  }

  function renderPdfThumbs(doc) {
    var wrap = $('#pdf-thumbs');
    wrap.innerHTML = '';
    if (ports.pdfThumbsObserver) { ports.pdfThumbsObserver.disconnect(); ports.pdfThumbsObserver = null; }
    if (!doc) return;
    var pages = doc.numPages;
    for (var p = 1; p <= pages; p++) {
      (function (pageNum) {
        var item = document.createElement('button');
        item.type = 'button';
        item.className = 'pdf-thumb';
        item.dataset.page = pageNum;
        item.setAttribute('aria-label', T('页码') + ' ' + pageNum);
        item.innerHTML = '<div class="pdf-thumb-canvas-wrap"><span class="pdf-thumb-placeholder">' + pageNum + '</span></div>' +
          '<span class="pdf-thumb-num">' + pageNum + '</span>';
        item.addEventListener('click', function () { ports.goToPdfPage(pageNum); });
        wrap.appendChild(item);
      })(p);
    }
    ports.pdfThumbsObserver = new IntersectionObserver(function (entries) {
      entries.forEach(function (entry) {
        if (!entry.isIntersecting) return;
        var item = entry.target;
        if (item.dataset.done) return;
        item.dataset.done = '1';
        var pageNum = Number(item.dataset.page);
        doc.getPage(pageNum).then(function (page) {
          if (!pdfState.handle || pdfState.handle.doc !== doc || !item.isConnected) return;
          var viewport = page.getViewport({ scale: 1 });
          var scale = 120 * (window.devicePixelRatio || 1) / viewport.width;
          var thumbViewport = page.getViewport({ scale: scale });
          var canvas = document.createElement('canvas');
          canvas.style.width = '120px';
          canvas.style.height = Math.round(120 * viewport.height / viewport.width) + 'px';
          var holder = item.querySelector('.pdf-thumb-canvas-wrap');
          holder.innerHTML = '';
          holder.appendChild(canvas);
          return page.renderToCanvas(canvas, thumbViewport.scale, thumbViewport.rotation);
        }).catch(function () {});
      });
    }, { root: wrap, rootMargin: '200px 0px' });
    Array.prototype.forEach.call(wrap.children, function (child) { ports.pdfThumbsObserver.observe(child); });
    markPdfThumb(pdfState.currentPage || 1);
  }

  function setPdfSideVisible(show) {
    var side = $('#pdf-side');
    side.hidden = !show;
    side.inert = !show;
    $('#pdf-reader-main').classList.toggle('pdf-side-collapsed', !show);
    $('#pdf-side-resizer').hidden = !show;
    $('#pdf-side-open').hidden = show;
    $('#pdf-side-open').setAttribute('aria-expanded', String(show));
    $('#pdf-side-toggle').setAttribute('aria-pressed', show ? 'true' : 'false');
    try { localStorage.setItem(PDF_SIDE_COLLAPSED_KEY, show ? '0' : '1'); } catch (e) {}
    if (show) selectPdfSideTab(side.dataset.tab || 'thumbs');
  }

  function selectPdfSideTab(tab) {
    var side = $('#pdf-side');
    if (side.hidden) setPdfSideVisible(true);
    side.dataset.tab = tab;
    $('#pdf-side-tab-outline').classList.toggle('active', tab === 'outline');
    $('#pdf-side-tab-thumbs').classList.toggle('active', tab === 'thumbs');
    $('#pdf-side-tab-outline').setAttribute('aria-selected', String(tab === 'outline'));
    $('#pdf-side-tab-thumbs').setAttribute('aria-selected', String(tab === 'thumbs'));
    $('#pdf-side-tab-outline').tabIndex = tab === 'outline' ? 0 : -1;
    $('#pdf-side-tab-thumbs').tabIndex = tab === 'thumbs' ? 0 : -1;
    $('#pdf-outline').hidden = tab !== 'outline';
    $('#pdf-thumbs').hidden = tab !== 'thumbs';
    if (pdfState.handle && pdfState.handle.doc) {
      if (tab === 'outline' && !$('#pdf-outline').childNodes.length) renderPdfOutline(pdfState.handle.doc);
      if (tab === 'thumbs' && !$('#pdf-thumbs').childNodes.length) renderPdfThumbs(pdfState.handle.doc);
    }
    if (tab === 'thumbs') markPdfThumb(pdfState.currentPage);
    else markPdfOutline(pdfState.currentPage);
  }

  return { markPdfOutline, renderPdfOutline, markPdfThumb, renderPdfThumbs, setPdfSideVisible, selectPdfSideTab };
});

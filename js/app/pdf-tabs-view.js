/* """PDF 阅读进度与标签渲染。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).pdfTabsView = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, desktop, $, debounce, save, renderAll, primaryAttachment, epubState, persistEpubReadPos,
   stashEpubTab, switchEpubTab, closeEpubTab, epubTtsStop, switchPdfTab, closePdfTab } = ports;

  // ---------- 内置 PDF 阅读器 ----------
  var pdfState = {
    handle: null, scale: 1.35, rotation: 0, paper: null, attachment: null, attachmentId: '', layout: 'single', currentPage: 1, pageCount: 0,
    selectedText: '', selectionPositions: [], annotationColor: '#ffd400', translationRequest: 0,
    renderToken: 0, searchResults: [], searchMatches: [], searchIndex: -1
  };
  var PDF_SIDE_WIDTH_KEY = 'litboard.pdfSideWidth';
  var PDF_SIDE_COLLAPSED_KEY = 'litboard.pdfSideCollapsed';
  var PDF_READING_THRESHOLD_MS = 10 * 60 * 1000;
  var pdfReadingElapsed = Object.create(null);
  var pdfReadingActive = null;

  function pausePdfReadingTimer() {
    if (!pdfReadingActive) return;
    clearTimeout(pdfReadingActive.timer);
    pdfReadingElapsed[pdfReadingActive.key] = (pdfReadingElapsed[pdfReadingActive.key] || 0) +
      Math.max(0, Date.now() - pdfReadingActive.started);
    pdfReadingActive = null;
  }

  function startPdfReadingTimer(paper, attachmentId) {
    pausePdfReadingTimer();
    if (!paper || !attachmentId || paper.status !== 'unread' || document.hidden || $('#pdf-overlay').hidden) return;
    var key = paper.id + ':' + attachmentId;
    var active = { paper: paper, key: key, started: Date.now(), timer: null };
    pdfReadingActive = active;
    active.timer = setTimeout(function () {
      if (pdfReadingActive !== active) return;
      pausePdfReadingTimer();
      if (paper.status !== 'unread' || $('#pdf-overlay').hidden || !pdfState.paper ||
          pdfState.paper.id !== paper.id || pdfState.attachmentId !== attachmentId) return;
      paper.status = 'reading';
      save();
      renderAll();
      if (ports.drawerId === paper.id) $('#d-status').value = 'reading';
    }, Math.max(0, PDF_READING_THRESHOLD_MS - (pdfReadingElapsed[key] || 0)));
  }

  document.addEventListener('visibilitychange', function () {
    if (document.hidden) pausePdfReadingTimer();
    else if (!$('#pdf-overlay').hidden && pdfState.pageCount > 0) startPdfReadingTimer(pdfState.paper, pdfState.attachmentId);
  });

  function persistReadPos(paperId) {
    if (!desktop || !desktop.setSetting || !pdfState.paper || pdfState.paper.id !== paperId) return;
    var attachmentId = pdfState.attachmentId || '';
    desktop.setSetting('readpos:' + paperId + ':' + attachmentId, {
      attachmentId: attachmentId,
      page: pdfState.currentPage || 1,
      scale: pdfState.scale,
      layout: pdfState.layout,
      rotation: pdfState.rotation,
      scrollTop: $('#pdf-scroll').scrollTop || 0
    }).catch(function () {});
  }
  var saveReadPos = debounce(function () {
    if (pdfState.paper) persistReadPos(pdfState.paper.id);
  }, 800);

  function pdfAttachment(paper, attachmentId) {
    if (!paper) return null;
    var atts = paper.attachments || [];
    if (attachmentId) return atts.find(function (att) { return att.id === attachmentId; }) || null;
    return primaryAttachment(paper);
  }

  // 阅读器渲染层只看当前附件的批注（F06：防跨附件串显）
  function viewerAnnotations() {
    return annotationsForAttachment(pdfState.paper, pdfState.attachment);
  }
  function syncViewerAnnotations() {
    if (pdfState.handle) pdfState.handle.setAnnotations(viewerAnnotations());
  }

  function annotationsForAttachment(paper, attachment) {
    if (!paper || !attachment) return [];
    return (paper.pdfAnnotations || []).filter(function (annotation) {
      return annotation.attachmentId === attachment.id && annotation.sourceStatus !== 'unresolved';
    });
  }

  function stashPdfTab() {
    if (!pdfState.paper) return;
    // 同一条目可有多个 PDF 标签，必须按附件身份保存，不能覆盖同条目的第一个标签。
    var tab = window.LitPdfTabs.find(ports.pdfTabs, pdfState.paper.id, pdfState.attachmentId);
    if (tab) {
      tab.page = pdfState.currentPage;
      tab.attachment = pdfState.attachment;
      tab.scale = pdfState.scale;
      tab.layout = pdfState.layout;
      tab.rotation = pdfState.rotation;
      tab.scrollTop = $('#pdf-scroll').scrollTop || 0;
    }
  }

  function goToLibraryTab() {
    ++ports.pdfOpenRequest;
    pausePdfReadingTimer();
    saveReadPos.flush();
    stashPdfTab();
    if (!$('#epub-overlay').hidden) { stashEpubTab(); persistEpubReadPos.flush(); }
    ports.hidePdfTranslation();
    setPdfPageLocked(false);
    $('#pdf-overlay').hidden = true;
    $('#epub-overlay').hidden = true;
    epubTtsStop();
    renderPdfTabs();
  }

  function setPdfPageLocked(locked) {
    document.body.classList.toggle('pdf-locked', !!locked);
  }

  function renderPdfTabs() {
    var bar = $('#pdf-tabs');
    bar.innerHTML = '';
    var pdfActive = !$('#pdf-overlay').hidden && !!pdfState.paper;
    var epubActive = !$('#epub-overlay').hidden && !!epubState.paper;
    // 第一个标签固定为「文献库」
    var libChip = document.createElement('span');
    libChip.className = 'pdf-tab' + ((pdfActive || epubActive) ? '' : ' active');
    var libTitle = document.createElement('button');
    libTitle.type = 'button';
    libTitle.className = 'pdf-tab-title';
    libTitle.title = T('返回文献库');
    libTitle.textContent = T('▤ 文献库');
    libTitle.addEventListener('click', goToLibraryTab);
    libChip.appendChild(libTitle);
    bar.appendChild(libChip);
    ports.pdfTabs.forEach(function (tab) {
      var chip = document.createElement('span');
      chip.className = 'pdf-tab' + (pdfActive && pdfState.paper.id === tab.paper.id && pdfState.attachmentId === (tab.attachment && tab.attachment.id || '') ? ' active' : '');
      var title = document.createElement('button');
      title.type = 'button';
      title.className = 'pdf-tab-title';
      title.title = tab.paper.title || tab.paper.pdfFileName || 'PDF';
      title.textContent = (tab.paper.title || tab.paper.pdfFileName || 'PDF').slice(0, 26);
       title.addEventListener('click', function () { switchPdfTab(tab.key); });
      var close = document.createElement('button');
      close.type = 'button';
      close.className = 'pdf-tab-x';
      close.title = T('关闭该标签');
      close.textContent = '×';
      close.addEventListener('click', function (e) {
        e.stopPropagation();
         closePdfTab(tab.key);
      });
      chip.appendChild(title);
      chip.appendChild(close);
      bar.appendChild(chip);
    });
    ports.epubTabs.forEach(function (tab) {
      var chip = document.createElement('span');
      chip.className = 'pdf-tab' + (epubActive && epubState.paper.id === tab.paper.id && epubState.attachmentId === (tab.attachment && tab.attachment.id || '') ? ' active' : '');
      var title = document.createElement('button');
      title.type = 'button';
      title.className = 'pdf-tab-title';
      title.title = tab.paper.title || tab.attachment.fileName || 'EPUB';
      title.textContent = '📖 ' + (tab.paper.title || tab.attachment.fileName || 'EPUB').slice(0, 24);
      title.addEventListener('click', function () { switchEpubTab(tab.key); });
      var close = document.createElement('button');
      close.type = 'button';
      close.className = 'pdf-tab-x';
      close.title = T('关闭该标签');
      close.textContent = '×';
      close.addEventListener('click', function (e) {
        e.stopPropagation();
        closeEpubTab(tab.key);
      });
      chip.appendChild(title);
      chip.appendChild(close);
      bar.appendChild(chip);
    });
  }

  return { pdfState, PDF_SIDE_WIDTH_KEY, PDF_SIDE_COLLAPSED_KEY, pdfReadingElapsed, pausePdfReadingTimer,
    startPdfReadingTimer, persistReadPos, saveReadPos, pdfAttachment, syncViewerAnnotations,
    annotationsForAttachment, stashPdfTab, setPdfPageLocked, renderPdfTabs };
});

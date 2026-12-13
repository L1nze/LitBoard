/* """EPUB 阅读状态、进度和目录。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).epubPosition = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, desktop, $, $all, debounce } = ports;

  // ---------- 内置 EPUB 阅读器（阶段六） ----------
  var epubState = {
    paper: null, attachment: null, attachmentId: '', api: null,
    tocItems: [], cfi: '', annotationColor: '#ffd400',
    pendingSelection: null, token: 0, fontSize: 16, theme: 'light'
  };
  var epubProgressEl = null; // 进度条常驻元素（激活重建视图时重挂，避免被 innerHTML 清掉）
  function keepEpubProgress() {
    if (!epubProgressEl) epubProgressEl = $('#epub-progress');
    var view = $('#epub-view');
    if (epubProgressEl && view && epubProgressEl.parentNode !== view) view.appendChild(epubProgressEl);
    var fill = $('#epub-progress-fill');
    if (fill) fill.style.width = '0%';
  }
  function showEpubProgress() {
    if (!epubState.api) return;
    var prog = epubState.api.progress();
    if (!prog) return;
    var fill = $('#epub-progress-fill');
    if (fill) fill.style.width = prog.percent + '%';
    return Math.round(prog.percent);
  }

  function epubAttachment(paper, attachmentId) {
    if (!paper) return null;
    var atts = paper.attachments || [];
    if (attachmentId) return atts.find(function (att) { return att.id === attachmentId; }) || null;
    return atts.find(function (att) { return att.kind === 'epub' && att.path; }) || null;
  }

  var persistEpubReadPos = debounce(function () {
    if (!desktop || !desktop.setSetting || !epubState.paper) return;
    desktop.setSetting('readpos:epub:' + epubState.paper.id + ':' + epubState.attachmentId, window.LitEpub.encodeReadPos({
      cfi: epubState.cfi, fontSize: epubState.fontSize, theme: epubState.theme
    })).catch(function () {});
  }, 5000);

  function stashEpubTab() {
    if (!epubState.paper) return;
    var tab = ports.epubTabs.find(function (t) { return t.key === epubState.paper.id + ':' + epubState.attachmentId; });
    if (tab) {
      tab.cfi = epubState.cfi;
      tab.fontSize = epubState.fontSize;
      tab.theme = epubState.theme;
    }
  }

  function epubOnRelocated(cfi, href) {
    epubState.cfi = cfi;
    // 位置标签：当前 TOC 章节名 + 阅读进度百分比
    var label = '';
    epubState.tocItems.forEach(function (item) {
      if (item.href && href && (href === item.href || href.indexOf(item.href.split('#')[0]) === 0)) label = item.label;
    });
    var pct = showEpubProgress();
    $('#epub-location').textContent = (label ? label + ' · ' : '') + (pct != null ? pct + '%' : '');
    $all('#epub-toc .epub-toc-item').forEach(function (btn) {
      btn.classList.toggle('active', !!label && btn.textContent === label);
    });
    persistEpubReadPos();
    // 朗读：等翻章结果
    if (ports.epubTtsState.waitingChapter) {
      ports.epubTtsState.waitingChapter = false;
      ports.epubTtsState.sentences = ports.epubTtsCollect();
      ports.epubTtsState.index = 0;
      if (!ports.epubTtsState.sentences.length) {
        ports.epubTtsState.emptyChapterTries++;
        if (ports.epubTtsState.emptyChapterTries >= 3 || !epubState.api) { ports.epubTtsStop(); if ($('#tts-status')) $('#tts-status').textContent = T('朗读完成'); return; }
        ports.epubTtsState.waitingChapter = true;
        epubState.api.next();
        return;
      }
      ports.epubTtsState.emptyChapterTries = 0;
      ports.epubTtsSpeakNext();
    }
  }

  function epubOnSelected(cfiRange, range, contents) {
    var text = range ? String(range.toString() || '') : '';
    if (!text.trim()) { hideEpubSelPopover(); return; }
    epubState.pendingSelection = window.LitEpub.rangeToAnnotationData(range, cfiRange);
    ports.refreshAgentChips(); // 新选区落定，agent 上下文 chip 即时反映「选中」
    var pop = $('#epub-sel-popover');
    var x = 80, y = 90;
    try {
      var rect = range.getBoundingClientRect();
      var frame = contents && contents.window && contents.window.frameElement ? contents.window.frameElement.getBoundingClientRect() : null;
      if (rect && frame) {
        x = Math.max(8, frame.left + rect.left);
        y = Math.max(8, frame.top + rect.top - 44);
      }
    } catch (e) {}
    pop.style.left = x + 'px';
    pop.style.top = y + 'px';
    pop.hidden = false;
  }
  function hideEpubSelPopover() {
    var had = !!epubState.pendingSelection;
    epubState.pendingSelection = null;
    $('#epub-sel-popover').hidden = true;
    if (had) ports.refreshAgentChips(); // 选区清空，agent 上下文 chip 同步摘掉
  }

  function renderEpubToc(items) {
    epubState.tocItems = items || [];
    var box = $('#epub-toc');
    box.innerHTML = '';
    if (!epubState.tocItems.length) {
      box.innerHTML = T('<p class="d-abstract none">本书没有目录</p>');
      return;
    }
    epubState.tocItems.forEach(function (item) {
      var btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'epub-toc-item';
      btn.style.paddingLeft = (8 + item.depth * 14) + 'px';
      btn.textContent = item.label;
      btn.title = item.label;
      btn.addEventListener('click', function () {
        if (epubState.api && item.href) epubState.api.display(item.href);
      });
      box.appendChild(btn);
    });
  }

  function applyEpubPrefs() {
    if (!epubState.api) return;
    epubState.api.setFontSize(epubState.fontSize);
    epubState.api.setTheme(epubState.theme);
    $('#epub-font-size').textContent = epubState.fontSize + 'px';
  }

  return { epubState, keepEpubProgress, showEpubProgress, epubAttachment, persistEpubReadPos, stashEpubTab,
    epubOnRelocated, epubOnSelected, hideEpubSelPopover, renderEpubToc, applyEpubPrefs };
});

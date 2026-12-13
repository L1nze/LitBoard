/* """EPUB 朗读与批注。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).epubAnnotations = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, $, toast, save, makeSnapshot, commitUndo, epubState, hideEpubSelPopover, renderEpubNoteStale,
   annotationUid } = ports;

  /* EPUB 朗读：本章句子播完自动 next() 翻章（ relocated 钩子续播，空章最多跳 3 个） */
  var epubTtsState = { sentences: [], index: 0, speaking: false, waitingChapter: false, emptyChapterTries: 0 };

  /* 朗读状态栏：EPUB 朗读专用（PDF 朗读已裁撤），语速/暂停/停止共用一份 */
  var ttsState = { rate: 1.2, paused: false, bar: null };
  function ttsEnsureBar(parent) {
    if (ttsState.bar) return ttsState.bar;
    var bar = document.createElement('div');
    bar.className = 'pdf-tts-bar';
    bar.hidden = true;
    bar.innerHTML = '<span id="tts-status"></span>' +
      T('<select id="tts-rate" title="语速"><option value="0.8">0.8×</option><option value="1">1×</option><option value="1.2" selected>1.2×</option><option value="1.5">1.5×</option><option value="2">2×</option></select>') +
      T('<button type="button" class="btn btn-ghost btn-xs" id="tts-pause">暂停</button>') +
      T('<button type="button" class="btn btn-ghost btn-xs" id="tts-stop">停止</button>');
    parent.appendChild(bar);
    bar.querySelector('#tts-rate').addEventListener('change', function (e) {
      ttsState.rate = Number(e.target.value) || 1.2;
    });
    bar.querySelector('#tts-pause').addEventListener('click', function () {
      if (!epubTtsState.speaking) return;
      if (!ttsState.paused) { window.speechSynthesis.pause(); ttsState.paused = true; this.textContent = T('继续'); }
      else { window.speechSynthesis.resume(); ttsState.paused = false; this.textContent = T('暂停'); }
    });
    bar.querySelector('#tts-stop').addEventListener('click', function () { epubTtsStop(); });
    ttsState.bar = bar;
    return bar;
  }
  function epubTtsCollect() {
    var t = epubState.api ? epubState.api.visibleText() : '';
    var sentences = [];
    (t.match(/[^。！？.!?]+[。！？.!?]?/g) || []).forEach(function (s) {
      s = s.trim();
      if (s.length > 1) sentences.push(s);
    });
    return sentences;
  }
  function epubTtsSpeakNext() {
    if (!epubTtsState.speaking) return;
    var s = epubTtsState;
    if (s.index >= s.sentences.length) {
      s.sentences = [];
      s.index = 0;
      if (!epubState.api) { epubTtsStop(); return; }
      s.waitingChapter = true;
      epubState.api.next();
      return;
    }
    var u = new window.SpeechSynthesisUtterance(s.sentences[s.index]);
    u.lang = /[㐀-鿿]/.test(s.sentences[s.index]) ? 'zh-CN' : 'en-US';
    u.rate = ttsState.rate;
    u.onend = function () { s.index++; epubTtsSpeakNext(); };
    u.onerror = function () { s.index++; epubTtsSpeakNext(); };
    if ($('#tts-status')) $('#tts-status').textContent = T('第 ') + (s.index + 1) + '/' + s.sentences.length + T(' 句');
    window.speechSynthesis.speak(u);
  }
  function epubTtsStop() {
    epubTtsState.speaking = false;
    epubTtsState.waitingChapter = false;
    window.speechSynthesis.cancel();
    if (ttsState.bar) ttsState.bar.hidden = true;
  }
  function epubTtsToggle() {
    if (epubTtsState.speaking) { epubTtsStop(); return; }
    var sentences = epubTtsCollect();
    if (!sentences.length) { toast(T('本章没有可朗读的文本')); return; }
    epubTtsState.sentences = sentences;
    epubTtsState.index = 0;
    epubTtsState.speaking = true;
    epubTtsState.emptyChapterTries = 0;
    ttsState.paused = false;
    var epubBar = ttsEnsureBar($('#epub-overlay'));
    epubBar.hidden = false;
    var epubPause = epubBar.querySelector('#tts-pause');
    if (epubPause) epubPause.textContent = T('暂停');
    epubTtsSpeakNext();
  }

  /* ---- EPUB 批注（CFI 定位，阶段六切片 3） ---- */
  function attachEpubRenditionAnnotation(ann) {
    if (!epubState.api || !ann || !ann.position || !ann.position.cfi) return;
    try {
      epubState.api.rendition.annotations.add(
        ann.type === 'underline' ? 'underline' : 'highlight',
        ann.position.cfi,
        { id: ann.id },
        null,
        'lb-epub-ann',
        { fill: ann.color || '#ffd400' }
      );
    } catch (e) {}
  }
  function attachAllEpubRenditionAnnotations() {
    if (!epubState.api || !epubState.paper) return;
    ports.annotationsForAttachment(epubState.paper, epubState.attachment).forEach(attachEpubRenditionAnnotation);
  }
  function detachEpubRenditionAnnotation(ann) {
    if (!epubState.api || !ann || !ann.position || !ann.position.cfi) return;
    try {
      epubState.api.rendition.annotations.remove(ann.type === 'underline' ? 'underline' : 'highlight', ann.position.cfi);
    } catch (e) {}
  }

  function createEpubAnnotation(type, comment) {
    var sel = epubState.pendingSelection;
    if (!epubState.paper || !sel || !sel.cfi) { hideEpubSelPopover(); return; }
    var now = Date.now();
    var undoBefore = makeSnapshot({ papers: [epubState.paper.id] });
    var addition = {
      id: annotationUid(), type: type, color: epubState.annotationColor, attachmentId: epubState.attachmentId,
      text: (sel.text || '').slice(0, 12000), comment: comment || '',
      position: { cfi: sel.cfi, textAnchor: { exact: (sel.text || '').slice(0, 2000), prefix: '', suffix: '' } },
      createdAt: now, updatedAt: now
    };
    epubState.paper.pdfAnnotations = window.LitModel.normalizePdfAnnotations(
      (epubState.paper.pdfAnnotations || []).concat([addition])
    );
    commitUndo(T('添加批注'), undoBefore, { papers: [epubState.paper.id] });
    save();
    var added = epubState.paper.pdfAnnotations.filter(function (a) { return a.position && a.position.cfi === sel.cfi; }).pop();
    if (added) attachEpubRenditionAnnotation(added);
    hideEpubSelPopover();
    try {
      var selection = window.getSelection();
      if (selection) selection.removeAllRanges();
    } catch (e) {}
    renderEpubAnnotations(added && added.id);
    renderEpubNoteStale();
    toast(T('已添加') + (type === 'highlight' ? T('高亮') : T('批注')));
  }

  function renderEpubAnnotations(activeId) {
    var list = $('#epub-annotation-list');
    var empty = $('#epub-annotation-empty');
    var annotations = ports.annotationsForAttachment(epubState.paper, epubState.attachment).slice()
      .sort(function (a, b) { return window.LitEpub.compareCfi((a.position && a.position.cfi) || '', (b.position && b.position.cfi) || ''); });
    list.innerHTML = '';
    $('#epub-annotation-count').textContent = annotations.length;
    empty.hidden = annotations.length > 0;
    annotations.forEach(function (annotation) {
      var item = document.createElement('article');
      item.className = 'pdf-annotation-item' + (annotation.id === activeId ? ' active' : '');
      item.dataset.annotationId = annotation.id;
      item.style.setProperty('--annotation-color', annotation.color);
      var head = document.createElement('div');
      head.className = 'pdf-annotation-item-head';
      var label = document.createElement('strong');
      label.textContent = { highlight: T('高亮'), underline: T('下划线'), note: T('批注') }[annotation.type] || T('批注');
      var page = document.createElement('span');
      page.textContent = 'EPUB';
      page.title = (annotation.position && annotation.position.cfi) || '';
      var remove = document.createElement('button');
      remove.type = 'button';
      remove.className = 'pdf-annotation-delete';
      remove.dataset.deleteAnnotation = annotation.id;
      remove.title = T('删除批注');
      remove.setAttribute('aria-label', T('删除批注'));
      remove.textContent = '×';
      head.appendChild(label); head.appendChild(page); head.appendChild(remove);
      var quote = document.createElement('p');
      quote.className = 'pdf-annotation-quote';
      quote.textContent = annotation.text || T('无文字内容');
      var comment = document.createElement('textarea');
      comment.className = 'pdf-annotation-comment';
      comment.dataset.annotationComment = annotation.id;
      comment.rows = 2;
      comment.placeholder = T('添加批注内容…');
      comment.value = annotation.comment || '';
      var actions = document.createElement('div');
      actions.className = 'pdf-annotation-actions';
      var toNote = document.createElement('button');
      toNote.type = 'button';
      toNote.className = 'btn btn-ghost btn-xs';
      toNote.dataset.annotationToNote = annotation.id;
      toNote.title = T('把这条批注作为摘录加入笔记');
      toNote.textContent = T('加到笔记');
      actions.appendChild(toNote);
      var tagBox = document.createElement('span');
      tagBox.className = 'pdf-annotation-tags';
      (annotation.tags || []).forEach(function (tag) {
        var chipEl = document.createElement('span');
        chipEl.className = 'pdf-annotation-tag';
        chipEl.dataset.annotationTagRemove = annotation.id;
        chipEl.dataset.tag = tag;
        chipEl.title = T('点击移除标签');
        chipEl.textContent = tag;
        tagBox.appendChild(chipEl);
      });
      var tagInput = document.createElement('input');
      tagInput.className = 'pdf-annotation-tag-input';
      tagInput.dataset.annotationTagInput = annotation.id;
      tagInput.placeholder = T('＋标签');
      tagInput.setAttribute('aria-label', T('批注标签'));
      tagBox.appendChild(tagInput);
      actions.appendChild(tagBox);
      item.appendChild(head); item.appendChild(quote); item.appendChild(comment); item.appendChild(actions);
      list.appendChild(item);
    });
  }

  function focusEpubAnnotation(annotationId) {
    if (!epubState.paper || !epubState.api) return;
    var annotation = ports.annotationsForAttachment(epubState.paper, epubState.attachment).find(function (item) { return item.id === annotationId; });
    if (!annotation || !annotation.position || !annotation.position.cfi) return;
    // textAnchor 随行：旧 epub.js CFI 解析失败时的回退锚（findAnchorRange 章内查找）
    epubState.api.goTo(annotation.position.cfi, annotation.position.textAnchor);
    renderEpubAnnotations(annotationId);
    var item = $('#epub-annotation-list [data-annotation-id="' + annotationId + '"]');
    if (item) item.scrollIntoView({ block: 'nearest' });
  }

  return { epubTtsState, epubTtsCollect, epubTtsSpeakNext, epubTtsStop, epubTtsToggle,
    attachEpubRenditionAnnotation, attachAllEpubRenditionAnnotations, detachEpubRenditionAnnotation,
    createEpubAnnotation, renderEpubAnnotations, focusEpubAnnotation };
});

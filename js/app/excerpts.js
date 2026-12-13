/* """阅读笔记编辑与批注摘录。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).excerpts = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, $, esc, debounce, toast, save, notesForPaper, topicNotes, findNote, createNote,
   findAnnotationAnywhere, annotationQuote, addAnnotationsToNote, epubState, renderEpubNoteEditor,
   exportNoteToWord, dlgPrompt, pdfState, annotationsForAttachment, openNoteEditor } = ports;

  /* ---- 阅读器侧栏笔记编辑器（阶段三）：目标笔记选择/新建、Markdown 编辑+预览、来源更新提示 ---- */
  function fillNoteSelect(select, paperId, currentId) {
    select.innerHTML = '';
    [{ label: T('本篇笔记'), list: notesForPaper(paperId) }, { label: T('主题笔记'), list: topicNotes() }]
      .forEach(function (group) {
        if (!group.list.length) return;
        var og = document.createElement('optgroup');
        og.label = group.label;
        group.list.forEach(function (note) {
          var opt = document.createElement('option');
          opt.value = note.id;
          opt.textContent = note.title || T('（无标题笔记）');
          og.appendChild(opt);
        });
        select.appendChild(og);
      });
    if (!select.options.length) {
      var placeholder = document.createElement('option');
      placeholder.value = '';
      placeholder.textContent = T('（无笔记，点「＋新建」创建）');
      select.appendChild(placeholder);
    }
    if (currentId && select.querySelector('option[value="' + currentId + '"]')) select.value = currentId;
    else select.selectedIndex = 0;
  }

  function createReaderNotePanel(prefix, getPaper) {
    if (!window.LitNotePanel) return null;
    return window.LitNotePanel.create({
      $: $, T: T, debounce: debounce, prefix: prefix, getPaper: getPaper,
      notesForPaper: notesForPaper, topicNotes: topicNotes, findNote: findNote,
      findAnnotationAnywhere: findAnnotationAnywhere, annotationQuote: annotationQuote,
      fillSelect: fillNoteSelect, noteMl: window.LitNoteMl, markdown: window.LitMarkdown,
      excerpt: window.LitExcerpt, touch: function (note) { window.LitModel.touch(note); },
      save: save, toast: toast, createNote: createNote,
      prompt: function (title, body, placeholder) { return dlgPrompt(title, body, placeholder); },
      openRichtext: openNoteEditor, exportWord: exportNoteToWord
    });
  }

  function initReaderNotePanels() {
    ports.epubNotePanel = createReaderNotePanel('epub', function () { return epubState.paper; });
    ports.pdfNotePanel = createReaderNotePanel('pdf', function () { return pdfState.paper; });
    if (ports.epubNotePanel) ports.epubNotePanel.bind();
    if (ports.pdfNotePanel) ports.pdfNotePanel.bind();
  }

  function currentPdfNote() {
    return ports.pdfNotePanel ? ports.pdfNotePanel.current() : null;
  }

  function renderPdfNoteEditor() {
    if (ports.pdfNotePanel) ports.pdfNotePanel.render();
  }

  /* ---- 批注多选加入笔记弹窗（#excerpt-mask） ---- */

  function openExcerptDialog(paper) {
    var readerPaper = paper && pdfState.paper === paper && pdfState.attachment
      ? Object.assign({}, paper, { pdfAnnotations: annotationsForAttachment(paper, pdfState.attachment) }) : paper;
    if (!readerPaper || !(readerPaper.pdfAnnotations || []).length) { toast(T('当前附件还没有批注')); return; }
    var checked = {};
    (readerPaper.pdfAnnotations || []).forEach(function (a) { checked[a.id] = true; });
    ports.excerptDlg = { paper: readerPaper, colorFilter: '', tagFilter: '', checked: checked };
    $('#excerpt-mask').hidden = false;
    renderExcerptDialog();
  }

  function renderExcerptDialog() {
    if (!ports.excerptDlg) return;
    var paper = ports.excerptDlg.paper;
    var annotations = paper.pdfAnnotations || [];
    $('#excerpt-summary').textContent = '《' + paper.title + T('》共 ') + annotations.length + T(' 条批注，勾选后加入目标笔记。');
    // 颜色筛选 chips
    var colors = [];
    annotations.forEach(function (a) { if (colors.indexOf(a.color) === -1) colors.push(a.color); });
    var colorBox = $('#excerpt-color-filter');
    colorBox.innerHTML = '';
    var allChip = document.createElement('button');
    allChip.type = 'button';
    allChip.className = 'excerpt-color-chip' + (ports.excerptDlg.colorFilter ? '' : ' active');
    allChip.title = T('全部颜色');
    allChip.style.background = 'linear-gradient(90deg,#ffd400,#ff6b6b,#5aa9ff,#5fbf77,#b28dff)';
    allChip.addEventListener('click', function () { ports.excerptDlg.colorFilter = ''; renderExcerptDialog(); });
    colorBox.appendChild(allChip);
    colors.forEach(function (color) {
      var chip = document.createElement('button');
      chip.type = 'button';
      chip.className = 'excerpt-color-chip' + (ports.excerptDlg.colorFilter === color ? ' active' : '');
      chip.style.background = color;
      chip.title = color;
      chip.addEventListener('click', function () {
        ports.excerptDlg.colorFilter = ports.excerptDlg.colorFilter === color ? '' : color;
        renderExcerptDialog();
      });
      colorBox.appendChild(chip);
    });
    // 标签筛选
    var tags = [];
    annotations.forEach(function (a) {
      (a.tags || []).forEach(function (tag) { if (tags.indexOf(tag) === -1) tags.push(tag); });
    });
    var tagFilter = $('#excerpt-tag-filter');
    var keep = ports.excerptDlg.tagFilter;
    tagFilter.innerHTML = T('<option value="">全部标签</option>') +
      tags.map(function (tag) { return '<option value="' + esc(tag) + '">' + esc(tag) + '</option>'; }).join('');
    tagFilter.value = tags.indexOf(keep) !== -1 ? keep : '';
    ports.excerptDlg.tagFilter = tagFilter.value;
    // 清单
    var list = $('#excerpt-list');
    list.innerHTML = '';
    var visible = annotations.filter(function (a) {
      if (ports.excerptDlg.colorFilter && a.color !== ports.excerptDlg.colorFilter) return false;
      if (ports.excerptDlg.tagFilter && (a.tags || []).indexOf(ports.excerptDlg.tagFilter) === -1) return false;
      return true;
    });
    if (!visible.length) {
      list.innerHTML = T('<p class="field-hint">当前筛选下没有批注。</p>');
    }
    visible.forEach(function (a) {
      var row = document.createElement('label');
      row.className = 'excerpt-item';
      var checkbox = document.createElement('input');
      checkbox.type = 'checkbox';
      checkbox.checked = ports.excerptDlg.checked[a.id] !== false;
      checkbox.addEventListener('change', function () { ports.excerptDlg.checked[a.id] = checkbox.checked; });
      row.appendChild(checkbox);
      var dot = document.createElement('span');
      dot.className = 'pdf-color';
      dot.style.background = a.color;
      row.appendChild(dot);
      var quote = document.createElement('span');
      quote.className = 'excerpt-item-quote';
      quote.textContent = annotationQuote(a).split('\n')[0].slice(0, 80);
      row.appendChild(quote);
      var meta = document.createElement('span');
      meta.className = 'excerpt-item-meta';
      meta.textContent = 'p.' + (a.position.pageIndex + 1) + (a.comment ? T(' · 有评论') : '');
      row.appendChild(meta);
      list.appendChild(row);
    });
    // 目标笔记
    var currentNote = currentPdfNote();
    fillNoteSelect($('#excerpt-target'), paper.id, currentNote ? currentNote.id : '');
  }

  function confirmExcerptDialog() {
    if (!ports.excerptDlg) return;
    var paper = ports.excerptDlg.paper;
    var chosen = (paper.pdfAnnotations || []).filter(function (a) { return ports.excerptDlg.checked[a.id] !== false; });
    if (!chosen.length) { toast(T('没有勾选任何批注')); return; }
    var targetId = $('#excerpt-target').value;
    var note = targetId ? findNote(targetId) : null;
    if (!note) {
      note = createNote(paper.id, '');
      toast(T('已新建本篇笔记'));
    }
    var n = addAnnotationsToNote(note, chosen, paper);
    if (!$('#epub-overlay').hidden) {
      if (ports.epubNotePanel) ports.epubNotePanel.setCurrentId(note.id);
      $('#excerpt-mask').hidden = true;
      ports.excerptDlg = null;
      renderEpubNoteEditor();
    } else {
      if (ports.pdfNotePanel) ports.pdfNotePanel.setCurrentId(note.id);
      $('#excerpt-mask').hidden = true;
      ports.excerptDlg = null;
      renderPdfNoteEditor();
    }
    toast(T('✓ 已把 ') + n + T(' 条摘录加入「') + (note.title || T('笔记')) + '」');
  }

  return { initReaderNotePanels, currentPdfNote, renderPdfNoteEditor, openExcerptDialog, renderExcerptDialog,
    confirmExcerptDialog };
});

/* """标识符解析、快速新建与文献编辑。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).paperEditor = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, state, $, uid, toast, save, addPapers, getById, makeSnapshot, commitUndo, renderAll,
   organizePaperAttachments, refreshFolderJournalRanks, openDrawer } = ports;

  // ---------- 快速添加（DOI / arXiv / 标题）----------
  function extractDoi(s) {
    var m = String(s).match(/\b(10\.\d{4,9}\/[^\s"'<>]+)/);
    return m ? m[1].replace(/[).,;\]]+$/, '') : '';
  }
  function arxivId(s) {
    var m = String(s).trim().match(/^(?:arxiv:)?\s*(\d{4}\.\d{4,5})(?:v\d+)?$/i);
    return m ? m[1] : '';
  }
  function isbnId(s) {
    var m = String(s).trim().match(/^(?:isbn[:\s]*)?([0-9][0-9\- ]{8,18}[0-9xX])$/i);
    if (!m) return '';
    var id = m[1].replace(/[-\s]/g, '');
    return /^\d{9}[\dXx]$/.test(id) || /^97[89]\d{10}$/.test(id) ? id : '';
  }
  function pmidId(s) {
    var t = String(s).trim();
    var m = t.match(/^pmid[:\s]*(\d{1,9})$/i);
    if (m) return m[1];
    return /^\d{7,9}$/.test(t) ? t : '';
  }
  function patchToPaper(patch, doiHint) {
    return {
      title: patch.titleFromApi || T('(未命名)'),
      authors: patch.authorsFromApi || [],
      year: patch.year != null ? patch.year : null,
      venue: patch.venue || '',
      volume: patch.volume || '',
      issue: patch.issue || '',
      pages: patch.pages || '',
      publisher: patch.publisher || '',
      issn: patch.issn || '',
      isbn: patch.isbn || '',
      doi: patch.doi || doiHint || '',
      url: patch.url || '',
      abstract: patch.abstract || '',
      citations: patch.citations != null ? patch.citations : null,
      citationSource: patch.source || '',
      oaUrl: patch.oaUrl || '',
      openalexId: patch.openalexId || ''
    };
  }
  function quickAdd(raw) {
    var input = String(raw || '').trim();
    var statusEl = $('#add-status');
    if (!input) { statusEl.textContent = T('请输入 DOI、arXiv 编号、PMID、ISBN 或标题。'); return; }
    var fetchBtn = $('#add-fetch');
    if (fetchBtn) fetchBtn.disabled = true;      // 抓取期间禁连点，避免重复请求
    statusEl.textContent = T('正在联网抓取…');
    var doi = extractDoi(input);
    var ax = arxivId(input);
    var isbn = isbnId(input);
    var pmid = isbn ? '' : pmidId(input);
    var lookup;
    if (doi) lookup = window.LitEnrich.byDoi(doi);
    else if (ax) lookup = window.LitEnrich.byDoi('10.48550/arXiv.' + ax).then(function (p) {
      return p || window.LitEnrich.byTitle(input);
    });
    else if (isbn) lookup = window.LitEnrich.byIsbn(isbn);
    else if (pmid) lookup = window.LitEnrich.byPmid(pmid);
    else lookup = window.LitEnrich.byTitle(input);
    lookup.then(function (patch) {
      if (!patch) { statusEl.textContent = T('未找到，可改为手动录入，或核对 DOI / 标题。'); return; }
      var base = patchToPaper(patch, doi || (ax ? '10.48550/arXiv.' + ax : ''));
      var r = addPapers([base]);
      $('#add-mask').hidden = true;
      $('#add-id').value = '';
      statusEl.textContent = '';
      toast(r.added ? T('✓ 已添加：') + String(base.title).slice(0, 40) : T('与已有文献重复，已合并元数据'));
      renderAll();
    }).catch(function (err) {
      statusEl.textContent = T('⚠ 抓取失败：') + (err && err.message || T('网络错误'));
    }).finally(function () {
      if (fetchBtn) fetchBtn.disabled = false;
    });
  }

  // ---------- 新建 / 编辑 ----------
  var editingId = null;
  function openEditModal(paper) {
    editingId = paper ? paper.id : null;
    $('#edit-head').textContent = paper ? T('编辑文献') : T('新建文献');
    var p = paper || {};
    $('#e-title').value = p.title || '';
    $('#e-authors').value = (p.authors || []).join('; ');
    $('#e-year').value = p.year != null ? p.year : '';
    $('#e-type').value = p.entryType || 'article';
    $('#e-venue').value = p.venue || '';
    $('#e-volume').value = p.volume || '';
    $('#e-issue').value = p.issue || '';
    $('#e-pages').value = p.pages || '';
    $('#e-language').value = p.language || '';
    $('#e-publisher').value = p.publisher || '';
    $('#e-issn').value = p.issn || '';
    $('#e-isbn').value = p.isbn || '';
    $('#e-doi').value = p.doi || '';
    $('#e-url').value = p.url || '';
    $('#e-citekey').value = p.key || '';
    $('#e-abstract').value = p.abstract || '';
    $('#edit-mask').hidden = false;
    $('#e-title').focus();
  }
  function parseAuthorInput(val) {
    var s = String(val || '').trim();
    if (!s) return [];
    if (/[;\n；]/.test(s)) {
      return s.split(/[;\n；]+/).map(function (t) { return t.trim(); }).filter(Boolean);
    }
    return [s];
  }
  function saveEditModal() {
    var citekey = $('#e-citekey').value.trim();
    var data = {
      title: $('#e-title').value.trim(),
      authors: parseAuthorInput($('#e-authors').value),
      year: $('#e-year').value.trim() ? parseInt($('#e-year').value, 10) : null,
      entryType: $('#e-type').value || 'article',
      venue: $('#e-venue').value.trim(),
      volume: $('#e-volume').value.trim(),
      issue: $('#e-issue').value.trim(),
      pages: $('#e-pages').value.trim(),
      language: $('#e-language').value.trim(),
      publisher: $('#e-publisher').value.trim(),
      issn: $('#e-issn').value.trim(),
      isbn: $('#e-isbn').value.trim(),
      doi: $('#e-doi').value.trim(),
      url: $('#e-url').value.trim(),
      abstract: $('#e-abstract').value
    };
    if (!data.title) { toast(T('标题不能为空')); return; }
    if (editingId) {
      var p = getById(editingId); if (!p) { $('#edit-mask').hidden = true; return; }
      var result = applyPaperEdits(p, data, citekey);
      if (!result) return;
      $('#edit-mask').hidden = true;
      if (ports.drawerId === editingId) openDrawer(editingId);
      toast(T('✓ 已保存'));
      if (result.venueChanged) refreshFolderJournalRanks(state.activeFolderId);
    } else {
      if (citekey) { data.key = citekey; data.keyPinned = true; }
      var r = addPapers([data]);
      $('#edit-mask').hidden = true;
      toast(r.added ? T('✓ 已新建文献') : T('与已有文献重复，已合并'));
      renderAll();
    }
  }

  /** 编辑弹窗与详情区原位编辑共用这一条保存路径，防止 creators/date 投影或 citekey
   * 冲突校验在两处漂移。data 只需携带本次实际可编辑的字段。 */
  function applyPaperEdits(p, data, citekey) {
    // 先检查冲突，避免被拒绝的保存把未规范化草稿留在内存对象上。
    if (citekey && citekey !== p.key) {
      var conflict = state.papers.some(function (other) {
        return other.id !== p.id && String(other.key || '').toLowerCase() === citekey.toLowerCase();
      });
      if (conflict) { toast('citekey「' + citekey + T('」已被其他文献使用')); return null; }
    }
    var undoBefore = makeSnapshot({ papers: [p.id] });
    var venueBefore = String(p.venue || '').trim().toLowerCase();
    var hasAuthors = Object.prototype.hasOwnProperty.call(data, 'authors');
    var hasYear = Object.prototype.hasOwnProperty.call(data, 'year');
    var authorsBefore = JSON.stringify(p.authors || []);
    var yearBefore = p.year != null ? p.year : null;
    Object.keys(data).forEach(function (k) { p[k] = data[k]; });
    // creators/date 是权威字段，authors/year 是投影：改投影时同步权威字段，避免 normalize 还原旧值。
    if (hasAuthors && JSON.stringify(data.authors) !== authorsBefore) {
      var preservedCreators = (p.creators || []).filter(function (c) { return c && c.creatorType !== 'author'; });
      var authorCreators = data.authors.map(function (a) {
        var c = window.LitModel.parseCreatorName(a);
        if (c) c.creatorType = 'author';
        return c;
      }).filter(Boolean);
      p.creators = preservedCreators.concat(authorCreators);
    }
    if (hasYear && data.year !== yearBefore) p.date = data.year != null ? String(data.year) : '';
    var venueChanged = venueBefore !== String(p.venue || '').trim().toLowerCase();
    if (venueChanged) {
      p.journalRank = null;
      p.journalRankCheckedAt = 0;
    }
    // citekey 被修改则钉住（防止自动重排）；与库内他人冲突时拒绝。
    if (citekey && citekey !== p.key) {
      p.key = citekey;
      p.keyPinned = true;
    } else if (!citekey) {
      p.key = '';
      p.keyPinned = false;
    }
    var norm = window.LitModel.normalizePaper(p, uid);
    norm.id = p.id;
    var idx = state.papers.indexOf(p);
    if (idx !== -1) state.papers[idx] = norm;
    commitUndo(T('编辑字段'), undoBefore, { papers: [p.id] });
    save(); renderAll();
    organizePaperAttachments(p.id);
    return { venueChanged: venueChanged };
  }

  return { quickAdd, openEditModal, parseAuthorInput, saveEditModal, applyPaperEdits };
});

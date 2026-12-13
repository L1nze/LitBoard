/* """引文样式与复制。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).citation = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, $, toast, copyToClipboard, getById } = ports;

  // ---------- 引用生成 ----------
  var citePaperId = null;

  function stripHtml(html) {
    var div = document.createElement('div');
    div.innerHTML = html;
    return div.textContent || '';
  }

  function renderCslCitation(styleIdOrXml) {
    var paper = getById(citePaperId);
    var out = $('#cite-csl-output');
    if (!paper || !window.LitCsl) return;
    out.textContent = T('渲染中…');
    var isCustomXml = styleIdOrXml.indexOf('<') !== -1;
    var locale = paper.language === 'en' ? 'en-US' : 'zh-CN';
    var localeFile = 'vendor/citeproc/locales/' + locale + '.xml';
    var stylePromise = isCustomXml
      ? Promise.resolve(styleIdOrXml)
      : fetch('vendor/citeproc/styles/' + styleIdOrXml + '.csl').then(function (r) {
        if (!r.ok) throw new Error(T('样式文件缺失'));
        return r.text();
      });
    Promise.all([stylePromise, fetch(localeFile).then(function (r) { return r.text(); })])
      .then(function (texts) {
        return window.LitCsl.renderBibliography([paper], texts[0], texts[1]);
      }).then(function (htmlList) {
        out.innerHTML = htmlList[0] || T('（无输出）');
      }).catch(function (error) {
        out.textContent = T('CSL 渲染失败：') + (error && error.message || error);
      });
  }

  function openCiteModal(paper) {
    citePaperId = paper.id;
    var wrap = $('#cite-list');
    wrap.innerHTML = '';
    var loading = document.createElement('div');
    loading.className = 'cite-item';
    loading.textContent = T('渲染中…');
    wrap.appendChild(loading);
    // 样式渲染走 citeproc（异步）：单样式失败只影响该条目，其余照常
    Promise.allSettled(window.LitCite.formats.map(function (fmt) {
      return window.LitCite.renderFormat(fmt.styleId, paper);
    })).then(function (results) {
      if (citePaperId !== paper.id) return; // 等待期间已改开别的文献
      wrap.innerHTML = '';
      window.LitCite.formats.forEach(function (fmt, i) {
        var res = results[i];
        var ok = res.status === 'fulfilled';
        var text = ok ? res.value : '';
        var item = document.createElement('div');
        item.className = 'cite-item';
        var head = document.createElement('div');
        head.className = 'cite-item-head';
        var label = document.createElement('span');
        label.className = 'cite-item-label';
        label.textContent = fmt.label;
        head.appendChild(label);
        if (ok) {
          var copy = document.createElement('button');
          copy.className = 'cite-copy';
          copy.textContent = T('复制');
          copy.addEventListener('click', function () {
            copyToClipboard(text).then(function () { toast(T('✓ 已复制 ') + fmt.label); });
          });
          head.appendChild(copy);
        }
        var body = document.createElement('div');
        body.className = 'cite-text';
        body.textContent = ok ? (text || T('（无输出）'))
          : T('CSL 渲染失败：') + (res.reason && res.reason.message || res.reason);
        item.appendChild(head); item.appendChild(body);
        wrap.appendChild(item);
      });
    });
    // CSL 样式区
    var select = $('#cite-csl-style');
    if (!select.options.length && window.LitCsl) {
      window.LitCsl.BUILTIN_STYLES.forEach(function (style) {
        var opt = document.createElement('option');
        opt.value = style.id;
        opt.textContent = style.label;
        select.appendChild(opt);
      });
      var saved = null;
      try { saved = localStorage.getItem('litboard.cslStyle'); } catch (e) {}
      if (saved && window.LitCsl.BUILTIN_STYLES.some(function (s) { return s.id === saved; })) select.value = saved;
    }
    renderCslCitation(select.value || 'china-national-standard-gb-t-7714-2015-numeric');
    $('#cite-mask').hidden = false;
  }

  return { stripHtml, renderCslCitation, openCiteModal };
});

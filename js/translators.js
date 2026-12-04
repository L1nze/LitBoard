/* """静态网站采集器共用于扩展和 Node。content.js 提供页面元标签、JSON-LD 和 DOM 读取接口，按站点输出条目、附件和解析结果。""" */
(function (root, factory) {
  var api = factory();
  if (typeof module === 'object' && module.exports) module.exports = api;
  if (root) root.LitTranslators = api;
})(typeof window !== 'undefined' ? window : null, function () {
  'use strict';
  var T = (typeof window !== 'undefined' && window.LitI18n && window.LitI18n.t) || function (s) { return s == null ? '' : String(s); }; // i18n：中文源串为键，译文见 js/i18n-en.js

  function text(v) { return typeof v === 'string' ? v : (v == null ? '' : String(v)); }
  function firstNonEmpty(list) {
    for (var i = 0; i < list.length; i++) { var v = text(list[i]).trim(); if (v) return v; }
    return '';
  }
  function parseAuthors(value) {
    return text(value).split(/;\s*/).map(function (s) { return s.trim(); }).filter(Boolean);
  }
  function parseCnkiPublicationInfo(value) {
    var source = text(value).replace(/\s+/g, ' ')
      .replace(/\s*[·•,，.．]?\s*查看该刊数据库收录来源[\s\S]*$/, '')
      .replace(/[。.]$/, '').trim();
    if (!source) return {};
    var yearMatch = /(?:^|\D)((?:19|20)\d{2})(?=\D|$)/.exec(source);
    if (!yearMatch) return { venue: source };
    var year = yearMatch[1];
    var yearIndex = yearMatch.index + yearMatch[0].indexOf(year);
    var venue = source.slice(0, yearIndex).replace(/[\s.,，。;；:：]+$/, '').replace(/^《|》$/g, '').trim();
    var tail = source.slice(yearIndex + year.length).replace(/^\s*[,，.。;；:]\s*/, '').trim();
    var volume = '', issue = '', pages = '';
    var volumeMatch = /^(\d+)(?:\s*[(（](\d+)[)）])?/.exec(tail);
    if (volumeMatch) {
      volume = volumeMatch[1];
      issue = volumeMatch[2] || '';
      tail = tail.slice(volumeMatch[0].length);
      var pageMatch = /[:：]\s*([\d\s,，-]+)/.exec(tail);
      if (pageMatch) pages = pageMatch[1].replace(/\s+/g, '').replace(/[，,]+$/, '');
    }
    return { venue: venue, year: year, volume: volume, issue: issue, pages: pages };
  }
  /** 将多值元标签和当前文章投影为采集条目。 */
  function itemFromMeta(ctx) {
    var m = function (name) { return ctx.meta(name); };
    var ms = function (name) {
      if (typeof ctx.metas === 'function') return ctx.metas(name) || [];
      var single = ctx.meta(name);
      return single ? [single] : [];
    };
    var article = (ctx.article !== undefined ? ctx.article : ctx.jsonld && articleMetadata(ctx.jsonld(), {
      doi: articleDoi([m('citation_doi'), ctx.url()]), url: ctx.url(), titles: [m('citation_title'), m('dc.Title'), m('og:title')]
    })) || {};
    var authorList = [ms('citation_author'), ms('dc.Creator'), parseAuthors(m('citation_author') || m('dc.Creator')), article.authors]
      .find(names => names && names.length) || [];
    var item = {
      title: firstNonEmpty([m('citation_title'), m('dc.Title'), article.title, m('og:title')]),
      authors: authorList.map(function (s) { return String(s).trim(); }).filter(Boolean).slice(0, 100),
      venue: firstNonEmpty([m('citation_journal_title'), m('citation_conference_title'), m('prism.publicationName')]),
      volume: m('citation_volume'), issue: m('citation_issue'),
      pages: firstNonEmpty([m('citation_firstpage') + (m('citation_lastpage') ? '-' + m('citation_lastpage') : ''), m('citation_pages')]),
      publisher: m('citation_publisher'),
      issn: m('citation_issn'), isbn: m('citation_isbn'),
      doi: articleDoi(m('citation_doi')) || article.doi || '',
      date: m('citation_date') || m('citation_publication_date') || m('prism.publicationDate') || '',
      language: m('citation_language') || '',
      abstract: m('citation_abstract') || article.abstract || m('dc.Description') || article.description || '',
      url: ctx.url(),
      entryType: 'article',
      attachments: [],
      tags: [],
      bibtexExtra: {}
    };
    var pdf = m('citation_pdf_url') || m('citation_fulltext_pdf_url');
    if (pdf) {
      item.attachments.push({ kind: 'pdf', fileName: decodeURIComponent((pdf.match(/\/([^/?]+\.pdf)(?:[?#]|$)/i) || [])[1] || 'paper.pdf'), path: '', url: pdf, source: 'page-link' });
    }
    // 关键词 → 标签（逐条 meta 优先，其次分隔符拆分）
    var keywords = ms('citation_keywords').concat(ms('dc.Subject'));
    if (!keywords.length && m('citation_keywords')) keywords = m('citation_keywords').split(/[,，;；]/);
    item.tags = keywords.map(function (s) { return String(s).trim(); }).filter(Boolean).slice(0, 30);
    return item;
  }
  /** 从文章标识或定位地址读取 DOI。 */
  function articleDoi(value) {
    for (var entry of [].concat(value || [])) {
      var id = typeof entry === 'string' ? entry.trim() : entry && (entry.value || entry['@id']);
      if (/^https?:\/\//i.test(id)) {
        try {
          var url = new URL(id);
          id = [decodeURIComponent(url.pathname), url.searchParams.get('doi'), url.searchParams.get('id')].filter(Boolean).join(' ');
        } catch (e) { continue; }
      }
      var match = /(?:^|doi:\s*|[\s/])(10\.\d{4,9}\/[^\s<>"?#]+)/i.exec(id || '');
      if (match) return match[1].replace(/[.,;]+$/, '');
    }
    return '';
  }
  /** 将文章地址和页面规范地址作精确对照。 */
  function articleUrl(value, base) {
    var url = typeof value === 'string' ? value : value && (value['@id'] || value.url);
    if (!url || url[0] === '#') return '';
    try { return new URL(url, base).href.split('#')[0].replace(/\/$/, ''); } catch (e) { return ''; }
  }
  /** 按文章作者顺序解析图中的人员和机构引用。 */
  function articleAuthors(author, nodes) {
    var byId = new Map(nodes.filter(function (n) { return n['@id'] && (n.name || n.familyName || n.givenName); })
      .map(function (n) { return [n['@id'], n]; }));
    return [].concat(author || []).map(function (person) {
      var id = typeof person === 'string' ? person : person && person['@id'];
      person = byId.get(id) || person;
      if (typeof person === 'string') return /^(?:#|https?:\/\/)/i.test(person) ? '' : person;
      return person && (person.name || [person.givenName, person.familyName].filter(Boolean).join(' '));
    }).filter(function (name) { return typeof name === 'string' && name.trim(); });
  }
  /** 展开图和主实体，忽略嵌套的引用列表。 */
  function graphNodes(records) {
    var nodes = [], pending = [records];
    while (pending.length) {
      var value = pending.pop();
      if (Array.isArray(value)) { value.forEach(v => pending.push(v)); continue; }
      if (!value || typeof value !== 'object') continue;
      nodes.push(value);
      pending.push(value['@graph'], value.mainEntity);
    }
    return nodes;
  }
  /** 提取唯一身份匹配的文章与有序作者。 */
  function articleMetadata(records, page) {
    var nodes = graphNodes(records);
    var urls = [page.url, page.canonical].map(function (u) { return articleUrl(u, page.url); }).filter(Boolean);
    var titleKey = function (v) { return typeof v === 'string' ? v.trim().toLowerCase().replace(/\s+/g, ' ') : ''; };
    var titles = page.titles.map(titleKey).filter(Boolean);
    var main = nodes.filter(function (n) { return n.mainEntity && [].concat(n['@type']).some(t => /(?:^|[:/])WebPage$/i.test(t)) &&
      [n.url, n['@id']].some(v => urls.includes(articleUrl(v, page.url))); }).flatMap(n => [].concat(n.mainEntity));
    var best = 0, article = null;
    nodes.forEach(function (node) {
      if (![].concat(node['@type']).some(function (type) { return /^(?:.*[:/])?(?:Scholarly|MedicalScholarly|News|Tech)?Article$/i.test(type); })) return;
      var doi = articleDoi([].concat(node.doi || [], node.identifier || [], node['@id'] || [], node.url || [], node.sameAs || []));
      if (page.doi && doi && page.doi.toLowerCase() !== doi.toLowerCase()) return;
      var titleMatches = titles.includes(titleKey(node.headline || node.name));
      var id = node['@id'];
      var links = [node.url, node.mainEntityOfPage, titleMatches || !String(id).includes('#') ? id : '']
        .map(function (v) { return articleUrl(v, page.url); }).filter(Boolean);
      var isMain = main.some(v => v === node || (id && (v === id || v?.['@id'] === id)));
      var score = page.doi && doi ? 3 : isMain || links.some(v => urls.includes(v)) ? 2 :
        titleMatches && links.every(v => /^https?:\/\/(?:dx\.)?doi\.org\//i.test(v)) ? 1 : 0;
      if (!score || score < best) return;
      article = score === best ? null : { node: node, doi: doi };
      best = score;
    });
    if (!article) return null;
    var node = article.node;
    return { title: typeof (node.headline || node.name) === 'string' ? node.headline || node.name : '', doi: article.doi,
      authors: articleAuthors(node.author, nodes),
      abstract: typeof node.abstract === 'string' ? node.abstract.trim() : '',
      description: typeof node.description === 'string' ? node.description.trim() : '' };
  }
  function arxivIdFromUrl(url) {
    var m = /arxiv\.org\/(?:abs|pdf)\/([^/?#]+)/i.exec(text(url));
    return m ? m[1].replace(/\.pdf$/i, '') : '';
  }

  var translators = [
    {
      id: 'arxiv',
      label: 'arXiv',
      match: function (url) { return /(^|\.)arxiv\.org$/.test(new URL(text(url)).hostname); },
      run: function (ctx) {
        var item = itemFromMeta(ctx);
        var id = arxivIdFromUrl(ctx.url());
        if (!id) return null;
        item.entryType = 'preprint';
        item.sourceType = 'translator:arxiv';
        item.bibtexExtra.eprint = id.split('v')[0];
        item.bibtexExtra.eprinttype = 'arxiv';
        if (!item.date) {
          var m = /\[(\d{4})\.(\d{2})/.exec(ctx.text('.dateline') || ctx.text('div.dateline') || '');
          if (m) item.date = m[1] + '-' + m[2];
        }
        var absUrl = 'https://arxiv.org/abs/' + id;
        if (item.url !== absUrl) item.url = absUrl;
        if (!item.attachments.length) {
          item.attachments.push({ kind: 'pdf', fileName: id + '.pdf', path: '', url: 'https://arxiv.org/pdf/' + id, source: 'oa-url' });
        }
        return { item: item, attachments: item.attachments, snapshot: false, report: { translator: 'arxiv' } };
      }
    },
    {
      id: 'pubmed',
      label: 'PubMed',
      match: function (url) { return /(^|\.)pubmed\.ncbi\.nlm\.nih\.gov$/.test(new URL(text(url)).hostname); },
      run: function (ctx) {
        var item = itemFromMeta(ctx);
        var pmid = (ctx.url().match(/pubmed\.ncbi\.nlm\.nih\.gov\/(\d+)/) || [])[1] || ctx.meta('citation_pmid');
        if (!pmid) return null;
        item.sourceType = 'translator:pubmed';
        item.bibtexExtra.pmid = pmid;
        var pmcid = text(ctx.text('.pmc-link') || '').match(/PMC\d+/) || text(ctx.url()).match(/PMC\d+/);
        if (pmcid) item.bibtexExtra.pmcid = pmcid[0];
        if (!item.doi) {
          var doiInPage = text(ctx.text('.citation-doi') || '').match(/10\.\d{4,9}\/\S+/);
          if (doiInPage) item.doi = doiInPage[0];
        }
        return { item: item, attachments: item.attachments, snapshot: false, report: { translator: 'pubmed' } };
      }
    },
    {
      id: 'cnki',
      label: 'CNKI',
      match: function (url) { return /(^|\.)cnki\.net$/.test(new URL(text(url)).hostname.replace(/^www\./, '')); },
      run: function (ctx) {
        var item = itemFromMeta(ctx);
        if (!item.title) item.title = firstNonEmpty([ctx.meta('dc.title'), ctx.text('h1')]);
        if (!item.title) return null;
        item.sourceType = 'translator:cnki';
        // CNKI 中文文献：作者 meta 可能为整体字符串，按中文分号/空格粗切
        if (item.authors.length === 1 && /[;；]/.test(ctx.meta('citation_author'))) {
          item.authors = ctx.meta('citation_author').split(/[;；]/).map(function (s) { return s.trim(); }).filter(Boolean);
        }
        var publicationInfo = parseCnkiPublicationInfo(ctx.text('.top-tip'));
        if (!item.venue) item.venue = firstNonEmpty([ctx.meta('dc.source'), publicationInfo.venue, ctx.text('.top-tip')]);
        if (!item.date && publicationInfo.year) item.date = publicationInfo.year;
        if (!item.volume && publicationInfo.volume) item.volume = publicationInfo.volume;
        if (!item.issue && publicationInfo.issue) item.issue = publicationInfo.issue;
        if (!item.pages && publicationInfo.pages) item.pages = publicationInfo.pages;
        var dbcode = (ctx.url().match(/[?&]dbcode=(\w+)/) || [])[1];
        if (dbcode) item.bibtexExtra.dbcode = dbcode;
        return { item: item, attachments: item.attachments, snapshot: false, report: { translator: 'cnki' } };
      }
    },
    {
      id: 'google-scholar',
      label: 'Google Scholar',
      match: function (url) {
        var host = new URL(text(url)).hostname;
        return /(^|\.)scholar\.google\./.test(host);
      },
      run: function (ctx) {
        var item = itemFromMeta(ctx);
        if (!item.title) return { item: null, attachments: [], snapshot: false, report: { translator: 'google-scholar', failed: true, reason: 'no-meta' } };
        item.sourceType = 'translator:google-scholar';
        // GS 的 PDF 链接（右侧 [PDF]）常无 citation_pdf_url，ctx.text 兜底由 content.js 提供
        if (!item.attachments.length) {
          var pdfHref = ctx.attr ? ctx.attr('a[href*="pdf"]', 'href') : '';
          if (pdfHref) {
            item.attachments.push({ kind: 'pdf', fileName: 'scholar.pdf', path: '', url: pdfHref, source: 'page-link' });
          }
        }
        return { item: item, attachments: item.attachments, snapshot: false, report: { translator: 'google-scholar' } };
      }
    },
    {
      // 通用出版商层：ScienceDirect / SpringerLink / Wiley / T&F / ACS / IEEE / ACM / PLOS /
      // Frontiers / Oxford / Cambridge / Nature / Science / bioRxiv / medRxiv —— 均以 citation_* 方言为主，
      // 特例由后续站点 translator 覆盖（本层放最后，兜底专用）。
      id: 'publisher',
      label: T('出版商通用'),
      match: function (url) {
        var host = new URL(text(url)).hostname.replace(/^www\./, '');
        return /(sciencedirect\.com|springer\.com|link\.springer|wiley\.com|onlinelibrary\.wiley|tandfonline\.com|acs\.org|ieee\.org|computer\.org|acm\.org|plos\.org|frontiersin\.org|oup\.com|oxfordacademic\.com|cambridge\.org|nature\.com|science\.org|biorxiv\.org|medrxiv\.org)$/.test(host);
      },
      run: function (ctx) {
        var item = itemFromMeta(ctx);
        if (!item.title) return { item: null, attachments: [], snapshot: false, report: { translator: 'publisher', failed: true, reason: 'no-meta' } };
        item.sourceType = 'translator:publisher';
        // IEEE/ACM 等会议条目：conference 优先于 journal
        var confTitle = ctx.meta('citation_conference_title');
        if (confTitle && !item.venue) item.venue = confTitle;
        if (confTitle) item.entryType = 'inproceedings';
        if (/biorxiv\.org|medrxiv\.org$/.test(new URL(ctx.url()).hostname.replace(/^www\./, ''))) {
          item.entryType = 'preprint';
          item.bibtexExtra.server = new URL(ctx.url()).hostname.indexOf('medrxiv') !== -1 ? 'medRxiv' : 'bioRxiv';
        }
        return { item: item, attachments: item.attachments, snapshot: false, report: { translator: 'publisher' } };
      }
    }
  ];

  function runTranslators(ctx) {
    var url = ctx.url();
    for (var i = 0; i < translators.length; i++) {
      var t = translators[i];
      var matched = false;
      try { matched = t.match(url); } catch (e) { matched = false; }
      if (!matched) continue;
      var result = null;
      try { result = t.run(ctx); } catch (e) { result = null; }
      if (result && result.item && result.item.title) {
        result.report = result.report || {};
        result.report.translator = t.id;
        return result;
      }
      // 专用 translator 命中但解析失败 → 交由调用方按失败原因展示并走兜底
      return { item: null, attachments: [], snapshot: false,
        report: { translator: t.id, failed: true, reason: result && result.report && result.report.reason || 'parse-failed' } };
    }
    return null;
  }

  return { translators: translators, runTranslators: runTranslators, itemFromMeta: itemFromMeta,
    articleDoi: articleDoi, articleMetadata: articleMetadata, parseCnkiPublicationInfo: parseCnkiPublicationInfo };
});

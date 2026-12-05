/* LitBoard 调研库纯函数层：OpenAlex 规范化、Windows 文件名消毒、身份合并、会话文档（浏览器 / Node 共用）
 *
 * 约定：
 * - 调研行（work row）是调研库的唯一内容形态：id 为代理身份（'W…' 外部 / 'local:<hex>' 本地），
 *   DOI / OpenAlex ID 等外部标识一律进 ext_ids 索引，身份本身永不变更（合并只并外部标识）；
 * - 本模块零 IO、零依赖，全部可被 node:test 直接覆盖；
 * - 消毒函数面向 Windows：非法字符、保留名（CON/PRN/…）、结尾点与空格、长度上限都要处理，
 *   否则会话目录在真实磁盘上落不了盘。
 */
(function (root, factory) {
  var api = factory();
  if (typeof module === 'object' && module.exports) module.exports = api;
  if (root) root.LitResearch = api;
})(typeof window !== 'undefined' ? window : null, function () {
  'use strict';

  /* ---------------- OpenAlex 规范化 ---------------- */

  // OpenAlex 各实体的短 ID 形态：W(works)/S(sources)/I(institutions)/A(authors)/C(concepts)/P(publishers)/F(funders)
  var OPENALEX_ID_RE = /^[WSIACPF]\d+$/i;

  /** 'https://openalex.org/W123' → 'W123'；已是的原样返回；空返回 '' */
  function shortWorkId(value) {
    var s = String(value == null ? '' : value).trim();
    if (!s) return '';
    var at = s.lastIndexOf('/');
    if (at >= 0 && OPENALEX_ID_RE.test(s.slice(at + 1))) return s.slice(at + 1).toUpperCase();
    if (OPENALEX_ID_RE.test(s)) return s.toUpperCase();
    return s;
  }

  /** 归一 DOI 标签、解析器 URL 和大小写。 */
  function normalizeDoi(value) {
    var text = String(value || '').trim().replace(/^doi\s*:\s*/i, '');
    var resolver = /^(?:https?:\/\/)?(?:dx\.)?doi\.org\//i;
    if (resolver.test(text)) {
      text = text.replace(resolver, '').split(/[?#]/)[0];
      try { text = decodeURIComponent(text); } catch (error) { /* 保留字面百分号 */ }
    }
    text = text.trim().toLowerCase();
    return /^10\.\d+\/\S+$/.test(text) ? text : '';
  }

  /** 仅认可 OpenAlex 作品号及其官方链接。 */
  function openAlexWorkId(value) {
    var match = /^(?:https?:\/\/openalex\.org\/)?(W\d+)\/?$/i.exec(String(value || '').trim());
    return match ? match[1].toUpperCase() : '';
  }

  /** 提取新旧式 arXiv 基号，省去版本和 PDF 扩展名。 */
  function normalizeArxivId(value) {
    var text = String(value || '').trim().replace(/^arxiv\s*:\s*/i, '')
      .replace(/^https?:\/\/(?:(?:www|export)\.)?arxiv\.org\/(?:abs|pdf|html)\//i, '')
      .replace(/^10\.48550\/arxiv\./i, '');
    var match = /^(\d{4}\.\d{4,5}|[a-z][a-z\d.-]*\/\d{7})(?:v\d+)?(?:\.pdf)?\/?(?:[?#].*)?$/i.exec(text);
    return match ? match[1].toLowerCase() : '';
  }

  /** 提取 PMID，接受 PubMed 和 Europe PMC 记录链接。 */
  function normalizePmid(value) {
    var text = String(value || '').trim().replace(/^pmid\s*:\s*/i, '')
      .replace(/^https?:\/\/(?:pubmed\.ncbi\.nlm\.nih\.gov\/|(?:www\.)?ncbi\.nlm\.nih\.gov\/pubmed\/|(?:www\.)?europepmc\.org\/article\/med\/)/i, '');
    var match = /^([1-9]\d*)\/?(?:[?#].*)?$/.exec(text);
    return match ? match[1] : '';
  }

  /** 提取 Europe PMC 的 PPR 编号。 */
  function normalizePprId(value) {
    var text = String(value || '').trim().replace(/^https?:\/\/(?:www\.)?europepmc\.org\/article\/ppr\//i, '');
    var match = /^(?:ppr:\s*)?ppr(\d+)\/?(?:[?#].*)?$/i.exec(text);
    return match ? 'PPR' + match[1] : '';
  }

  /** 由来源登记字段与可信落地页补齐原生别名。 */
  function nativeAliases(row, links) {
    var id = String(row.id || '');
    var doi = normalizeDoi(row.doi);
    var urls = (links || []).filter(function (url) { return /^https?:\/\//i.test(url); });
    return {
      arxivId: [row.arxivId, id, doi].concat(urls).map(normalizeArxivId).find(Boolean) || '',
      pmid: [row.pmid, /^(?:pmid:|https?:)/i.test(id) ? id : ''].concat(urls).map(normalizePmid).find(Boolean) || '',
      pprId: [row.pprId, id].concat(urls).map(normalizePprId).find(Boolean) || ''
    };
  }

  /** OpenAlex 摘要倒排索引 → 正文（按位置重组；位置空洞留空位再压缩空白） */
  function abstractFromInvertedIndex(inverted) {
    if (!inverted || typeof inverted !== 'object' || Array.isArray(inverted)) return '';
    var slots = [];
    var max = -1;
    Object.keys(inverted).forEach(function (word) {
      var positions = inverted[word];
      if (!Array.isArray(positions)) return;
      positions.forEach(function (pos) {
        var p = Number(pos);
        if (!isFinite(p) || p < 0 || p > 20000) return;
        slots[p] = String(word);
        if (p > max) max = p;
      });
    });
    if (max < 0) return '';
    var out = [];
    for (var i = 0; i <= max; i++) out.push(slots[i] != null ? slots[i] : '');
    return out.join(' ').replace(/\s+/g, ' ').trim();
  }

  function pickAuthors(authorships) {
    var list = Array.isArray(authorships) ? authorships : [];
    var out = [];
    for (var i = 0; i < list.length && out.length < 50; i++) {
      var a = list[i] || {};
      var name = '';
      if (typeof a.raw_author_name === 'string' && a.raw_author_name) name = a.raw_author_name;
      else if (a.author && typeof a.author.display_name === 'string') name = a.author.display_name;
      if (!name) continue;
      var entry = { name: name };
      if (a.author && typeof a.author.orcid === 'string' && a.author.orcid) {
        var orcid = a.author.orcid.replace(/^https?:\/\/orcid\.org\//i, '');
        if (orcid) entry.orcid = orcid;
      }
      out.push(entry);
    }
    return out;
  }

  /** 提取 OpenAlex 概念和关键词的显示名。 */
  function openAlexLabels(list, fallback) {
    return (Array.isArray(list) ? list : []).slice(0, 10).map(function (item) {
      return String((item && (item.display_name || item[fallback])) || '');
    }).filter(Boolean);
  }

  /** 从 OpenAlex 标识及各馆藏的官方链接取别名。 */
  function openAlexAliases(work) {
    var ids = work.ids || {};
    var locations = [work.primary_location, work.best_oa_location].concat(work.locations || []).filter(Boolean);
    var links = locations.flatMap(function (location) { return [location.landing_page_url, location.pdf_url]; });
    links.push((work.open_access || {}).oa_url);
    return nativeAliases({ arxivId: ids.arxiv, pmid: ids.pmid, pprId: ids.ppr, doi: work.doi || ids.doi }, links);
  }

  /** 将 OpenAlex 作品及其可信别名映射为调研行。 */
  function normalizeOpenAlexWork(work) {
    var w = work || {};
    var location = w.primary_location || {};
    var source = location.source || {};
    var oa = w.open_access || {};
    return Object.assign(openAlexAliases(w), {
      id: openAlexWorkId(w.id), doi: normalizeDoi(w.doi || (w.ids || {}).doi),
      title: String(w.title || w.display_name || '').trim(),
      year: Number(w.publication_year) || null,
      pubdate: String(w.publication_date || '').slice(0, 10),
      type: String(w.type || ''),
      sourceId: shortWorkId(source.id), sourceName: String(source.display_name || ''),
      abstract: abstractFromInvertedIndex(w.abstract_inverted_index),
      lang: String(w.language || ''), citedBy: Number(w.cited_by_count) || 0,
      isOa: oa.is_oa === true,
      oaUrl: String((w.best_oa_location || {}).pdf_url || location.pdf_url || oa.oa_url || ''),
      pageUrl: String(location.landing_page_url || (w.best_oa_location || {}).landing_page_url || ''),
      authors: pickAuthors(w.authorships),
      refs: (Array.isArray(w.referenced_works) ? w.referenced_works : []).map(shortWorkId).filter(Boolean),
      concepts: openAlexLabels(w.concepts), keywords: openAlexLabels(w.keywords, 'keyword')
    });
  }

  var chineseIdFields = { cnki: 'cnkiId', wanfang: 'wanfangId', cqvip: 'cqvipId', pubscholar: 'pubscholarId' };
  var cnkiCode = /^(?:CJF[QDNT]|CMFD|CDFD|CDMD|CAPJ|CCJD|CPFD|IPFD|CIPD|CCND|CJTL|ZHYX|SCPD|SCSF|SNAD)$/i;
  var wanfangType = /^(?:periodical|thesis|conference|patent|standard|nstr|cstad|claw|nstlqk|nstlhy)$/i;
  var chineseHosts = { cnki: /^(?:kns(?:8s?)?|oversea)\.cnki\.net$|^(?:www\.)?cnki\.com\.cn$/,
    wanfang: /^(?:[ds](?:\.g)?|www)\.wanfangdata\.com\.cn$/, cqvip: /^(?:qikan|lib|cstj|www)\.cqvip\.com$/,
    pubscholar: /^(?:www\.)?pubscholar\.cn$/ };

  /** 归一知网分库与题录文件名。 */
  function cnkiRecord(code, filename) {
    var db = /^([A-Z]{4})(?:\d+|LAST\d+|TOTAL|AUTO)?$/i.exec(code);
    if (!db || !cnkiCode.test(db[1])) return '';
    var name = String(filename || '').toUpperCase();
    if (/^(CMFD|CDFD|CDMD)$/i.test(db[1])) name = name.replace(/\.NH$/, '');
    return /^[A-Z0-9][A-Z0-9_-]{0,127}$/.test(name) ? db[1].toUpperCase().replace(/^CJFD$/, 'CJFQ') + '.' + name : '';
  }

  /** 归一不透明路径段的转义，保留大小写和分段边界。 */
  function opaqueRecord(text) {
    if (!text || text.length > 500 || text.includes('/')) return '';
    var token;
    try { token = decodeURIComponent(text); } catch { return ''; }
    if (!/^[A-Za-z0-9._~+/=-]+$/.test(token) || /(?:^|\/)\.{1,2}(?:\/|$)/.test(token)) return '';
    return token.replace(/\//g, '%2F');
  }

  /** 保留万方资源种类及大小写敏感的编号。 */
  function wanfangRecord(type, id) {
    var token = wanfangType.test(type) && opaqueRecord(id);
    return token && /^[A-Za-z0-9]/.test(token) ? type.toLowerCase() + '_' + token : '';
  }

  /** 接受一个明确的详情参数，兼容旧站大小写。 */
  function recordParam(url, name) {
    var values = Array.from(url.searchParams).filter(function (pair) { return pair[0].toLowerCase() === name; });
    if (!values.length) return undefined;
    return values.length === 1 ? values[0][1] : '';
  }

  /** 从正式题录路径读取原生编号。 */
  function chinesePageId(kind, url) {
    var path = url.pathname, match;
    if (kind === 'cnki') {
      match = /^\/Article\/([A-Z]{4})Total-([\w-]+)\.htm$/i.exec(path);
      if (match) return cnkiRecord(match[1], match[2]);
      if (!/^\/kcms2?\/(?:detail\/detail\.aspx|article\/abstract)\/?$/i.test(path)) return '';
      return cnkiRecord(recordParam(url, 'dbcode') ?? recordParam(url, 'dbname'), recordParam(url, 'filename'));
    }
    if (kind === 'wanfang') {
      match = /^\/([a-z]+)\/([^/]+)\/?$/i.exec(path) || /^\/([a-z]+)_(.+)\.aspx$/i.exec(path);
      if (match && wanfangType.test(match[1])) return wanfangRecord(match[1], match[2]);
      return '';
    }
    if (kind === 'cqvip') {
      return /^\/qikan\/article\/detail\/?$/i.test(path) ? chineseBareId(kind, recordParam(url, 'id')) : '';
    }
    match = /^\/articles\/(?:v2\/)?([^/]+)\/?$/.exec(path);
    return match ? chineseBareId(kind, match[1]) : '';
  }

  /** 识别官方落地页，检索目录不能用作作品别名。 */
  function chinesePage(value) {
    if (!/^https?:\/\//i.test(value) || !/(?:cnki|wanfangdata|cqvip|pubscholar)\./i.test(value)) return null;
    var url;
    try { url = new URL(value); } catch { return null; }
    var kind = Object.keys(chineseHosts).find(function (key) { return chineseHosts[key].test(url.hostname); });
    if (!kind) return null;
    var valid = !url.username && !url.password && !url.port;
    var id = valid ? chinesePageId(kind, url) : '';
    var tokenPage = valid && kind === 'cnki' && /^\/kcms2\/article\/abstract\/?$/i.test(url.pathname) && recordParam(url, 'v');
    return { kind: kind, value: id, detail: !!(id || tokenPage) };
  }

  /** 校验有来源字段约束的原生编号。 */
  function chineseBareId(kind, text) {
    var split;
    if (kind === 'cnki') {
      split = text.indexOf('.');
      return split < 0 ? '' : cnkiRecord(text.slice(0, split), text.slice(split + 1));
    }
    if (kind === 'wanfang') {
      split = text.indexOf('_');
      return split < 0 ? '' : wanfangRecord(text.slice(0, split), text.slice(split + 1));
    }
    if (kind === 'cqvip') return text && /^[A-Za-z0-9][\w-]{0,199}$/.test(text) && !/^\d{4}-\d{2}-\d{2}$/.test(text) ? text : '';
    return kind === 'pubscholar' ? opaqueRecord(text) : '';
  }

  /** 归一带命名空间的原生编号或官方记录链接。 */
  function normalizeChineseId(kind, value) {
    if (!Object.hasOwn(chineseIdFields, kind) || !(typeof value === 'string' || Number.isSafeInteger(value))) return '';
    var text = String(value).trim();
    if (/^https?:\/\//i.test(text)) {
      var page = chinesePage(text);
      return page && page.kind === kind ? page.value : '';
    }
    if (text.slice(0, kind.length + 1).toLowerCase() === kind + ':') text = text.slice(kind.length + 1).trim();
    return chineseBareId(kind, text);
  }

  /** 登记可信中外别名，剔除与明示编号矛盾的链接。 */
  function extIdsForRow(row) {
    var r = row || {};
    var native = nativeAliases(r, [r.pageUrl, r.oaUrl]);
    var fields = { openalex: openAlexWorkId(r.id), doi: normalizeDoi(r.doi), s2: String(r.s2Id || '').trim(),
      arxiv: native.arxivId, pmid: native.pmid, ppr: native.pprId };
    var page = chinesePage(r.pageUrl), oa = chinesePage(r.oaUrl), id = String(r.id || '');
    Object.keys(chineseIdFields).forEach(function (kind) {
      var scoped = id.toLowerCase().startsWith(kind + ':') ? id : '';
      fields[kind] = normalizeChineseId(kind, r[chineseIdFields[kind]]) || normalizeChineseId(kind, scoped) ||
        (page && page.kind === kind && page.value) || (oa && oa.kind === kind && oa.value) || '';
    });
    if (!page || (page.detail && (!page.value || page.value === fields[page.kind]))) fields.url = String(r.pageUrl || '').trim();
    return Object.keys(fields).filter(function (kind) { return fields[kind]; }).map(function (kind) {
      return { kind: kind, value: fields[kind] };
    });
  }

  /**
   * Semantic Scholar paper → 调研行（R16；字段语义比照 normalizeOpenAlexWork）。
   * 注意事项：
   * - s2Id 是 S2 自己的 paperId（哈希或 CorpusId:…），只作为 ext_id 溯源，**不当** workId——
   *   我们的身份是代理键（'W…' / 'local:…'），id 由调用方按 DOI→s2→local 顺序决定；
   * - publicationTypes 映射到我们认识的少量类型，认识不了就留空（不硬塞 'article'）；
   * - tldr 是上游机器生成的一句话摘要，不是论文摘要也不属于网页片段——
   *   放进 snippet（非摘要检索片段）以保证「缺摘要时仍有可检索文本」且不冒充 abstract。
   */
  function normalizeSemanticScholarPaper(paper) {
    var p = paper || {};
    var ext = p.externalIds || {};
    var oaUrl = String((p.openAccessPdf || {}).url || '');
    var pageUrl = String(p.url || '');
    var snippet = String((p.tldr || {}).text || '').trim();
    var aliases = nativeAliases({ arxivId: ext.ArXiv, pmid: ext.PubMed, pprId: ext.PPR, doi: ext.DOI }, [pageUrl, oaUrl]);
    return Object.assign(aliases, {
      id: '', s2Id: String(p.paperId || ''), doi: normalizeDoi(ext.DOI),
      title: String(p.title || '').trim(), year: Number(p.year) || null,
      pubdate: String(p.publicationDate || '').slice(0, 10),
      type: semanticScholarType(p.publicationTypes),
      sourceId: '', sourceName: String((p.journal || {}).name || p.venue || ''),
      abstract: String(p.abstract || ''), snippet,
      ...(snippet ? { evidenceProviders: { snippet: 'semanticscholar' } } : {}),
      pageUrl: /^https?:\/\//i.test(pageUrl) ? pageUrl : '',
      lang: '', citedBy: Number(p.citationCount) || 0, isOa: /^https?:\/\//i.test(oaUrl),
      oaUrl: /^https?:\/\//i.test(oaUrl) ? oaUrl : '',
      authors: (Array.isArray(p.authors) ? p.authors : []).map(function (a) {
        return { name: String((a && a.name) || '') };
      }).filter(function (a) { return a.name; }).slice(0, 50),
      refs: [], concepts: [], keywords: []
    });
  }

  /** 映射 S2 明示的文献类型。 */
  function semanticScholarType(publicationTypes) {
    var types = Array.isArray(publicationTypes) ? publicationTypes.join(' ').toLowerCase() : '';
    if (/review/.test(types)) return 'review';
    if (/conference/.test(types)) return 'proceedings-article';
    if (/journalarticle/.test(types)) return 'article';
    if (/book/.test(types)) return 'book';
    if (/dataset/.test(types)) return 'dataset';
    if (/preprint|postedcontent/.test(types)) return 'preprint';
    return '';
  }

  /* ---------------- Crossref 归一化（检索渠道：最新上线的文献） ---------------- */

  /** HTML 实体解码（Crossref abstract 常含 &amp; 等；amp 放最后避免二次解码） */
  function decodeEntities(s) {
    return String(s || '')
      .replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&quot;/g, '"')
      .replace(/&#0?39;/g, "'").replace(/&amp;/g, '&');
  }

  /** Crossref message.abstract 多为 JATS 标签串 → 剥标签、解实体取纯文本 */
  function crossrefAbstract(item) {
    var raw = item && typeof item.abstract === 'string' ? item.abstract : '';
    if (!raw) return '';
    return decodeEntities(raw.replace(/<[^>]+>/g, ' ')).replace(/\s+/g, ' ').trim();
  }

  /** issued / published-online / published-print / created 的首个 date-parts → { year, pubdate }
   *  （issued 对在线优先（ahead-of-print）通常是上线日期——对「找最新文献」恰恰是想要的） */
  function crossrefDate(item) {
    var keys = ['issued', 'published-online', 'published-print', 'created'];
    for (var i = 0; i < keys.length; i++) {
      var parts = item && item[keys[i]] && item[keys[i]]['date-parts'];
      var first = parts && Array.isArray(parts[0]) ? parts[0] : null;
      if (first && first[0]) {
        var pubdate = String(first[0]) +
          (first[1] != null ? '-' + String(first[1]).padStart(2, '0') : '') +
          (first[2] != null ? '-' + String(first[2]).padStart(2, '0') : '');
        return { year: Number(first[0]) || null, pubdate: pubdate };
      }
    }
    return { year: null, pubdate: '' };
  }

  // Crossref type → 我们认识的少量类型（与 normalizeSemanticScholarPaper 的口径一致：认识不了不硬塞）
  var CROSSREF_TYPES = {
    'journal-article': 'article',
    'book-chapter': 'book-chapter',
    'book': 'book',
    'monograph': 'book',
    'edited-book': 'book',
    'proceedings-article': 'proceedings-article',
    'posted-content': 'preprint',
    'report': 'report',
    'dissertation': 'dissertation',
    'dataset': 'dataset'
  };

  /**
   * Crossref work（/works 的 message item）→ 调研行（字段语义比照 normalizeOpenAlexWork）。
   * Crossref 是 DOI 注册库：出版商一登记就收录，最新上线的论文常比 OpenAlex / S2 更早出现。
   * 注意事项：
   * - 没有 OpenAlex 的 W-id：id 留空，身份由调用方按 DOI → 标题 → local: 顺序决定（ingestCandidates）；
   * - 摘要只有部分出版商登记（带内联 JATS 标签），剥标签后入库；
   * - Crossref 不提供 OA 判定（license 字段形态杂、直链罕见），PDF 定位交由补全链。
   */
  function normalizeCrossrefWork(item) {
    var m = item && typeof item === 'object' ? item : {};
    var date = crossrefDate(m);
    var doi = normalizeDoi(m.DOI || '');
    return {
      id: '',
      doi: doi,
      title: String((Array.isArray(m.title) ? m.title : [])[0] || '').trim(),
      year: date.year,
      pubdate: date.pubdate,
      type: CROSSREF_TYPES[String(m.type || '').toLowerCase()] || String(m.type || '').toLowerCase(),
      sourceId: '',
      sourceName: Array.isArray(m['container-title']) && m['container-title'][0] ? String(m['container-title'][0]) : '',
      abstract: crossrefAbstract(m),
      pageUrl: doi ? 'https://doi.org/' + doi : '',
      lang: '',
      citedBy: Number(m['is-referenced-by-count']) || 0,
      isOa: false,
      oaUrl: '',
      authors: (Array.isArray(m.author) ? m.author : []).map(function (a) {
        if (!a) return null;
        var name = String(a.name || ((a.given || '') + ' ' + (a.family || '')).trim()).trim();
        if (!name) return null;
        var entry = { name: name };
        if (a.ORCID) {
          var orcid = String(a.ORCID).replace(/^https?:\/\/orcid\.org\//i, '');
          if (orcid) entry.orcid = orcid;
        }
        return entry;
      }).filter(Boolean).slice(0, 50),
      refs: [],
      concepts: [],
      keywords: []
    };
  }

  /* ---------------- Windows 文件名 / 目录名消毒 ---------------- */

  var RESERVED_NAMES = /^(CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])$/i;

  /**
   * 消毒为可安全落盘的文件名主干（不含扩展名）：
   * - 去非法字符 \ / : * ? " < > | 与控制字符；空白折叠为单空格；
   * - 基名（首个点之前）命中 Windows 保留名时加下划线后缀；
   * - 去结尾的点与空格（Windows 会静默剥掉它们，导致「看着存在却打不开」）；
   * - 超长截断（默认 50，调用方可放宽；截断点取字符边界，不做代理对切半）。
   */
  function sanitizeFileStem(value, maxLen) {
    var cap = Number(maxLen) || 50;
    var s = String(value == null ? '' : value);
    s = s.replace(/[\\/:*?"<>|\u0000-\u001f]/g, ' ').replace(/\s+/g, ' ').trim();
    s = Array.from(s).slice(0, cap).join('');
    s = s.replace(/[\s.]+$/, '');
    if (!s) return '未命名';
    var base = s.split('.')[0];
    if (RESERVED_NAMES.test(base)) s = s + '_';
    return s;
  }

  /** 会话目录名：'<消毒标题> <两位序号>'（用户约定的布局，序号从 01 起） */
  function sessionDirName(title, seq) {
    var n = Math.max(1, Number(seq) || 1);
    return sanitizeFileStem(title, 50) + ' ' + String(n).padStart(2, '0');
  }

  /* ---------------- 会话文档 ---------------- */

  /** 首条用户消息 → 会话显示标题（截 ~20 字符，不消毒磁盘名——那由 sessionDirName 负责） */
  function sessionTitleFrom(text) {
    var s = String(text == null ? '' : text).replace(/\s+/g, ' ').trim();
    if (!s) return '新会话';
    var chars = Array.from(s);
    return chars.length <= 20 ? s : chars.slice(0, 20).join('') + '…';
  }

  /** 工具结果落盘截断：字符串超限截断并标注（会话文件不能被一次检索结果撑爆） */
  function truncateForDisk(value, cap) {
    var limit = Number(cap) || 12000;
    var s = String(value == null ? '' : value);
    if (s.length <= limit) return s;
    return s.slice(0, limit) + '\n…[已截断，原长 ' + s.length + ' 字符]';
  }

  function mdEscape(s) {
    return String(s == null ? '' : s).replace(/([\\`*_[\]<>&])/g, '\\$1');
  }

  /** 会话对象 → 会话记录.md 全文（生成物，供直接阅读与归档；session.json 才是事实源） */
  function renderSessionMarkdown(session) {
    var s = session && typeof session === 'object' ? session : {};
    var lines = [];
    lines.push('# ' + mdEscape(s.title || '未命名会话'));
    lines.push('');
    lines.push('- 会话 ID：`' + String(s.id || '') + '`');
    lines.push('- 创建：' + String(s.createdAt || ''));
    lines.push('- 更新：' + String(s.updatedAt || ''));
    if (s.model) lines.push('- 模型：' + mdEscape(s.model));
    lines.push('');
    (Array.isArray(s.attachments) ? s.attachments : []).forEach(function (att) {
      if (!att || !att.file) return;
      lines.push('- 附件：`' + String(att.file) + '`' + (att.label ? '（' + mdEscape(att.label) + '）' : ''));
    });
    if ((s.attachments || []).length) lines.push('');
    lines.push('---');
    lines.push('');
    (Array.isArray(s.messages) ? s.messages : []).forEach(function (msg) {
      var role = msg && msg.role;
      if (role === 'user') {
        lines.push('## 🙋');
        lines.push('');
        lines.push(String(msg.content || ''));
        (Array.isArray(msg.images) ? msg.images : []).forEach(function (img) {
          if (img && img.ref) lines.push('');
          if (img && img.ref) lines.push('🖼️ `' + String(img.ref) + '`' + (img.label ? '（' + mdEscape(img.label) + '）' : ''));
        });
        lines.push('');
      } else if (role === 'assistant') {
        lines.push('## 🤖');
        lines.push('');
        if (msg.content) lines.push(String(msg.content));
        (Array.isArray(msg.toolCalls) ? msg.toolCalls : []).forEach(function (call) {
          if (!call || !call.name) return;
          lines.push('');
          lines.push('> 🔧 `' + mdEscape(call.name) + '`'
            + (call.status === 'error' ? '（失败）' : '')
            + (call.summary ? '：' + mdEscape(call.summary) : ''));
        });
        lines.push('');
      } else if (role === 'error') {
        lines.push('## ⚠️');
        lines.push('');
        lines.push(String(msg.content || ''));
        lines.push('');
      }
    });
    return lines.join('\n');
  }

  /** 会话对象瘦身校验：确保 JSON 可序列化、工具结果已截断（写盘前最后一道闸） */
  function sanitizeSessionForDisk(session, cap) {
    var s = JSON.parse(JSON.stringify(session && typeof session === 'object' ? session : {}));
    s.v = 1;
    if (!Array.isArray(s.messages)) s.messages = [];
    s.messages = s.messages.map(function (msg) {
      var m = msg || {};
      if (m.role === 'tool' || typeof m.content !== 'string') {
        m.content = typeof m.content === 'string' ? truncateForDisk(m.content, cap) : '';
      }
      // M9-5 多模态消息链：user 消息的图像**引用**随会话落盘（重启后可恢复）；
      // 只认 {type:'image', ref} 且拒绝 data: URL——内联 base64 一律剥掉，防会话文件膨胀
      if (Array.isArray(m.images) && m.images.length) {
        m.images = m.images.filter(function (img) {
          return img && typeof img === 'object' && img.type === 'image' &&
            typeof img.ref === 'string' && img.ref && img.ref.indexOf('data:') !== 0;
        }).slice(0, 8).map(function (img) {
          var out = { type: 'image', ref: String(img.ref) };
          if (img.label) out.label = String(img.label).slice(0, 200);
          return out;
        });
        if (!m.images.length) delete m.images;
      } else if (m.images) {
        delete m.images;
      }
      if (Array.isArray(m.toolCalls)) {
        m.toolCalls = m.toolCalls.map(function (call) {
          var c = call || {};
          if (c.result && typeof c.result === 'string') c.result = truncateForDisk(c.result, cap);
          return c;
        });
      }
      return m;
    });
    if (!Array.isArray(s.attachments)) s.attachments = [];
    return s;
  }

  /** 标题规范化键（身份去重用）：小写 + 非字母数字折叠为空格 + 去首尾空白。
   *  调研库把它落成 title_norm 列并建索引——旧实现是「按被引数取前 400 篇再逐行比对」，
   *  低被引的既有条目匹配不到，反复检索会为同一篇论文造出重复身份（A-followup #5）。 */
  function normalizeTitleKey(title) {
    return String(title == null ? '' : title)
      .toLowerCase()
      .replace(/[^\p{L}\p{N}]+/gu, ' ')
      .trim();
  }

  /**
   * 语义检索可用性判定（A-followup #4）：必须按**当前嵌入模型 + 配方**的覆盖判定。
   * 「全库向量总数 > 0」会把「换过模型、新模型还没建」误判为可用——cosineSearch 只认同模型
   * 同配方的向量，进了向量分支也一篇都命不中，用户看到的像是「没有相关文献」。
   * @param target   embedService.resolveTarget() 的结果（{ok, model}）
   * @param coverage researchDb.vecCoverage({model, recipe}) 的结果（{total, matched}）
   * @returns {{ready: boolean, reason: string}} reason ∈ '' | 'unconfigured' | 'stale-model'
   */
  function vectorReadiness(target, coverage) {
    if (!target || target.ok !== true) return { ready: false, reason: 'unconfigured' };
    var c = coverage || { total: 0, matched: 0 };
    if (Number(c.matched) > 0) return { ready: true, reason: '' };
    return { ready: false, reason: Number(c.total) > 0 ? 'stale-model' : 'unconfigured' };
  }

  /* ---------------- 嵌入（二期：调研库向量） ---------------- */

  // 嵌入配方版本：配方或模型变更必须 bump——旧版本向量视为缺失、全量重算。
  // 与上游 harness 的 EMBEDDING_VERSION 同语义（v2 = title + Abstract + Concepts + Keywords）。
  var EMBED_RECIPE = 2;

  /**
   * 嵌入文本配方（与上游 harness 已验证配方一致）：
   * title + Abstract + Concepts + Keywords，摘要截 2200 字符、总长截 3000。
   * 输入只取「代表内容本身」的字段——updatedAt 这类易变字段绝不参与（否则每次检索都重嵌）。
   */
  function embeddingText(row) {
    var r = row || {};
    var parts = [String(r.title || '').trim()];
    var abs = String(r.abstract || '').trim();
    if (abs) parts.push('Abstract: ' + abs.slice(0, 2200));
    var concepts = (Array.isArray(r.concepts) ? r.concepts : []).filter(Boolean);
    if (concepts.length) parts.push('Concepts: ' + concepts.join(', '));
    var keywords = (Array.isArray(r.keywords) ? r.keywords : []).filter(Boolean);
    if (keywords.length) parts.push('Keywords: ' + keywords.join(', '));
    return parts.join('\n').slice(0, 3000);
  }

  /** 内容 hash（FNV-1a 64bit 两段拼 hex）：判定「内容变了没」用，非安全用途 */
  function contentHash(text) {
    var s = String(text == null ? '' : text);
    var h1 = 0x811c9dc5, h2 = 0x01000193;
    for (var i = 0; i < s.length; i++) {
      var c = s.charCodeAt(i);
      h1 = Math.imul(h1 ^ c, 0x01000193) >>> 0;
      h2 = Math.imul(h2 ^ ((c << 1) & 0xffff), 0x85ebca6b) >>> 0;
    }
    return ('0000000' + h1.toString(16)).slice(-8) + ('0000000' + h2.toString(16)).slice(-8);
  }

  /** 嵌入内容的稳定指纹（同一调研行，剔除易变字段后恒等） */
  function embeddingHash(row) {
    return contentHash(embeddingText(row));
  }

  /** 粗估嵌入 token（成本确认框用）：CJK ~1 token/字，其余 ~1 token/4 字符 */
  function estimateEmbedTokens(texts) {
    var list = Array.isArray(texts) ? texts : [texts];
    var total = 0;
    list.forEach(function (t) {
      var s = String(t || '');
      var cjk = (s.match(/[\u3400-\u9fff\uf900-\ufaff\u3040-\u30ff]/g) || []).length;
      total += Math.ceil(cjk + (s.length - cjk) / 4);
    });
    return total;
  }

  return {
    EMBED_RECIPE: EMBED_RECIPE,
    shortWorkId: shortWorkId,
    normalizeDoi: normalizeDoi,
    openAlexWorkId: openAlexWorkId,
    normalizeArxivId: normalizeArxivId,
    normalizePmid: normalizePmid,
    normalizePprId: normalizePprId,
    chineseIdFields: chineseIdFields,
    normalizeChineseId: normalizeChineseId,
    abstractFromInvertedIndex: abstractFromInvertedIndex,
    normalizeOpenAlexWork: normalizeOpenAlexWork,
    normalizeSemanticScholarPaper: normalizeSemanticScholarPaper,
    normalizeCrossrefWork: normalizeCrossrefWork,
    crossrefAbstract: crossrefAbstract,
    extIdsForRow: extIdsForRow,
    sanitizeFileStem: sanitizeFileStem,
    sessionDirName: sessionDirName,
    sessionTitleFrom: sessionTitleFrom,
    truncateForDisk: truncateForDisk,
    renderSessionMarkdown: renderSessionMarkdown,
    sanitizeSessionForDisk: sanitizeSessionForDisk,
    normalizeTitleKey: normalizeTitleKey,
    vectorReadiness: vectorReadiness,
    embeddingText: embeddingText,
    contentHash: contentHash,
    embeddingHash: embeddingHash,
    estimateEmbedTokens: estimateEmbedTokens
  };
});

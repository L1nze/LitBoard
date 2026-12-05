/* """核对中文检索的公开书目字段，合并来源身份，并按实际扫描范围统计结果。""" */
'use strict';

const { normalizeDoi, normalizeTitleKey, normalizeChineseId, extIdsForRow } = require('../js/research.js');
const { documentTypes, fitsPaper } = require('./research-paper-filter.js');
const { siteUrl } = require('./chinese-search-window.js');
const canonicalTypes = { journal: 'journal-article', master: 'master-thesis', doctoral: 'doctoral-thesis' };
const privateParam = /^(?:.*[_-])?(?:token|ticket|password|passwd|cookie|sessionid|authorization|credential|signature|accessToken|refreshToken|authToken|apiKey|sid|jsessionid)$/i;

/** 保留有界纯文本。 */
function text(value, max = 4000) { return typeof value === 'string' ? value.trim().slice(0, max) : ''; }

/** 来源地址只返回同站公开部分。 */
function publicUrl(raw, hosts, base) {
  const href = siteUrl(raw, hosts, base);
  if (!href) return '';
  const url = new URL(href);
  for (const key of [...url.searchParams.keys()]) if (privateParam.test(key)) url.searchParams.delete(key);
  if (/(?:^#|[?&])(?:access_token|token|ticket|sessionid)=/i.test(url.hash)) url.hash = '';
  return url.href;
}

/** 统一站点标注的期刊与学位类型。 */
function recordType(value) {
  const type = text(value, 100);
  if (/^article$/i.test(type)) return 'article';
  const kind = documentTypes.find(documentType => fitsPaper({ title: '题录', type }, { documentType }));
  return canonicalTypes[kind] || type;
}

/** 读取作者署名。 */
function recordAuthors(raw) {
  const authors = Array.isArray(raw) ? raw : text(raw).split(/[、,，;；]/);
  return authors.slice(0, 100).map(author => ({ name: text(author?.name || author, 500) })).filter(author => author.name);
}

/** 只保留站点声明的书目元数据。 */
function listRecord(raw, source, hosts, base) {
  const title = text(raw?.title);
  if (!title) return null;
  const date = text(raw.pubdate, 30);
  const year = Number(raw.year || date.match(/^\d{4}/)?.[0]);
  const nativeKey = source + 'Id';
  const oaUrl = publicUrl(raw.oaUrl, hosts, base);
  const pageUrl = publicUrl(raw.pageUrl, hosts, base);
  const ids = new Map(extIdsForRow({ [nativeKey]: raw[nativeKey], id: raw.id, pageUrl, oaUrl }).map(id => [id.kind, id.value]));
  return { title, type: recordType(raw.type), year: Number.isInteger(year) && year > 1000 && year <= 9999 ? year : null,
    pubdate: date, sourceName: text(raw.sourceName || raw.venue, 500), authors: recordAuthors(raw.authors),
    [nativeKey]: ids.get(source) || '', doi: normalizeDoi(text(raw.doi, 500)), abstract: '',
    snippet: text(raw.snippet || raw.abstract, 4000), lang: text(raw.lang, 40),
    pageUrl: ids.get('url') || '', oaUrl, keywords: Array.isArray(raw.keywords) ? raw.keywords.slice(0, 100).map(word => text(word, 250)).filter(Boolean) : [],
    isOa: raw.isOa === true, citedBy: Math.max(0, Number(raw.citedBy) || 0) };
}

/** 筛选已核实的具体类型和年份。 */
function matches(row, params) {
  return fitsPaper(row, params, true) && (!params.documentType || row.type === canonicalTypes[params.documentType]);
}

/** 判断缺失字段能否由同站详情补足。 */
function mayMatch(row, params) {
  if (!row) return false;
  const degree = /^(?:dissertation|thesis|学位(?:论文)?)$/i.test(row.type);
  const unknown = !row.type || row.type === 'article' || (params.documentType !== 'journal' && degree);
  return fitsPaper(row, unknown ? { ...params, documentType: null } : params);
}

/** 识别没有明文题录编号的知网详情页。 */
function opaqueCnkiPage(raw) {
  if (!raw || normalizeChineseId('cnki', raw)) return false;
  const url = new URL(raw);
  return /^\/kcms2\/article\/abstract\/?$/i.test(url.pathname) && [...url.searchParams].some(([key, value]) => key.toLowerCase() === 'v' && !!value);
}

/** 只回填已确认属于当前文章的详情。 */
function mergeDetail(row, fields, source, hosts) {
  if (!fields || typeof fields !== 'object') return false;
  if (fields.title && normalizeTitleKey(fields.title) !== normalizeTitleKey(row.title)) return false;
  const key = source + 'Id';
  const pageUrl = publicUrl(fields.pageUrl, hosts, row.pageUrl || undefined);
  const linked = normalizeChineseId(source, pageUrl);
  const declared = normalizeChineseId(source, fields[key]);
  const native = declared || linked;
  const doi = normalizeDoi(text(fields.doi, 500));
  if ((linked && native !== linked) || (row[key] && native && row[key] !== native) || (row.doi && doi && row.doi !== doi)) return false;
  if (native) row[key] = native;
  if (source === 'cnki' && linked && linked === declared && opaqueCnkiPage(row.pageUrl)) row.pageUrl = pageUrl;
  const abstract = typeof fields.abstract === 'string' && fields.abstract.length <= 100000 && fields.abstract.trim();
  if (abstract && !/(?:…|\.{3})(?:\s*(?:展开|更多|查看全文))?\s*$/.test(abstract)) row.abstract = abstract;
  if (doi) row.doi = doi;
  const date = text(fields.pubdate, 30);
  const year = Number(fields.year || date.match(/^\d{4}/)?.[0]);
  const type = recordType(fields.type);
  if (Number.isInteger(year) && year > 1000 && year <= 9999) row.year = year;
  if (date) row.pubdate = date;
  if (type && (!row.type || Object.values(canonicalTypes).includes(type))) row.type = type;
  if (!row.sourceName) row.sourceName = text(fields.sourceName, 500);
  if (!row.authors.length) row.authors = recordAuthors(fields.authors);
  return !!(row.abstract || doi || date || type || year || native);
}

/** 优先使用来源编号、DOI 和落地页去重。 */
function identityKeys(row, source) {
  const keys = [row[source + 'Id'] && 'id:' + row[source + 'Id'], row.doi && 'doi:' + row.doi, row.pageUrl && 'url:' + row.pageUrl].filter(Boolean);
  if (!keys.length || (row.year && (row.sourceName || row.authors[0]?.name))) {
    keys.push(JSON.stringify([normalizeTitleKey(row.title), row.year, row.type, row.sourceName, row.authors[0]?.name]));
  }
  return keys;
}

/** 有明示 DOI 或同来源编号冲突时保留独立行。 */
function compatibleRows(rows, source) {
  return ['doi', source + 'Id'].every(key => new Set(rows.map(row => row[key]).filter(Boolean)).size <= 1);
}

/** 补齐重复候选中缺失的字段。 */
function fillMissing(prior, row) {
  for (const [key, value] of Object.entries(row)) {
    if (!prior[key] || (Array.isArray(prior[key]) && !prior[key].length)) prior[key] = value;
  }
}

/** 通过相容的交叠别名去重，保留首现顺序。 */
function uniqueRecords(rows, source) {
  const groups = new Set();
  for (const row of rows) {
    const keys = identityKeys(row, source);
    const matches = [...groups].filter(group => keys.some(key => group.keys.has(key)) && compatibleRows([row, group.row], source));
    if (!matches.length || !compatibleRows([row, ...matches.map(group => group.row)], source)) {
      groups.add({ row, keys: new Set(keys) });
      continue;
    }
    const [first, ...rest] = matches;
    fillMissing(first.row, row);
    for (const key of keys) first.keys.add(key);
    for (const group of rest) {
      fillMissing(first.row, group.row);
      for (const key of group.keys) first.keys.add(key);
      groups.delete(group);
    }
  }
  return [...groups].map(group => group.row);
}

/** 生成可信的分页标识，兼容未给页号的来源。 */
function pageKey(page) {
  return text(page.pageKey) || JSON.stringify(page.rows?.map(row => [row?.pageUrl, row?.title, row?.year]));
}

/** 区分扫描匹配数和上游未过滤的总数。 */
function outcome(scan, params, source) {
  const candidates = uniqueRecords(scan.rows, source);
  const rows = candidates.filter(row => matches(row, params));
  const filtered = !!(params.yearFrom || params.yearTo || params.documentType);
  const pending = candidates.some(row => !matches(row, params) && mayMatch(row, params));
  const exhausted = scan.exhausted;
  const exact = exhausted && !scan.unresolved && !scan.unknownFields && !pending;
  const count = !filtered && scan.upstreamTotal !== null ? scan.upstreamTotal : exact ? rows.length : null;
  return { count, results: rows.slice(0, params.limit), coverage: { pagesScanned: scan.pages.size,
    recordsScanned: scan.recordsScanned, upstreamTotal: scan.upstreamTotal, exhausted } };
}

module.exports = { listRecord, mergeDetail, uniqueRecords, pageKey, outcome, matches, mayMatch };

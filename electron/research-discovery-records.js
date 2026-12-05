/* """将 arXiv Atom、PubMed XML 和 Europe PMC 预印本记录归一为调研行。""" */
'use strict';

const { normalizeDoi, normalizeArxivId, normalizePmid, normalizePprId } = require('../js/research.js');
const { validatePublicHttpsUrl } = require('./safe-fetch.js');
const { parseXml, children, child, text, attr, htmlText, compact } = require('./research-feed-xml.js');
const atomNamespace = 'http://www.w3.org/2005/Atom';
const arxivNamespace = 'http://arxiv.org/schemas/atom';
const months = 'jan feb mar apr may jun jul aug sep oct nov dec'.split(' ');

/** 组装统一调研行并保留来源原生编号。 */
function workRow(fields) {
  return {
    id: '', sourceId: '', lang: '', citedBy: 0, oaUrl: '', refs: [], concepts: [], keywords: [], ...fields,
    doi: normalizeDoi(fields.doi), year: Number(fields.pubdate.slice(0, 4)) || null,
    isOa: !!fields.isOa || !!fields.oaUrl, authors: fields.authors.filter(author => author.name).slice(0, 50)
  };
}

/** 只保留无凭据的公共 HTTPS 链接。 */
function publicLink(raw) {
  if (typeof raw !== 'string') return '';
  try {
    const url = validatePublicHttpsUrl(raw);
    const host = url.hostname.replace(/\.$/, '');
    if (!host.includes('.') || /\.(?:localhost|local|internal)$/i.test(host) || host === 'localhost') return '';
    return url.href;
  } catch { return ''; }
}

/** 区分限流提示与其他上游错误。 */
function upstreamError(source, detail) {
  const message = compact(typeof detail === 'string' ? detail : JSON.stringify(detail)).slice(0, 300);
  if (/rate\s*(?:limit|exceeded)|too many requests|request limits? exceeded|\b429\b/i.test(message)) {
    return Object.assign(new Error(`${source} 返回限流提示：${message}`), { status: 429 });
  }
  return new Error(`${source} 检索错误：${message}`);
}

/** 将上游非负总数转为整数，缺失或无效时返回 null。 */
function upstreamCount(raw) {
  if (typeof raw !== 'number' && typeof raw !== 'string') return null;
  const count = Number(raw);
  return /^\d+$/.test(String(raw).trim()) && Number.isSafeInteger(count) ? count : null;
}

/** 提取 ISO 日期已知的年、月、日。 */
function isoPrefix(value) {
  return String(value || '').match(/^\d{4}(?:-\d{2}(?:-\d{2})?)?/)?.[0] || '';
}

/** 保留官方 Atom 声明的该版本 PDF。 */
function arxivPdf(entry, id) {
  for (const link of children(entry, 'link')) {
    if (attr(link, 'type') !== 'application/pdf' && attr(link, 'title').toLowerCase() !== 'pdf') continue;
    const path = attr(link, 'href').match(/^https?:\/\/(?:www\.|export\.)?arxiv\.org\/pdf\/([^?#]+?)(\.pdf)?(?:[?#].*)?$/i);
    if (path && normalizeArxivId(path[1]) === id) return `https://arxiv.org/pdf/${path[1]}${path[2] || ''}`;
  }
  return '';
}

/** 提取 Atom 元数据，识别 HTTP 200 错误条目。 */
function arxivRow(entry) {
  const rawId = text(entry, 'id');
  const arxivId = normalizeArxivId(rawId);
  const title = text(entry, 'title');
  if (/\/api\/errors[?#]/i.test(rawId) || (!arxivId && /^(?:error|rate exceeded)$/i.test(title))) {
    throw upstreamError('arXiv', text(entry, 'summary') || title);
  }
  if (!arxivId || !title) return null;
  return workRow({
    arxivId, title, pubdate: isoPrefix(text(entry, 'published')), type: 'preprint', sourceName: 'arXiv',
    doi: text(children(entry, 'doi', arxivNamespace)[0]), abstract: text(entry, 'summary'),
    pageUrl: `https://arxiv.org/abs/${arxivId}`, oaUrl: arxivPdf(entry, arxivId), isOa: true,
    lang: attr(entry, 'xml:lang'), authors: children(entry, 'author').map(author => ({ name: text(author, 'name') }))
  });
}

/** 读取 Atom 总数和条目，错误正文单独报告。 */
function arxivFeed(raw) {
  if (/^\s*(?:rate[\s-]*(?:limit|exceeded)|too many requests|429\b)/i.test(raw)) throw upstreamError('arXiv', raw);
  const root = parseXml(raw, 'arXiv');
  if (root.name !== 'feed' || (root.uri && root.uri !== atomNamespace)) throw upstreamError('arXiv', text(root) || '缺少 Atom feed');
  const entries = children(root, 'entry', root.uri);
  const results = entries.map(arxivRow).filter(Boolean);
  return { count: upstreamCount(text(root, 'totalResults')), results };
}

/** 读取 PubMed 发表日期，包括旧式刊期。 */
function medDate(node) {
  const year = isoPrefix(text(node, 'Year') || text(node, 'MedlineDate'));
  if (!year) return '';
  const raw = text(node, 'Month');
  const month = Number(raw) || months.indexOf(raw.slice(0, 3).toLowerCase()) + 1;
  if (month < 1 || month > 12) return year;
  const day = Number(text(node, 'Day'));
  return year + '-' + String(month).padStart(2, '0') + (day >= 1 && day <= 31 ? '-' + String(day).padStart(2, '0') : '');
}

/** 核对闭区间内的发表或首次公开年份。 */
function inYears(year, req) {
  return (!req.yearFrom || year >= req.yearFrom) && (!req.yearTo || (year && year <= req.yearTo));
}

/** 从有序发表日期中选取检索区间内的日期。 */
function articleDate(article, journal, req) {
  const dates = [...children(article, 'ArticleDate'), child(journal, 'JournalIssue', 'PubDate'), child(article, 'Book', 'PubDate')]
    .map(medDate).filter(Boolean);
  return dates.find(date => inYears(Number(date.slice(0, 4)), req)) || dates[0] || '';
}

/** 从分段 AbstractText 提取原文及栏目标题。 */
function medAbstract(article) {
  return children(child(article, 'Abstract'), 'AbstractText').map(section => {
    const body = text(section);
    const label = compact(attr(section, 'Label'));
    return body && label ? `${label}: ${body}` : body;
  }).filter(Boolean).join('\n');
}

/** 提取个人或团体署名、可选 ORCID。 */
function medAuthor(author) {
  const name = text(author, 'CollectiveName') || [text(author, 'ForeName') || text(author, 'Initials'), text(author, 'LastName')].filter(Boolean).join(' ');
  const orcid = text(children(author, 'Identifier').find(id => attr(id, 'Source').toLowerCase() === 'orcid')).replace(/^https?:\/\/orcid\.org\//i, '');
  return orcid ? { name, orcid } : { name };
}

/** 区分 PubMed 收录的期刊论文、预印本与书目。 */
function medType(article, book) {
  if (book) return text(article, 'ArticleTitle') ? 'book-chapter' : 'book';
  const types = children(child(article, 'PublicationTypeList'), 'PublicationType').map(type => text(type).toLowerCase());
  if (types.includes('preprint')) return 'preprint';
  return types.includes('dataset') ? 'dataset' : 'article';
}

/** 解析 PubMed 本文标识，排除参考文献的 DOI。 */
function pubmedRow(record, req) {
  const book = record.name === 'PubmedBookArticle';
  const citation = child(record, book ? 'BookDocument' : 'MedlineCitation');
  const article = book ? citation : child(citation, 'Article');
  const pmid = normalizePmid(text(citation, 'PMID'));
  const title = text(article, 'ArticleTitle') || text(article, 'Book', 'BookTitle') || text(article, 'VernacularTitle');
  if (!pmid || !title) return null;
  const ids = child(record, book ? 'PubmedBookData' : 'PubmedData', 'ArticleIdList') || child(citation, 'ArticleIdList');
  const doiId = children(ids, 'ArticleId').find(id => attr(id, 'IdType') === 'doi');
  const location = children(article, 'ELocationID').find(id => attr(id, 'EIdType') === 'doi' && attr(id, 'ValidYN') !== 'N');
  const journal = child(article, 'Journal');
  return workRow({
    pmid, title, doi: text(doiId) || text(location), type: medType(article, book), pubdate: articleDate(article, journal, req),
    sourceName: text(journal, 'Title') || text(journal, 'ISOAbbreviation') || text(article, 'Book', 'BookTitle'),
    abstract: medAbstract(article), lang: text(article, 'Language'), pageUrl: `https://pubmed.ncbi.nlm.nih.gov/${pmid}/`,
    authors: children(child(article, 'AuthorList') || child(article, 'Book', 'AuthorList'), 'Author').map(medAuthor)
  });
}

/** 解析 EFetch 文献集，按 ESearch 的相关度排序。 */
function pubmedFeed(raw, ids, req) {
  const root = parseXml(raw, 'PubMed');
  if (root.name !== 'PubmedArticleSet' || child(root, 'ERROR')) throw upstreamError('PubMed', text(child(root, 'ERROR') || root) || '缺少 PubmedArticleSet');
  const rows = [...children(root, 'PubmedArticle'), ...children(root, 'PubmedBookArticle')].map(record => pubmedRow(record, req)).filter(Boolean);
  const byId = new Map(rows.map(row => [row.pmid, row]));
  return ids.map(id => byId.get(id)).filter(Boolean);
}

/** 从出版商链接识别预印本发布平台。 */
function preprintPlatform(links, item) {
  const hosts = links.map(link => new URL(link.url).hostname);
  for (const [domain, platform] of [['biorxiv.org', 'bioRxiv'], ['medrxiv.org', 'medRxiv'], ['researchsquare.com', 'Research Square']]) {
    if (hosts.some(host => host === domain || host.endsWith('.' + domain))) return platform;
  }
  return compact(item.bookOrReportDetails?.publisher || item.journalInfo?.journal?.title || item.publisher);
}

/** 只接受来源标注可公开阅读的 PDF。 */
function openPdf(link, item) {
  const availability = compact(link.availabilityCode || link.availability).toLowerCase();
  return link.style === 'pdf' && (availability ? ['oa', 'f', 'open access', 'free'].includes(availability) : item.isOpenAccess === 'Y');
}

/** 将 PPR 核心记录映射为预印本调研行。 */
function preprintRow(item) {
  const pprId = normalizePprId(item?.id);
  const title = htmlText(item?.title);
  if (!pprId || !title || (item.source && item.source !== 'PPR')) return null;
  const links = (item.fullTextUrlList?.fullTextUrl || []).filter(Boolean)
    .map(link => ({ ...link, style: compact(link.documentStyle).toLowerCase(), url: publicLink(link.url) })).filter(link => link.url);
  const authors = (item.authorList?.author || []).filter(Boolean).map(author => ({
    name: compact(author.fullName || author.collectiveName || [author.firstName, author.lastName].filter(Boolean).join(' '))
  }));
  if (!authors.length && item.authorString) authors.push(...item.authorString.split(',').map(name => ({ name: compact(name) })));
  return workRow({
    pprId, title, doi: item.doi, type: 'preprint', sourceName: preprintPlatform(links, item), authors,
    pubdate: isoPrefix(item.firstPublicationDate) || isoPrefix(item.electronicPublicationDate) || isoPrefix(item.pubYear),
    abstract: htmlText(item.abstractText), lang: compact(item.language), citedBy: Number(item.citedByCount) || 0,
    pageUrl: links.find(link => link.style === 'html')?.url || `https://europepmc.org/article/PPR/${pprId}`,
    isOa: item.isOpenAccess === 'Y', oaUrl: links.find(link => openPdf(link, item))?.url || ''
  });
}

module.exports = { arxivFeed, pubmedFeed, preprintRow, inYears, upstreamCount, upstreamError };

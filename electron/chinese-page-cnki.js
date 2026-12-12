/* """读取知网主题检索的公开结果表、详情列表和单篇题录，沿站内分页并识别验证窗口。""" */
/* global document, location */
'use strict';

/** 构建知网总库的主题检索地址。 */
function startUrl(query) {
  return 'https://kns.cnki.net/kns8s/search?classid=WD0FTY92&korder=SU&language=CHS&uniplatform=NZKPT&kw=' +
    encodeURIComponent(String(query || '').trim().replace(/\s+/g, ' '));
}

/** 读取节点的公开文本并合并空白。 */
function text(node) {
  return (node?.textContent || '').replace(/\s+/g, ' ').trim();
}

/** 判断节点及其祖先是否可见。 */
function visible(node) {
  if (!node || node.closest('[hidden],[aria-hidden="true"]')) return false;
  return node.checkVisibility({ opacityProperty: true, visibilityProperty: true });
}

/** 找到页面中可见的验证或登录遮罩。 */
function blocked() {
  const widgets = '#tCaptchaDyMainWrap,#tcaptcha_transform_dy,iframe[title*="验证码"],iframe[title*="安全验证"]';
  if (location.origin !== 'https://kns.cnki.net') return false;
  if ([...document.querySelectorAll(widgets)].some(visible)) return true;
  if (/\/verify(?:\/|$)/i.test(location.pathname) && document.body) return true;
  const dialogs = '[role="dialog"],dialog[open],.login-dialog,.login-modal,.layui-layer-page';
  return [...document.querySelectorAll(dialogs)].some(node => visible(node) &&
    /登录|安全验证|人机验证|验证码|完成验证/.test(node.innerText));
}

/** 核对当前页面的站点、检索词和主题字段。 */
function searchPage(query) {
  const url = new URL(location.href);
  const term = (url.searchParams.get('kw') || '').trim().replace(/\s+/g, ' ');
  return url.origin === 'https://kns.cnki.net' && /^\/kns8s\/search\/?$/i.test(url.pathname) &&
    url.searchParams.get('korder') === 'SU' && !!term && (!query || term === query.trim().replace(/\s+/g, ' '));
}

/** 归一知网分库、题录编号及固定链接。 */
function record(code, filename) {
  const db = String(code || '').toUpperCase().match(/^([A-Z]{4})(?:\d+|LAST\d+|TOTAL|AUTO)?$/)?.[1];
  if (!/^(?:CJF[QDNT]|CMFD|CDFD|CDMD|CAPJ|CCJD|CPFD|IPFD|CIPD|CCND|CJTL|ZHYX|SCPD|SCSF|SNAD)$/.test(db)) return null;
  const library = db === 'CJFD' ? 'CJFQ' : db;
  const raw = String(filename || '').toUpperCase();
  const suffix = /^(?:CMFD|CDFD|CDMD)$/.test(db) && raw.endsWith('.NH');
  const name = suffix ? raw.slice(0, -3) : raw;
  if (!/^[A-Z0-9][A-Z0-9_-]{0,127}$/.test(name)) return null;
  return { id: library + '.' + name, code: library,
    url: `https://kns.cnki.net/kcms/detail/detail.aspx?dbcode=${library}&filename=${name}${suffix ? '.nh' : ''}` };
}

/** 只解析知网正式单篇链接及其唯一参数。 */
function recordLink(href) {
  if (!href) return null;
  let url;
  try { url = new URL(href, location.href); } catch { return null; }
  if (url.origin !== 'https://kns.cnki.net' || url.username || url.password ||
    !/^\/kcms2?\/(?:article\/abstract|detail\/detail\.aspx)\/?$/i.test(url.pathname)) return null;
  const params = new URLSearchParams([...url.searchParams].map(([key, value]) => [key.toLowerCase(), value]));
  if (['dbcode', 'dbname', 'filename', 'v'].some(key => params.getAll(key).length > 1)) return null;
  const stamp = record(params.get('dbcode') || params.get('dbname'), params.get('filename'));
  return stamp || (/\/article\/abstract\/?$/i.test(url.pathname) && params.get('v') ? { id: '', code: '', url: url.href } : null);
}

/** 按数据库和题录标签识别文献类型。 */
function paperType(label, code) {
  if (code === 'CMFD' || /硕士/.test(label)) return 'master-thesis';
  if (code === 'CDFD' || /博士/.test(label)) return 'doctoral-thesis';
  if (code === 'CDMD' || /学位/.test(label)) return 'dissertation';
  if (/期刊/.test(label) || /^(?:CJF[QNT]|CAPJ)$/.test(code)) return 'journal-article';
  if (/会议/.test(label) || /^(?:CPFD|IPFD|CIPD)$/.test(code)) return 'proceedings-article';
  if (/报纸/.test(label) || code === 'CCND') return 'newspaper-article';
  return '';
}

/** 提取作者链接，忽略机构及展开控件。 */
function authors(row) {
  const links = row.querySelectorAll('.author a.KnowledgeNetLink,.author a[href*="/author/"],.authorinfo a[href*="/author/"]');
  const plain = (row.querySelector('.author')?.innerText || '').split(/显示全部作者|更多作者/)[0];
  const names = links.length ? [...links].map(text) : plain.split(/[;；、\n]/);
  return [...new Set(names.map(name => name.trim()).filter(name => name && !/^(?:等|…+|\.+)$/.test(name)))].map(name => ({ name }));
}

/** 从发表日期字段读取已给出的年月日。 */
function pubDate(value) {
  const parts = /^(\d{4})(?:[-/年](\d{1,2})(?:[-/月](\d{1,2}))?)?(?=\D|$)/.exec(value);
  return parts ? parts.slice(1).filter(Boolean).map(part => part.padStart(2, '0')).join('-') : '';
}

/** 提取表格或详情列表中的一篇题录。 */
function resultRow(row) {
  const anchor = row.querySelector('.name a[href],h6 a.fz14');
  const title = text(anchor);
  const linked = recordLink(anchor?.getAttribute('href'));
  const tag = row.querySelector('[data-filename]');
  const stamped = record(tag?.getAttribute('data-dbcode') || tag?.getAttribute('data-dbname'), tag?.getAttribute('data-filename'));
  const item = stamped || linked;
  if (!title || !item || (stamped && linked?.id && stamped.id !== linked.id)) return null;
  const pubdate = pubDate(text(row.querySelector('.date')));
  const keywords = [...row.querySelectorAll('.keywords a')].map(node => text(node).replace(/[;；]$/, '')).filter(Boolean);
  return { title, pageUrl: item.url, cnkiId: item.id, authors: authors(row), pubdate, year: Number(pubdate.slice(0, 4)) || null,
    ...(stamped && linked && !linked.id ? { detailUrl: linked.url } : {}),
    sourceName: text(row.querySelector('.source,.baseinfo a[href*="knavi/detail"]')),
    type: paperType(text(row.querySelector('.data,.baseinfo > span:first-child')), item.code),
    abstract: '', snippet: text(row.querySelector('.abstract')).replace(/^摘要\s*[:：]\s*/, ''), keywords };
}

/** 取得可操作的常规下一页链接。 */
function nextButton() {
  const button = document.querySelector('#PageNext');
  return visible(button) && !button.matches('[disabled],[aria-disabled="true"],.disabled,.disable') ? button : null;
}

/** 读取已完成的命中统计或可见空提示。 */
function listStatus() {
  const total = [...document.querySelectorAll('.pagerTitleCell')].filter(visible).map(text).join(' ');
  const match = /共找到\s*([\d,，]+)\s*条结果/.exec(total);
  const count = match ? Number(match[1].replace(/[,，]/g, '')) : null;
  const notice = [...document.querySelectorAll('#briefBox .no-content,#ModuleSearchResult .no-content')].find(visible);
  return { count, message: text(notice) };
}

/** 只从真实主题检索页报告结果和零命中。 */
function inspect({ query } = {}) {
  if (blocked()) return { state: 'verify', message: '请在知网页面完成验证或登录' };
  if (!searchPage(query)) return { state: 'error', message: '知网未停留在本次主题检索结果页' };
  const { count, message } = listStatus();
  const nodes = [...document.querySelectorAll('table.result-table-list tr,dl.result-detail-list > dd')].filter(visible);
  const rows = nodes.map(resultRow).filter(Boolean);
  if (rows.length) return { state: 'results', count, rows, pageKey: rows.map(row => row.cnkiId || row.title).join('|'), hasNext: !!nextButton() };
  if (message && !/暂无数据|未(?:检索|查找|找到).*结果/.test(message)) return { state: 'error', message };
  if (count === 0 || (count === null && message)) return { state: 'empty', count: 0, rows: [], message };
  return { state: 'loading' };
}

/** 点击当前主题检索结果的下一页。 */
function next({ query } = {}) {
  const button = searchPage(query) && !blocked() && nextButton();
  if (!button) return false;
  button.click();
  return true;
}

/** 提取本文的完整摘要和标注的 DOI。 */
function detailFields() {
  const meta = name => document.querySelector(`meta[name="${name}" i]`)?.content?.trim() || '';
  const full = document.querySelector('#abstract_text')?.value?.trim();
  const summary = full || text(document.querySelector('#ChDivSummary,.abstract-text')) || meta('citation_abstract');
  const labels = [...document.querySelectorAll('span.rowtit')].filter(node => !node.closest('#reference,.reference,.references,.ref-list'));
  const label = labels.find(node => /^DOI\s*[:：]?$/i.test(text(node)));
  const value = meta('citation_doi') || text(label?.nextElementSibling);
  const doi = /^(?:https?:\/\/(?:dx\.)?doi\.org\/|doi\s*[:：]\s*)?(10\.\d{4,9}\/[^\s<>"?#]+)$/i.exec(value)?.[1];
  const yearLabel = labels.find(node => /^(?:发表时间|学位授予年(?:度)?|出版年)\s*[:：]?$/.test(text(node)));
  const issue = text(document.querySelector('.top-tip')).match(/(?:^|[\s.。])((?:18|19|20)\d{2})\s*[,，(（]/)?.[1];
  const pubdate = pubDate(meta('citation_publication_date') || meta('citation_date') || text(yearLabel?.nextElementSibling) || issue || '');
  const patch = {};
  if (summary && !/(?:\.{3}|…+)\s*$/.test(summary)) patch.abstract = summary;
  if (doi) patch.doi = doi.replace(/[.,;，。；]+$/, '').toLowerCase();
  if (pubdate) Object.assign(patch, { pubdate, year: Number(pubdate.slice(0, 4)) });
  return patch;
}

/** 验明单篇身份后读取本文详情。 */
function detail(params = {}) {
  if (blocked()) return { state: 'verify' };
  const link = recordLink(location.href);
  if (!link) return {};
  const field = id => document.querySelector(id)?.value;
  const code = field('#paramdbcode') || field('#paramdbname');
  const filename = field('#paramfilename') || field('#param-filename');
  const stamp = record(code, filename);
  const row = params.row || params;
  const fromList = !stamp && !link.id && row.cnkiId && params.detailUrl === location.href;
  const item = fromList ? recordLink(row.pageUrl) : stamp || link;
  if (!item?.id || (link.id && stamp && link.id !== stamp.id) || (row.cnkiId && row.cnkiId !== item.id)) return {};
  if (fromList && filename && record(code || item.code, filename)?.id !== item.id) return {};
  const titles = [text(document.querySelector('.wx-tit h1')), document.querySelector('meta[name="citation_title" i]')?.content,
    document.title?.match(/^(.+?)\s*-\s*中国知网$/)?.[1]].filter(Boolean);
  if (!titles.length) return {};
  const expected = row.title?.replace(/\s/g, '');
  if ((fromList || !row.cnkiId) && !titles.some(title => title.replace(/\s/g, '') === expected)) return {};
  const patch = detailFields();
  const type = paperType('', item.code);
  if (type && type !== row.type) patch.type = type;
  return { ...patch, cnkiId: item.id, pageUrl: item.url };
}

module.exports = { startUrl, hosts: ['kns.cnki.net'],
  helpers: [text, visible, blocked, searchPage, record, recordLink, paperType, authors, pubDate, resultRow, nextButton, listStatus, detailFields],
  inspect, next, detail };

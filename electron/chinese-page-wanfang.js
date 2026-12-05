/* """读取万方关键词检索的公开题录、分页和单篇详情，从独立字段提取作者、刊期与学位。""" */
/* global document, location, MutationObserver */
'use strict';

/** 构造万方结果中检索生成的年份表达式。 */
function keywordQuery(query, { yearFrom, yearTo } = {}) {
  const term = String(query || '').trim().replace(/\s+/g, ' ');
  const plain = /^[\p{L}\p{N} ]+$/u.test(term) && !/\b(?:AND|OR|NOT)\b/i.test(term);
  const bounded = [yearFrom, yearTo].every(year => Number.isInteger(year) && year > 1000 && year <= 9999);
  return plain && bounded && yearFrom <= yearTo ? `(${term}) Date:${yearFrom}-${yearTo}` : term;
}

/** 构建关键词及站内资源类型筛选地址。 */
function startUrl(query, params = {}) {
  const url = new URL('https://s.wanfangdata.com.cn/paper');
  url.searchParams.set('q', keywordQuery(query, params));
  const choice = { journal: ['期刊论文', 'Periodical'], master: ['学位论文', 'Thesis'], doctoral: ['学位论文', 'Thesis'] }[params.documentType];
  if (choice) url.searchParams.set('facet', JSON.stringify([{ Type: { label: [choice[0]], title: '资源类型', value: [choice[1]] } }]));
  return url.href.replace(/\+/g, '%20');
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

/** 识别可见的登录或验证窗口。 */
function blocked() {
  const widgets = '#tCaptchaDyMainWrap,.geetest_panel,iframe[title*="验证码"],iframe[title*="安全验证"]';
  if (!['https://s.wanfangdata.com.cn', 'https://d.wanfangdata.com.cn'].includes(location.origin)) return false;
  if ([...document.querySelectorAll(widgets)].some(visible)) return true;
  const dialogs = '[role="dialog"],dialog[open],.ivu-modal-wrap,.login-dialog,.login-modal';
  return [...document.querySelectorAll(dialogs)].some(node => visible(node) &&
    /登录|安全验证|人机验证|验证码|完成验证/.test(node.innerText));
}

/** 核对万方列表地址和本次检索词。 */
function searchPage(params) {
  const url = new URL(location.href);
  const term = (url.searchParams.get('q') || '').trim().replace(/\s+/g, ' ');
  return url.origin === 'https://s.wanfangdata.com.cn' && /^\/paper\/?$/.test(url.pathname) && !!term &&
    (!params.query || term === keywordQuery(params.query, params));
}

/** 从万方公开资源类别及编号构建固定地址。 */
function record(nativeId) {
  const match = /^(periodical|thesis|conference|patent|standard|nstr|cstad|claw|nstlqk|nstlhy)_([A-Z0-9][A-Z0-9._~-]{0,255})$/i.exec(nativeId);
  if (!match) return null;
  const kind = match[1].toLowerCase();
  return { id: `${kind}_${match[2]}`, kind, url: `https://d.wanfangdata.com.cn/${kind}/${match[2]}` };
}

/** 将题录上的资源和学位标签映射为文献类型。 */
function paperType(kind, label) {
  if (kind === 'thesis') {
    if (/硕士/.test(label)) return 'master-thesis';
    if (/博士/.test(label)) return 'doctoral-thesis';
    return 'dissertation';
  }
  return { periodical: 'journal-article', nstlqk: 'journal-article', conference: 'proceedings-article',
    nstlhy: 'proceedings-article', patent: 'patent', standard: 'standard', nstr: 'report' }[kind] || '';
}

/** 仅读取作者区内独立的出版年或刊期。 */
function publication(area) {
  const names = [...(area?.querySelectorAll('.authors') || [])].map(text).filter(Boolean);
  const org = area?.querySelector('.org');
  const parts = [...(org?.children || [])].map(text);
  const yearField = [...parts, ...names].find(part => /^(?:18|19|20)\d{2}(?:年|[-/]|$)/.test(part));
  const pubdate = yearField?.slice(0, 4) || '';
  const journal = text(area?.querySelector('.periodical-title')).replace(/^《(.*)》$/, '$1');
  const sourceName = journal || parts.find(part => part && part !== yearField) || '';
  const authors = [...new Set(names.filter(part => part !== yearField && !/^(?:等|…+|\.+)$/.test(part)))].map(name => ({ name }));
  return { sourceName, pubdate, year: Number(pubdate) || null, authors };
}

/** 读取结果卡片，不把列表预览充作摘要。 */
function resultRow(card) {
  const title = text(card.querySelector('.title-area .title'));
  const item = record(text(card.querySelector('.title-id-hidden')));
  if (!title || !item) return null;
  const area = card.querySelector('.author-area');
  const keywords = [...card.querySelectorAll('.keywords-area .keywords-list')].map(text).filter(Boolean);
  return { title, wanfangId: item.id, pageUrl: item.url, ...publication(area), type: paperType(item.kind, text(area?.querySelector('.essay-type'))),
    abstract: '', snippet: text(card.querySelector('.abstract-area')).replace(/^摘要\s*[:：]\s*/, ''), keywords };
}

/** 只返回尚可操作的结果页下一页按钮。 */
function nextButton() {
  const node = document.querySelector('.bottom-pagination .next');
  return visible(node) && !node.closest('[disabled],[aria-disabled="true"],.disabled,.disable') ? node : null;
}

/** 读取命中总数，不使用初始化的分页数。 */
function resultCount() {
  const total = [...document.querySelectorAll('.total-number')].find(visible);
  const match = /找到\s*([\d,，]+)\s*条文献/.exec(text(total));
  return match ? Number(match[1].replace(/[,，]/g, '')) : null;
}

/** 区分加载中的空壳、真实零命中和结果。 */
function inspect(params = {}) {
  if (blocked()) return { state: 'verify', message: '请在万方页面完成验证或登录' };
  if (!searchPage(params)) return { state: 'error', message: '万方未停留在本次关键词检索结果页' };
  const cards = [...document.querySelectorAll('.normal-list')].filter(visible);
  const rows = cards.map(resultRow).filter(Boolean);
  if (rows.length) return { state: 'results', rows, count: resultCount(), pageKey: rows.map(row => row.wanfangId).join('|'), hasNext: !!nextButton() };
  const notice = [...document.querySelectorAll('.no-result,.ivu-message-error')].filter(visible).map(text).join(' ');
  if (/没有检索到数据|未(?:检索到|找到).{0,12}(?:文献|结果)|暂无检索结果/.test(notice)) return { state: 'empty', count: 0, rows: [] };
  if (notice) return { state: 'error', message: notice.slice(0, 200) };
  return { state: 'loading' };
}

/** 点击当前关键词检索结果的下一页。 */
function next(params = {}) {
  const button = searchPage(params) && !blocked() && nextButton();
  if (!button) return false;
  button.click();
  return true;
}

/** 核对实际详情地址与列表中声明的身份。 */
function detailRecord(row) {
  const url = new URL(location.href);
  const path = /^\/([a-z]+)\/([^/]+)\/?$/i.exec(url.pathname);
  if (url.origin !== 'https://d.wanfangdata.com.cn' || !path || url.username || url.password) return null;
  const item = record(path[1] + '_' + path[2]);
  if (!item || (row.wanfangId && row.wanfangId !== item.id)) return null;
  return item;
}

/** 展开摘要本栏，等待正文更新或超时。 */
async function fullSummary(area) {
  const button = area?.querySelector('.abstractIcon[title="查看全部"]');
  if (visible(button)) await new Promise(resolve => {
    const observer = new MutationObserver(() => {
      if (!visible(area.querySelector('.abstractIcon[title="查看全部"]'))) finish();
    });
    const timer = setTimeout(finish, 800);
    /** 停止观察本次摘要展开。 */
    function finish() { observer.disconnect(); clearTimeout(timer); resolve(); }
    observer.observe(area, { childList: true, characterData: true, attributes: true, subtree: true });
    button.click();
  });
  const summary = text(area?.querySelector('.item + *'));
  return /(?:\.{3}|…+)\s*$/.test(summary) ? '' : summary;
}

/** 区分正式发表日期、期刊年卷期和学位年度。 */
function detailDate(root, kind) {
  const label = [...root.querySelectorAll('.publish .item')].find(node => /^(?:文献发表日期|发表日期|出版日期)\s*[:：]?$/.test(text(node)));
  const metaDate = document.querySelector('meta[name="citation_publication_date" i],meta[name="citation_date" i]')?.content;
  const date = /^(\d{4})(?:[-/](\d{1,2})(?:[-/](\d{1,2}))?)?(?=\D|$)/.exec(text(label?.nextElementSibling) || metaDate || '');
  if (date) return date.slice(1).filter(Boolean).map(part => part.padStart(2, '0')).join('-');
  const field = kind === 'thesis' ? root.querySelector('.thesisYear') : root.querySelector('.publishData > .item + *');
  return text(field).match(/(?:^|\D)((?:18|19|20)\d{2})(?=\D|$)/)?.[1] || '';
}

/** 从公开的单篇著录区提取完整摘要、学位和 DOI。 */
async function detail(params = {}) {
  if (blocked()) return { state: 'verify' };
  const row = params.row || params;
  const item = detailRecord(row);
  if (!item) return {};
  const root = document.querySelector('.detailWBG');
  if (!root?.querySelector('.detailTitle,.detailTitelInner')) return {};
  const summary = await fullSummary(root.querySelector('.summary'));
  if (blocked()) return { state: 'verify' };
  if (!detailRecord(row)) return {};
  const value = text(root.querySelector('.doiStyle')) || document.querySelector('meta[name="citation_doi" i]')?.content || '';
  const doi = /^(?:DOI\s*[:：]\s*|https?:\/\/(?:dx\.)?doi\.org\/)?(10\.\d{4,9}\/[^\s<>"?#]+)$/i.exec(value);
  const patch = {};
  if (summary) patch.abstract = summary;
  if (doi) patch.doi = doi[1].replace(/[.,;，。；]+$/, '').toLowerCase();
  const degree = text(root.querySelector('.degree .itemUrl'));
  if (degree) patch.type = paperType(item.kind, degree);
  const pubdate = detailDate(root, item.kind);
  if (pubdate) Object.assign(patch, { pubdate, year: Number(pubdate.slice(0, 4)) });
  return patch;
}

module.exports = { startUrl, hosts: ['s.wanfangdata.com.cn', 'd.wanfangdata.com.cn'],
  helpers: [keywordQuery, text, visible, blocked, searchPage, record, paperType, publication, resultRow, nextButton, resultCount, detailRecord, fullSummary, detailDate],
  inspect, next, detail };

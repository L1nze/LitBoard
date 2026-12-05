/* """提交维普期刊官网检索表单，按正式结果编号合并列表视图并读取单篇详情。""" */
/* global document, location, Event */
'use strict';

/** 从官网公开检索表单开始。 */
function startUrl(query) { return 'https://qikan.cqvip.com/'; }

/** 提取元素的紧凑纯文本。 */
function vipText(node) { return (node?.textContent || '').replace(/\s+/g, ' ').trim(); }

/** 排除隐藏控件与未显示的验证层。 */
function vipVisible(node) { return !!node?.checkVisibility({ opacityProperty: true, visibilityProperty: true }); }

/** 识别真实显示的人工验证或登录提示。 */
function vipGate() {
  const captcha = [...document.querySelectorAll('input[placeholder*="验证码"]')].find(vipVisible);
  if (captcha) return { state: 'verify', message: '维普要求完成人工验证' };
  const panels = [...document.querySelectorAll('[role="dialog"], .layui-layer')].filter(vipVisible);
  const text = panels.map(vipText).join(' ');
  const challengePage = /^(?:访问验证|安全验证|人机验证)(?:\s*[-|_]|$)/.test(document.title || '') &&
    /(?:请输入|请完成|请拖动|点击.{0,8}验证)/.test(document.body?.innerText || '');
  if (challengePage || /访问验证|安全验证|人机验证|请输入验证码|访问异常.{0,20}验证/.test(text)) return { state: 'verify', message: '维普要求完成人工验证' };
  const signIn = /\/(?:login|signin)(?:\/|$)/i.test(location.pathname) && [...document.querySelectorAll('input[type="password"]')].some(vipVisible);
  if (signIn || /请先登录|登录后(?:继续|检索|访问)|账号登录|密码登录/.test(text)) return { state: 'verify', message: '维普要求先登录' };
  return null;
}

/** 取得站点当前可见的检索输入框。 */
function vipInput() { return [...document.querySelectorAll('input[placeholder="请输入检索词"]')].find(vipVisible); }

/** 找到与该输入框最近的正式检索按钮。 */
function vipButton(input) {
  for (let scope = input.parentElement; scope && scope !== document.body; scope = scope.parentElement) {
    const choices = scope.querySelectorAll('button, a, input[type="button"], input[type="submit"], [role="button"]');
    const button = [...choices].find(node => vipVisible(node) && /^(?:检索|搜索)$/.test((vipText(node) || node.value || '').replace(/[\s\uE000-\uF8FF]/g, '')));
    if (button) return button;
  }
  return null;
}

/** 使用官网表单提交当前查询一次。 */
function submit({ query }) {
  const input = vipInput();
  if (!query || !input || !/^\/(?:index\/?|index\.html)?$/i.test(location.pathname) || vipGate()) return false;
  const button = vipButton(input);
  if (input.dataset.litboardSubmitted === query || button?.disabled || (!button && !input.form)) return false;
  input.value = query;
  input.dispatchEvent(new Event('input', { bubbles: true }));
  input.dispatchEvent(new Event('change', { bubbles: true }));
  input.dataset.litboardSubmitted = query;
  if (button) button.click();
  else input.form.requestSubmit();
  return true;
}

/** 仅从本站正式详情地址读取原生编号。 */
function vipIdentity(raw) {
  if (!raw) return null;
  let url;
  try { url = new URL(raw, 'https://qikan.cqvip.com/'); } catch { return null; }
  if (url.origin !== 'https://qikan.cqvip.com' || url.username || url.password || !/^\/Qikan\/Article\/Detail\/?$/i.test(url.pathname)) return null;
  const id = url.searchParams.get('id');
  if (!id || !/^(?=[A-Za-z\d]*\d)[A-Za-z\d]{1,128}$/.test(id)) return null;
  return { cqvipId: id, pageUrl: 'https://qikan.cqvip.com/Qikan/Article/Detail?id=' + id };
}

/** 读取已应用的站点检索条件或回显。 */
function vipQueryMatches(query) {
  const norm = value => String(value || '').normalize('NFKC').replace(/\s+/g, ' ').trim().toLowerCase();
  const target = norm(query);
  if (!target) return false;
  const input = vipInput();
  return norm(input?.value) === target;
}

/** 提取标注明确的字段及对应元素。 */
function vipField(root, label) {
  for (const node of root.querySelectorAll('dt, dd, strong, b, label, span')) {
    const text = vipText(node);
    if (!label.test(text)) continue;
    const value = text.replace(label, '').trim();
    if (value) return { node, value };
    const sibling = node.nextElementSibling;
    const parent = node.parentElement;
    if (sibling && (node.tagName === 'DT' || sibling.tagName === 'DD')) return { node: sibling, value: vipText(sibling) };
    if (parent && parent !== root) return { node: parent, value: vipText(parent).replace(label, '').trim() };
  }
  return { node: null, value: '' };
}

/** 读取预览中的正文和高亮，跳过控件及隐藏分支。 */
function vipPreviewText(node) {
  if (node.nodeType === 3) return node.textContent;
  if (node.nodeType !== 1 || node.matches('a, button, [role="button"], [hidden], [aria-hidden="true"]')) return '';
  const style = document.defaultView.getComputedStyle(node);
  if (style.display === 'none' || style.visibility === 'hidden' || style.opacity === '0') return '';
  return [...node.childNodes].map(vipPreviewText).join('');
}

/** 按当前列表布局选取一段官网预览。 */
function vipSnippet(row) {
  const block = row.querySelector('.abstract');
  if (!block || (vipVisible(row) && !vipVisible(block))) return '';
  const versions = block.querySelectorAll(':scope > span');
  for (const version of versions.length ? versions : [block]) {
    const text = vipPreviewText(version).replace(/\s+/g, ' ').trim().replace(/^摘\s*要\s*[:：]\s*/, '');
    if (text) return text;
  }
  return '';
}

/** 读取条目自身的姓名、期刊、年份与摘要片段。 */
function vipMetadata(row) {
  const author = row.querySelector('.author');
  const names = [...(author?.querySelectorAll('a') || [])].map(vipText).filter(name => name && !/^(作者|等|更多|[….]+)$/.test(name));
  const authorText = vipText(author).replace(/^作者\s*[:：]?\s*/, '').replace(/\s*(?:等|et al\.)\s*$/i, '');
  const source = vipText(row.querySelector('.from'));
  const journal = source.match(/《([^》]+)》/)?.[1] || source;
  const date = vipText(row.querySelector('.vol')).match(/(?:^|[^\d])((?:18|19|20)\d{2})(?=\s*年|\b)/)?.[1] || '';
  return { authors: [...new Set(names.length ? names : authorText.split(/[、,，;；]/).map(name => name.trim()).filter(Boolean))].map(name => ({ name })),
    sourceName: journal, pubdate: date, year: Number(date) || null, snippet: vipSnippet(row) };
}

/** 合并同一文献在不同列表视图中的字段。 */
function vipRows(list) {
  const records = new Map();
  const visibleIds = new Set();
  for (const item of list.querySelectorAll('.simple-list > dl, .full-list > dl, .table-list tr')) {
    const links = item.querySelectorAll(item.tagName === 'DL' ? ':scope > dt a[href]' : 'td a[href]');
    const link = [...links].find(node => vipText(node) && vipIdentity(node.href));
    if (!link) continue;
    const id = vipIdentity(link.href);
    const visible = vipVisible(link);
    if (visible) visibleIds.add(id.cqvipId);
    const fields = vipMetadata(item);
    const row = records.get(id.cqvipId) || { ...id, title: vipText(link), type: 'journal-article', abstract: '', ...fields };
    if (fields.snippet && (visible || !row.snippet)) row.snippet = fields.snippet;
    if (fields.authors.length > row.authors.length) row.authors = fields.authors;
    if (!row.sourceName) row.sourceName = fields.sourceName;
    if (!row.year && fields.year) { row.year = fields.year; row.pubdate = fields.pubdate; }
    records.set(id.cqvipId, row);
  }
  return [...visibleIds].map(id => records.get(id));
}

/** 获取结果总数以及可用的下一页按钮。 */
function vipPageInfo() {
  const main = document.querySelector('.search-main') || document.body;
  const marker = (main.innerText || '').match(/共找到\s*([\d,，]+)\s*篇文章/);
  const count = marker ? Number(marker[1].replace(/[,，]/g, '')) : null;
  const next = [...document.querySelectorAll('.page a.layui-laypage-next')].find(vipVisible);
  const button = next && !next.classList.contains('layui-disabled') && next.getAttribute('aria-disabled') !== 'true' ? next : null;
  return { count, button };
}

/** 判定真实查询的结果、空态与人工验证。 */
function inspect({ query }) {
  const gate = vipGate();
  if (gate) return gate;
  if (!/^\/Qikan\/Search\/Index\/?$/i.test(location.pathname)) {
    const input = vipInput();
    const home = /^\/(?:index\/?|index\.html)?$/i.test(location.pathname);
    return { state: home && input && input.dataset.litboardSubmitted !== query ? 'form' : 'loading' };
  }
  const list = document.querySelector('.search-main .search-result-list');
  if (!vipQueryMatches(query) || !list) return { state: 'loading' };
  const { count, button } = vipPageInfo();
  const rows = vipRows(list);
  if (rows.length) return { state: 'results', rows, count, hasNext: !!button, pageKey: rows.map(row => row.cqvipId).join('|') };
  const text = (list.innerText || '').trim();
  if (count === 0 || /^(?:抱歉[，,！!]?\s*)?(?:没有找到|未(?:检索|搜索)到|暂无)(?:任何)?(?:相关)?(?:文献|文章|结果)/.test(text)) {
    return { state: 'empty', count: 0, rows: [] };
  }
  return { state: 'loading' };
}

/** 点击与当前结果页对应的下一页一次。 */
function next({ query }) {
  if (vipGate() || !vipQueryMatches(query)) return false;
  const list = document.querySelector('.search-main .search-result-list');
  const { button } = vipPageInfo();
  if (!list || !button) return false;
  const key = vipRows(list).map(row => row.cqvipId).join('|');
  if (!key || button.dataset.litboardPage === key) return false;
  button.dataset.litboardPage = key;
  button.click();
  return true;
}

/** 展开当前文章摘要，只读显示中的原文。 */
function vipAbstract(scope) {
  const visibleBlock = () => [...(scope?.querySelectorAll('div.abstract > span.abstract') || [])].find(vipVisible);
  let block = visibleBlock();
  if (!block) return '';
  const more = [...block.querySelectorAll('a.btndetailmore')].find(vipVisible);
  if (more) {
    if (!more.dataset.litboardClicked) { more.dataset.litboardClicked = '1'; more.click(); }
    block = visibleBlock();
    if (!block || [...block.querySelectorAll('a.btndetailmore')].some(vipVisible)) return null;
  }
  const walker = document.createTreeWalker(block, 4);
  const parts = [];
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    const parent = node.parentElement;
    if (vipVisible(parent) && !parent.closest('a.btndetailmore, a.btndetailcut')) parts.push(node.textContent);
  }
  const text = parts.join('').replace(/\s+/g, ' ').trim();
  return /(?:…|\.{3})$/.test(text) ? '' : text;
}

/** 读取主文献题名、全文摘要及 DOI。 */
function detail({ row } = {}) {
  const gate = vipGate();
  if (gate) return gate;
  const id = vipIdentity(location.href);
  if (!id || (row?.cqvipId && row.cqvipId !== id.cqvipId)) return null;
  const meta = name => document.querySelector(`meta[name="${name}" i]`)?.content.trim() || '';
  const heading = document.querySelector('.article-main h1') || document.querySelector('h1');
  const title = meta('citation_title') || [...(heading?.childNodes || [])].filter(node => node.nodeType === 3)
    .map(node => node.textContent).join('').replace(/\s+/g, ' ').trim();
  if (!title) return null;
  const scope = document.querySelector('.article-main .article-detail');
  const body = vipAbstract(scope);
  const abstract = body || meta('citation_abstract');
  if (body === null && !abstract) return { state: 'loading' };
  const doiText = scope ? vipField(scope, /^DOI\s*[:：]?\s*/i).value : '';
  const doi = meta('citation_doi') || doiText.match(/10\.\d{4,9}\/[^\s]+/i)?.[0] || '';
  if (!scope && !abstract && !doi) return { state: 'loading' };
  return { ...id, title, abstract, doi, type: 'journal-article' };
}

module.exports = { startUrl, hosts: ['qikan.cqvip.com'], inspect, submit, next, detail,
  helpers: [vipText, vipVisible, vipGate, vipInput, vipButton, vipIdentity, vipQueryMatches, vipField, vipPreviewText, vipSnippet, vipMetadata, vipRows, vipPageInfo, vipAbstract] };

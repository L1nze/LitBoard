/* """提交 PubScholar 主题检索，读取正式结果，通过标题点击取得官网详情地址。""" */
/* global document, location, Event */
'use strict';

/** 从官网主题检索表单开始。 */
function startUrl(query) { return 'https://pubscholar.cn/'; }

/** 取得节点内的紧凑文本。 */
function psText(node) { return (node?.textContent || '').replace(/\s+/g, ' ').trim(); }

/** 判断节点及其祖先是否可见。 */
function psVisible(node) { return !!node?.checkVisibility({ opacityProperty: true, visibilityProperty: true }); }

/** 仅报告当前显示的站点验证或登录要求。 */
function psGate() {
  const captcha = [...document.querySelectorAll('.CaptchaForm, .SignFlow__captcha')].find(psVisible);
  if (captcha) return { state: 'verify', message: 'PubScholar 要求完成人工验证' };
  const dialogs = document.querySelectorAll('[role="dialog"], .base-dialog, .AppDialog');
  for (const dialog of dialogs) {
    if (!psVisible(dialog)) continue;
    const text = psText(dialog);
    if (/机器人验证|输入图形算式结果|人机验证/.test(text)) return { state: 'verify', message: 'PubScholar 要求完成人工验证' };
    if (/请先登录|登录后|登录账号|账号登录|密码登录/.test(text)) return { state: 'verify', message: 'PubScholar 要求先登录' };
  }
  return null;
}

/** 找到首页主题表单中的真实输入控件。 */
function psInput() { return document.querySelector('.AppSearchBar input[placeholder="发现你感兴趣的内容..."]'); }

/** 通过官网按钮提交一次已填好的检索词。 */
async function submit({ query }) {
  const input = psInput();
  const button = input?.closest('.AppSearchBar')?.querySelector('.AppSearchBar__button');
  if (!query || location.pathname !== '/' || !psVisible(input) || !psVisible(button) || button.disabled || psGate()) return false;
  if (input.dataset.litboardSubmitted === query) return false;
  input.value = query;
  input.dispatchEvent(new Event('input', { bubbles: true }));
  await Promise.resolve();
  if (input.value !== query || button.disabled) return false;
  input.dataset.litboardSubmitted = query;
  button.click();
  return true;
}

/** 复核结果页已应用的主题或标题栏检索词。 */
function psQueryMatches(query, root) {
  const norm = value => String(value || '').normalize('NFKC').replace(/\s+/g, ' ').trim().toLowerCase();
  const target = norm(query);
  if (!target) return false;
  const chips = [...root.querySelectorAll('.AppSearchRefineItemText')].map(psText).map(norm);
  const topics = chips.filter(chip => /^(?:主题|topic)\s*:/.test(chip));
  if (topics.length) return topics.some(chip => chip.replace(/^(?:主题|topic)\s*:\s*/, '') === target);
  const inputs = document.querySelectorAll('.AppHeaderSearchBar__inputInner input');
  return [...inputs].some(input => norm(input.value) === target);
}

/** 仅读取当前论文页签的主结果列表。 */
function psRoot() {
  if (!/^\/explore\/?$/.test(location.pathname)) return null;
  const tab = document.querySelector('.AppSearchMain .AppSearchTab.is-active');
  if (tab && !/^(?:论文|Scientific Literature|Articles|Papers)$/i.test(psText(tab))) return null;
  const root = document.querySelector('.AppSearchMain .AppSearchTabContent');
  return psVisible(root) ? root : null;
}

/** 保留结果顺序，跳过加载占位条。 */
function psItems(root) { return [...root.querySelectorAll(':scope > .List > .List__item:not(.List__item--skeleton)')]; }

/** 可定位文献的正式链接，只接受官网文章路由。 */
function resolveRow(row, raw) {
  if (!row?.title || typeof raw !== 'string') return null;
  let url;
  try { url = new URL(raw, 'https://pubscholar.cn/'); } catch { return null; }
  if (url.origin !== 'https://pubscholar.cn' || url.username || url.password) return null;
  const match = /^\/articles\/(?:v2\/)?([^/]{1,500})\/?$/.exec(url.pathname);
  if (!match) return null;
  let token;
  try { token = decodeURIComponent(match[1]); } catch { return null; }
  if (!/^[\w.~+/=-]+$/.test(token) || /(?:^|\/)\.{1,2}(?:\/|$)/.test(token)) return null;
  const result = { ...row, pubscholarId: token.replace(/\//g, '%2F'), pageUrl: url.origin + url.pathname.replace(/\/$/, '') };
  delete result.clickIndex;
  return result;
}

/** 从官网标记识别学位、期刊、会议与预印本。 */
function psType(card, journal) {
  const degree = psText(card.querySelector('.AuthorInfo__name--light .AuthorInfo__nameText.is-disabled'));
  const labels = [...card.querySelectorAll('.ContentItem__label, .ArticleInfo__label, .ArticleInfo__titleLabel')].map(psText).join(' ');
  if (/博士|doctor|Ph\.?D/i.test(degree)) return 'doctoral-thesis';
  if (/硕士|master/i.test(degree)) return 'master-thesis';
  if (/学位|dissertation|thesis|conferred/i.test(labels)) return 'dissertation';
  if (/会议|conference/i.test(labels)) return 'proceedings-article';
  if (/预印本|预发布|提交时间|posted date|preprint/i.test(labels)) return 'preprint';
  return journal || /期刊|journal article/i.test(labels) ? 'journal-article' : '';
}

/** 读取书目正文中标注的作者、刊名和年份。 */
function psMetadata(card) {
  const journal = psText(card.querySelector('.ContentItem__metaSource, .ArticleInfo__metaSource')).replace(/^《|》$/g, '').trim();
  const label = [...card.querySelectorAll('.ContentItem__label, .ArticleInfo__label')]
    .find(node => /学位授予单位|授予机构|conferring institution/i.test(psText(node)));
  const school = psText(label?.parentElement.querySelector('.AuthorInfo__nameText'));
  const fields = [...card.querySelectorAll('.ContentItem__source, .ArticleInfo__sourceTitle')].map(psText).join(' ');
  const date = fields.replace(/《[^》]*》/g, '').match(/(?:^|[^\d])((?:18|19|20)\d{2}(?:-\d{2}(?:-\d{2})?)?)(?!\d)/)?.[1] || '';
  const authorList = card.querySelector('.ContentItem__author .AuthorInfo__content, .ArticleInfo__author .AuthorInfo__content');
  const names = [...(authorList?.querySelectorAll('.AuthorInfo__name:not(.AuthorInfo__name--light) .AuthorInfo__nameText') || [])].map(psText);
  return { authors: [...new Set(names.filter(Boolean))].map(name => ({ name })), sourceName: journal || school,
    year: Number(date.slice(0, 4)) || null, pubdate: date, type: psType(card, journal) };
}

/** 解析结果条目并保留用于复核的标题索引。 */
function psRow(item, clickIndex) {
  const card = item.querySelector('.ContentItem');
  const heading = card?.querySelector('h2.ContentItem__title');
  const text = heading?.querySelector('.ContentItem__titleText');
  const title = (text?.getAttribute('data-title') || psText(text)).trim();
  if (!title || !psVisible(heading)) return null;
  const snippet = psText(card.querySelector('.ContentItem__abstracts .RichText'));
  const row = { title, ...psMetadata(card), snippet, abstract: '', clickIndex };
  const link = heading.closest('a[href]') || heading.querySelector('a[href]');
  return link ? resolveRow(row, link.href) : row;
}

/** 原位点击仍匹配该结果的正式标题。 */
function openRow({ row, query }) {
  const root = psRoot();
  if (!root || psGate() || (query && !psQueryMatches(query, root)) || !Number.isInteger(row?.clickIndex)) return false;
  const item = psItems(root)[row.clickIndex];
  const heading = item?.querySelector('.ContentItem h2.ContentItem__title');
  const text = heading?.querySelector('.ContentItem__titleText');
  if (!psVisible(heading) || (text?.getAttribute('data-title') || psText(text)).trim() !== row.title) return false;
  heading.click();
  return true;
}

/** 提取明确显示的整型总数。 */
function psCount(root) {
  const counter = [...root.querySelectorAll('.MetaCounting, .AppSearchFilterSummary .AppFilterMeta')].find(psVisible);
  const value = psText(counter).match(/^(?:\d[\d,]*\s*\/\s*|找到\s*)?(\d[\d,]*)\s*(?:条|篇|项|results?\b)/i);
  return value ? Number(value[1].replace(/,/g, '')) : null;
}

/** 读取本批结果，区分官方空态和等待中。 */
function inspect({ query }) {
  const gate = psGate();
  if (gate) return gate;
  if (location.pathname === '/') {
    const input = psInput();
    return { state: psVisible(input) && input.dataset.litboardSubmitted !== query ? 'form' : 'loading' };
  }
  const root = psRoot();
  if (!root || !psQueryMatches(query, root)) return { state: 'loading' };
  const empty = root.querySelector('.AppEmpty .AppEmptyText');
  if (psVisible(empty) && /没有找到相关数据|no (?:related )?(?:results|data)/i.test(psText(empty))) return { state: 'empty', count: 0, rows: [] };
  const items = psItems(root);
  const start = Number(root.dataset.litboardOffset || 0);
  const rows = items.slice(start).map((item, index) => psRow(item, start + index)).filter(Boolean);
  if (!rows.length) return { state: 'loading' };
  const count = psCount(root);
  const hasNext = !!root.querySelector(':scope > .List > .List__item--skeleton') && (count === null || count > items.length);
  return { state: 'results', rows, count, pageKey: JSON.stringify([items.length, rows.at(-1).title]), hasNext };
}

/** 滚动官网主视图以追加下一批论文。 */
function next({ query }) {
  const root = psRoot();
  const scroller = root?.closest('.base-scrollbar__wrap');
  if (!scroller || psGate() || !psQueryMatches(query, root) || !root.querySelector(':scope > .List > .List__item--skeleton')) return false;
  const offset = psItems(root).length;
  if (!offset || Number(root.dataset.litboardOffset) === offset) return false;
  root.dataset.litboardOffset = String(offset);
  scroller.scrollTop = scroller.scrollHeight;
  return true;
}

/** 从当前文章正文读取完整摘要和 DOI。 */
function detail({ row } = {}) {
  const gate = psGate();
  if (gate) return gate;
  const card = document.querySelector('.ArticleContentLayout__mainColumn .ArticleInfo');
  const title = psText(card?.querySelector('h1 .ArticleInfo__titleText'));
  if (!title) return null;
  const result = resolveRow({ title, ...psMetadata(card), abstract: psText(card.querySelector('.ArticleInfo__abstracts.FullAbstracts')),
    doi: psText(card.querySelector('.DOIText')) }, location.href);
  return row?.pubscholarId && row.pubscholarId !== result?.pubscholarId ? null : result;
}

module.exports = { startUrl, hosts: ['pubscholar.cn'], inspect, submit, next, detail, openRow, resolveRow,
  helpers: [psText, psVisible, psGate, psInput, psQueryMatches, psRoot, psItems, resolveRow, psType, psMetadata, psRow, psCount] };

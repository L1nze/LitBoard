/* """在隔离 Chromium 运行两站公开 DOM 夹具，核对表单事件、候选范围和真实点击得到的详情地址。""" */
'use strict';

const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const vm = require('node:vm');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
const vip = require('../electron/chinese-page-cqvip.js');
const ps = require('../electron/chinese-page-pubscholar.js');
const query = '城市绿地';
const vipHome = vip.startUrl(query);
const vipResults = vipHome + 'Qikan/Search/Index?from=index';
const psHome = ps.startUrl(query);
const psResults = psHome + 'explore';

/** 核对主进程用于确认文献的官方地址。 */
function identityTest() {
  const row = { title: '公园环境', clickIndex: 2 };
  assert.deepEqual(vip.hosts, ['qikan.cqvip.com']);
  assert.deepEqual(ps.hosts, ['pubscholar.cn']);
  assert.deepEqual(ps.resolveRow(row, psHome + 'articles/AbC-x7_9?ref=search'),
    { title: row.title, pubscholarId: 'AbC-x7_9', pageUrl: psHome + 'articles/AbC-x7_9' });
  assert.equal(ps.resolveRow(row, psHome + 'articles/v2/X%2by%2fz%3D').pubscholarId, 'X+y%2Fz=');
  assert.equal(ps.resolveRow(row, psHome + 'articles/X%2f..%2fy'), null);
  for (const url of ['https://pubscholar.cn.evil.test/articles/123', 'https://user@pubscholar.cn/articles/123',
    'https://pubscholar.cn:8100/articles/X', 'http://pubscholar.cn/articles/X', '/patents/p', '/explore', '/articles/', '/articles/a/b']) {
    assert.equal(ps.resolveRow(row, url), null, url);
  }
}

/** 提供纯 Node 环境所需的文本、可见性和节点引用。 */
function testNode(text = '', nodes = {}, fields = {}) {
  return { textContent: text, innerText: text, dataset: {}, checkVisibility: () => true,
    querySelector: selector => nodes[selector]?.[0] || null, querySelectorAll: selector => nodes[selector] || [], ...fields };
}

/** 在仅有页面数据的独立环境执行检索检查。 */
function inspectState(site, href, document) {
  const declarations = site.helpers.map(fn => fn.toString()).join('\n');
  return vm.runInNewContext(`${declarations}\n(${site.inspect.toString()})({query}).state`, { document, location: new URL(href), query, URL });
}

/** 无需安装 Electron 即可核对查询和验证状态。 */
function portableStateTest() {
  const search = testNode('', {}, { value: query });
  const fields = { 'input[placeholder="请输入检索词"]': [search], '.search-main .search-result-list': [testNode()],
    '.search-main': [testNode('共找到 0 篇文章')] };
  const doc = testNode('', fields);
  assert.equal(inspectState(vip, vipResults, doc), 'empty');
  search.value = '';
  assert.equal(inspectState(vip, vipResults, doc), 'loading');
  assert.equal(inspectState(vip, vipHome, doc), 'form');
  const root = testNode('', { '.AppSearchRefineItemText': [testNode('主题: ' + query)],
    '.AppEmpty .AppEmptyText': [testNode('没有找到相关数据，换个条件试试？')] });
  const parts = { '.AppSearchMain .AppSearchTabContent': [root], '.AppSearchMain .AppSearchTab.is-active': [testNode('论文')] };
  const page = testNode('', parts);
  assert.equal(inspectState(ps, psResults, page), 'empty');
  parts['.AppSearchMain .AppSearchTab.is-active'] = [testNode('专利')];
  assert.equal(inspectState(ps, psResults, page), 'loading');
  parts['.CaptchaForm, .SignFlow__captcha'] = [testNode('机器人验证')];
  assert.equal(inspectState(ps, psResults, page), 'verify');
}

/** 加载内存夹具，不向网络发送请求。 */
async function show(ctx, url, html) {
  const page = '<!doctype html><meta charset="utf-8">' + html;
  const current = ctx.win.webContents.getURL();
  if (current && new URL(current).origin === new URL(url).origin) {
    await ctx.win.webContents.executeJavaScript(`history.replaceState(null, '', ${JSON.stringify(url)}); document.open(); document.write(${JSON.stringify(page)}); document.close()`);
  } else {
    ctx.pages.set(url, page);
    await ctx.win.loadURL(url);
  }
}

/** 以生产方式序列化页面函数及独立助手。 */
function action(ctx, site, name, params = { query }) {
  const declarations = site.helpers.map(fn => fn.toString()).join('\n');
  const code = `(() => { ${declarations}\nreturn (${site[name].toString()})(${JSON.stringify(params)}); })()`;
  return ctx.win.webContents.executeJavaScriptInIsolatedWorld(1001, [{ code }]);
}

/** 验证输入事件、正式按钮和重复提交保护。 */
async function formTest(ctx, site, url, input, button) {
  const html = `<div class="AppSearchBar">
    ${input.replace('<input', '<input oninput="this.closest(\'.AppSearchBar\').dataset.typed=this.value"')}<div>${button.replace('<button',
    '<button onclick="const data=this.closest(\'.AppSearchBar\').dataset; data.value=data.typed; data.count=Number(data.count||0)+1"')}</div></div>
    <div hidden class="CaptchaForm"><input placeholder="图形验证码"></div>`;
  await show(ctx, url, html);
  assert.equal((await action(ctx, site, 'inspect')).state, 'form');
  assert.equal(await action(ctx, site, 'submit'), true);
  assert.equal(await action(ctx, site, 'submit'), false);
  assert.deepEqual(await ctx.win.webContents.executeJavaScript('Object.assign({}, document.querySelector(".AppSearchBar").dataset)'),
    { typed: query, value: query, count: '1' });
  assert.equal((await action(ctx, site, 'inspect')).state, 'loading');
}

/** 构造正式维普结果条目。 */
function vipItem(id, title, fields = '') {
  return `<dl><dd class="no">1</dd><dd class="sel"></dd><dt><a href="/Qikan/Article/Detail?id=${id}">${title}</a></dt>${fields}</dl>`;
}

/** 构造带回显、正式列表和推荐栏的维普页面。 */
function vipPage(term, count, items, full = '', more = false) {
  return `<input placeholder="请输入检索词" value="${term}"><section class="layui-form search-main">共找到 ${count} 篇文章
    <div class="search-result-list"><div class="simple-list">${items}</div><div hidden class="full-list">${full}</div></div>
    <aside class="simple-list">${vipItem('Other007', '推荐阅读')}</aside>
    <div class="page"><div class="layui-laypage"><a class="layui-laypage-next ${more ? '' : 'layui-disabled'}" onclick="this.dataset.clicked='yes'">下一页</a></div></div></section>`;
}

/** 构造同卡内的短预览、隐藏正文与操作。 */
function vipPreview(short, full) {
  const extra = full ? ` <span style="display:none">${full}</span><a>展开更多</a>` : '';
  return `<dd><span class="abstract"><span>${short}</span>${extra}</span></dd>`.replaceAll('城市绿地', '<u>城市绿地</u>');
}

/** 核对维普多条正式记录、片段以及翻页。 */
async function vipRowsTest(ctx) {
  const source = '<dd><span class="author">作者 <a>张三</a> <a>李四</a></span><span class="from">《城市研究》</span>' +
    '<span class="vol">2023年第4期102-105</span></dd><dd class="source"><a>在线阅读</a> 下载PDF 职称材料</dd>';
  const title = '城市绿地与企业生产效率:基于劳动力视角的分析';
  const lead = '城市绿地是中国政府推动生态文明建设的重点工程,本文基于2004年';
  const end = '城市绿地能有效促进企业生...';
  const preview = lead.padEnd(118 - end.length, '样本文字') + end;
  const full = lead.padEnd(324, '样本文字') + '。';
  const records = vipItem('7203230724', title, source + vipPreview(preview, full)) +
    vipItem('7100002', '绿化空间') + vipItem('Invalid', '缺少数字的栏目链接');
  const alt = vipItem('7203230724', title, vipPreview(full)) + vipItem('7100002', '绿化空间', vipPreview('备用列表预览。'));
  await show(ctx, vipResults, vipPage(query, '1,200', records, alt, true));
  const page = await action(ctx, vip, 'inspect');
  assert.deepEqual([page.state, page.count, page.hasNext], ['results', 1200, true]);
  assert.deepEqual(page.rows.map(row => row.cqvipId), ['7203230724', '7100002']);
  assert.equal(page.rows[0].snippet.length, 118);
  assert.deepEqual(page.rows[0], { cqvipId: '7203230724', pageUrl: vipHome + 'Qikan/Article/Detail?id=7203230724',
    title, type: 'journal-article', abstract: '', authors: [{ name: '张三' }, { name: '李四' }],
    sourceName: '城市研究', year: 2023, pubdate: '2023', snippet: preview });
  assert.equal(page.rows[1].snippet, '备用列表预览。');
  assert.equal(await action(ctx, vip, 'next'), true);
  assert.equal(await action(ctx, vip, 'next'), false);
  await show(ctx, vipResults, vipPage('', '80,000,000', records));
  assert.notEqual((await action(ctx, vip, 'inspect')).state, 'results');
  await show(ctx, vipResults, vipPage(query, 0, ''));
  assert.equal((await action(ctx, vip, 'inspect')).state, 'empty');
}

/** 构造 PubScholar 当前正式文献卡。 */
function psItem(title, metadata = '', id = '') {
  const click = id ? `onclick="window.open('/articles/${id}', '_blank')"` : '';
  return `<div class="List__item"><div class="ContentItem"><h2 class="ContentItem__title" ${click}>
    <span class="ContentItem__titleText" data-title="${title}">${title}</span></h2>${metadata}</div></div>`;
}

/** 构造 PubScholar 查询、候选、推荐与总数。 */
function psPage(term, items, extra = '', count = 2) {
  return `<header class="AppHeaderSearchBar__inputInner"><input value="${query}"></header>
    <div class="base-scrollbar__wrap" style="height:180px; overflow:auto"><div class="AppSearchMain">
    <button class="AppSearchTab is-active">论文</button><div class="AppSearchTabContent">
    <span class="AppSearchRefineItemText">主题: ${term}</span><div class="MetaCounting">0 / ${count} 条</div>
    <div class="List">${items}</div>${extra}</div></div><div style="height:600px"></div></div>
    <aside class="List">${psItem('推荐论文', '', 'Rec123')}</aside>`;
}

/** 验证正式论文类型和点击前后的原生身份。 */
async function psRowsTest(ctx) {
  const author = '<div class="ContentItem__author"><div class="AuthorInfo__content"><span class="AuthorInfo__name"><span class="AuthorInfo__nameText">王五</span></span></div></div>';
  const fields = author + '<div class="ContentItem__source"><span class="ContentItem__metaSource">《园林学报》</span>2024 年 第 2 期</div>' +
    '<div class="ContentItem__abstracts"><span class="RichText">绿地与社区……</span></div>';
  const items = psItem('绿地调查', fields, 'aB09Qw') + psItem('学位调查', '<div class="AuthorInfo__name--light"><span class="AuthorInfo__nameText is-disabled">工学硕士</span></div>');
  await show(ctx, psResults, psPage(query, items));
  const page = await action(ctx, ps, 'inspect');
  assert.equal(page.state, 'results');
  assert.deepEqual(page.rows.map(row => row.title), ['绿地调查', '学位调查']);
  assert.deepEqual(page.rows[0], { title: '绿地调查', authors: [{ name: '王五' }], year: 2024, pubdate: '2024', sourceName: '园林学报',
    type: 'journal-article', snippet: '绿地与社区……', abstract: '', clickIndex: 0 });
  assert.equal(page.rows[1].type, 'master-thesis');
  assert.equal(page.count, 2);
  assert.equal(page.hasNext, false);
  const row = page.rows[0];
  assert.equal(await action(ctx, ps, 'openRow', { query, row: { ...row, clickIndex: 1 } }), false);
  assert.equal(await action(ctx, ps, 'openRow', { query: '别的主题', row }), false);
  assert.equal(await action(ctx, ps, 'openRow', { query, row }), true);
  assert.equal(ps.resolveRow(row, ctx.popup).pubscholarId, 'aB09Qw');
}

/** 验证查询回显、真实空态和滚动追加。 */
async function psPagingTest(ctx) {
  const skeleton = '<div class="List__item List__item--skeleton"></div>';
  await show(ctx, psResults, psPage('未应用的查询', psItem('其他研究')));
  assert.notEqual((await action(ctx, ps, 'inspect')).state, 'results');
  await show(ctx, psResults, psPage(query, '', '', 0));
  assert.equal((await action(ctx, ps, 'inspect')).state, 'loading');
  await show(ctx, psResults, psPage(query, '', '<div class="AppEmpty"><div class="AppEmptyText">没有找到相关数据，换个条件试试？</div></div>', 0));
  assert.equal((await action(ctx, ps, 'inspect')).state, 'empty');
  await show(ctx, psResults, psPage(query, psItem('首批') + skeleton));
  const first = await action(ctx, ps, 'inspect');
  assert.equal(first.rows[0].type, '');
  assert.equal(first.hasNext, true);
  assert.equal(await action(ctx, ps, 'next'), true);
  assert.equal(await action(ctx, ps, 'next'), false);
  assert.equal((await action(ctx, ps, 'inspect')).state, 'loading');
  const second = psItem('博士论文', '<span class="AuthorInfo__name--light"><span class="AuthorInfo__nameText is-disabled">博士</span></span>');
  await ctx.win.webContents.executeJavaScript(`document.querySelector('.List__item--skeleton').outerHTML=${JSON.stringify(second)}`);
  const next = await action(ctx, ps, 'inspect');
  assert.deepEqual(next.rows.map(row => [row.title, row.type]), [['博士论文', 'doctoral-thesis']]);
  assert.notEqual(next.pageKey, first.pageKey);
  assert.equal(next.hasNext, false);
  assert.ok(await ctx.win.webContents.executeJavaScript('document.querySelector(".base-scrollbar__wrap").scrollTop > 0'));
}

/** 核对可见验证码与详情正文提取边界。 */
async function detailTest(ctx) {
  await show(ctx, vipResults, '<div class="layui-layer">请先登录后继续检索</div>');
  assert.equal((await action(ctx, vip, 'inspect')).state, 'verify');
  await show(ctx, psResults, '<div class="CaptchaForm"><input placeholder="图形验证码（输入算式结果）"></div>');
  assert.equal((await action(ctx, ps, 'inspect')).state, 'verify');
  const article = '<div class="article-main"><h1>城市公园 <a>免费获取</a><a>认领</a></h1><div class="article-detail"><div class="abstract"><span class="label">摘要：</span>' +
    '<span class="abstract"><span>仅是预览…… <a class="btndetailmore" onclick="const short=this.closest(\'span.abstract\');short.hidden=true;short.nextElementSibling.hidden=false">展开更多</a></span></span>' +
    '<span class="abstract" hidden><span>本文的完整摘要。<a class="btndetailcut">收起</a></span></span>' +
    '<em class="abstract" hidden>English preview…</em><em class="abstract">English abstract.</em></div><dl><dt>DOI：</dt><dd>10.1234/real</dd></dl></div></div>';
  await show(ctx, vipHome + 'Qikan/Article/Detail?id=ABC123', '<aside><span class="abstract">其他摘要</span></aside>' + article);
  const detail = await action(ctx, vip, 'detail');
  assert.equal(detail.title, '城市公园');
  assert.equal(detail.abstract, '本文的完整摘要。');
  assert.equal(detail.doi, '10.1234/real');
  assert.equal((await action(ctx, vip, 'detail')).abstract, detail.abstract);
  await show(ctx, psHome + 'articles/aB09Qw', '<aside class="DOIText">10.1234/wrong</aside><main class="ArticleContentLayout__mainColumn"><div class="ArticleInfo">' +
    '<h1><span class="ArticleInfo__titleText">绿地调查</span></h1><span class="ArticleInfo__titleLabel">「学位论文」</span>' +
    '<div class="ArticleInfo__abstracts FullAbstracts">本文比较了两类公园。</div><span class="DOIText">10.1234/green</span></div></main>');
  const result = await action(ctx, ps, 'detail');
  assert.equal(result.pubscholarId, 'aB09Qw');
  assert.equal(result.type, 'dissertation');
  assert.equal(result.abstract, '本文比较了两类公园。');
  assert.equal(result.doi, '10.1234/green');
}

/** 正文延迟出现或展开中时保持等待。 */
async function vipWaitingTest(ctx) {
  const url = vipHome + 'Qikan/Article/Detail?id=ABC123';
  const heading = '<div class="article-main"><h1>城市公园</h1>';
  await show(ctx, url, heading + '</div>');
  assert.equal((await action(ctx, vip, 'detail')).state, 'loading');
  const excerpt = '<span class="abstract">预览……<a class="btndetailmore" onclick="this.dataset.count=Number(this.dataset.count||0)+1">展开更多</a></span>';
  await show(ctx, url, heading + '<div class="article-detail"><div class="abstract">' + excerpt + '<span class="abstract" hidden>异步显示的中文摘要。</span></div></div></div>');
  assert.equal((await action(ctx, vip, 'detail')).state, 'loading');
  assert.equal((await action(ctx, vip, 'detail')).state, 'loading');
  const count = await ctx.win.webContents.executeJavaScript(`const short=document.querySelector('span.abstract');
    short.hidden=true; short.nextElementSibling.hidden=false; short.querySelector('a').dataset.count`);
  assert.equal(count, '1');
  assert.equal((await action(ctx, vip, 'detail')).abstract, '异步显示的中文摘要。');
}

/** 创建仅响应该批夹具的内存浏览器。 */
async function browserTests() {
  const { app, BrowserWindow } = require('electron');
  await app.whenReady();
  const win = new BrowserWindow({ show: false, webPreferences: { partition: 'chinese-page-fixtures', sandbox: true, contextIsolation: true, backgroundThrottling: false } });
  const ctx = { win, pages: new Map(), popup: '' };
  win.webContents.session.protocol.handle('https', req => new Response(ctx.pages.get(req.url) || '', { headers: { 'Content-Type': 'text/html; charset=utf-8' } }));
  win.webContents.setWindowOpenHandler(({ url }) => { ctx.popup = url; return { action: 'deny' }; });
  try {
    await formTest(ctx, vip, vipHome, '<input placeholder="请输入检索词">', '<button><i>\uE605</i> 检索</button>');
    await formTest(ctx, ps, psHome, '<input placeholder="发现你感兴趣的内容...">', '<button class="AppSearchBar__button">检索</button>');
    await vipRowsTest(ctx);
    await psRowsTest(ctx);
    await psPagingTest(ctx);
    await detailTest(ctx);
    await vipWaitingTest(ctx);
  } finally { win.destroy(); }
}

/** 找到仓库或项目外工具链中的 Electron。 */
function electronBinary() {
  try { return require('electron'); } catch { /* 项目支持将开发工具安装在仓库外。 */ }
  return path.join(process.env.LOCALAPPDATA || '', 'LitBoardBuildTools', 'node_modules', 'electron', 'dist', 'electron.exe');
}

/** 用临时用户目录运行 Chromium 夹具。 */
function runFixtures(t) {
  const binary = electronBinary();
  if (!fs.existsSync(binary)) return t.skip('当前环境没有安装 Electron');
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'litboard-public-page-test-'));
  const env = { ...process.env };
  delete env.ELECTRON_RUN_AS_NODE;
  try {
    const result = spawnSync(binary, [__filename, '--user-data-dir=' + dir, '--disable-gpu'], { env, encoding: 'utf8', timeout: 90000 });
    assert.equal(result.status, 0, [result.error, result.stdout, result.stderr].filter(Boolean).join('\n'));
  } finally { fs.rmSync(dir, { recursive: true, force: true, maxRetries: 3 }); }
}

if (process.type === 'browser' && process.versions.electron) {
  const { app } = require('electron');
  browserTests().then(() => app.exit(0), error => { console.error(error); app.exit(1); });
} else {
  const test = require('node:test');
  test('维普和 PubScholar 保留官网检索入口，点击所得编号保持原始大小写', identityTest);
  test('无 Electron 时仍核对正式检索回显、页签、官方空态和可见验证', portableStateTest);
  test('维普与 PubScholar 在真实 DOM 中提交、读取、翻页并区分验证和空结果', runFixtures);
}

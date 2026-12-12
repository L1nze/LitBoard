/* """在纯 Node 隔离上下文用公开页面结构测试知网、万方的检索状态、书目、分页和单篇补全。""" */
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');
const cnki = require('../electron/chinese-page-cnki.js');
const wanfang = require('../electron/chinese-page-wanfang.js');
const { fixtureDocument, FixtureObserver } = require('./fixtures/chinese-page-dom.cjs');
const query = '城市绿地';

/** 仅注入公开参数和适配器声明的函数。 */
function page(site, markup, href = site.startUrl(query)) {
  const document = fixtureDocument(markup);
  const context = vm.createContext({ location: new URL(href), document, URL, URLSearchParams, MutationObserver: FixtureObserver, setTimeout, clearTimeout });
  const declarations = site.helpers.map(helper => helper.toString()).join('\n');
  return { document, async run(action, params = { query }) {
    const script = `(() => { 'use strict';\n${declarations}\nreturn (${site[action].toString()})(${JSON.stringify(params)}); })()`;
    return JSON.parse(JSON.stringify(await vm.runInContext(script, context)));
  } };
}

/** 生成知网表格中的一条发表记录。 */
function cnkiRow({ title = '上海地区城市绿地天牛类害虫群落结构调查及分析', code = 'CJFQ', name = 'SLYK202606033',
  date = '2026-11-26', type = '期刊', href = '/kcms2/article/abstract?v=list', source = '上海农业科技' } = {}) {
  return `<tr><td class="name"><a class="fz14 inline" href="${href}">${title}</a><b>网络首发</b></td>
    <td class="author"><a class="KnowledgeNetLink" href="/kcms2/author/detail">刘莹</a></td>
    <td class="source"><p>${source}</p></td><td class="date">${date}</td><td class="data"><span>${type}</span></td>
    <td class="operat"><a data-dbname="${code}" data-filename="${name}">收藏</a></td></tr>`;
}

/** 生成知网结果页容器和可选导航。 */
function cnkiList(rows, extra = '') {
  return `<div id="ModuleSearchResult"><div id="briefBox"><table class="result-table-list"><tbody>${rows}</tbody></table>${extra}</div></div>`;
}

/** 生成万方公开结果卡片。 */
function wanfangCard(id, title, type, biblio) {
  return `<div class="normal-list"><div class="title-area"><span class="index">1.</span><span class="title">${title}</span>
    <span class="title-id-hidden" style="display:none">${id}</span></div><div class="author-area"><span>[<span class="essay-type">${type}</span>]</span>${biblio}</div>
    <div class="abstract-area">摘要：文内使用2001年的观察结果验证模型</div><div class="keywords-area"><span class="keywords-list">绿地</span></div></div>`;
}

/** 装配万方单篇详情，并保留引用区干扰项。 */
function wanfangDetail(fields) {
  return `<div class="detailWBG"><div class="detailTitle"><div class="detailTitelInner">单篇论文</div></div>${fields}</div>
    <div class="references"><span class="doiStyle">DOI: 10.1234/foreign</span><span class="thesisYear">1998</span></div>`;
}

test('只使用两站公开入口，保留检索词特殊字符和真实资源类型筛选', () => {
  const term = 'A+B & C/生物', cn = new URL(cnki.startUrl(term)), wf = new URL(wanfang.startUrl(term));
  assert.deepEqual(cnki.hosts, ['kns.cnki.net']);
  assert.deepEqual(wanfang.hosts, ['s.wanfangdata.com.cn', 'd.wanfangdata.com.cn']);
  assert.equal(cn.origin + cn.pathname, 'https://kns.cnki.net/kns8s/search');
  assert.deepEqual(Object.fromEntries(cn.searchParams), { classid: 'WD0FTY92', korder: 'SU', language: 'CHS', uniplatform: 'NZKPT', kw: term });
  assert.equal(wf.origin + wf.pathname, 'https://s.wanfangdata.com.cn/paper');
  assert.deepEqual(Object.fromEntries(wf.searchParams), { q: term });
  for (const [documentType, label, value] of [['journal', '期刊论文', 'Periodical'], ['master', '学位论文', 'Thesis'], ['doctoral', '学位论文', 'Thesis']]) {
    const url = new URL(wanfang.startUrl(term, { documentType }));
    assert.deepEqual(JSON.parse(url.searchParams.get('facet')), [{ Type: { label: [label], title: '资源类型', value: [value] } }]);
  }
});

test('万方普通关键词复现公开双端年份筛选，单侧年份和特殊表达保留原词', async () => {
  const req = { query, documentType: 'journal', yearFrom: 2018, yearTo: 2024 };
  const url = new URL(wanfang.startUrl(query, req));
  assert.equal(url.searchParams.get('q'), '(城市绿地) Date:2018-2024');
  assert.equal(JSON.parse(url.searchParams.get('facet'))[0].Type.value[0], 'Periodical');
  assert.match(url.href, /%20Date%3A2018-2024/);
  for (const term of ['A+B & C', '主题:"城市"', '(鸟类 OR 水体)', 'bird AND habitat']) {
    assert.equal(new URL(wanfang.startUrl(term, req)).searchParams.get('q'), term);
  }
  for (const bounds of [{ yearFrom: 2018 }, { yearTo: 2024 }]) assert.equal(new URL(wanfang.startUrl(query, bounds)).searchParams.get('q'), query);
  const card = wanfangCard('periodical_A1', '城市绿地', '期刊论文', '<span class="authors">2024年5期</span>');
  const doc = page(wanfang, card + '<div class="bottom-pagination"><span class="next"/></div>', url.href);
  assert.equal((await doc.run('inspect', req)).state, 'results');
  assert.equal(await doc.run('next', req), true);
  assert.equal((await doc.run('inspect', { ...req, yearTo: 2023 })).state, 'error');
});

test('知网从真实列提取期刊、学位身份和日期，稳定链接不携带检索令牌', async () => {
  const rows = cnkiRow({ code: 'CJFDLAST2026' }) + cnkiRow({ code: 'cmfd', name: '1026654183.nh', type: '学位' }) +
    cnkiRow({ code: 'CDFD', name: '1026037613.NH', type: '博士', date: '', title: '研究1998年至2020年的城市绿地' });
  const doc = page(cnki, cnkiList(rows, '<div class="pagerTitleCell">共找到 <em>20,245</em> 条结果</div><a id="PageNext">下一页</a>'));
  const result = await doc.run('inspect');
  assert.deepEqual([result.state, result.count, result.hasNext], ['results', 20245, true]);
  assert.deepEqual(result.rows[0], { title: '上海地区城市绿地天牛类害虫群落结构调查及分析', cnkiId: 'CJFQ.SLYK202606033',
    detailUrl: 'https://kns.cnki.net/kcms2/article/abstract?v=list',
    pageUrl: 'https://kns.cnki.net/kcms/detail/detail.aspx?dbcode=CJFQ&filename=SLYK202606033', authors: [{ name: '刘莹' }],
    pubdate: '2026-11-26', year: 2026, sourceName: '上海农业科技', type: 'journal-article', abstract: '', snippet: '', keywords: [] });
  assert.deepEqual(result.rows.slice(1).map(r => [r.cnkiId, r.type, r.year]), [
    ['CMFD.1026654183', 'master-thesis', 2026], ['CDFD.1026037613', 'doctoral-thesis', null] ]);
  assert.match(result.rows[1].pageUrl, /filename=1026654183\.nh$/);
  assert.equal(await doc.run('next'), true);
  assert.equal(doc.document.querySelector('#PageNext').clicks, 1);
  assert.equal(await doc.run('next', { query: '另一主题' }), false);
});

test('知网详情列表仅把列表摘要记为预览，并排除机构和不可用链接', async () => {
  const item = `<dl class="result-detail-list"><dd><h6><a href="/kcms/detail/detail.aspx?DBCODE=CDMD&amp;FILENAME=L123.nh" class="fz14">植被研究</a></h6>
    <p class="authorinfo"><a href="/kcms2/author/detail">王青</a><a href="/kcms2/organ/detail">某大学</a></p>
    <div class="baseinfo"><span>【学位论文】</span><a href="/knavi/detail">某大学</a><span class="date">2026-09-10 14:18</span></div>
    <p class="abstract"><span>摘要：</span><span>公开预览...</span></p><p class="keywords"><a>植被;</a></p></dd></dl>`;
  const result = await page(cnki, item + cnkiList(cnkiRow({ code: '', name: '', href: 'https://other.example/kcms/detail/detail.aspx?filename=A1' }))).run('inspect');
  assert.equal(result.rows.length, 1);
  const row = result.rows[0];
  assert.deepEqual([row.cnkiId, row.type, row.pubdate, row.abstract, row.snippet, row.keywords, row.authors],
    ['CDMD.L123', 'dissertation', '2026-09-10', '', '公开预览...', ['植被'], [{ name: '王青' }]]);
  const conflicting = cnkiRow({ href: '/kcms/detail/detail.aspx?dbcode=CMFD&amp;filename=OTHER' });
  assert.equal((await page(cnki, cnkiList(conflicting)).run('inspect')).state, 'loading');
});

test('知网仅在真实主题结果页辨认零命中、错误、加载及可见验证', async () => {
  const empty = cnkiList('', '<p class="no-content">抱歉，暂无数据，请稍后重试。</p>');
  const login = '<nav>登录 / 注册　技术验证</nav><div id="tCaptchaDyMainWrap" style="display:none">安全验证</div>';
  assert.equal((await page(cnki, empty + login).run('inspect')).state, 'empty');
  assert.equal((await page(cnki, '<div id="briefBox"></div>' + login).run('inspect')).state, 'loading');
  assert.equal((await page(cnki, cnkiList('', '<p class="no-content">系统繁忙，请稍后重试</p>')).run('inspect')).state, 'error');
  assert.equal((await page(cnki, empty, 'https://kns.cnki.net/').run('inspect')).state, 'error');
  assert.equal((await page(cnki, empty, cnki.startUrl('其他')).run('inspect')).state, 'error');
  const overlay = page(cnki, empty + '<div id="tCaptchaDyMainWrap">拖动下方拼图完成验证</div>');
  assert.equal((await overlay.run('inspect')).state, 'verify');
  assert.deepEqual(await overlay.run('detail'), { state: 'verify' });
  assert.deepEqual(await page(cnki, '<p>安全验证</p>', 'https://kns.cnki.net/verify/home').run('detail'), { state: 'verify' });
});

test('知网单篇 DOM 核对编号并提取全文摘要与本文 DOI', async () => {
  const markup = `<div class="wx-tit"><h1>一篇论文</h1></div><input id="paramdbcode" value="CMFD"/><input id="paramfilename" value="L120.nh"/>
    <input id="abstract_text" value="完整的研究摘要。"/><span id="ChDivSummary">这是截断预览...</span>
    <div class="references"><span class="rowtit">DOI：</span><p>10.1234/ref</p></div><span class="rowtit">DOI：</span><p>10.1234/L120</p>
    <span class="rowtit">学位授予年度：</span><p>2025</p>`;
  const doc = page(cnki, markup, 'https://kns.cnki.net/kcms2/article/abstract?v=public-record');
  assert.deepEqual(await doc.run('detail', { row: { cnkiId: 'CMFD.L120' } }), { abstract: '完整的研究摘要。', doi: '10.1234/l120',
    pubdate: '2025', year: 2025, type: 'master-thesis', cnkiId: 'CMFD.L120', pageUrl: 'https://kns.cnki.net/kcms/detail/detail.aspx?dbcode=CMFD&filename=L120.nh' });
  assert.deepEqual(await doc.run('detail', { row: { cnkiId: 'CDFD.L120' } }), {});
  assert.deepEqual(await doc.run('detail', { row: { title: '另一篇论文' } }), {});
  assert.deepEqual(await page(cnki, markup).run('detail'), {});
});

test('知网详情无编号时须同时匹配原始链接、题名和列表身份', async () => {
  const html = cnkiList(cnkiRow({ title: '城市绿地', code: 'CAPJ' }));
  const [row] = (await page(cnki, html).run('inspect')).rows;
  const detailUrl = 'https://kns.cnki.net/kcms2/article/abstract?v=list';
  const article = '<div class="wx-tit"><h1>城市绿地</h1></div><input id="abstract_text" value="正文摘要。"/>';
  const doc = page(cnki, article, detailUrl);
  const params = { row, detailUrl };
  const patch = await doc.run('detail', params);
  assert.equal(patch.abstract, '正文摘要。');
  assert.equal(patch.cnkiId, row.cnkiId);
  assert.equal(patch.pageUrl, row.pageUrl);
  assert.deepEqual(await doc.run('detail', { ...params, detailUrl: detailUrl + '2' }), {});
  assert.deepEqual(await doc.run('detail', { ...params, row: { ...row, title: '另一篇' } }), {});
  assert.deepEqual(await doc.run('detail', { ...params, row: { ...row, cnkiId: 'CAPJ.OTHER' } }), {});
  const conflict = article + '<input id="paramdbcode" value="CAPJ"/><input id="paramfilename" value="OTHER"/>';
  assert.deepEqual(await page(cnki, conflict, detailUrl).run('detail', params), {});
  const video = article.replace('城市绿地', '城市绿地 <span>附视频</span>') + '<input id="param-filename" value="SLYK202606033"/>';
  const withVideo = page(cnki, video, detailUrl);
  withVideo.document.title = '城市绿地 - 中国知网';
  assert.deepEqual(await withVideo.run('detail', params), patch);
  const mismatch = page(cnki, video.replace('SLYK202606033', 'OTHER'), detailUrl);
  mismatch.document.title = withVideo.document.title;
  assert.deepEqual(await mismatch.run('detail', params), {});
});

test('知网只给临时链接时按详情题名与本文编号回填规范身份', async () => {
  const html = cnkiList(cnkiRow({ title: '一篇论文', code: '', name: '', href: '/kcms2/article/abstract?v=list-only' }));
  const [row] = (await page(cnki, html).run('inspect')).rows;
  assert.equal(row.cnkiId, '');
  assert.equal(row.pageUrl, 'https://kns.cnki.net/kcms2/article/abstract?v=list-only');
  const metadata = '<input id="paramdbcode" value="CJFD"/><input id="paramfilename" value="SLYK202606033"/><div class="wx-tit"><h1>一篇论文</h1></div>';
  const expected = { cnkiId: 'CJFQ.SLYK202606033', pageUrl: 'https://kns.cnki.net/kcms/detail/detail.aspx?dbcode=CJFQ&filename=SLYK202606033' };
  assert.deepEqual(await page(cnki, metadata, row.pageUrl).run('detail', { row }), expected);
  assert.deepEqual(await page(cnki, metadata, row.pageUrl).run('detail', { row: { ...row, title: '另一篇论文' } }), {});
  assert.deepEqual(await page(cnki, metadata, 'https://kns.cnki.net/kcms/detail/detail.aspx?dbcode=CJFQ&filename=OTHER').run('detail', { row }), {});
});

test('万方卡片区分作者、刊期、专业和院校，按公开编号生成单篇地址', async () => {
  const journal = '<span class="authors">董林水</span><span class="authors">任月恒</span><span>等</span><span class="periodical-title">《干旱区资源与环境》</span><span class="authors">2026年6期</span>';
  const degree = '<span class="authors">马新宇</span><span>城市规划</span><span class="org"><span>山东建筑大学</span><span>2026</span></span>';
  const markup = wanfangCard('periodical_ghqzyyhj202606012', '黄河三角洲城市绿地春夏季鸟类多样性动态研究', '期刊论文', journal) +
    wanfangCard('thesis_D04611816', '城市更新背景下洪涝适应型公园绿地系统空间优化研究', '硕士论文', degree) +
    wanfangCard('thesis_CiB_ID.1~X', '1998年绿地评价', '博士论文', '') + wanfangCard('thesis_F9', '未说明层次', '学位论文', '');
  const doc = page(wanfang, markup + '<span class="total-number">找到51,984条文献</span><div class="bottom-pagination"><span class="next">&gt;</span></div>');
  const result = await doc.run('inspect');
  assert.deepEqual([result.state, result.count, result.hasNext], ['results', 51984, true]);
  assert.deepEqual(result.rows.map(row => [row.type, row.sourceName, row.year, row.authors.map(a => a.name)]), [
    ['journal-article', '干旱区资源与环境', 2026, ['董林水', '任月恒']], ['master-thesis', '山东建筑大学', 2026, ['马新宇']],
    ['doctoral-thesis', '', null, []], ['dissertation', '', null, []] ]);
  assert.equal(result.rows[1].pageUrl, 'https://d.wanfangdata.com.cn/thesis/D04611816');
  assert.equal(result.rows[2].wanfangId, 'thesis_CiB_ID.1~X');
  assert.deepEqual([result.rows[0].abstract, result.rows[0].snippet, result.rows[0].keywords], ['', '文内使用2001年的观察结果验证模型', ['绿地']]);
  assert.equal(await doc.run('next'), true);
  assert.equal(doc.document.querySelector('.next').clicks, 1);
  assert.notEqual(result.pageKey, (await page(wanfang, wanfangCard('thesis_F9', '未说明层次', '学位论文', '')).run('inspect')).pageKey);
});

test('万方初始 1/0、零结果提示、隐藏遮罩和可见登录各有不同状态', async () => {
  const shell = '<nav>登录 / 注册</nav><div>1 / 0</div><div class="login-modal" style="display:none">账号登录</div>';
  const zero = '<div class="no-result"><p>温馨提示：</p>没有检索到数据，请检查您输入的内容是否正确</div>';
  assert.equal((await page(wanfang, shell).run('inspect')).state, 'loading');
  assert.deepEqual(await page(wanfang, shell + zero).run('inspect'), { state: 'empty', count: 0, rows: [] });
  assert.equal((await page(wanfang, zero, 'https://s.wanfangdata.com.cn/').run('inspect')).state, 'error');
  assert.equal((await page(wanfang, zero, wanfang.startUrl('另一检索词')).run('inspect')).state, 'error');
  const login = page(wanfang, zero + '<div role="dialog">个人账号登录</div>');
  assert.equal((await login.run('inspect')).state, 'verify');
  assert.deepEqual(await login.run('detail'), { state: 'verify' });
  assert.equal((await page(wanfang, '<div class="ivu-message-error">服务暂不可用</div>').run('inspect')).state, 'error');
});

test('禁用分页、错误地址和非来源记录不能触发分页或身份补全', async () => {
  assert.equal(await page(cnki, '<a id="PageNext" class="disabled">下一页</a>').run('next'), false);
  const footer = '<div class="bottom-pagination"><span class="next" aria-disabled="true">下一页</span></div>';
  assert.equal(await page(wanfang, footer).run('next'), false);
  const bad = wanfangCard('other_abc', '其他资源', '', '') + wanfangCard('thesis_../../outside', '错误编号', '论文', '');
  assert.equal((await page(wanfang, bad).run('inspect')).state, 'loading');
  const fields = wanfangDetail('<div class="doiStyle">DOI: 10.1234/VALID</div>');
  const row = { wanfangId: 'thesis_D04611816' };
  for (const url of ['https://s.wanfangdata.com.cn/thesis/D04611816', 'https://d.wanfangdata.com.cn/thesis/OTHER',
    'https://d.wanfangdata.com.cn.evil.example/thesis/D04611816', 'https://d.wanfangdata.com.cn/', 'https://d.wanfangdata.com.cn/thesis/D04611816/other']) {
    assert.deepEqual(await page(wanfang, fields, url).run('detail', { row }), {});
  }
});

test('万方详情只展开作者摘要，区分本文 DOI、参考文献和平台上线年', async () => {
  const markup = wanfangDetail(`<div class="doiStyle">DOI: 10.13448/j.cnki.jalre.2026.103</div>
    <div class="summary"><span class="item">摘要：</span><span class="text-overflow">短预览...<span class="abstractIcon" title="查看全部"/></span></div>
    <div>自动生成的内容总结。</div><div class="publish"><span class="item">在线出版日期：</span><span>2027-01-15</span></div>
    <div class="publish"><span class="item">文献发表日期：</span><span>2026-06-01</span></div>`);
  const row = { wanfangId: 'periodical_ghqzyyhj202606012' };
  const doc = page(wanfang, markup, 'https://d.wanfangdata.com.cn/periodical/ghqzyyhj202606012');
  const area = doc.document.querySelector('.summary'), button = area.querySelector('.abstractIcon');
  button.onClick = () => queueMicrotask(() => {
    button.attrs.title = '收起';
    area.querySelector('.text-overflow').parts = ['作者发表的完整摘要。', button];
    area.notify();
  });
  assert.deepEqual(await doc.run('detail', { row }), { abstract: '作者发表的完整摘要。', doi: '10.13448/j.cnki.jalre.2026.103', pubdate: '2026-06-01', year: 2026 });
  assert.equal(button.clicks, 1);
});

test('万方详情的学位年度可补缺年，始终排除论文正文年份和预览', async () => {
  const url = 'https://d.wanfangdata.com.cn/thesis/D04611816', row = { wanfangId: 'thesis_D04611816' };
  const preview = '<div class="summary"><span class="item">摘要：</span><span>根据2000年的记录...</span></div>';
  assert.deepEqual(await page(wanfang, wanfangDetail(preview), url).run('detail', { row }), {});
  const degree = '<div class="degree"><span class="item">授予学位：</span><span class="itemUrl">博士</span></div>';
  const year = '<div class="thesisYear"><span class="item">学位年度：</span><span class="itemUrl">2025</span></div>';
  assert.deepEqual(await page(wanfang, wanfangDetail(degree + year + preview), url).run('detail', { row }), { type: 'doctoral-thesis', pubdate: '2025', year: 2025 });
});

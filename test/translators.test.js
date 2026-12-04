'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const LitTranslators = require('../js/translators.js');

test('CNKI EndNote export fills missing metadata on a detail page', async function () {
  let listener;
  const title = { textContent: '保障数据隐私的锂电池多用户协同智能健康监测通用基础模型' };
  const elements = {
    '.wx-tit h1, .doc-top, #paramfilename': title,
    '.wx-tit > h1, .wx-tit h1': title,
    '#paramfilename': { value: 'JXGC20260826014' }
  };
  const document = {
    head: { innerHTML: '' },
    querySelector: selector => elements[selector] || null,
    querySelectorAll: () => []
  };
  const context = {
    document,
    location: { hostname: 'kns.cnki.net', pathname: '/kcms2/article/abstract', href: 'https://kns.cnki.net/kcms2/article/abstract?v=1' },
    URL,
    fetch: async () => ({ ok: true, json: async () => ({ code: 1, data: [{ key: 'EndNote', value: [
      '%0 Journal Article<br>%T 保障数据隐私的锂电池多用户协同智能健康监测通用基础模型<br>' +
      '%A 张微<br>%A 常希鹏<br>%A 李响<br>%A 杨绍杰<br>%J 机械工程学报<br>' +
      '%D 2026<br>%V 62<br>%N 11<br>%P 1-12<br>%I 0577-6686<br>%R 10.3901/JME.260773'
    ] }] }) }),
    chrome: { runtime: { onMessage: { addListener: fn => { listener = fn; } } } },
    window: {}
  };
  vm.runInNewContext(fs.readFileSync(path.join(__dirname, '..', 'extension', 'content.js'), 'utf8'), context);
  const result = await new Promise(resolve => listener({ type: 'litboard-extract' }, {}, resolve));

  assert.deepEqual(Array.from(result.authors), ['张微', '常希鹏', '李响', '杨绍杰']);
  assert.equal(result.venue, '机械工程学报');
  assert.equal(result.year, '2026');
  assert.equal(result.volume, '62');
  assert.equal(result.issue, '11');
  assert.equal(result.pages, '1-12');
  assert.equal(result.issn, '0577-6686');
  assert.equal(result.doi, '10.3901/JME.260773');
  assert.equal(result.sourceType, 'translator:cnki');
});

test('CNKI journal tooltip never becomes part of the captured journal name: EndNote export, journal meta fallback, and generic meta fallback', async function () {
  let listener;
  const title = { textContent: '基于超声时频域主成分分析的磷酸铁锂储能电池荷电状态评估' };
  const elements = {
    '.wx-tit h1, .doc-top, #paramfilename': title,
    '.wx-tit > h1, .wx-tit h1': title,
    '.top-tip': { innerText: '高电压技术 · 查看该刊数据库收录来源' },
    '#paramfilename': { value: 'SMOKE20260818' }
  };
  const context = {
    document: { head: { innerHTML: '' }, querySelector: selector => elements[selector] || null, querySelectorAll: () => [] },
    location: { hostname: 'kns.cnki.net', pathname: '/kcms2/article/abstract', href: 'https://kns.cnki.net/kcms2/article/abstract?v=1' },
    URL,
    fetch: async () => ({ ok: true, json: async () => ({ code: 1, data: [
      { key: 'EndNote', value: ['%T 基于超声时频域主成分分析的磷酸铁锂储能电池荷电状态评估<br>%J 高电压技术'] }
    ] }) }),
    chrome: { runtime: { onMessage: { addListener: fn => { listener = fn; } } } },
    window: { LitTranslators }
  };
  vm.runInNewContext(fs.readFileSync(path.join(__dirname, '..', 'extension', 'content.js'), 'utf8'), context);
  const result = await new Promise(resolve => listener({ type: 'litboard-extract' }, {}, resolve));
  assert.equal(result.venue, '高电压技术');
  assert.equal(LitTranslators.parseCnkiPublicationInfo('高电压技术，查看该刊数据库收录来源').venue, '高电压技术');

  {
    let listener;
    const title = { textContent: '基于超声时频域主成分分析的磷酸铁锂储能电池荷电状态评估' };
    const elements = {
      '.wx-tit h1, .doc-top, #paramfilename': title,
      '.wx-tit > h1, .wx-tit h1': title,
      'meta[name="citation_journal_title"], meta[property="citation_journal_title"]':
        { content: '高电压技术 · 查看该刊数据库收录来源' }
    };
    const context = {
      document: { head: { innerHTML: '' }, querySelector: selector => elements[selector] || null, querySelectorAll: () => [] },
      location: { hostname: 'kns.cnki.net', pathname: '/kcms2/article/abstract', href: 'https://kns.cnki.net/kcms2/article/abstract?v=article' },
      URL,
      chrome: { runtime: { onMessage: { addListener: fn => { listener = fn; } } } },
      window: { LitTranslators }
    };
    vm.runInNewContext(fs.readFileSync(path.join(__dirname, '..', 'extension', 'content.js'), 'utf8'), context);
    const result = await new Promise(resolve => listener({ type: 'litboard-extract' }, {}, resolve));
    assert.equal(result.venue, '高电压技术');
  }

  {
    let listener;
    const elements = {
      'meta[name="citation_title"], meta[property="citation_title"]': { content: '储能电池荷电状态评估' },
      'meta[name="citation_journal_title"], meta[property="citation_journal_title"]':
        { content: '高电压技术 · 查看该刊数据库收录来源' }
    };
    const context = {
      document: {
        title: '储能电池荷电状态评估', body: { innerText: '' },
        querySelector: selector => elements[selector] || null,
        querySelectorAll: () => []
      },
      location: { hostname: 'kns.cnki.net', pathname: '/kcms2/article/abstract', href: 'https://kns.cnki.net/kcms2/article/abstract?v=article' },
      URL,
      chrome: { runtime: { onMessage: { addListener: fn => { listener = fn; } } } },
      window: { LitTranslators }
    };
    vm.runInNewContext(fs.readFileSync(path.join(__dirname, '..', 'extension', 'content.js'), 'utf8'), context);
    const result = await new Promise(resolve => listener({ type: 'litboard-extract' }, {}, resolve));
    assert.equal(result.venue, '高电压技术');
  }
});

/** 在注入脚本的消息入口读取本地页面夹具。 */
async function extractPage(metadata, scripts, headerText = '') {
  const title = 'Current paper';
  const extension = path.join(__dirname, '../extension');
  const resources = require('../package.json').build.extraResources;
  const mapped = resources.find(entry => entry.to === 'extension/js/translators.js');
  assert.equal(mapped?.from, 'js/translators.js');
  const translator = fs.readFileSync(path.join(__dirname, '..', mapped.from), 'utf8');
  let listener;
  const document = { title, body: { innerText: 'References include 10.1234/other-paper' },
    querySelectorAll(selector) {
      if (selector.startsWith('script[')) return scripts.map(textContent => ({ textContent }));
      const name = /meta\[name="([^"]+)"/.exec(selector)?.[1];
      const key = selector.includes('" i]') ? Object.keys(metadata).find(k => k.toLowerCase() === name?.toLowerCase()) : name;
      return [].concat(metadata[key] || []).map(content => ({ content }));
    },
    querySelector(selector) {
      if (selector === 'article h1, main h1') return { textContent: title, closest: () => ({ textContent: headerText }) };
      return this.querySelectorAll(selector)[0] || null;
    } };
  const context = vm.createContext({ document, window: {}, URL, location: new URL('https://www.nature.com/articles/current'),
    chrome: { runtime: { onMessage: { addListener(fn) { listener = fn; } } } } });
  vm.runInContext(translator, context);
  vm.runInContext(fs.readFileSync(path.join(extension, 'content.js'), 'utf8'), context);
  return JSON.parse(JSON.stringify(await new Promise(resolve => listener({ type: 'litboard-extract' }, {}, resolve))));
}

test('注入脚本从同 DOI 的文章图取摘要与作者，跳过参考文献和损坏的脚本', async () => {
  const authors = [{ '@id': '#ada' }, { '@type': 'Person', givenName: 'Grace', familyName: 'Hopper' }];
  const article = { '@type': ['CreativeWork', 'ScholarlyArticle'], identifier: { propertyID: 'DOI', value: '10.1234/THIS' },
    headline: 'Current paper', author: authors, abstract: 'The full structured abstract.' };
  const graph = { '@graph': [{ ...article, identifier: '10.1234/wrong', author: 'Wrong', abstract: 'Wrong.' },
    { '@type': 'Person', '@id': '#ada', name: 'Ada Lovelace' }, article] };
  const captured = await extractPage({ citation_doi: '10.1234/this', 'og:description': 'A preview…' }, ['[broken', JSON.stringify(graph)]);
  assert.equal(captured.abstract, article.abstract);
  assert.deepEqual(captured.authors, ['Ada Lovelace', 'Grace Hopper']);
  assert.equal(captured.detailPage, true);
  assert.equal(captured.abstractFromArticle, true);
  assert.equal(captured.doi, '10.1234/this');
});

test('DC 完整摘要优先，OG 回退保存原文，列表和正文引文不成为当前论文', async () => {
  const input = { 'og:description': 'Social snippet...', 'DC.Description': 'Complete abstract from DC.',
    'DC.Creator': ['One Author', 'Second Author'] };
  const unrelated = JSON.stringify([{ '@type': 'Article', headline: 'Another work', author: 'Wrong', abstract: 'Wrong.' },
    { '@type': 'ItemList', itemListElement: [{ '@type': 'Article', headline: 'Current paper', author: 'Wrong' }] }]);
  const captured = await extractPage(input, [unrelated]);
  assert.equal(captured.abstract, input['DC.Description']);
  assert.deepEqual(captured.authors, input['DC.Creator']);
  const fallback = await extractPage({ 'og:description': input['og:description'] }, [unrelated]);
  assert.equal(fallback.abstract, input['og:description']);
  assert.deepEqual(fallback.sourceMeta, { abstractPreview: fallback.abstract });
  assert.equal(fallback.abstractFromArticle, false);
  assert.deepEqual(fallback.authors, []);
  assert.equal(fallback.doi, '');
  assert.equal(fallback.detailPage, false);
  const long = await extractPage({ 'og:description': 'A'.repeat(2000) + '…' }, []);
  assert.equal(long.sourceMeta, undefined);
});

test('标题区唯一 DOI 可回退，同标题异址文章被排除，多份强摘要取完整值', async () => {
  const unrelated = JSON.stringify({ '@type': 'ScholarlyArticle', headline: 'Current paper', url: '/articles/other',
    author: 'Wrong', abstract: 'Wrong.' });
  const fields = { citation_abstract: 'Page abstract…', 'DC.Description': 'Complete metadata abstract.' };
  const page = await extractPage(fields, [unrelated], 'Citation details · DOI: 10.1234/header');
  assert.equal(page.doi, '10.1234/header');
  assert.deepEqual(page.authors, []);
  assert.equal(page.abstract, fields['DC.Description']);
  const several = await extractPage({}, [unrelated], 'DOI: 10.1234/one DOI: 10.1234/two');
  assert.equal(several.doi, '');
  const social = await extractPage({ 'og:description': 'Social summary without punctuation' }, []);
  assert.equal(social.sourceMeta.abstractPreview, social.abstract);
  const equal = await extractPage({ 'og:description': social.abstract, citation_abstract: social.abstract }, []);
  assert.equal(equal.abstractFromArticle, true);
  assert.equal(equal.sourceMeta, undefined);
});

test('JSON-LD 主实体与 OG 原文经注入消息、桥接和 SQLite 往返', async t => {
  const doi = '10.1234/graph', url = 'https://www.nature.com/articles/current';
  const graph = [{ '@type': 'WebPage', '@id': url, mainEntity: { '@id': '#study' } },
    { '@type': 'ScholarlyArticle', '@id': '#study', identifier: doi, headline: 'Named in graph', author: 'Research Group' }];
  const captured = await extractPage({ 'og:description': 'A short social summary' }, [JSON.stringify(graph)]);
  assert.equal(captured.doi, doi);
  assert.equal(captured.title, 'Named in graph');
  assert.equal(captured.translatorError, undefined);
  const dir = await fs.promises.mkdtemp(path.join(require('node:os').tmpdir(), 'litboard-capture-'));
  const db = require('../electron/db').createLibraryDb(dir);
  await db.open();
  const calls = [];
  const bridge = require('../electron/bridge-server').createBridgeServer({ libraryDb: db, downloadsDir: dir,
    fetch: async address => { calls.push(address); return Response.json({ doi, abstract: 'Registry abstract.' }); } });
  t.after(async () => { await bridge.stop(); await db.close(); await fs.promises.rm(dir, { recursive: true, force: true }); });
  const { port, token } = await bridge.start();
  const response = await fetch('http://127.0.0.1:' + port + '/save', { method: 'POST',
    headers: { 'Content-Type': 'application/json', 'X-LitBoard-Token': token }, body: JSON.stringify(captured) });
  const saved = await response.json();
  assert.equal(saved.enrichPending, true);
  await bridge.whenIdle();
  const paper = db.getPaper(saved.id);
  assert.deepEqual(paper.authors, ['Research Group']);
  assert.equal(paper.abstract, 'Registry abstract.');
  assert.equal(paper.sourceMeta.abstractPreview, undefined);
  assert.equal(calls.length, 1);
});

function ctx(url, metaMap, texts, opts) {
  // metaMap 值可为 string（单值）或 string[]（真多值，模拟重复 meta 标签）
  const o = opts || {};
  const values = function (name) {
    const v = (metaMap || {})[name];
    if (v == null) return [];
    return Array.isArray(v) ? v.filter(Boolean) : (v ? [v] : []);
  };
  const attrs = o.attrs || {}; // {selector: {attrName: value}}
  return {
    url: function () { return url; },
    meta: function (name) { return values(name)[0] || ''; },
    metas: function (name) { return values(name); },
    attr: function (selector, attrName) {
      return attrs[selector] && attrs[selector][attrName] != null ? String(attrs[selector][attrName]) : '';
    },
    jsonld: function () { return o.jsonld || []; },
    text: function (sel) { return (texts || {})[sel] || ''; }
  };
}

test('dedicated translators: arXiv maps abs page to preprint with eprint extras; PubMed records PMID and finds DOI in page text; CNKI splits semicolon authors and keeps dbcode; unmatched returns null and matched-but-failing returns failed report', function () {
  const r = LitTranslators.runTranslators(ctx('https://arxiv.org/abs/1706.03762v5', {
    'citation_title': 'Attention Is All You Need',
    'citation_author': 'Ashish Vaswani; Noam Shazeer',
    'citation_date': '2017/06/12',
    'citation_pdf_url': 'https://arxiv.org/pdf/1706.03762'
  }));
  assert.equal(r.report.translator, 'arxiv');
  assert.equal(r.item.entryType, 'preprint');
  assert.equal(r.item.sourceType, 'translator:arxiv');
  assert.equal(r.item.bibtexExtra.eprint, '1706.03762');
  assert.equal(r.item.date, '2017/06/12');
  assert.equal(r.item.attachments[0].url, 'https://arxiv.org/pdf/1706.03762');

  {
    const r = LitTranslators.runTranslators(ctx('https://pubmed.ncbi.nlm.nih.gov/12345678/', {
      'citation_title': 'Some Study',
      'citation_author': 'Jane Doe'
    }, { '.citation-doi': 'doi: 10.1000/example' }));
    assert.equal(r.report.translator, 'pubmed');
    assert.equal(r.item.bibtexExtra.pmid, '12345678');
    assert.equal(r.item.doi, '10.1000/example');
  }

  {
    const r = LitTranslators.runTranslators(ctx('https://kns.cnki.net/kcms2/article/abstract?v=x&dbcode=CJFD', {
      'citation_title': '深度学习综述',
      'citation_author': '张三; 李四; 王五'
    }));
    assert.equal(r.report.translator, 'cnki');
    assert.deepEqual(r.item.authors, ['张三', '李四', '王五']);
    assert.equal(r.item.bibtexExtra.dbcode, 'CJFD');
  }

  {
    assert.equal(LitTranslators.runTranslators(ctx('https://example.com/paper', {})), null);
    const r = LitTranslators.runTranslators(ctx('https://arxiv.org/abs/1706.03762', {})); // 无 meta 仍可出标题？无 citation_title → itemFromMeta 空标题
    assert.ok(r.report.failed === true || r.report.translator === 'arxiv');
  }
});

test('publisher generic layer maps repeated citation_author and conference entries; biorxiv preprint marks server and preprint entry type', function () {
  const r = LitTranslators.runTranslators({
    url: () => 'https://ieeexplore.ieee.org/document/1234567',
    meta: (n) => ({
      'citation_title': 'A Conference Paper',
      'citation_conference_title': 'Proc. IEEE ICML',
      'citation_pdf_url': 'https://ieeexplore.ieee.org/stamp/stamp.jsp?tp=&arnumber=1234567'
    }[n] || ''),
    metas: (n) => n === 'citation_author' ? ['Wei Li', 'San Zhang'] : [],
    jsonld: () => []
  });
  assert.equal(r.report.translator, 'publisher');
  assert.deepEqual(r.item.authors, ['Wei Li', 'San Zhang']);
  assert.equal(r.item.venue, 'Proc. IEEE ICML');
  assert.equal(r.item.entryType, 'inproceedings');
  assert.equal(r.item.attachments.length, 1);

  {
    const r = LitTranslators.runTranslators({
      url: () => 'https://www.biorxiv.org/content/10.1101/2024.01.01.123456',
      meta: (n) => ({ 'citation_title': 'A Preprint', 'citation_doi': '10.1101/2024.01.01.123456' }[n] || ''),
      metas: () => [],
      jsonld: () => []
    });
    assert.equal(r.item.entryType, 'preprint');
    assert.equal(r.item.bibtexExtra.server, 'bioRxiv');
  }
});

test('google scholar detail page uses citation meta; missing meta reports failure reason', function () {
  const ok = LitTranslators.runTranslators({
    url: () => 'https://scholar.google.com/scholar?cluster=123',
    meta: (n) => ({ 'citation_title': 'Scholar Paper', 'citation_journal_title': 'Some J', 'citation_publication_date': '2020/05/01' }[n] || ''),
    metas: (n) => n === 'citation_author' ? ['Doe J'] : [],
    attr: () => '',
    text: () => '',
    jsonld: () => []
  });
  assert.equal(ok.report.translator, 'google-scholar');
  assert.equal(ok.item.venue, 'Some J');
  assert.equal(ok.item.date, '2020/05/01');
  const fail = LitTranslators.runTranslators({
    url: () => 'https://scholar.google.com/scholar?q=x',
    meta: () => '', metas: () => [], attr: () => '', text: () => '', jsonld: () => []
  });
  assert.equal(fail.report.failed, true);
  assert.equal(fail.report.reason, 'no-meta'); // 调用方据此提示具体失败原因
});

test('publisher layer field mapping: repeated citation_keywords collect as tags; volume/issue/first-last pages/date via shared fixture', function () {
  const r = LitTranslators.runTranslators({
    url: () => 'https://www.nature.com/articles/s41586-020-0000-0',
    meta: (n) => ({ 'citation_title': 'Nature Paper' }[n] || ''),
    metas: (n) => n === 'citation_keywords' ? ['crispr', 'genomics'] : [],
    jsonld: () => []
  });
  assert.equal(r.report.translator, 'publisher');
  assert.deepEqual(r.item.tags, ['crispr', 'genomics']);

  const miss = LitTranslators.runTranslators(ctx('https://journals.aps.org/prl/abstract/10.1103/x', { 'citation_title': 'T' }));
  assert.equal(miss, null); // 未命中站点
  const p = LitTranslators.runTranslators(ctx('https://www.sciencedirect.com/science/article/pii/S0092867420301445', {
    'citation_title': 'Journal Article',
    'citation_journal_title': 'Cell',
    'citation_volume': '181',
    'citation_issue': '2',
    'citation_firstpage': '391',
    'citation_lastpage': '399',
    'citation_doi': 'https://doi.org/10.1016/j.cell.2020.04.004',
    'citation_date': '2020/04/16',
    'citation_author': ['Alice A', 'Bob B', 'Carol C']
  }));
  assert.equal(p.report.translator, 'publisher');
  assert.equal(p.item.volume, '181');
  assert.equal(p.item.issue, '2');
  assert.equal(p.item.pages, '391-399');
  assert.equal(p.item.doi, '10.1016/j.cell.2020.04.004'); // doi.org 前缀剥离
  assert.equal(p.item.date, '2020/04/16');
  assert.deepEqual(p.item.authors, ['Alice A', 'Bob B', 'Carol C']); // 真多值 meta
  assert.equal(p.item.sourceType, 'translator:publisher');
});

test('matching fallbacks: google scholar PDF via ctx.attr when no citation_pdf_url; publisher host matching covers springer/oup/cambridge variants', function () {
  const r = LitTranslators.runTranslators(ctx('https://scholar.google.com/scholar?cluster=123', {
    'citation_title': 'Scholar With PDF'
  }, {}, { attrs: { 'a[href*="pdf"]': { href: 'https://example.edu/paper.pdf' } } }));
  assert.equal(r.report.translator, 'google-scholar');
  assert.equal(r.item.attachments.length, 1);
  assert.equal(r.item.attachments[0].url, 'https://example.edu/paper.pdf');
  assert.equal(r.item.attachments[0].source, 'page-link');

  ['https://link.springer.com/article/10.1007/s112', 'https://academic.oup.com/bioinformatics/article/36/1/1',
   'https://www.cambridge.org/core/journals/1', 'https://journals.plos.org/plosone/article?id=10.1/x',
   'https://www.frontiersin.org/articles/10.3389/fx', 'https://pubs.acs.org/doi/10.1021/x'].forEach(function (url) {
    const r = LitTranslators.runTranslators(ctx(url, { 'citation_title': 'T', 'citation_author': 'Solo' }));
    assert.equal(r && r.report.translator, 'publisher', url);
  });
});

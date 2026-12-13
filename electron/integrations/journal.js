/* """期刊分级查询和连接测试。""" */
'use strict';

/** 绑定当前实例的运行依赖。 */
function create({ request, decrypt, loadRawConfig }) {
  async function requestScigreat(apiKey, input) {
    const query = {};
    const issn = Array.isArray(input && input.issn) ? input.issn : [];
    const journal = String(input && input.journal || '').trim();
    if (issn.length) query.issn = issn.map(function (value) { return String(value).trim(); }).filter(Boolean);
    if (journal) query.journal = [journal];
    if (!query.issn && !query.journal) throw new Error('请提供期刊名称或 ISSN');
    const response = await request('https://api.scigreat.com/info/getrank', {
      method: 'POST',
      headers: { Authorization: 'Bearer ' + apiKey, 'Content-Type': 'application/json' },
      body: JSON.stringify([query])
    });
    const body = await response.text();
    let data = {};
    try { data = body ? JSON.parse(body) : {}; } catch (error) { throw new Error('SciGreat 返回了无效 JSON'); }
    if (!response.ok || (data.code != null && Number(data.code) !== 200)) {
      throw new Error(data.message || data.status || ('SciGreat 请求失败（' + response.status + '）'));
    }
    return data;
  }

  async function getScigreatRank(input) {
    const config = await loadRawConfig();
    const apiKey = decrypt(config.scigreatApiKey);
    if (!apiKey) throw new Error('请先在 设置 → 集成与服务 中填写 SciGreat API Key');
    return requestScigreat(apiKey, input || {});
  }

  async function testScigreatConnection(input) {
    const config = await loadRawConfig();
    const apiKey = input && input.scigreatApiKey ? String(input.scigreatApiKey) : decrypt(config.scigreatApiKey);
    if (!apiKey) throw new Error('请填写 SciGreat API Key');
    return requestScigreat(apiKey, { journal: String(input && input.journal || 'Nature') });
  }

  // ---- EasyScholar 期刊等级查询（https://www.easyscholar.cc/open/getPublicationRank）----
  // 官方限制：GET、免登录、免费开放、每秒最多 2 次请求；期刊名需 encodeURIComponent 编码。
  let easyscholarPace = Promise.resolve();
  function pacedEasyscholar(url) {
    const run = easyscholarPace.then(function () {
      return new Promise(function (resolve) { setTimeout(resolve, 500); })
        .then(function () { return request(url); });
    });
    easyscholarPace = run.catch(function () {});  // 单次失败不中断后续节奏
    return run;
  }
  function easyscholarUrl(apiKey, journal) {
    return 'https://www.easyscholar.cc/open/getPublicationRank?secretKey=' +
      encodeURIComponent(apiKey) + '&publicationName=' + encodeURIComponent(String(journal || '').trim());
  }
  async function requestEasyscholar(apiKey, journal) {
    if (!apiKey) throw new Error('请填写 EasyScholar SecretKey');
    if (!String(journal || '').trim()) throw new Error('请提供期刊名称');
    const response = await pacedEasyscholar(easyscholarUrl(apiKey, journal));
    const body = await response.text();
    let data = null;
    try { data = body ? JSON.parse(body) : null; } catch (error) { throw new Error('EasyScholar 返回了无效 JSON'); }
    if (data && Number(data.code) === 200 && data.data && typeof data.data === 'object') return data;
    throw new Error((data && data.msg) || ('EasyScholar 请求失败（' + response.status + '）'));
  }

  function resolveRankProvider(raw, input) {
    const requested = String(input && input.rankProvider || '');
    if (requested === 'easyscholar' || requested === 'scigreat') return requested;
    return raw && raw.rankProvider === 'easyscholar' ? 'easyscholar' : 'scigreat';
  }

  // 统一入口：按配置/入参的 provider 路由到 SciGreat 或 EasyScholar
  async function getJournalRank(input) {
    const config = await loadRawConfig();
    const provider = resolveRankProvider(config, input);
    if (provider === 'easyscholar') {
      const apiKey = input && input.easyscholarApiKey
        ? String(input.easyscholarApiKey) : decrypt(config.easyscholarApiKey);
      if (!apiKey) throw new Error('请先在设置中填写 EasyScholar SecretKey');
      return requestEasyscholar(apiKey, String(input && input.journal || ''));
    }
    return getScigreatRank(input);
  }

  async function testJournalRankConnection(input) {
    const config = await loadRawConfig();
    const provider = resolveRankProvider(config, input);
    const journal = String(input && input.journal || 'Nature');
    if (provider === 'easyscholar') {
      const apiKey = input && input.easyscholarApiKey
        ? String(input.easyscholarApiKey) : decrypt(config.easyscholarApiKey);
      if (!apiKey) throw new Error('请填写 EasyScholar SecretKey');
      const response = await requestEasyscholar(apiKey, journal);
      return { provider: 'easyscholar', code: response.code, data: response.data };
    }
    const response = await testScigreatConnection(input);
    return { provider: 'scigreat', results: response.results || [] };
  }

  return { getScigreatRank, testScigreatConnection, resolveRankProvider, getJournalRank,
    testJournalRankConnection };
}

module.exports = { create };

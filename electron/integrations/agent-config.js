/* """调研和助手运行时配置。""" */
'use strict';
const LitAgentCfg = require('../../js/agentcfg.js');

/** 绑定当前实例的运行依赖。 */
function create({ AGENT_DIALECTS, decrypt, loadRawConfig, saveConfig }) {
  /* 调研助手运行时配置：主进程内部使用（含解密后的 Key），不回渲染层。
   * 与划词翻译凭据完全独立——AI 助手 / OpenAlex 检索各有各的 Key。
   * AI 助手三项取「当前生效服务商」（配置文件里的扁平字段即它的镜像，这里直接从清单解，
   * 免得读到配置文件被外部工具改坏后的残留值）。 */
  async function getResearchRuntimeConfig() {
    const raw = await loadRawConfig();
    const agentActive = LitAgentCfg.activeProvider(LitAgentCfg.normalizeConfig(raw));
    return {
      agentBaseUrl: String(agentActive.baseUrl || '').trim(),
      agentModel: String(agentActive.activeModel || '').trim(),
      agentApiDialect: AGENT_DIALECTS.indexOf(agentActive.dialect) >= 0 ? agentActive.dialect : '',
      agentApiKey: agentActive.apiKey ? decrypt(agentActive.apiKey) : '',
      // 向量模型（调研库向量专用；未配置时由 js/embedcfg.js 回退到上面的 AI 助手端点）
      embedProvider: String(raw.embedProvider || '').trim(),
      embedBaseUrl: String(raw.embedBaseUrl || '').trim(),
      embedModel: String(raw.embedModel || '').trim(),
      embedApiKey: decrypt(raw.embedApiKey),
      openalexEmail: String(raw.openalexEmail || '').trim(),
      openalexApiKey: decrypt(raw.openalexApiKey),
      elsevierApiKey: decrypt(raw.elsevierApiKey),
      tinyfishApiKey: decrypt(raw.tinyfishApiKey),
      semanticscholarApiKey: decrypt(raw.semanticscholarApiKey)
    };
  }

  /** 按 id 取某个服务商的运行期凭据（设置页「测试连接 / 拉取模型」用；用户没重填 Key 时
   *  也要能测，故由主进程解自己存的那把）。返回 null 表示 id 不存在。 */
  async function getAgentProviderRuntime(id) {
    const wanted = String(id == null ? '' : id).trim();
    if (!wanted) return null;
    const raw = await loadRawConfig();
    const cfg = LitAgentCfg.normalizeConfig(raw);
    const found = cfg.providers.filter(function (p) { return p.id === wanted; })[0];
    if (!found) return null;
    return {
      id: found.id,
      name: found.name,
      baseUrl: found.baseUrl,
      dialect: found.dialect,
      model: found.activeModel,
      models: found.models.slice(),
      apiKey: found.apiKey ? decrypt(found.apiKey) : ''
    };
  }

  /** 仅供用户显式「查看 / 复制」的按需解密入口；常规 getConfig 永不返回完整凭据。 */
  async function revealSecret(input) {
    const request = input || {};
    const kind = String(request.kind || '').trim();
    const raw = await loadRawConfig();
    const fields = {
      translator: 'translatorApiKey', scigreat: 'scigreatApiKey', easyscholar: 'easyscholarApiKey',
      openalex: 'openalexApiKey', elsevier: 'elsevierApiKey', tinyfish: 'tinyfishApiKey', embed: 'embedApiKey'
    };
    if (kind === 'agent') {
      const providerId = String(request.providerId || '').trim();
      const provider = LitAgentCfg.normalizeConfig(raw).providers.filter(function (item) { return item.id === providerId; })[0];
      return provider && provider.apiKey ? decrypt(provider.apiKey) : '';
    }
    return fields[kind] ? decrypt(raw[fields[kind]]) : '';
  }

  /** 对话面板底部切换服务商 / 模型（不打开设置即生效）：只改选中项，凭据原样保留 */
  async function setAgentSelection(input) {
    const req = input || {};
    const raw = await loadRawConfig();
    const cfg = LitAgentCfg.normalizeConfig(raw);
    const picked = LitAgentCfg.selectModel(cfg, req.providerId, req.model);
    return saveConfig({
      // 不带 apiKey：合并按 id 沿用已存的密文，避免把密文当明文二次加密
      agentProviders: picked.providers.map(function (p) {
        return {
          id: p.id, name: p.name, baseUrl: p.baseUrl, dialect: p.dialect,
          models: p.models, activeModel: p.activeModel
        };
      }),
      agentActiveProviderId: picked.activeId
    });
  }

  return { getResearchRuntimeConfig, getAgentProviderRuntime, revealSecret, setAgentSelection };
}

module.exports = { create };

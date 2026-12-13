/* """向量配置、服务商列表与模型草稿。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).providerList = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, $, esc, secretInputValue } = ports;

  /** 向量模型来源提示：如实说明「调研库向量当前用谁的端点与 Key」。
   * 解析规则与主进程同一份（js/embedcfg.js），所以这里显示什么，实际就发什么。 */
  function refreshEmbedSourceHint() {
    var target = $('#sync-embed-source');
    if (!target || !window.LitEmbedCfg) return;
    var pendingKey = secretInputValue('sync-embed-api-key');
    var known = ports.integrationConfig || {};
    var target_ = LitEmbedCfg.resolveTarget({
      embedProvider: $('#sync-embed-provider') ? $('#sync-embed-provider').value : '',
      embedBaseUrl: $('#sync-embed-base-url') ? $('#sync-embed-base-url').value.trim() : '',
      embedApiKey: pendingKey || (known.hasEmbedApiKey ? 'set' : ''),
      embedModel: $('#sync-embed-model') ? $('#sync-embed-model').value.trim() : '',
      agentBaseUrl: known.agentBaseUrl || '',
      agentApiKey: known.hasAgentApiKey ? 'set' : ''
    });
    if (!target_.ok) { target.textContent = T(target_.reason); return; }
    if (target_.source === 'configured') {
      target.textContent = T('调研库向量将使用上面这套独立配置：{url}', { url: embedEndpointOf(target_.baseUrl) });
      return;
    }
    target.textContent = T('未填独立的 Base URL / API Key：调研库向量沿用 AI 助手端点 {url}（模型 {model}）', {
      url: embedEndpointOf(target_.baseUrl), model: target_.model
    });
  }

  /** 嵌入端点推导复用协议层的规则（去掉尾段再拼 /embeddings），避免设置页与实际发包地址不一致 */
  function embedEndpointOf(baseUrl) {
    if (window.LitAgentProto) return LitAgentProto.embeddingsEndpointFor(baseUrl);
    return String(baseUrl || '').replace(/\/+$/, '') + '/embeddings';
  }

  /* ===== AI 调研助手（一期）：设置区绑定与抽屉初始化 ===== */
  /** 接口格式提示：如实显示「当前 Base URL + 模型名会按哪种协议、发到哪个地址」。
   * 配 opencode / anthropic 兼容端点时最容易踩的坑就是「URL 看着对、协议不对」。 */
  function refreshAgentDialectHint() {
    var target = $('#agent-p-dialect-hint');
    if (!target) return;
    var base = $('#agent-p-base-url') ? $('#agent-p-base-url').value.trim() : '';
    if (!base || !window.LitAgentProto) {
      target.textContent = T('填好 Base URL 后会显示实际使用的接口协议与请求地址');
      return;
    }
    var provider = agentProviderDraft(ports.agentProviderSelected);
    var dialect = LitAgentProto.detectDialect(base, {
      dialect: $('#agent-p-dialect') ? $('#agent-p-dialect').value : '',
      model: (provider && provider.activeModel) || ''
    });
    // 协议名是专有名词（与品牌名同例：界面语言 ≠ 协议名），不进词典
    var labels = {
      chat: 'OpenAI Chat Completions',
      responses: 'OpenAI Responses',
      messages: 'Anthropic Messages'
    };
    target.textContent = T('将按 {dialect} 发包：{url}', {
      dialect: labels[dialect] || dialect,
      url: LitAgentProto.endpointFor(base, dialect)
    });
  }

  /* ===== AI 助手「模型与服务商」（设置 → 集成与服务 → AI 助手） =====
   * 配置语义全在 js/agentcfg.js（浏览器/Node 共用纯函数）；这里只维护**草稿**：
   * 服务商清单 + 当前选中项 + 详情区正在编辑的那一个。任何改动都走既有的自动保存
   * 通道（syncFormValue → integrations:save-config），主进程按 id 合并 Key
   * （非空 = 更新，留空/缺省 = 保持原值），所以清单里的 Key 只在用户重填时进草稿。 */
  var AGENT_PRESET_HINTS = {          // 选预设时顺手填进「添加模型」输入框的建议值（不落配置）
    'https://opencode.ai/zen/go/v1': 'deepseek-flash',
    'https://opencode.ai/zen/v1': 'deepseek-flash',
    'https://api.openai.com/v1': 'gpt-5',
    'https://api.anthropic.com': 'claude-sonnet-4-5',
    'https://api.deepseek.com': 'deepseek-flash',
    'https://api.deepseek.com/anthropic': 'deepseek-flash',
    'https://api.moonshot.cn/v1': 'kimi-k2.7-code',
    'https://api.kimi.com/coding/v1': 'kimi-for-coding',
    'https://api.xiaomimimo.com/v1': 'mimo-v2.6-pro',
    'https://open.bigmodel.cn/api/paas/v4': 'glm-5.2',
    'https://open.bigmodel.cn/api/anthropic': 'glm-5.2',
    'https://api.z.ai/api/anthropic': 'glm-5.2',
    'https://dashscope.aliyuncs.com/compatible-mode/v1': 'qwen-plus',
    'http://localhost:11434/v1': 'qwen3'
  };

  function agentCfgMod() { return window.LitAgentCfg || null; }

  /** Base URL 预设（每次渲染时构造：标签随界面语言即时变化）。
   *  纯品牌名不包 T()——界面语言 ≠ 品牌名。 */
  function agentPresetOptions() {
    return [
      { value: 'https://opencode.ai/zen/go/v1', label: T('OpenCode Go（订阅套餐）') },
      { value: 'https://opencode.ai/zen/v1', label: 'OpenCode Zen' },
      { value: 'https://api.openai.com/v1', label: 'OpenAI' },
      { value: 'https://api.anthropic.com', label: 'Anthropic (Claude)' },
      { value: 'https://api.deepseek.com', label: 'DeepSeek' },
      { value: 'https://api.deepseek.com/anthropic', label: T('DeepSeek（Anthropic 兼容）') },
      { value: 'https://api.moonshot.cn/v1', label: T('Kimi（Moonshot）') },
      { value: 'https://api.kimi.com/coding/v1', label: T('Kimi Code（编程订阅）') },
      { value: 'https://api.xiaomimimo.com/v1', label: T('小米 MiMo') },
      { value: 'https://open.bigmodel.cn/api/paas/v4', label: T('智谱 GLM') },
      { value: 'https://open.bigmodel.cn/api/anthropic', label: T('智谱 GLM（Anthropic 兼容）') },
      { value: 'https://api.z.ai/api/anthropic', label: T('Z.ai（Anthropic 兼容）') },
      { value: 'https://dashscope.aliyuncs.com/compatible-mode/v1', label: T('通义千问（DashScope）') },
      { value: 'https://openrouter.ai/api/v1', label: 'OpenRouter' },
      { value: 'https://api.siliconflow.cn/v1', label: T('硅基流动 SiliconFlow') },
      { value: 'http://localhost:11434/v1', label: T('本地 ollama') }
    ];
  }

  /** 从配置装载草稿（打开设置、或非自动保存成功后回填） */
  function loadAgentProviders(config) {
    var mod = agentCfgMod();
    if (!mod) { ports.agentProvidersDraft = null; return; }
    var cfg = mod.normalizeConfig(config || {});
    ports.agentProvidersDraft = cfg.providers;
    ports.agentProvidersActiveId = cfg.activeId;
    if (!agentProviderDraft(ports.agentProviderSelected)) ports.agentProviderSelected = cfg.activeId;
    renderAgentProviderList();
    ports.renderAgentProviderDetail();
  }

  function agentProviderDraft(id) {
    return (ports.agentProvidersDraft || []).filter(function (p) { return p.id === id; })[0] || null;
  }

  /** 提交给主进程的清单：只在用户重填过 Key 时带上明文（主进程加密后落盘） */
  function agentProvidersForForm() {
    if (!ports.agentProvidersDraft) return undefined;
    return ports.agentProvidersDraft.map(function (p) {
      var out = {
        id: p.id, name: p.name, baseUrl: p.baseUrl, dialect: p.dialect,
        models: (p.models || []).slice(), activeModel: p.activeModel
      };
      if (p.apiKey) out.apiKey = p.apiKey;
      return out;
    });
  }

  /** 保存成功后：草稿里的明文已落盘，就地清掉（输入框没焦点时才清，免得打断正在输入的人） */
  function afterAgentProvidersSaved() {
    (ports.agentProvidersDraft || []).forEach(function (p) {
      if (!p.apiKey) return;
      p.hasApiKey = true;
      if ($('#agent-p-api-key') && document.activeElement !== $('#agent-p-api-key')) $('#agent-p-api-key').value = '';
      delete p.apiKey;
    });
    renderAgentProviderList();
    var input = $('#agent-p-api-key');
    var provider = agentProviderDraft(ports.agentProviderSelected);
    if (input && provider && !input.value) input.placeholder = agentKeyPlaceholder(provider);
  }

  function agentKeyPlaceholder(provider) {
    return provider && (provider.hasApiKey || provider.apiKey)
      ? T('已保存 Key（留空则保持不变）')
      : T('粘贴 API Key');
  }

  function agentProviderLabelOf(provider) {
    var mod = agentCfgMod();
    var label = mod ? mod.providerLabel(provider, window.LitAgentProto) : '';
    return label || T('未命名服务商');
  }

  function renderAgentProviderList() {
    var host = $('#agent-provider-items');
    if (!host || !ports.agentProvidersDraft) return;
    var mod = agentCfgMod();
    host.innerHTML = '';
    ports.agentProvidersDraft.forEach(function (provider) {
      var row = document.createElement('button');
      row.type = 'button';
      row.className = 'agent-provider-row' + (provider.id === ports.agentProviderSelected ? ' active' : '');
      row.title = provider.baseUrl || T('未填写 Base URL');
      var status = mod ? mod.providerStatus(provider) : 'empty';
      row.innerHTML = '<span class="agent-provider-dot ' + status + '" aria-hidden="true"></span>' +
        '<span class="agent-provider-name">' + esc(agentProviderLabelOf(provider)) + '</span>' +
        (provider.id === ports.agentProvidersActiveId
          ? '<span class="agent-provider-current">' + esc(T('当前')) + '</span>' : '');
      row.addEventListener('click', function () {
        ports.agentProviderSelected = provider.id;
        renderAgentProviderList();
        ports.renderAgentProviderDetail();
      });
      host.appendChild(row);
    });
  }

  function renderAgentModelList(provider) {
    var host = $('#agent-p-models');
    if (!host) return;
    host.innerHTML = '';
    if (!(provider.models || []).length) {
      var empty = document.createElement('div');
      empty.className = 'agent-model-empty';
      empty.textContent = T('还没有模型：填一个模型名点「添加模型」，或点「拉取模型」从端点取回清单。');
      host.appendChild(empty);
      return;
    }
    provider.models.forEach(function (model) {
      var row = document.createElement('div');
      row.className = 'agent-model-row' + (provider.activeModel === model ? ' active' : '');
      var pick = document.createElement('button');
      pick.type = 'button';
      pick.className = 'agent-model-pick';
      pick.title = T('点选即设为当前使用的模型');
      pick.innerHTML = '<span class="agent-model-radio" aria-hidden="true"></span><span class="agent-model-id">' +
        esc(model) + '</span>' +
        (provider.activeModel === model
          ? '<span class="agent-model-badge">' + esc(provider.id === ports.agentProvidersActiveId ? T('当前') : T('待启用')) + '</span>'
          : '');
      pick.addEventListener('click', function () { ports.selectAgentModel(provider.id, model); });
      var remove = document.createElement('button');
      remove.type = 'button';
      remove.className = 'btn btn-ghost agent-model-del';
      remove.textContent = '✕';
      remove.title = T('移除该模型');
      remove.addEventListener('click', function () { ports.removeAgentModel(provider.id, model); });
      row.appendChild(pick);
      row.appendChild(remove);
      host.appendChild(row);
    });
  }

  return { refreshEmbedSourceHint, refreshAgentDialectHint, AGENT_PRESET_HINTS, agentCfgMod, agentPresetOptions,
    loadAgentProviders, agentProviderDraft, agentProvidersForForm, afterAgentProvidersSaved, agentKeyPlaceholder,
    agentProviderLabelOf, renderAgentProviderList, renderAgentModelList };
});

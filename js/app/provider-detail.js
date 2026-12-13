/* """服务商详情、模型编辑与选择。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).providerDetail = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, desktop, $, esc, toast, dlgConfirm, markRetainedKey, refreshAgentDialectHint, AGENT_PRESET_HINTS,
   agentCfgMod, agentPresetOptions, agentProviderDraft, agentKeyPlaceholder, agentProviderLabelOf,
   renderAgentProviderList, renderAgentModelList } = ports;

  /** 详情区（每次渲染重建：字段少、状态简单，重建比增量同步更不容易出错） */
  function renderAgentProviderDetail() {
    var host = $('#agent-provider-detail');
    if (!host || !ports.agentProvidersDraft) return;
    var mod = agentCfgMod();
    var provider = agentProviderDraft(ports.agentProviderSelected) || ports.agentProvidersDraft[0];
    if (!provider) { host.innerHTML = ''; return; }
    ports.agentProviderSelected = provider.id;
    var isDefault = !mod || provider.id === mod.DEFAULT_PROVIDER_ID;
    var presets = '<option value="">' + esc(T('常用预设…')) + '</option>' +
      agentPresetOptions().map(function (item) {
        return '<option value="' + esc(item.value) + '">' + esc(item.label) + '</option>';
      }).join('');
    host.innerHTML =
      '<div class="agent-detail-head">' +
        '<input type="text" class="text-input" id="agent-p-name" maxlength="60" value="' + esc(provider.name || '') +
          '" placeholder="' + esc(T('服务商名称（可留空）')) + '">' +
      '</div>' +
      '<label class="agent-field">Base URL' +
        '<div class="inline-row">' +
          '<select id="agent-p-preset">' + presets + '</select>' +
          '<input type="text" id="agent-p-base-url" value="' + esc(provider.baseUrl || '') +
            '" placeholder="' + esc(T('https://api.deepseek.com（本地服务可用 http://localhost）')) + '">' +
        '</div>' +
      '</label>' +
      '<label class="agent-field">' + esc(T('接口格式')) +
        '<select id="agent-p-dialect">' +
          '<option value="">' + esc(T('自动识别（推荐）')) + '</option>' +
          '<option value="chat">OpenAI Chat Completions</option>' +
          '<option value="responses">OpenAI Responses</option>' +
          '<option value="messages">Anthropic Messages</option>' +
        '</select>' +
      '</label>' +
      '<div class="field-hint" id="agent-p-dialect-hint">—</div>' +
      '<label class="agent-field">API Key' +
        '<input type="password" id="agent-p-api-key" autocomplete="new-password" placeholder="' +
          esc(agentKeyPlaceholder(provider)) + '">' +
      '</label>' +
      '<div class="agent-model-block">' +
        '<div class="agent-model-head"><span>' + esc(T('模型')) + '</span>' +
          '<span class="agent-model-hint">' + esc(T('点选即设为当前使用')) + '</span></div>' +
        '<div class="agent-model-list" id="agent-p-models"></div>' +
        '<div class="inline-row">' +
          '<input type="text" id="agent-p-model-input" placeholder="' + esc(T('如 deepseek-flash')) + '">' +
          '<button type="button" class="btn" id="agent-p-model-add">' + esc(T('添加模型')) + '</button>' +
          '<button type="button" class="btn" id="agent-p-fetch-models">' + esc(T('拉取模型')) + '</button>' +
        '</div>' +
        '<div class="sync-inline-status" id="agent-p-status" role="status" aria-live="polite"></div>' +
      '</div>' +
      '<div class="sync-inline-actions">' +
        '<button type="button" class="btn" id="agent-p-test">' + esc(T('测试连接')) + '</button>' +
        (isDefault ? '' : '<button type="button" class="btn agent-provider-delete" id="agent-p-delete">' +
          esc(T('删除该服务商')) + '</button>') +
      '</div>';
    if ($('#agent-p-dialect')) $('#agent-p-dialect').value = provider.dialect || '';
    if (provider.hasApiKey && !provider.apiKey) {
      markRetainedKey('agent-p-api-key', true, provider.apiKeyHint, { kind: 'agent', providerId: provider.id });
    }
    renderAgentModelList(provider);
    refreshAgentDialectHint();
    bindAgentProviderDetail(provider, isDefault);
  }

  /** 详情区事件：所有改动 = 改草稿 → 重画 → 自动保存（与设置页其余字段同一条通道） */
  function bindAgentProviderDetail(provider, isDefault) {
    function commit() {
      renderAgentProviderList();
      refreshAgentDialectHint();
      ports.queueSyncAutoSave();
    }
    [['agent-p-name', 'name'], ['agent-p-base-url', 'baseUrl']].forEach(function (pair) {
      var input = $('#' + pair[0]);
      if (!input) return;
      input.addEventListener('input', function () { provider[pair[1]] = input.value.trim(); renderAgentProviderList(); refreshAgentDialectHint(); });
      input.addEventListener('change', function () { provider[pair[1]] = input.value.trim(); commit(); });
    });
    var keyInput = $('#agent-p-api-key');
    if (keyInput) {
      keyInput.addEventListener('input', function () { provider.apiKey = keyInput.value; });
      keyInput.addEventListener('change', function () { provider.apiKey = keyInput.value; commit(); });
    }
    var dialect = $('#agent-p-dialect');
    if (dialect) {
      dialect.addEventListener('change', function () { provider.dialect = dialect.value; commit(); });
    }
    var preset = $('#agent-p-preset');
    if (preset) {
      preset.addEventListener('change', function () {
        if (!preset.value) return;
        provider.baseUrl = preset.value;
        var baseInput = $('#agent-p-base-url');
        if (baseInput) baseInput.value = preset.value;
        // 预设顺带把「添加模型」输入框填上建议模型名（要点「添加模型」才进清单，不静默落配置）
        var hint = AGENT_PRESET_HINTS[preset.value];
        var modelInput = $('#agent-p-model-input');
        if (hint && modelInput && !modelInput.value.trim() && !(provider.models || []).length) modelInput.value = hint;
        preset.value = '';
        commit();
      });
    }
    var addBtn = $('#agent-p-model-add');
    if (addBtn) {
      addBtn.addEventListener('click', function () {
        var input = $('#agent-p-model-input');
        var value = input ? input.value.trim() : '';
        if (!value) { ports.setSyncInlineStatus('agent-p-status', T('请先填写模型名'), 'error'); return; }
        if (provider.models.indexOf(value) === -1) {
          provider.models.push(value);
          if (!provider.activeModel) provider.activeModel = value;
        }
        provider.activeModel = value;
        ports.agentProvidersActiveId = provider.id;
        if (input) input.value = '';
        ports.setSyncInlineStatus('agent-p-status', T('已添加：') + value, 'success');
        renderAgentProviderDetail();
        commit();
      });
      var modelInput = $('#agent-p-model-input');
      if (modelInput) {
        modelInput.addEventListener('keydown', function (event) {
          if (event.key === 'Enter') { event.preventDefault(); addBtn.click(); }
        });
      }
    }
    var fetchBtn = $('#agent-p-fetch-models');
    if (fetchBtn) {
      fetchBtn.addEventListener('click', function () {
        var button = this;
        button.disabled = true;
        ports.setSyncInlineStatus('agent-p-status', T('正在拉取模型清单…'), 'pending');
        // 先把手上的改动落盘：主进程要按 id 取该服务商存的 Key（没重填也能测）
        Promise.resolve(ports.flushSyncAutoSave()).then(function () {
          return desktop.agentListModels({
            providerId: provider.id,
            baseUrl: provider.baseUrl,
            apiKey: provider.apiKey || '',
            model: provider.activeModel,
            dialect: provider.dialect
          });
        }).then(function (result) {
          var models = (result && result.models) || [];
          var added = 0;
          models.forEach(function (id) {
            if (provider.models.indexOf(id) === -1) { provider.models.push(id); added++; }
          });
          if (!provider.activeModel && provider.models.length) provider.activeModel = provider.models[0];
          renderAgentProviderDetail();
          commit();
          ports.setSyncInlineStatus('agent-p-status',
            T('✓ 拉取到 ') + models.length + T(' 个模型') + (added ? T('，其中 ') + added + T(' 个已加入清单') : T('，清单已是最新')), 'success');
        }).catch(function (error) {
          ports.setSyncInlineStatus('agent-p-status', error && error.message || String(error), 'error');
        }).finally(function () { button.disabled = false; });
      });
    }
    var testBtn = $('#agent-p-test');
    if (testBtn) {
      testBtn.addEventListener('click', function () {
        var button = this;
        button.disabled = true;
        ports.setSyncInlineStatus('agent-p-status', T('正在连接…'), 'pending');
        Promise.resolve(ports.flushSyncAutoSave()).then(function () {
          return desktop.agentTest({
            providerId: provider.id,
            baseUrl: provider.baseUrl,
            apiKey: provider.apiKey || '',
            model: provider.activeModel,
            dialect: provider.dialect
          });
        }).then(function (result) {
          ports.setSyncInlineStatus('agent-p-status', T('连接成功') + (result && result.model ? ' · ' + result.model : ''), 'success');
        }).catch(function (error) {
          ports.setSyncInlineStatus('agent-p-status', error && error.message || String(error), 'error');
        }).finally(function () { button.disabled = false; });
      });
    }
    var deleteBtn = $('#agent-p-delete');
    if (deleteBtn && !isDefault) {
      deleteBtn.addEventListener('click', function () {
        dlgConfirm(T('删除该服务商'), T('「') + agentProviderLabelOf(provider) + T('」的 Base URL、API Key 与模型清单都会从本机删除。'), T('删除'), true).then(function (ok) {
          if (!ok) return;
          var mod = agentCfgMod();
          var next = mod ? mod.removeProvider({ providers: ports.agentProvidersDraft, activeId: ports.agentProvidersActiveId }, provider.id) : null;
          if (!next) return;
          ports.agentProvidersDraft = next.providers;
          ports.agentProvidersActiveId = next.activeId;
          ports.agentProviderSelected = next.activeId;
          renderAgentProviderList();
          renderAgentProviderDetail();
          ports.queueSyncAutoSave();
          toast(T('✓ 已删除服务商'));
        });
      });
    }
  }

  /** 底部模型菜单（对话面板）与设置页共同的选择入口：选中即改当前服务商与模型 */
  function selectAgentModel(providerId, model) {
    var mod = agentCfgMod();
    if (!mod || !ports.agentProvidersDraft) return;
    var next = mod.selectModel({ providers: ports.agentProvidersDraft, activeId: ports.agentProvidersActiveId }, providerId, model);
    ports.agentProvidersDraft = next.providers;
    ports.agentProvidersActiveId = next.activeId;
    renderAgentProviderList();
    renderAgentProviderDetail();
    ports.queueSyncAutoSave();
  }

  function removeAgentModel(providerId, model) {
    var provider = agentProviderDraft(providerId);
    if (!provider) return;
    provider.models = provider.models.filter(function (id) { return id !== model; });
    if (provider.activeModel === model) provider.activeModel = provider.models[0] || '';
    renderAgentProviderDetail();
    renderAgentProviderList();
    ports.queueSyncAutoSave();
  }

  function addAgentProvider() {
    var mod = agentCfgMod();
    if (!mod || !ports.agentProvidersDraft) return;
    if (ports.agentProvidersDraft.length >= mod.MAX_PROVIDERS) {
      toast(T('服务商数量已达上限'));
      return;
    }
    var provider = {
      id: mod.newProviderId(ports.agentProvidersDraft),
      name: '', baseUrl: '', dialect: '', models: [], activeModel: '', hasApiKey: false
    };
    ports.agentProvidersDraft = ports.agentProvidersDraft.concat([provider]);
    ports.agentProviderSelected = provider.id;
    renderAgentProviderList();
    renderAgentProviderDetail();
    var nameInput = $('#agent-p-name');
    if (nameInput) nameInput.focus();
    ports.queueSyncAutoSave();
  }

  return { renderAgentProviderDetail, selectAgentModel, removeAgentModel, addAgentProvider };
});

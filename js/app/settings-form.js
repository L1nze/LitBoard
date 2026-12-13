/* """设置表单取值、密钥与回显。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).settingsForm = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, desktop, state, $, $all, toast, copyToClipboard, scheduleBibAutoExport } = ports;

  /* 设置表单是否已按配置装载过（fillSyncForm 收尾置位）。未装载时表单里只有 HTML 默认值
     ——下拉首项、空输入框、默认勾选态；把这些提交上去等于用默认值覆盖已存配置
     （打开设置页时读配置失败就停在这种状态，见 openSyncSettings 的错误分支）。
     未装载时提交空对象：saveConfig 逐字段「缺省沿用现值」，即整份配置原样不动。 */

  function syncFormValue() {
    if (!ports.syncFormLoaded) return {};
    return {
      nutstoreUrl: $('#sync-nutstore-url').value.trim(),
      nutstoreUser: $('#sync-nutstore-user').value.trim(),
      nutstorePassword: $('#sync-nutstore-password').value,
      nutstoreFolder: $('#sync-nutstore-folder').value.trim(),
      nutstorePacing: $('#sync-nutstore-pacing') ? $('#sync-nutstore-pacing').value : '',
      bibExportPath: $('#sync-bib-export-path') ? $('#sync-bib-export-path').value.trim() : undefined,
      renameTemplate: $('#sync-rename-template') ? $('#sync-rename-template').value.trim() : undefined,
      autoRenameOnImport: $('#sync-auto-rename-import') ? !!$('#sync-auto-rename-import').checked : undefined,
      zoteroWebDavFolder: $('#sync-zotero-webdav-folder').value.trim(),
      zoteroDataDir: $('#sync-zotero-dir').value.trim(),
      translatorProvider: $('#sync-translator-provider').value,
      translatorModel: $('#sync-translator-model').value.trim(),
      translatorTarget: $('#sync-translator-target').value,
      translatorApiKey: secretInputValue('sync-translator-api-key'),
      rankProvider: $('#sync-rank-provider').value,
      scigreatApiKey: secretInputValue('sync-scigreat-api-key'),
      easyscholarApiKey: secretInputValue('sync-easyscholar-api-key'),
      /* AI 助手「服务商 + 模型」：清单由本页草稿承载（含刚敲、尚未保存的明文 Key），
       * 主进程按 id 合并。草稿还没装载（设置从未打开）时两项都不提交——提交空清单会把
       * 服务商全删掉，提交空 activeProviderId 会把当前选中项打回内置服务商。 */
      agentProviders: ports.agentProvidersForForm(),
      agentActiveProviderId: ports.agentProvidersDraft ? ports.agentProvidersActiveId : undefined,
      // 默认值也会展示给用户；若用户未改默认显示值，仍提交空串保持「未显式设置」的存储语义。
      agentContextTokens: agentBudgetFormValue('sync-agent-context-tokens'),
      agentMaxOutputTokens: agentBudgetFormValue('sync-agent-max-output-tokens'),
      openalexEmail: $('#sync-openalex-email') ? $('#sync-openalex-email').value.trim() : '',
      openalexApiKey: secretInputValue('sync-openalex-key'),
      embedProvider: $('#sync-embed-provider') ? $('#sync-embed-provider').value : '',
      embedBaseUrl: $('#sync-embed-base-url') ? $('#sync-embed-base-url').value.trim() : '',
      embedModel: $('#sync-embed-model') ? $('#sync-embed-model').value.trim() : '',
      embedApiKey: secretInputValue('sync-embed-api-key'),
      elsevierApiKey: secretInputValue('sync-elsevier-key'),
      tinyfishApiKey: secretInputValue('sync-tinyfish-key')
    };
  }

  function agentBudgetDefaults() {
    var defaults = window.LitAgentCore && LitAgentCore.DEFAULTS;
    return {
      contextTokens: Number(defaults && defaults.contextTokens) || 256000,
      maxOutputTokens: Number(defaults && defaults.maxOutputTokens) || 12800
    };
  }

  function fillAgentBudgetInput(id, configuredValue, fallback) {
    var input = $('#' + id);
    if (!input) return;
    var explicit = Number(configuredValue) > 0;
    input.value = String(explicit ? configuredValue : fallback);
    input.dataset.defaultValue = String(fallback);
    input.dataset.usingDefault = explicit ? '0' : '1';
  }

  function agentBudgetFormValue(id) {
    var input = $('#' + id);
    if (!input) return '';
    var value = input.value.trim();
    return input.dataset.usingDefault === '1' && value === input.dataset.defaultValue ? '' : value;
  }

  function secretInputValue(id) {
    var input = $('#' + id);
    return input && input.dataset.secretState !== 'masked' ? input.value : '';
  }

  function secretInputShell(input) {
    if (!input) return null;
    if (input.parentNode && input.parentNode.classList.contains('secret-key-shell')) return input.parentNode;
    var shell = document.createElement('div');
    shell.className = 'secret-key-shell';
    input.parentNode.insertBefore(shell, input);
    shell.appendChild(input);
    return shell;
  }

  function secretRefOf(input) {
    return { kind: input.dataset.secretKind || '', providerId: input.dataset.secretProviderId || '' };
  }

  function replaceSecretInput(input) {
    input.dataset.secretState = 'editing';
    input.value = '';
    input.type = 'password';
    input.readOnly = false;
    input.classList.remove('key-retained');
    input.placeholder = input.dataset.emptyPlaceholder || T('粘贴 API Key');
    input.title = '';
    var actions = secretInputShell(input).querySelector('.secret-key-actions');
    if (actions) actions.hidden = true;
    input.focus();
  }

  function bindSecretActions(input) {
    if (!input || input.dataset.secretBound === '1') return;
    input.dataset.secretBound = '1';
    var shell = secretInputShell(input);
    var actions = document.createElement('span');
    actions.className = 'secret-key-actions';
    var copy = document.createElement('button');
    copy.type = 'button'; copy.className = 'btn btn-ghost btn-xs'; copy.textContent = T('复制');
    copy.addEventListener('click', function () {
      var ref = secretRefOf(input);
      var job = input.dataset.secretState === 'revealed' ? copyToClipboard(input.value)
        : (desktop && desktop.copyIntegrationSecret ? desktop.copyIntegrationSecret(ref) : Promise.reject(new Error('not available')));
      Promise.resolve(job).then(function () { toast(T('✓ 已复制')); }).catch(function (error) { toast(String(error && error.message || error)); });
    });
    var view = document.createElement('button');
    view.type = 'button'; view.className = 'btn btn-ghost btn-xs'; view.textContent = T('查看');
    view.addEventListener('click', function () {
      if (input.dataset.secretState === 'revealed') { renderMaskedSecret(input); return; }
      if (!desktop || !desktop.revealIntegrationSecret) return;
      desktop.revealIntegrationSecret(secretRefOf(input)).then(function (secret) {
        if (!secret) throw new Error(T('未找到已保存的 API Key'));
        input.value = secret; input.type = 'text'; input.readOnly = true;
        input.dataset.secretState = 'revealed'; input.classList.add('key-retained');
        input.title = T('已显示完整 Key；再次点“查看”恢复脱敏显示');
      }).catch(function (error) { toast(String(error && error.message || error)); });
    });
    var edit = document.createElement('button');
    edit.type = 'button'; edit.className = 'btn btn-ghost btn-xs'; edit.textContent = T('编辑');
    edit.addEventListener('click', function () { replaceSecretInput(input); });
    actions.appendChild(copy); actions.appendChild(view); actions.appendChild(edit);
    shell.appendChild(actions);
  }

  function renderMaskedSecret(input) {
    input.value = input.dataset.secretHint || '****';
    input.type = 'text'; input.readOnly = true;
    input.dataset.secretState = 'masked'; input.classList.add('key-retained');
    input.placeholder = ''; input.title = T('已保存 Key（留空则保持不变）');
    var actions = secretInputShell(input).querySelector('.secret-key-actions');
    if (actions) actions.hidden = false;
  }

  function markRetainedKey(id, saved, hint, ref) {
    var input = $('#' + id);
    if (!input) return;
    if (!input.dataset.emptyPlaceholder) input.dataset.emptyPlaceholder = input.placeholder;
    if (!saved) {
      input.dataset.secretState = '';
      input.type = 'password'; input.readOnly = false;
      input.placeholder = input.dataset.emptyPlaceholder; input.title = '';
      input.classList.remove('key-retained');
      var hiddenActions = secretInputShell(input).querySelector('.secret-key-actions');
      if (hiddenActions) hiddenActions.hidden = true;
      return;
    }
    input.dataset.secretKind = ref && ref.kind || '';
    input.dataset.secretProviderId = ref && ref.providerId || '';
    input.dataset.secretHint = hint || '****';
    bindSecretActions(input);
    renderMaskedSecret(input);
  }

  /** 期刊分区只展示当前服务商需要的那把凭据；两把已存 Key 都保留，切换不会清空。 */
  function updateRankProviderFields() {
    var provider = $('#sync-rank-provider').value;
    $all('[data-rank-provider-key]').forEach(function (field) {
      field.hidden = field.dataset.rankProviderKey !== provider;
    });
  }

  function fillSyncForm(config) {
    ports.integrationConfig = config;
    $('#sync-nutstore-url').value = config.nutstoreUrl || 'https://dav.jianguoyun.com/dav/';
    $('#sync-nutstore-user').value = config.nutstoreUser || '';
    $('#sync-nutstore-password').value = '';
    $('#sync-nutstore-folder').value = config.nutstoreFolder || 'LitBoard';
    if ($('#sync-nutstore-pacing')) $('#sync-nutstore-pacing').value = config.nutstorePacing === 'pro' || config.nutstorePacing === 'unlimited' ? config.nutstorePacing : 'free';
    if ($('#sync-bib-export-path')) $('#sync-bib-export-path').value = config.bibExportPath || '';
    if (ports.bibPathEditing) { ports.bibPathEditing = false; scheduleBibAutoExport(state.papers); }
    if ($('#sync-rename-template')) $('#sync-rename-template').value = config.renameTemplate || '';
    if ($('#sync-auto-rename-import')) $('#sync-auto-rename-import').checked = config.autoRenameOnImport === true;
    if ($('#sync-mcp-config') && desktop && desktop.getMcpInfo) {
      desktop.getMcpInfo().then(function (info) {
        if (!info || !info.scriptPath) return;
        $('#sync-mcp-config').textContent = JSON.stringify({
          mcpServers: { litboard: { command: 'node', args: [info.scriptPath] } }
        }, null, 2);
      }).catch(function () {});
    }
    $('#sync-zotero-webdav-folder').value = config.zoteroWebDavFolder || 'zotero';
    $('#sync-zotero-dir').value = config.zoteroDataDir || '';
    $('#sync-translator-provider').value = config.translatorProvider || 'volc';
    $('#sync-translator-model').value = config.translatorModel || '';
    $('#sync-translator-target').value = config.translatorTarget || 'zh';
    $('#sync-translator-api-key').value = '';
    ports.updateTranslatorFields();
    $('#sync-rank-provider').value = config.rankProvider || 'scigreat';
    $('#sync-scigreat-api-key').value = '';
    $('#sync-easyscholar-api-key').value = '';
    markRetainedKey('sync-scigreat-api-key', !!config.hasScigreatApiKey, config.scigreatApiKeyHint, { kind: 'scigreat' });
    markRetainedKey('sync-easyscholar-api-key', !!config.hasEasyscholarApiKey, config.easyscholarApiKeyHint, { kind: 'easyscholar' });
    updateRankProviderFields();
    if ($('#agent-provider-items')) {
      // AI 助手服务商清单：草稿从配置装载（含 hasApiKey 占位），明文 Key 只在用户重填时进草稿
      ports.loadAgentProviders(config);
      var budgets = agentBudgetDefaults();
      fillAgentBudgetInput('sync-agent-context-tokens', config.agentContextTokens, budgets.contextTokens);
      fillAgentBudgetInput('sync-agent-max-output-tokens', config.agentMaxOutputTokens, budgets.maxOutputTokens);
      $('#sync-openalex-email').value = config.openalexEmail || '';
      $('#sync-openalex-key').value = '';
      markRetainedKey('sync-openalex-key', !!config.hasOpenalexApiKey, config.openalexApiKeyHint, { kind: 'openalex' });
      if ($('#sync-embed-provider')) $('#sync-embed-provider').value = config.embedProvider || '';
      if ($('#sync-embed-base-url')) $('#sync-embed-base-url').value = config.embedBaseUrl || '';
      $('#sync-embed-model').value = config.embedModel || '';
      if ($('#sync-embed-api-key')) $('#sync-embed-api-key').value = '';
      markRetainedKey('sync-embed-api-key', !!config.hasEmbedApiKey, config.embedApiKeyHint, { kind: 'embed' });
      $('#sync-elsevier-key').value = '';
      markRetainedKey('sync-elsevier-key', !!config.hasElsevierApiKey, config.elsevierApiKeyHint, { kind: 'elsevier' });
      $('#sync-tinyfish-key').value = '';
      markRetainedKey('sync-tinyfish-key', !!config.hasTinyfishApiKey, config.tinyfishApiKeyHint, { kind: 'tinyfish' });
    }
    if (desktop.getSetting && $('#sync-web-search-enabled')) {
      desktop.getSetting('webSearchEnabled').then(function (value) {
        $('#sync-web-search-enabled').checked = value === true;
      }).catch(function () {});
    }
    refreshEmbedUsageLine();
    ports.refreshEmbedSourceHint();
    // 表单已按真实配置装载：从这里起才允许把表单值提交回配置
    ports.syncFormLoaded = true;
  }

  /** 向量嵌入用量行（设置页常驻展示） */
  function refreshEmbedUsageLine() {
    var target = $('#sync-embed-usage');
    if (!target || !desktop.researchEmbedUsage) return;
    desktop.researchEmbedUsage().then(function (u) {
      target.textContent = T('嵌入用量：') + (u.tokens || 0) + T(' tokens / ') + (u.requests || 0) + T(' 次请求');
    }).catch(function () {});
  }

  return { syncFormValue, secretInputValue, markRetainedKey, updateRankProviderFields, fillSyncForm,
    refreshEmbedUsageLine };
});

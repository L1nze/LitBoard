/* """助手设置与服务连接测试。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).agentSettings = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, desktop, $, toast, dlgConfirm, secretInputValue, refreshEmbedUsageLine, refreshEmbedSourceHint,
   addAgentProvider, applyResearchProposals } = ports;

  function bindAgentSettings() {
    /* AI 助手服务商清单的入口按钮（详情区与模型行的监听在每次渲染时挂） */
    var addProvider = $('#agent-provider-add');
    if (addProvider) addProvider.addEventListener('click', addAgentProvider);
    var embedPreset = $('#sync-embed-provider');
    if (embedPreset) {
      embedPreset.addEventListener('change', function () {
        var preset = window.LitEmbedCfg ? LitEmbedCfg.PRESETS[embedPreset.value] : null;
        if (preset) {
          if ($('#sync-embed-base-url')) $('#sync-embed-base-url').value = preset.baseUrl;
          if ($('#sync-embed-model')) $('#sync-embed-model').value = preset.model;
        }
        refreshEmbedSourceHint();
      });
    }
    ['sync-embed-base-url', 'sync-embed-api-key', 'sync-embed-model'].forEach(function (id) {
      var input = document.getElementById(id);
      if (input) input.addEventListener('input', refreshEmbedSourceHint);
    });
    var embedTestBtn = $('#sync-embed-test');
    if (embedTestBtn) {
      embedTestBtn.addEventListener('click', function () {
        var button = this;
        button.disabled = true;
        ports.setSyncInlineStatus('sync-embed-test-status', T('正在连接…'), 'pending');
        desktop.embedTest({
          embedProvider: $('#sync-embed-provider') ? $('#sync-embed-provider').value : '',
          embedBaseUrl: $('#sync-embed-base-url') ? $('#sync-embed-base-url').value.trim() : '',
          embedApiKey: secretInputValue('sync-embed-api-key'),
          embedModel: $('#sync-embed-model') ? $('#sync-embed-model').value.trim() : ''
        }).then(function (result) {
          ports.setSyncInlineStatus('sync-embed-test-status',
            T('连接成功') + ' · ' + (result.model || '') + T('（{dim} 维）', { dim: result.dim || 0 }), 'success');
        }).catch(function (error) {
          ports.setSyncInlineStatus('sync-embed-test-status', error && error.message || String(error), 'error');
        }).finally(function () { button.disabled = false; });
      });
    }
    var refreshBtn = $('#sync-research-refresh');
    if (refreshBtn) {
      refreshBtn.addEventListener('click', function () {
        if (window.LitAgentUi) LitAgentUi.refreshResearchStats();
      });
    }
    var browseBtn = $('#sync-agent-session-browse');
    if (browseBtn) {
      browseBtn.addEventListener('click', function () {
        desktop.chooseDirectory({ title: T('选择会话记录根目录') }).then(function (picked) {
          // 程序写值不触发 change：手动补一次自动保存，否则选完目录不算数
          if (picked) { $('#sync-agent-session-root').value = picked; ports.queueSyncAutoSave(); }
        }).catch(function () {});
      });
    }
    var openBtn = $('#sync-agent-session-open');
    if (openBtn) {
      openBtn.addEventListener('click', function () {
        desktop.sessionOpenRoot().catch(function (error) { toast(T('打开失败：') + String(error && error.message || error)); });
      });
    }
    /* M9-4：科研网页检索——首次开启弹出境告知，确认落 webSearchEgressAcknowledged */
    var webSearchBox = $('#sync-web-search-enabled');
    if (webSearchBox) {
      webSearchBox.addEventListener('change', function () {
        if (!webSearchBox.checked) { ports.queueSyncAutoSave(); return; } // 关闭无需确认
        if (!desktop.getSetting) { ports.queueSyncAutoSave(); return; }
        desktop.getSetting('webSearchEgressAcknowledged').then(function (ack) {
          if (ack === true) { ports.queueSyncAutoSave(); return; }
          return dlgConfirm(T('启用科研网页检索'),
            T('开启后，AI 助手的检索词与抓取的 URL 将发送到 TinyFish 服务器（第三方数据出境，故默认关闭、需你知情确认）。') +
            T('\n\n抓取仅限公开学术域白名单内的 URL；关闭开关后不再有任何该主机外呼。'),
            T('知晓并开启')).then(function (yes) {
            // 落盘必须等告知确认之后：先存的话，用户点「取消」时后台已带着出境开关跑起来了
            if (yes) {
              desktop.setSetting('webSearchEgressAcknowledged', true).catch(function () {});
              ports.queueSyncAutoSave();
            } else {
              webSearchBox.checked = false;
            }
          });
        }).catch(function () {});
      });
    }
    /* M9 二期：摘要回填 / 补登记 / 向量构建（含估价确认） */
    var backfillBtn = $('#sync-research-backfill');
    if (backfillBtn) {
      backfillBtn.addEventListener('click', function () {
        var button = this;
        button.disabled = true;
        ports.setSyncInlineStatus('sync-research-status', T('回填中（Crossref → Elsevier）…'), 'pending');
        desktop.researchBackfill({ limit: 100 }).then(function (r) {
          var msg = T('✓ 回填完成：') + (r.updated || 0) + '/' + (r.total || 0);
          if (r.stopped) msg = T('回填被限流暂停：') + (r.updated || 0) + '/' + (r.total || 0) + T('（稍后再跑会续上）');
          ports.setSyncInlineStatus('sync-research-status', msg, r.stopped ? 'warning' : 'success');
          if (window.LitAgentUi) LitAgentUi.refreshResearchStats();
        }).catch(function (error) {
          ports.setSyncInlineStatus('sync-research-status', error && error.message || String(error), 'error');
        }).finally(function () { button.disabled = false; });
      });
      if (desktop.onResearchBackfillProgress) {
        desktop.onResearchBackfillProgress(function (p) {
          ports.setSyncInlineStatus('sync-research-status',
            T('回填中 ') + (p.done || 0) + '/' + (p.total || 0) + T('（已补 ') + (p.updated || 0) + '）', 'pending');
        });
      }
    }
    var registerBtn = $('#sync-research-register');
    if (registerBtn) {
      /* 一次点击跑全量（主进程分片 + 逐片进度）；运行中按钮变「停止」，
       * 再点一次置停止位——主进程当前片收尾后带着已完成部分返回 */
      var registerRunning = false;
      registerBtn.addEventListener('click', function () {
        if (registerRunning) {
          desktop.researchRegisterCancel();
          ports.setSyncInlineStatus('sync-research-status', T('正在停止补登记…'), 'pending');
          return;
        }
        var button = this;
        var label = button.textContent;
        registerRunning = true;
        button.textContent = T('停止');
        ports.setSyncInlineStatus('sync-research-status', T('补登记中（DOI 直查 + 本地身份）…'), 'pending');
        desktop.researchRegister({ limit: 0 }).then(function (r) {
          var applied = applyResearchProposals(r.proposals || []);
          var msg = (r.stopped ? T('已停止：扫描 ') : T('✓ 扫描 ')) + (r.scanned || 0) + T(' 条，补登记 ') + applied + T(' 条');
          // 带 DOI 但在线反查也没解析到的条目如实报出——否则「补登记 0 条」会把用户搞糊涂
          if (r.unresolved) msg += T('；有 ') + r.unresolved + T(' 条带 DOI 但暂未解析到调研身份（需联网反查 OpenAlex，稍后再试）');
          ports.setSyncInlineStatus('sync-research-status', msg, r.unresolved || r.stopped ? 'warning' : 'success');
        }).catch(function (error) {
          ports.setSyncInlineStatus('sync-research-status', error && error.message || String(error), 'error');
        }).finally(function () {
          registerRunning = false;
          button.textContent = label;
        });
      });
      if (desktop.onResearchRegisterProgress) {
        desktop.onResearchRegisterProgress(function (p) {
          if (!registerRunning) return;
          ports.setSyncInlineStatus('sync-research-status',
            T('补登记中 ') + (p.done || 0) + '/' + (p.total || 0) + T('（已解析 ') + (p.proposed || 0) + T(' 条）'), 'pending');
        });
      }
    }
    var embedBtn = $('#sync-embed-build');
    if (embedBtn) {
      embedBtn.addEventListener('click', function () {
        var button = this;
        button.disabled = true;
        ports.setSyncInlineStatus('sync-embed-status', T('统计待嵌入条目…'), 'pending');
        desktop.researchEmbedEstimate().then(function (est) {
          if (!est.count) {
            ports.setSyncInlineStatus('sync-embed-status', T('✓ 向量索引已是最新（0 条待嵌入）'), 'success');
            return null;
          }
          // R14：存在持久失败标记时明说「自动构建已停」，点「开始构建」即手动恢复
          var failedNote = est.failed
            ? '\n' + T('⚠ 上次自动构建失败已停批（') + String(est.failed.error || '') + T('）；点击开始构建将清除失败状态并续跑。')
            : '';
          return dlgConfirm(T('构建向量索引'),
            T('将为 ') + est.count + T(' 条文献嵌入向量，约 ') + est.approxTokens +
            T(' tokens（按内容比对增量：未变化的条目不会重复嵌入）。') + failedNote,
            T('开始构建')).then(function (yes) {
            if (!yes) { ports.setSyncInlineStatus('sync-embed-status', T('已取消'), ''); return null; }
            ports.setSyncInlineStatus('sync-embed-status', T('构建中…'), 'pending');
            return desktop.researchEmbedBuild().then(function (r) {
              if (r && r.error) {
                ports.setSyncInlineStatus('sync-embed-status', T('构建中断：') + r.error + T('（已停自动重试；修好配置后手动点「构建」续跑）'), 'error');
              } else if (r && r.stopped === 'busy') {
                ports.setSyncInlineStatus('sync-embed-status', T('库正忙，已暂停（空闲时自动续）'), 'warning');
              } else {
                ports.setSyncInlineStatus('sync-embed-status', T('✓ 构建完成：') + (r && r.embedded || 0) + T(' 条'), 'success');
              }
              refreshEmbedUsageLine();
            });
          });
        }).catch(function (error) {
          ports.setSyncInlineStatus('sync-embed-status', error && error.message || String(error), 'error');
        }).finally(function () { button.disabled = false; });
      });
      if (desktop.onEmbedProgress) {
        desktop.onEmbedProgress(function (p) {
          ports.setSyncInlineStatus('sync-embed-status', T('构建中：已嵌入 ') + (p.done || 0) + T(' 条'), 'pending');
        });
      }
    }
  }

  return { bindAgentSettings };
});

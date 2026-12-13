/* """联网服务与导入测试事件。""" */
(function (root, bind) {
  if (typeof module === 'object' && module.exports) module.exports = { bind };
  if (root) (root.LitAppModules ||= {}).integrationEvents = { bind };
})(typeof window === 'undefined' ? null : window, function bind(ports) {
  'use strict';
  const { T, desktop, state, $, toast, copyToClipboard, initZoteroWizard, showRemotePlan, initJournalRank,
   rankResultData, journalRankSummary, initQueryBuilder, initNoteExport, initWordPanel, dlgConfirm,
   TRANSLATOR_NAMES, scheduleSyncResume, syncFormValue, secretInputValue, setSyncInlineStatus, saveSyncSettings,
   queueSyncAutoSave, cancelSyncAutoSave, refreshPdfIndexStats, applySyncedWorkspace, mergeZoteroSnapshot,
   performSync } = ports;

  $('#sync-test-nutstore').addEventListener('click', function () {
    var button = this;
    button.disabled = true;
    setSyncInlineStatus('sync-nutstore-test-status', T('正在连接…'), 'pending');
    desktop.testNutstoreConnection(syncFormValue()).then(function (result) {
      var message = result.folderExists
        ? T('连接成功 · ') + result.folder
        : T('连接成功 · 目录将在首次同步时创建');
      setSyncInlineStatus('sync-nutstore-test-status', message, 'success');
    }).catch(function (error) {
      setSyncInlineStatus('sync-nutstore-test-status', error && error.message || String(error), 'error');
    }).finally(function () { button.disabled = false; });
  });
  $('#sync-test-translator').addEventListener('click', function () {
    var button = this;
    button.disabled = true;
    setSyncInlineStatus('sync-translator-test-status', T('正在翻译测试文本…'), 'pending');
    desktop.testTranslationConnection(syncFormValue()).then(function (result) {
      var provider = TRANSLATOR_NAMES[result.provider] || result.provider;
      setSyncInlineStatus('sync-translator-test-status', T('连接成功 · ') + provider + ' · ' + result.translation, 'success');
    }).catch(function (error) {
      setSyncInlineStatus('sync-translator-test-status', error && error.message || String(error), 'error');
    }).finally(function () { button.disabled = false; });
  });
  $('#sync-test-scigreat').addEventListener('click', function () {
    var button = this;
    button.disabled = true;
    setSyncInlineStatus('sync-scigreat-test-status', T('正在测试…'), 'pending');
    var provider = $('#sync-rank-provider').value;
    desktop.testScigreatConnection({
      rankProvider: provider,
      scigreatApiKey: secretInputValue('sync-scigreat-api-key'),
      easyscholarApiKey: secretInputValue('sync-easyscholar-api-key'),
      journal: 'Nature'
    }).then(function (result) {
      var data = rankResultData(result);
      var label = result.provider === 'easyscholar' ? 'EasyScholar' : 'OneScholar/SciGreat';
      setSyncInlineStatus('sync-scigreat-test-status', data
        ? T('API 可用 · ') + label + ' · ' + journalRankSummary(data)
        : T('已连接，但测试期刊无结果'), data ? 'success' : 'warning');
    }).catch(function (error) {
      setSyncInlineStatus('sync-scigreat-test-status', error && error.message || String(error), 'error');
    }).finally(function () { button.disabled = false; });
  });
  /* 检索与元数据服务：一个按钮测设置页可配置的三个源（OpenAlex / Elsevier / TinyFish）。
   * 逐行列出「哪个源能用、为什么不能用」——只报一句成功/失败等于没说。服务名是专有名词，
   * 不进词典；状态与细节走 T()。 */
  var SOURCE_TEST_LABELS = {
    openalex: 'OpenAlex', elsevier: 'Elsevier', tinyfish: 'TinyFish'
  };
  function sourceStatusText(item) {
    if (item.status === 'ok') return T('可用');
    if (item.status === 'skipped') {
      return item.code === 'not_enabled' ? T('未启用（需先勾选并确认出境告知）') : T('未配置');
    }
    var code = item.code || 'error';
    if (code === 'unauthorized') return T('凭据无效或无权限');
    if (code === 'rate_limited') return T('上游限流（稍后重试）');
    if (code === 'network') return T('无法连接');
    return T('测试失败');
  }
  function sourceDetailText(item) {
    if (item.status !== 'ok') return '';
    var parts = [];
    if (item.id === 'openalex') {
      parts.push(item.channel === 'key' ? T('带 API Key')
        : (item.channel === 'email' ? T('polite pool（邮箱）') : T('未填邮箱')));
      parts.push(T('命中 {n} 条').replace('{n}', String(item.count == null ? 0 : item.count)));
    } else if (item.id === 'elsevier') {
      // 摘要回填（只需 Key）与 Scopus 检索（另需机构订阅）分开说：常见情形是前者通、
      // 后者无权限，含混成一句会让用户以为 Key 坏了
      parts.push(item.abstract ? T('摘要回填可用') : T('摘要端点无该 DOI 记录'));
      if (item.scopus === 'ok') parts.push(T('Scopus 检索可用'));
      else if (item.scopus === 'unauthorized') parts.push(T('Scopus 检索无权限（需机构订阅）'));
      else parts.push(T('Scopus 检索不可用'));
    } else if (item.id === 'tinyfish') {
      parts.push(T('命中 {n} 条').replace('{n}', String(item.count == null ? 0 : item.count)));
    }
    return parts.join(' · ');
  }
  function renderSourcesTestResult(results) {
    var box = $('#sync-sources-test-result');
    if (!box) return;
    box.textContent = '';
    if (!results || !results.length) { box.hidden = true; return; }
    results.forEach(function (item) {
      var row = document.createElement('div');
      row.className = 'st-row' + (item.status === 'error' ? ' bad' : '');
      var name = document.createElement('span');
      name.className = 'st-name';
      name.textContent = SOURCE_TEST_LABELS[item.id] || item.id;
      var text = document.createElement('span');
      text.className = 'st-text';
      var detail = sourceDetailText(item);
      text.textContent = sourceStatusText(item) + (detail ? ' · ' + detail : '');
      row.appendChild(name);
      row.appendChild(text);
      box.appendChild(row);
    });
    box.hidden = false;
  }
  $('#sync-test-sources').addEventListener('click', function () {
    var button = this;
    button.disabled = true;
    setSyncInlineStatus('sync-sources-test-status', T('正在测试…'), 'pending');
    renderSourcesTestResult(null);
    desktop.testSources().then(function (payload) {
      var results = (payload && payload.results) || [];
      renderSourcesTestResult(results);
      var failed = results.filter(function (item) { return item.status === 'error'; }).length;
      setSyncInlineStatus('sync-sources-test-status',
        failed ? T('有 {n} 个服务未通过').replace('{n}', String(failed)) : T('测试完成'),
        failed ? 'error' : 'success');
    }).catch(function (error) {
      setSyncInlineStatus('sync-sources-test-status', error && error.message || String(error), 'error');
    }).finally(function () { button.disabled = false; });
  });
  // 「立即同步」（设置 → 云同步）：先取消待执行的自动保存、把当前表单一次性落盘，
  // 再发起一次非静默同步（状态与失败原因要看得见）。页脚不放同步按钮——改动本就即时保存，
  // 页脚再挂一个「保存并同步」会让人以为不点就丢设置。
  $('#sync-run').addEventListener('click', function () {
    cancelSyncAutoSave();
    saveSyncSettings().then(function (config) { return performSync(config, false); })
      .catch(function (error) {
        // 兜底：保存或同步链路上任何未预期的失败都要落到看得见的地方——点击处理没人接这个
        // promise，漏出去就是控制台里一条未捕获的 rejection（界面停在「配置已保存」）
        var message = error && error.message || String(error);
        $('#sync-status').classList.add('error');
        $('#sync-status').textContent = message;
        toast(T('同步失败：') + message);
      });
  });
  $('#sync-detect-zotero').addEventListener('click', function () {
    $('#sync-status').textContent = T('正在检测 Zotero 数据目录…');
    desktop.detectZoteroDataDir().then(function (dir) {
      $('#sync-zotero-dir').value = dir || '';
      $('#sync-status').textContent = dir ? T('已找到：') + dir : T('未找到 Zotero 数据目录');
      if (dir) queueSyncAutoSave();
    }).catch(function (error) {
      $('#sync-status').classList.add('error');
      $('#sync-status').textContent = error && error.message || String(error);
    });
  });
  $('#sync-choose-zotero').addEventListener('click', function () {
    desktop.chooseZoteroDataDir().then(function (dir) {
      if (dir) { $('#sync-zotero-dir').value = dir; $('#sync-status').textContent = T('已选择：') + dir; queueSyncAutoSave(); }
    }).catch(function () {
      $('#sync-status').classList.add('error');
      $('#sync-status').textContent = T('所选目录不是有效的 Zotero 数据目录');
    });
  });
  $('#sync-refresh-pdf-index').addEventListener('click', function () {
    refreshPdfIndexStats();
    setSyncInlineStatus('sync-pdf-index-status', T('已刷新'), 'ok');
    setTimeout(function () { setSyncInlineStatus('sync-pdf-index-status', '', ''); }, 1500);
  });
  $('#sync-build-pdf-index').addEventListener('click', function () {
    if (!window.LitPdfSearch || !window.LitPdfSearch.reindex) return;
    var button = $('#sync-build-pdf-index');
    button.disabled = true;
    setSyncInlineStatus('sync-pdf-index-status', T('正在构建全文索引…'), 'pending');
    window.LitPdfSearch.reindex(state.papers, function (progress) {
      setSyncInlineStatus('sync-pdf-index-status', T('正在构建 ') + progress.done + '/' + progress.total + '…', 'pending');
    }).then(function (result) {
      refreshPdfIndexStats();
      if (!result || !result.stale) setSyncInlineStatus('sync-pdf-index-status', T('全文索引已是最新'), 'success');
      else setSyncInlineStatus('sync-pdf-index-status', T('✓ 已构建 ') + result.indexed + T(' 份全文索引'), 'success');
    }).catch(function (error) {
      refreshPdfIndexStats();
      setSyncInlineStatus('sync-pdf-index-status', T('构建失败：') + (error && error.message || error), 'error');
    }).finally(function () {
      button.disabled = false;
    });
  });
  $('#sync-bridge-copy-token').addEventListener('click', function () {
    if (!ports.bridgeTokenCache) { toast(T('令牌未生成')); return; }
    copyToClipboard(ports.bridgeTokenCache).then(function () { toast(T('✓ 令牌已复制')); });
  });
  $('#sync-clear-pdf-cache').addEventListener('click', function () {
    dlgConfirm(T('删除全文索引'), T('删除 PDF 全文索引？下次全文检索时会重新提取正文（耗时取决于文献数量）。'), T('清除索引'), true).then(function (ok) {
      if (!ok) return;
      desktop.pdfSearchClear().then(function () {
        if (window.LitPdfSearch) window.LitPdfSearch.resetCache();
        refreshPdfIndexStats();
        $('#sync-status').textContent = T('PDF 全文索引已清除');
      }).catch(function (error) {
        $('#sync-status').classList.add('error');
        $('#sync-status').textContent = T('清除索引失败：') + (error && error.message || error);
      });
    });
  });
  /* Zotero 导入向导整体在 js/app/zotero-wizard.js（状态 + 绑定 + 四步流程） */
  initZoteroWizard();
  initJournalRank();
  initQueryBuilder();
  initWordPanel();
  initNoteExport();
  $('#sync-migrate-zotero-cloud').addEventListener('click', function () {
    if (ports.syncBusy) return;
    ports.syncBusy = true;
    $('#sync-migrate-zotero-cloud').disabled = true;
    $('#sync-status').classList.remove('error');
    $('#sync-status').textContent = T('正在读取 Zotero 并从坚果云迁移缺失 PDF…');
    saveSyncSettings().then(function () {
      return desktop.importZoteroLocal();
    }).then(function (snapshot) {
      return mergeZoteroSnapshot({ papers: state.papers, folders: state.folders }, snapshot);
    }).then(function (workspace) {
      return desktop.migrateZoteroCloudAttachments(workspace);
    }).then(function (result) {
      $('#sync-status').textContent = T('已下载 ') + result.downloaded + T(' 个 PDF，正在写入 LitBoard 坚果云目录…');
      return desktop.syncNutstore(result.workspace).then(function (synced) {
        if (synced && synced.paused) {
          // 限流软暂停：迁移内容在本机已就位，续传由限流调度器接管
          var pauseError = new Error(synced.message || T('迁移已暂停，等待续传'));
          pauseError.softPause = true;
          pauseError.resumeAt = synced.resumeAt;
          throw pauseError;
        }
        if (synced && synced.pendingPlan) {
          // 首传确认/冲突对照：内容已在合并计划里，弹对照让用户确认后应用
          showRemotePlan(synced.pendingPlan);
          var planError = new Error(T('迁移内容已并入云端对照，请在弹窗中完成确认'));
          planError.softPause = true;
          throw planError;
        }
        // eb284e5 重构后 syncNutstore 返回 {workspace, conflicts, …, syncToken}：
        // 这里必须解包取 merged workspace——旧写法把整个结果对象当 workspace，
        // normalizeWorkspace 会得到空工作区，迁移成功路径反而清空本地库
        return { workspace: synced.workspace, syncToken: synced.syncToken, stats: result };
      });
    }).then(function (result) {
      return applySyncedWorkspace(result.workspace).then(function () {
        // 基线确认制：迁移工作区已落库，主进程此刻才提交同步基线（失败自愈，不打断迁移完成状态）
        if (result.syncToken && desktop.confirmSyncApplied) {
          desktop.confirmSyncApplied(result.syncToken).catch(function () {});
        }
        $('#sync-status').textContent = T('迁移完成：下载 ') + result.stats.downloaded + T('，本地已有 ') +
          result.stats.existing + T('，云端缺失 ') + result.stats.missing + T('，失败 ') + result.stats.failed;
        toast(T('Zotero 云附件迁移完成'));
      });
    }).catch(function (error) {
      $('#sync-status').classList.remove('error');
      if (error && error.softPause) {
        // 软暂停不是失败：已迁移内容留在本机，限流续传或对照确认后自然落云
        if (error.resumeAt) scheduleSyncResume(error.resumeAt);
        $('#sync-status').textContent = error.message || T('迁移已暂停，等待续传');
      } else {
        $('#sync-status').classList.add('error');
        $('#sync-status').textContent = error && error.message || String(error);
      }
    }).finally(function () {
      ports.syncBusy = false;
      $('#sync-migrate-zotero-cloud').disabled = false;
    });
  });

});

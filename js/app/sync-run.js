/* """同步任务、进度与结果确认。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).syncRun = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, desktop, $, svgUse, toast, workspacePayload, showSyncConflicts, showRemotePlan,
   scheduleNutstoreSync, scheduleSyncResume, fillSyncForm, setSyncInlineStatus, applySyncedWorkspace } = ports;

  function setSyncIndicator(stateName, detail) {
    var el = $('#sync-indicator');
    if (!el) return;
    el.classList.remove('syncing', 'ok', 'error');
    el.innerHTML = svgUse('lb-i-sync');
    if (stateName === 'syncing') {
      el.classList.add('syncing');
      el.title = T('正在同步…') + (detail ? '\n' + detail : '');
    } else if (stateName === 'ok') {
      el.classList.add('ok');
      el.title = T('上次同步：') + (detail || new Date().toLocaleTimeString());
    } else if (stateName === 'error') {
      el.classList.add('error');
      el.title = T('同步失败：') + (detail || '');
    } else {
      el.title = detail || T('同步状态');
    }
  }

  function applyPortableConfigRuntime(config) {
    if (!config || typeof config !== 'object') return;
    if (config.autoWriteBack != null) ports.autoWriteBack = config.autoWriteBack === true;
  }

  function performSync(config, silent) {
    if (ports.syncBusy || !desktop) return Promise.resolve(false);
    if (ports.libraryLoadFailed) {
      var loadError = T('本地数据库未加载成功，已阻止同步：请重启应用或检查数据目录，避免把空库传到云端');
      setSyncIndicator('error', loadError);
      if (!silent) {
        $('#sync-status').classList.add('error');
        $('#sync-status').textContent = loadError;
        toast(T('同步已阻止：') + loadError);
      }
      return Promise.resolve(false);
    }
    var useNutstore = config.nutstoreUser && config.hasNutstorePassword;
    if (!useNutstore) {
      // 不抛异常：调用点是点击处理里 fire-and-forget 的 .then，抛出去只会变成未捕获的
      // rejection（控制台报错，而界面上停在上一句「配置已保存」，看着像点了没反应）
      var notConfigured = T('请先配置坚果云账号和应用密码');
      setSyncIndicator('error', notConfigured);
      if (!silent) {
        $('#sync-status').classList.add('error');
        $('#sync-status').textContent = notConfigured;
        toast(T('同步失败：') + notConfigured);
      }
      return Promise.resolve(false);
    }
    ports.syncBusy = true;
    if (ports.remotePlan) ports.remotePlan.invalidateInspection();
    $('#sync-stop').hidden = false;
    $('#sync-stop').disabled = false;
    setSyncIndicator('syncing');
    if (!silent) { $('#sync-status').classList.remove('error'); $('#sync-status').textContent = T('正在同步…'); }
    var current = workspacePayload();
    var syncRevision = ports.workspaceStore.getRevision();
    var chain = Promise.resolve(current);
    if (useNutstore) chain = chain.then(function (workspace) { return desktop.syncNutstore(workspace); });
    return chain.then(function (result) {
      if (result && result.paused) {
        // 限流软暂停：firstWrite 的合并结果随结果带回（云端已是这份内容），
        // 本地先落库对齐，再到点自动续传——不落库会让恢复同步产生伪冲突。
        // 同步运行期间本地有过修改时不能用旧快照的合并结果覆盖（S3 守卫）：
        // 跳过落库，续传时按新鲜本地重新合并。
        var resumeAt = Number(result.resumeAt) || (Date.now() + 15 * 60 * 1000);
        var resumeText = new Date(resumeAt).toLocaleTimeString();
        var pausedMsg = T('坚果云限流额度用尽，同步已暂停，') + resumeText + T(' 自动续传（可保持应用开着）');
        var pausedNote = '';
        var localChangedDuringSync = ports.workspaceStore.getRevision() !== syncRevision;
        var pausedApply = !localChangedDuringSync && result.workspace && result.workspace.papers && result.workspace !== current
          ? applySyncedWorkspace(result.workspace, true).then(function () {
              // 基线确认制：落库成功才让主进程提交同步基线；落库失败不确认——
              // 基线保持旧值，续传会把云端内容重新拉回，不产生静默回滚。
              // 确认本身失败（写盘故障）静默自愈：基线留在暂存，下次同步补写
              if (result.syncToken && desktop.confirmSyncApplied) {
                return desktop.confirmSyncApplied(result.syncToken).catch(function () {});
              }
            }).catch(function () {
              pausedNote = T('同步结果未能写入本地，暂停结果未应用；续传时将重新合并。');
            })
          : Promise.resolve();
        if (localChangedDuringSync) pausedNote = T('检测到新的本地修改，暂停结果未应用，续传时重新合并。');
        return pausedApply.then(function () {
          var finalMsg = pausedNote ? pausedNote + pausedMsg : pausedMsg;
          setSyncIndicator('error', finalMsg);
          if (!silent) $('#sync-status').textContent = finalMsg;
          scheduleSyncResume(resumeAt);
          return true;
        });
      }
      if (result && (result.pendingPlan || result.plan)) {
        showRemotePlan(result.pendingPlan || result.plan);
        setSyncInlineStatus('sync-remote-status', T('后台同步发现冲突，云端写入已暂停'), 'warning');
        if (!silent) $('#sync-status').textContent = T('同步发现冲突，请完成云端对照');
        return false;
      }
      var workspace = result && result.workspace ? result.workspace : result;
      if (ports.workspaceStore.getRevision() !== syncRevision) {
        scheduleNutstoreSync(true); // 本次同步已在进行中，收尾重排队不受自动同步开关影响
        if (!silent) $('#sync-status').textContent = T('检测到新的本地修改，已重新排队同步');
        return true;
      }
      return applySyncedWorkspace(workspace, true).then(function () {
        // 基线确认制：本地已落库，主进程此刻才提交同步基线。确认本身失败不打断
        // 成功状态——基线留在暂存，下次同步按本地新编辑重传（PUT 幂等，自愈）
        if (result.syncToken && desktop.confirmSyncApplied) {
          desktop.confirmSyncApplied(result.syncToken).catch(function () {});
        }
        if (result && result.config && ports.remotePlan && ports.remotePlan.shouldRefreshForm()) {
          ports.integrationConfig = result.config;
          applyPortableConfigRuntime(result.config);
          fillSyncForm(result.config);
          ports.remotePlan.clearRefreshFormFlag();
        }
        if (desktop.getIntegrationConfig) {
          desktop.getIntegrationConfig().then(function (freshConfig) {
            ports.integrationConfig = freshConfig;
            applyPortableConfigRuntime(freshConfig);
          }).catch(function () {});
        }
        if (ports.remotePlan && !$('#sync-mask').hidden) ports.remotePlan.inspect();
        var assetState = result && result.assets || {};
        var assetFailures = assetState.failures || [];
        var pendingUpload = Number(assetState.pendingUpload) || 0;
        var missingOnCloud = Number(assetState.missingOnCloud) || 0;
        if (assetFailures.length || pendingUpload || missingOnCloud) {
          // 附件失败不阻断词条同步，但状态必须说清三种情况：
          // 待上传（本机有文件，限流窗口自动续传）/ 云端缺失（需在有原文件的设备上补传）/ 其他暂时失败
          var afParts = [];
          if (pendingUpload) afParts.push(pendingUpload + T(' 个附件待上传（限流窗口自动续传）'));
          if (missingOnCloud) afParts.push(missingOnCloud + T(' 个附件云端缺失（需在有原文件的设备上用「以本机为准整理云端」补传）'));
          var otherFailures = assetFailures.length - pendingUpload - missingOnCloud;
          if (otherFailures > 0) afParts.push(otherFailures + T(' 个附件暂时失败（下次同步自动重试）'));
          var afMsg = T('文献库已同步；') + afParts.join(T('，'));
          setSyncIndicator('error', afMsg);
          if (!silent) $('#sync-status').textContent = afMsg;
          toast('⚠ ' + afMsg);
        } else {
          setSyncIndicator('ok');
          if (result && result.conflicts && result.conflicts.length) showSyncConflicts(result.conflicts);
          if (!silent) $('#sync-status').textContent = T('同步完成 · ') + new Date().toLocaleTimeString();
          if (!silent) toast(T('同步完成'));
        }
        return true;
      });
    }).catch(function (error) {
      if (error && String(error.message || error).indexOf('同步已停止') !== -1) {
        setSyncIndicator('', T('同步已停止'));
        if (!silent) $('#sync-status').textContent = T('同步已停止；已上传附件下次可续传');
        return false;
      }
      setSyncIndicator('error', error && error.message || String(error));
      if (!silent) {
        $('#sync-status').classList.add('error');
        $('#sync-status').textContent = error && error.message || String(error);
      }
      if (!silent) toast(T('同步失败：') + (error && error.message || error));
      return false;
    }).finally(function () {
      ports.syncBusy = false;
      $('#sync-stop').hidden = true;
    });
  }

  return { setSyncIndicator, applyPortableConfigRuntime, performSync };
});

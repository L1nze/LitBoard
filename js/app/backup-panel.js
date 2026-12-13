/* """备份恢复与索引状态。""" */
(function (root, create) {
  if (typeof module === 'object' && module.exports) module.exports = { create };
  if (root) (root.LitAppModules ||= {}).backupPanel = { create };
})(typeof window === 'undefined' ? null : window, function create(ports) {
  'use strict';
  const { T, desktop, state, $, dlgConfirm, dlgPick } = ports;

  // ---------- 完整备份（简化设置：目录、立即备份、恢复） ----------
  function setBackupStatusText(message, stateName) {
    var el = $('#sync-backup-status');
    if (!el) return;
    el.textContent = message || '';
    el.className = 'sync-inline-status' + (stateName ? ' ' + stateName : '');
  }

  function refreshBackupStatus() {
    if (!desktop || !desktop.getBackupStatus) return Promise.resolve(null);
    return desktop.getBackupStatus().then(function (info) {
      var input = $('#sync-backup-dir');
      if (input) input.value = info.backupDir || '';
      var configured = !!info.configured;
      var restoreBtn = $('#sync-backup-restore');
      var openBtn = $('#sync-backup-open');
      var backupBtn = $('#sync-backup-now');
      if (restoreBtn) restoreBtn.disabled = !configured;
      if (openBtn) openBtn.disabled = !configured;
      if (backupBtn) backupBtn.disabled = !configured;
      if (!configured) {
        setBackupStatusText(T('未设置备份目录 — 选择目录后立即创建首份完整备份。'), '');
        return info;
      }
      var parts = [];
      if (info.lastBackupAt) parts.push(T('上次备份：') + new Date(info.lastBackupAt).toLocaleString());
      if (info.snapshots && info.snapshots.length) {
        parts.push(T('备份副本 ') + info.snapshots.length + T(' 份（保留 ') + info.keepSnapshots + '）');
      }
      setBackupStatusText(parts.join(' · ') || T('已配置'), 'success');
      return info;
    }).catch(function () { return null; });
  }

  function chooseBackupDir() {
    if (!desktop || !desktop.chooseBackupDir) return;
    setBackupStatusText(T('正在选择目录并创建首份备份…'), 'pending');
    desktop.chooseBackupDir().then(function (result) {
      if (!result || result.canceled) { refreshBackupStatus(); return; }
      if (result.error) { setBackupStatusText(T('备份目录不可用：') + result.error, 'error'); return; }
      if (result.backup && result.backup.ok) {
        setBackupStatusText(T('✓ 备份目录已设置，首份完整备份已创建（') + result.backup.snapshotId + '）', 'success');
      } else if (result.backup && result.backup.existing) {
        setBackupStatusText(T('✓ 已挂载现有备份目录；未创建空库备份副本'), 'success');
      }
      refreshBackupStatus();
    }).catch(function (error) {
      setBackupStatusText(T('设置备份目录失败：') + (error && error.message || error), 'error');
    });
  }

  function runBackupNow() {
    if (!desktop || !desktop.backupNow) return;
    setBackupStatusText(T('正在创建完整备份…'), 'pending');
    desktop.backupNow().then(function (result) {
      if (result && result.ok && result.unchanged) {
        setBackupStatusText(T('✓ 文献库与最近一份备份副本内容一致，未重复保存（仍为 ') + result.snapshotId + '）', 'success');
      } else if (result && result.ok) {
        setBackupStatusText(T('✓ 完整备份完成：') + result.snapshotId, 'success');
      } else {
        setBackupStatusText(T('备份失败：') + ((result && result.error) || T('未知错误')), 'error');
      }
      refreshBackupStatus();
    }).catch(function (error) {
      setBackupStatusText(T('备份失败：') + (error && error.message || error), 'error');
    });
  }

  function restoreFromBackup() {
    if (!desktop || !desktop.restoreBackup) return;
    refreshBackupStatus().then(function (info) {
      var snapshots = info && info.snapshots ? info.snapshots.filter(function (item) { return item.valid; }) : [];
      if (!snapshots.length) { setBackupStatusText(T('备份目录中没有有效备份副本'), 'warning'); return; }
      dlgPick(T('从完整备份恢复'), T('选择要还原的备份副本（恢复前会先创建当前库的紧急备份副本，并逐项校验所选备份副本的数据库与附件哈希，随后重启应用）：'),
        snapshots.map(function (item) { return { id: item.id, label: item.createdAt + ' · ' + (item.assets || 0) + T(' 个附件') }; }))
        .then(function (snapshotId) {
          if (!snapshotId) return;
          return dlgConfirm(T('恢复完整备份'), T('将把当前文献库替换为备份副本 ') + snapshotId + T(' 的内容。') +
            T('当前库会先自动备份为紧急备份副本，恢复后应用将重启。是否继续？'), T('恢复并重启'), true)
            .then(function (ok) {
              if (!ok) return;
              setBackupStatusText(T('正在创建紧急备份副本并恢复…'), 'pending');
              return desktop.restoreBackup(snapshotId).then(function (result) {
                if (result && result.ok) setBackupStatusText(T('✓ 已从 ') + result.snapshotId + T(' 恢复，应用即将重启…'), 'success');
                else setBackupStatusText(T('恢复失败：') + ((result && result.error) || T('未知错误')), 'error');
              });
            });
        }).catch(function (error) {
          setBackupStatusText(T('恢复失败：') + (error && error.message || error), 'error');
        });
    });
  }

  function openBackupDir() {
    if (!desktop || !desktop.openBackupDir) return;
    desktop.openBackupDir().then(function (error) {
      if (error) setBackupStatusText(T('打开备份目录失败：') + error, 'error');
    }).catch(function () {});
  }

  /** 库内带本地全文文件（PDF/EPUB）的附件数与所属文献数（与 LitPdfSearch 的索引单元口径一致） */
  function localPdfUnitStats() {
    var units = 0, papers = 0;
    state.papers.forEach(function (paper) {
      if (paper.deletedAt) return;
      var list = (paper.attachments || []).filter(function (attachment) {
        return attachment && (attachment.kind === 'pdf' || attachment.kind === 'epub') && attachment.path;
      });
      if (list.length) { units += list.length; papers++; }
      else if (paper.pdfPath) { units++; papers++; }
    });
    return { units: units, papers: papers };
  }

  function refreshPdfIndexStats() {
    if (!desktop || !desktop.pdfSearchStats) return;
    desktop.pdfSearchStats().then(function (stats) {
      var el = $('#pdf-index-stats');
      if (!el) return;
      var mb = (stats.chars || 0) / 1024 / 1024;
      var indexed = stats.entries || 0;
      var scope = localPdfUnitStats();
      var total = scope.units;
      var missing = Math.max(0, total - indexed);
      var text = T('已索引 ') + indexed + ' / ' + total +
        T(' 份全文附件（约 ') + (mb >= 0.1 ? mb.toFixed(1) + ' MB' : '0 MB') + T('），分属 ') + scope.papers + T(' 篇文献。');
      if (!total) text = T('库内没有带本地全文文件（PDF/EPUB）的文献。');
      else if (missing) text += T('其余 ') + missing + T(' 份在首次全文检索时自动构建，也可点「构建索引」立即生成。');
      el.textContent = text;
    }).catch(function () {});
  }

  return { refreshBackupStatus, chooseBackupDir, runBackupNow, restoreFromBackup, openBackupDir,
    refreshPdfIndexStats };
});

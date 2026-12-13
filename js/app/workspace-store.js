/* """串行保存工作区，维护三方合并祖先及提交顺序。""" */
(function (root, factory) {
  var api = factory(typeof module === 'object' && module.exports ? require('./workspace-changes.js') : root.LitWorkspaceChanges);
  if (typeof module === 'object' && module.exports) module.exports = api;
  if (root) root.LitWorkspaceStore = api;
})(typeof window !== 'undefined' ? window : null, function (changes) {
  'use strict';

  function create(options) {
    var revision = 0;
    var persistedSignatures = null;
    var baseEntities = null;
    var saveChain = Promise.resolve(true);
    var model = options.model;
    // trailing 去抖：编辑风暴时把连续 save() 合并成一次落库（全库签名+序列化是大开销）。
    // maxWait 保证最长延迟；applyIncoming / waitForIdle 走立即路径，绝不因去抖丢数据。
    var SAVE_DEBOUNCE_MS = options.saveDebounceMs != null ? options.saveDebounceMs : 500;
    var SAVE_MAX_WAIT_MS = options.saveMaxWaitMs != null ? options.saveMaxWaitMs : 2000;
    var pendingSave = null; // { skipSyncAll, promise, resolve, timer, maxTimer }

    function payload() {
      var state = options.state;
      return {
        papers: state.papers,
        notes: state.notes,
        folders: state.folders.concat(state.folderTombstones),
        savedSearches: state.savedSearches.concat(state.savedSearchTombstones),
        tagColors: state.tagColors,
        tagColorRecords: state.tagColorRecords
      };
    }
    function cloneAll(workspace) {
      var out = { papers: {}, notes: {}, folders: {}, savedSearches: {}, tagColorRecords: {} };
      function cloneList(target, list, keyOf) {
        (list || []).forEach(function (item) {
          if (!item) return;
          try { target[keyOf(item)] = JSON.parse(JSON.stringify(item)); } catch (error) {}
        });
      }
      cloneList(out.papers, workspace && workspace.papers, function (item) { return item.id; });
      cloneList(out.notes, workspace && workspace.notes, function (item) { return item.id; });
      cloneList(out.folders, workspace && workspace.folders, function (item) { return item.id; });
      cloneList(out.savedSearches, workspace && workspace.savedSearches, function (item) { return item.id; });
      cloneList(out.tagColorRecords, workspace && workspace.tagColorRecords, function (item) { return item.tag; });
      return out;
    }
    function replaceMemory(workspace) {
      var state = options.state;
      state.papers = workspace.papers;
      state.notes = workspace.notes || [];
      state.folders = (workspace.folders || []).filter(function (folder) { return !folder.deletedAt; });
      state.folderTombstones = (workspace.folders || []).filter(function (folder) { return !!folder.deletedAt; });
      state.savedSearches = (workspace.savedSearches || []).filter(function (search) { return !search.deletedAt; });
      state.savedSearchTombstones = (workspace.savedSearches || []).filter(function (search) { return !!search.deletedAt; });
      state.tagColors = workspace.tagColors || {};
      state.tagColorRecords = workspace.tagColorRecords || [];
    }
    function confirmCurrent() {
      var workspace = payload();
      persistedSignatures = model.workspaceSignatures(workspace);
      baseEntities = cloneAll(workspace);
    }
    function track(promise) {
      saveChain = saveChain.then(function () { return promise; }, function () { return promise; })
        .then(function (result) { return result !== false; }, function () { return false; });
      return promise;
    }
    /** 仅接受已经核验的库端回执，再调度导出与同步。 */
    async function persistDesktop(skipSync, desktop) {
      try {
        const workspace = payload();
        const batch = changes.prepare(model, workspace, baseEntities, persistedSignatures);
        const result = await desktop.saveLibrary(batch.snapshot, batch.previous);
        const conflicts = result?.conflicts || [];
        if (conflicts.length && !await options.resolveConflicts(conflicts, baseEntities)) {
          options.toast(options.T('⚠ 保存冲突未解决，本地修改已保留，请重试'));
          return false;
        }
        if (!conflicts.length && !changes.verified(batch, result?.signatures)) {
          throw new Error(options.T('SQLite 写入后校验失败：数据库返回的内容签名与当前工作区不一致'));
        }
        if (!baseEntities) baseEntities = cloneAll({});
        if (!persistedSignatures) persistedSignatures = model.workspaceSignatures({});
        changes.accept(baseEntities, persistedSignatures, batch, result);
        if (conflicts.length) return persistDesktop(skipSync, desktop);
        if (options.onSaved) options.onSaved(workspace.papers.map(p => baseEntities.papers[p.id]).filter(Boolean));
        if (!skipSync) options.scheduleSync();
        return true;
      } catch (error) {
        options.toast(options.T('⚠ 本地数据保存失败：') + (error && error.message || error));
        return false;
      }
    }
    function enqueuePersist(skipSync) {
      var desktop = options.desktop();
      if (desktop) {
        var pending = saveChain.then(function () { return persistDesktop(skipSync, desktop); });
        saveChain = pending.then(function (result) { return result !== false; }, function () { return false; });
        return pending;
      }
      var workspace = payload();
      if (persistedSignatures) model.touchWorkspaceChanges(workspace, persistedSignatures, Date.now());
      var ok = true;
      try {
        options.localStorage.setItem(options.storeKey, JSON.stringify(workspace));
        confirmCurrent();
        if (options.onSaved) options.onSaved(workspace.papers);
        if (!skipSync) options.scheduleSync();
      } catch (error) {
        ok = false;
        options.toast(options.T('⚠ 本地存储已满，数据未能保存，请导出 JSON 备份'));
      }
      return track(Promise.resolve(ok));
    }
    /** 去抖冲刷：立即把挂起的合并保存入队（清除两个定时器）。同步入队，返回后
     *  saveChain 已包含本轮落库——waitForIdle 先调它再返回链条即可等完。 */
    function flushPendingSave() {
      if (!pendingSave) return;
      var pending = pendingSave;
      pendingSave = null;
      clearTimeout(pending.timer);
      clearTimeout(pending.maxTimer);
      try {
        var run = enqueuePersist(pending.skipSyncAll);
        run.then(function (result) { pending.resolve(result !== false); }, function () { pending.resolve(false); });
      } catch (error) {
        pending.resolve(false);
      }
    }
    function prepareForSave() {
      ++revision;
      model.assignCitationKeys(options.state.papers);
      if (options.clearQueryCache) options.clearQueryCache();
    }
    /** 立即落库（绕过去抖）：同步应用（applyIncoming）等不能延迟的路径用。 */
    function saveNow(skipSync) {
      prepareForSave();
      return enqueuePersist(skipSync);
    }
    function save(skipSync) {
      prepareForSave();
      if (SAVE_DEBOUNCE_MS > 0 && options.desktop()) {
        if (!pendingSave) {
          pendingSave = { skipSyncAll: true, resolve: null, promise: null, timer: 0, maxTimer: 0 };
          pendingSave.promise = new Promise(function (resolve) { pendingSave.resolve = resolve; });
          pendingSave.maxTimer = setTimeout(flushPendingSave, SAVE_MAX_WAIT_MS);
        }
        // skipSync 语义：合并窗口内只要有一次调用要触发同步，收尾就不跳过
        pendingSave.skipSyncAll = pendingSave.skipSyncAll && !!skipSync;
        clearTimeout(pendingSave.timer);
        pendingSave.timer = setTimeout(flushPendingSave, SAVE_DEBOUNCE_MS);
        return pendingSave.promise;
      }
      return enqueuePersist(skipSync);
    }
    /** 外部刷新先等待队列，加载期间有编辑则重新读取。 */
    async function load() {
      var desktop = options.desktop();
      if (desktop) {
        try {
          for (;;) {
            flushPendingSave();
            const chain = saveChain;
            if (!await chain) return false;
            const stamp = revision;
            const value = await desktop.loadLibrary();
            if (revision !== stamp || chain !== saveChain || pendingSave) continue;
            if (persistedSignatures) revision++;
            replaceMemory(model.normalizeWorkspace(value, options.uid));
            confirmCurrent();
            options.onLoad(true);
            return true;
          }
        } catch (error) {
          if (!persistedSignatures) replaceMemory(model.normalizeWorkspace({}, options.uid));
          options.onLoad(false, error);
          return false;
        }
      }
      try {
        var raw = options.localStorage.getItem(options.storeKey);
        replaceMemory(model.normalizeWorkspace(raw ? JSON.parse(raw) : {}, options.uid));
      } catch (error) {
        replaceMemory(model.normalizeWorkspace({}, options.uid));
      }
      confirmCurrent();
      options.onLoad(true);
      return Promise.resolve();
    }
    function applyIncoming(value, skipSync) {
      var workspace = model.normalizeWorkspace(value, options.uid);
      replaceMemory(workspace);
      return saveNow(skipSync).then(function (ok) {
        if (!ok) throw new Error(options.T('同步结果未能写入本地 SQLite，已停止显示完成状态'));
        return workspace;
      });
    }
    /** 先提交候选快照，成功后同步切换界面和基线。 */
    function replace(workspace) {
      flushPendingSave();
      const next = model.normalizeWorkspace(workspace, options.uid);
      const desktop = options.desktop();
      const replacing = saveChain.then(async ok => {
        if (!ok) throw new Error(options.T('本地保存失败'));
        if (desktop?.replaceLibrary) await desktop.replaceLibrary(next);
        else if (desktop) {
          replaceMemory(next);
          prepareForSave();
          return persistDesktop(true, desktop);
        } else options.localStorage.setItem(options.storeKey, JSON.stringify(next));
        replaceMemory(next);
        revision++;
        confirmCurrent();
        if (options.onSaved) options.onSaved(next.papers);
        return true;
      });
      const prior = saveChain;
      saveChain = replacing.catch(() => prior);
      return replacing;
    }
    return {
      applyIncoming: applyIncoming,
      getBase: function () { return baseEntities; },
      getRevision: function () { return revision; },
      load: load,
      payload: payload,
      replace: replace,
      save: save,
      saveNow: saveNow,
      // 等全部已排队的本地保存落库（before-quit / 批量导入收尾都靠它兜底）：
      // 先把去抖窗口里挂起的合并保存立即入队，再返回链条——绝不因去抖漏存。
      waitForIdle: function () { flushPendingSave(); return saveChain; }
    };
  }

  return { create: create };
});

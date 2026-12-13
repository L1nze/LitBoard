/* """对比已确认实体，只提交变更和规范化所需的关联笔记、文件夹。""" */
'use strict';
{
  const groups = ['papers', 'notes', 'folders', 'savedSearches', 'tagColorRecords'];
  /** 取集合内稳定身份。 */
  function keyOf(name, item) { return name === 'tagColorRecords' ? item.tag : item.id; }

  /** 比较规范化数据，和内容签名排除相同的顶层时间字段。 */
  function equal(a, b, root = true) {
    if (a === b) return true;
    if (!a || !b || typeof a !== 'object' || typeof b !== 'object') return false;
    if (Array.isArray(a)) {
      if (!Array.isArray(b) || a.length !== b.length) return false;
      for (let i = 0; i < a.length; i++) if (!equal(a[i], b[i], false)) return false;
      return true;
    }
    if (Array.isArray(b)) return false;
    const keys = Object.keys(a);
    if (keys.length !== Object.keys(b).length) return false;
    for (const k of keys) {
      if (root && (k === 'updatedAt' || k === 'addedAt' || k === 'lastReadAt')) continue;
      if (!Object.hasOwn(b, k) || (a[k] !== b[k] && !equal(a[k], b[k], false))) return false;
    }
    return true;
  }

  /** 扫描可原地编辑的实体，不依赖调用方手动标脏。 */
  function changed(workspace, base) {
    const now = Date.now(), selected = {};
    for (const name of groups) {
      const ids = selected[name] = new Set();
      for (const item of workspace[name]) {
        const id = keyOf(name, item);
        if (base && equal(item, base[name][id])) continue;
        if (base) item.updatedAt = now;
        ids.add(id);
      }
    }
    return selected;
  }

  /** 同步重算笔记的新旧父文献和目录删除造成的投影。 */
  function includeRelations(workspace, base, ids) {
    for (const note of workspace.notes) {
      if (!ids.notes.has(note.id)) continue;
      const prior = base?.notes[note.id]?.paperId;
      if (prior) ids.papers.add(prior);
      if (note.paperId) ids.papers.add(note.paperId);
    }
    const folders = new Map(workspace.folders.map(item => [item.id, item]));
    const removed = new Set(workspace.folders.filter(f => f.deletedAt && ids.folders.has(f.id)).map(f => f.id));
    for (const paper of workspace.papers) {
      if (removed.size && paper.folderIds?.some(id => removed.has(id))) ids.papers.add(paper.id);
      if (ids.papers.has(paper.id)) for (const id of paper.folderIds || []) ids.folders.add(id);
    }
    for (const id of ids.folders) {
      const parent = folders.get(id)?.parentId;
      if (parent) ids.folders.add(parent);
    }
    for (const note of workspace.notes) if (ids.papers.has(note.paperId)) ids.notes.add(note.id);
  }

  /** 固定发送快照以及该批实体的确认基线。 */
  function prepare(model, workspace, base, signatures) {
    const ids = changed(workspace, base);
    includeRelations(workspace, base, ids);
    const batch = {}, previous = {};
    for (const name of groups) {
      batch[name] = workspace[name].filter(item => ids[name].has(keyOf(name, item)));
      previous[name] = Object.fromEntries([...ids[name]].filter(id => signatures?.[name]?.[id] !== undefined)
        .map(id => [id, signatures[name][id]]));
    }
    const known = new Set(workspace.tagColorRecords.map(record => record.tag));
    batch.tagColors = Object.fromEntries(Object.entries(workspace.tagColors || {}).filter(([tag]) => !known.has(tag)));
    const snapshot = model.normalizeWorkspace(JSON.parse(JSON.stringify(batch)));
    snapshot.delta = true;
    return {snapshot, previous, expected:model.workspaceSignatures(snapshot)};
  }

  /** 只核对本次要写入的实体，保留未编辑的外部变更。 */
  function verified(batch, actual) {
    if (!actual) return false;
    for (const name of groups) {
      for (const [id, signature] of Object.entries(batch.expected[name])) {
        if (signature !== batch.previous[name][id] && signature !== actual[name]?.[id]) return false;
      }
    }
    return true;
  }

  /** 提交已确认的快照；冲突实体使用库端祖先。 */
  function accept(base, signatures, {snapshot, expected}, result) {
    for (const name of groups) {
      for (const item of snapshot[name]) {
        const id = keyOf(name, item);
        base[name][id] = item;
        signatures[name][id] = expected[name][id];
      }
    }
    for (const {collection, id, entity} of result.conflicts || []) {
      if (entity) {
        base[collection][id] = JSON.parse(JSON.stringify(entity));
        signatures[collection][id] = result.signatures[collection][id];
      } else {
        delete base[collection][id];
        delete signatures[collection][id];
      }
    }
  }

  const api = {prepare, verified, accept};
  if (typeof module === 'object' && module.exports) module.exports = api;
  if (typeof window !== 'undefined') window.LitWorkspaceChanges = api;
}

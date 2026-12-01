/* """依据全局审批档位读写文本，提交时复核路径、版本和当前策略。""" */
'use strict';

const fs = require('node:fs/promises');
const syncFs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
const paths = require('./agent-file-paths.js');
const text = require('./agent-file-text.js');
const operations = require('./agent-operations.js');
const policy = require('../js/agentpermissions.js');
const { searchFiles } = require('./agent-file-search.js');

/** 校验调用绑定的会话与轮次。 */
function requireId(id) {
  if (typeof id !== 'string' || !/^[\w-]{1,120}$/.test(id)) throw new Error('需要有效的会话或轮次');
  return id;
}

/** 生成只对当前会话和目标有效的版本凭据。 */
function version(state, target, data) {
  return crypto.createHmac('sha256', state.secret).update(JSON.stringify([
    target.file, target.attachmentId, data.identity, data.mode, data.hash
  ])).digest('hex');
}

/** 比对同一份已审阅的文件与登记身份。 */
function sameTarget(a, b) {
  return a.file === b.file && a.sessionFile === b.sessionFile && a.paperId === b.paperId && a.attachmentId === b.attachmentId;
}

/** 创建仅核实目标不存在，修改读取原状态。 */
async function priorState(target, create) {
  if (!create) {
    await fs.access(target.file, syncFs.constants.W_OK);
    const data = await text.readState(target.file);
    if (!(data.mode & 0o222)) throw new Error('该文件为只读');
    return data;
  }
  const exists = await fs.lstat(target.file).catch(err => {
    if (err.code === 'ENOENT') return null;
    throw err;
  });
  if (exists) throw new Error('文件已存在，请先读取再编辑');
  return null;
}

/** 以独占创建或原子改名发布已写完的文件。 */
function publish(temp, target, create) {
  if (!create) return syncFs.renameSync(temp, target);
  try { syncFs.linkSync(temp, target); }
  catch (error) {
    if (!['ENOTSUP', 'EOPNOTSUPP', 'EPERM', 'ENOSYS'].includes(error.code)) throw error;
    syncFs.copyFileSync(temp, target, syncFs.constants.COPYFILE_EXCL);
  }
}

/** 完成文件发布与条目登记，登记失败恢复原状。 */
function publishAndRegister(options, draft, temp) {
  const { target, before, create } = draft;
  publish(temp, target.file, create);
  if (!target.paperId) return target.sessionFile ? { sessionFile: target.sessionFile } : { path: target.file };
  try {
    const item = { id: target.attachmentId || 'at' + crypto.randomUUID(), kind: 'supp', path: target.file, fileName: target.name };
    const paper = options.db().attachItemFile(target.paperId, item, !create);
    if (!paper) throw new Error('条目或附件已变更，请重新读取');
    return { paperId: paper.id, attachment: paper.attachments.find(a => a.id === item.id) };
  } catch (error) {
    if (create) syncFs.unlinkSync(target.file);
    else { syncFs.writeFileSync(temp, before.raw, { flag: 'wx', mode: before.mode }); syncFs.renameSync(temp, target.file); }
    throw error;
  }
}

/** 只为已批准的新条目附件逐级创建父目录。 */
async function prepareParent(target) {
  if (!target.paperId) return;
  for (let i = 1; i < target.parts.length; i++) {
    const dir = await paths.checkedPath(target.root, target.parts.slice(0, i), true);
    try { await fs.mkdir(dir); } catch (err) { if (err.code !== 'EEXIST') throw err; }
    if (!(await fs.lstat(dir)).isDirectory()) throw new Error('附件目录无效');
  }
}

class FileAccess {
  /** 记录读取版本、待提交操作和文件锁。 */
  constructor(options) {
    this.options = options;
    this.sessions = new Map();
    this.tickets = new Map();
    this.locks = new Map();
  }

  /** 隔离会话版本凭据和当轮敏感读取确认。 */
  session(id) {
    const sessions = this.sessions;
    requireId(id);
    if (!sessions.has(id)) sessions.set(id, { secret: crypto.randomBytes(32), reads: new Set() });
    return sessions.get(id);
  }

  /** 关闭会话时清理读取和审批记录。 */
  revoke(id) {
    this.sessions.delete(id);
    this.cancel(id);
  }

  /** 停止轮次时立即作废未消费的审阅单。 */
  cancel(id, turnId) {
    for (const [key, draft] of this.tickets) {
      if (draft.input.sessionId === id && (!turnId || draft.input.turnId === turnId)) this.tickets.delete(key);
    }
  }

  /** 普通文档新建可自动审批，覆盖和敏感目标须审阅。 */
  reviewWrite(target, create) {
    const risky = !create || target.sensitive || !paths.regularDocument.test(target.name);
    return policy.needsApproval(this.options.mode(), true, risky);
  }

  /** 检查等待期间的停止或权限变更。 */
  active(input, state, signal) {
    operations.check(signal);
    if (this.sessions.get(input.sessionId) !== state) throw new Error('文件权限已变更');
  }

  /** 只列举读取期间身份保持一致的目录。 */
  async directory(input, state, target, original, offset, signal) {
    const page = await paths.listDirectory(target, offset);
    const fresh = await paths.resolveTarget(this.options, input, false);
    const live = await fs.lstat(fresh.file);
    this.checkRead(input, state, fresh, signal);
    if (!sameTarget(target, fresh) || original.dev !== live.dev || original.ino !== live.ino) throw new Error('目录已变更，请重新读取');
    return { entries: page.entries, nextOffset: page.more ? offset + page.entries.length : null };
  }

  /** 拒绝在读取过程中收紧策略后的未批准结果。 */
  checkRead(input, state, target, signal) {
    this.active(input, state, signal);
    if (policy.needsApproval(this.options.mode(), false, target.sensitive) && !state.reads.has(target.file)) {
      throw new Error('此读取需要批准，请重新读取');
    }
  }

  /** 返回一页文件名或带版本凭据的正文。 */
  async read(input, signal) {
    const options = this.options;
    requireId(input.turnId);
    const state = this.session(input.sessionId);
    if (state.turn !== input.turnId) { state.turn = input.turnId; state.reads.clear(); }
    const target = await paths.resolveTarget(options, input, false);
    const offset = Math.max(0, Math.trunc(Number(input.offset) || 0));
    if (policy.needsApproval(options.mode(), false, target.sensitive) && !state.reads.has(target.file)) {
      if (!await options.approveRead(target, input)) throw new Error('用户未批准读取');
      this.active(input, state, signal);
      const fresh = await paths.resolveTarget(options, input, false);
      if (!sameTarget(target, fresh)) throw new Error('读取目标已变更');
      state.reads.add(target.file);
    }
    const stat = !target.paperId && await fs.lstat(target.file);
    if (stat && stat.isDirectory()) return this.directory(input, state, target, stat, offset, signal);
    const data = await text.readState(target.file);
    const fresh = await paths.resolveTarget(options, input, false);
    if (!sameTarget(target, fresh)) throw new Error('文件目标已变更');
    this.checkRead(input, state, fresh, signal);
    const start = Math.min(data.text.length, offset), end = Math.min(start + 4000, data.text.length);
    return { name: target.name, text: data.text.slice(start, end), revision: version(state, target, data),
      offset: start, nextOffset: end < data.text.length ? end : null, totalChars: data.text.length };
  }

  /** 绑定检索根与审批档位，返回前复核权限和路径。 */
  async search(input, signal) {
    requireId(input.turnId);
    const state = this.session(input.sessionId), options = this.options;
    const request = { sessionId: input.sessionId, path: input.path ?? '.' };
    const target = await paths.resolveTarget(options, request, false);
    const mode = policy.normalize(options.mode()), dirs = options.sensitiveDirs();
    const identity = await fs.stat(target.file);
    const rootSensitive = target.sensitive;
    this.active(input, state, signal);
    if (policy.needsApproval(mode, false, rootSensitive) && !await options.approveRead(target, input, true)) {
      throw new Error('用户未批准检索');
    }
    this.active(input, state, signal);
    if (policy.normalize(options.mode()) !== mode) throw new Error('文件权限已变更');
    const result = await searchFiles(target, input, mode === 'full' || rootSensitive ? null : dirs, signal);
    const fresh = await paths.resolveTarget(options, request, false), live = await fs.stat(fresh.file);
    this.active(input, state, signal);
    if (!sameTarget(target, fresh) || live.dev !== identity.dev || live.ino !== identity.ino || policy.normalize(options.mode()) !== mode) {
      throw new Error('检索目标或权限已变更，请重新搜索');
    }
    return result;
  }

  /** 没有指定位置的调研文件先选择一次目的地。 */
  async destination(input, signal) {
    if (input.path || input.paperId || input.useSessionFolder || input.operation !== 'create') return input;
    const choice = await this.options.chooseDestination(input);
    operations.check(signal);
    if (!choice) return null;
    return Object.assign({}, input, choice.path ? { path: choice.path } : { useSessionFolder: true });
  }

  /** 生成一份有时限的只读审阅单。 */
  async preview(input, signal) {
    const { options, tickets } = this;
    requireId(input.turnId);
    const state = this.session(input.sessionId), create = input.operation === 'create';
    if (!create && input.operation !== 'replace') throw new Error('需要指定 create 或 replace');
    text.checkText(input.newText);
    input = await this.destination(input, signal);
    if (!input) return { canceled: true };
    const target = await paths.resolveTarget(options, input, create);
    if (!create && !input.revision) throw new Error('请先用 read_file 读取此文件');
    const before = await priorState(target, create);
    if (!create && input.revision !== version(state, target, before)) throw new Error('读取版本已失效，请重新读取');
    const after = create ? input.newText : text.replaceText(before.text, input.oldText, input.newText);
    text.checkText(after);
    if (!create && after === before.text) throw new Error('文件内容无变化');
    const bytes = Buffer.from((before && before.bom ? '\uFEFF' : '') + after);
    if (bytes.length > text.maxBytes) throw new Error('结果超过 1 MiB');
    this.active(input, state, signal);
    const token = crypto.randomUUID(), now = Date.now();
    for (const [key, d] of tickets) if (d.expires <= now) tickets.delete(key);
    if (tickets.size >= 32) throw new Error('请先处理待审阅的文件修改');
    const requiresApproval = this.reviewWrite(target, create);
    const bound = Object.assign({}, input, { fileName: target.name, fixedName: true, path: target.requested });
    tickets.set(token, { state, input: bound, before, bytes, target, create, requiresApproval, expires: now + 600000 });
    return { token, requiresApproval, path: target.file, title: target.title || '', operation: input.operation,
      diff: requiresApproval ? text.diff(before && before.text, after) : '' };
  }

  /** 提交前重查路径、授权及原文版本。 */
  async verify(draft, signal) {
    const { target, state, input, create, before } = draft;
    const fresh = await paths.resolveTarget(this.options, input, create);
    if (!sameTarget(target, fresh)) throw new Error('文件目标已变更');
    const live = await priorState(fresh, create);
    if (!create && (live.hash !== before.hash || live.identity !== before.identity || live.mode !== before.mode)) throw new Error('文件已变更，请重新读取并审阅');
    this.active(input, state, signal);
    if (!draft.reviewed && this.reviewWrite(fresh, create)) throw new Error('当前权限模式需要批准，请重新预览');
  }

  /** 串行发布完整内容，清理本次暂存文件。 */
  async apply(draft, signal) {
    await this.verify(draft, signal);
    const { target, before } = draft, parent = path.dirname(target.file);
    if (draft.create) await prepareParent(target);
    await this.verify(draft, signal);
    const temp = path.join(parent, '.litboard-' + crypto.randomUUID() + '.tmp');
    const fd = await fs.open(temp, 'wx', before ? before.mode : 0o600);
    try {
      try {
        await fd.writeFile(draft.bytes);
        if (before && process.platform !== 'win32') await fd.chmod(before.mode & 0o777);
      } finally { await fd.close(); }
      await this.verify(draft, signal);
      return Object.assign({ saved: true, name: target.name }, publishAndRegister(this.options, draft, temp));
    } finally { await fs.rm(temp, { force: true }); }
  }

  /** 消费一次审阅凭据，仅接收来源轮次的决定。 */
  async decide(input, signal) {
    const { tickets, locks } = this;
    const draft = tickets.get(input.token);
    if (!draft || draft.input.sessionId !== input.sessionId || draft.input.turnId !== input.turnId) throw new Error('审阅凭据无效');
    tickets.delete(input.token);
    if (input.approved !== true && input.automatic !== true) return { saved: false };
    draft.reviewed = draft.requiresApproval && input.approved === true;
    if (draft.requiresApproval && !draft.reviewed) throw new Error('此修改需要用户批准');
    if (draft.expires <= Date.now()) throw new Error('审阅已过期，请重新预览');
    const key = process.platform === 'win32' ? draft.target.file.toLowerCase() : draft.target.file;
    const task = (locks.get(key) || Promise.resolve()).catch(() => {}).then(() => this.apply(draft, signal));
    locks.set(key, task);
    try { return await task; } finally { if (locks.get(key) === task) locks.delete(key); }
  }

}

/** 创建主进程文件工具实例。 */
function createFileAccess(options) { return new FileAccess(options); }
module.exports = { createFileAccess };

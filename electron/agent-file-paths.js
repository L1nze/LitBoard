/* """解析本机显式路径和条目附件，核对真实目标并标记需审批的访问。""" */
'use strict';

const fs = require('node:fs/promises');
const path = require('node:path');
const { itemAttachmentDir } = require('./item-storage.js');
const regularDocument = /\.(?:md|markdown|txt|csv|tsv|bib|ris)$/i;
const privateName = /^(?:\.|credentials?(?:[._-]|$)|secrets?(?:[._-]|$)|id_(?:rsa|dsa|ecdsa|ed25519)(?:\.|$))|(?:\.pem|\.key|\.pfx|\.p12)$/i;
const reserved = /^(?:con|prn|aux|nul|conin\$|conout\$|(?:com|lpt)[0-9¹²³])(?:\.|$)/i;

/** 判断实际目标是否位于给定目录。 */
function within(root, file) {
  const rel = path.relative(root, file);
  return rel !== '..' && !rel.startsWith('..' + path.sep) && !path.isAbsolute(rel);
}

/** 排除设备名、数据流和易混淆的文件名。 */
function validName(name) {
  return !!name && name.length <= 255 && !reserved.test(name) &&
    !/[\\/<>:"|?*\x00-\x1f\x7f\u202a-\u202e\u2066-\u2069]|[ .]$/.test(name);
}

/** 根据真实路径识别敏感访问。 */
function sensitivePath(file, dirs) {
  return file.split(/[\\/]/).some(part => privateName.test(part)) || dirs.some(root => root && within(path.resolve(root), file));
}

/** 条目目录逐级检查，允许新附件尚未建目录。 */
async function checkedPath(root, parts, allowMissing) {
  let file = await fs.realpath(root);
  for (const part of parts) {
    file = path.join(file, part);
    const stat = await fs.lstat(file).catch(err => {
      if (allowMissing && err.code === 'ENOENT') return null;
      throw err;
    });
    if (stat && (stat.isSymbolicLink() || (!stat.isDirectory() && (!stat.isFile() || stat.nlink !== 1)))) {
      throw new Error('附件目标包含链接或特殊文件');
    }
    if (stat && path.relative(file, await fs.realpath(file))) throw new Error('附件的真实路径已变更');
  }
  return file;
}

/** 保留同名原件，按顺序生成新的文件名。 */
async function availableName(dir, suggested, attachments = []) {
  if (!validName(suggested)) throw new Error('请提供单个有效文件名');
  const onDisk = await fs.readdir(dir).catch(err => { if (err.code === 'ENOENT') return []; throw err; });
  const taken = new Set(onDisk.concat(attachments.map(a => a.fileName)).map(name => String(name).toLowerCase()));
  const ext = path.extname(suggested), stem = path.basename(suggested, ext);
  let name = suggested;
  for (let n = 2; taken.has(name); n++) name = stem + '-' + n + ext;
  return name;
}

/** 保留会话存档、附件目录及内建导出物。 */
function reservedOutput(name) { return /^session\.json(?:\.|$)|^会话记录\.md$|^附件$|^\./i.test(name); }

/** 只用真实主库身份生成或定位附件。 */
async function itemTarget(options, input, create) {
  const paper = options.db().getPaper(input.paperId);
  if (!paper || paper.deletedAt) throw new Error('未找到对应的主库条目');
  const root = options.configDir(), dir = itemAttachmentDir(root, paper.id);
  const parent = path.relative(root, dir).split(path.sep);
  let item, name, leaf;
  if (create) {
    name = leaf = input.fileName || await availableName(await checkedPath(root, parent, true), '论文总结.md', paper.attachments);
    if (input.attachmentId || typeof leaf !== 'string' || !validName(leaf)) throw new Error('新附件须提供单个有效文件名');
    if (paper.attachments.some(a => a.fileName.toLowerCase() === name.toLowerCase())) throw new Error('条目已有同名附件，请读取后编辑或使用新名称');
  } else {
    item = paper.attachments.find(a => a.id === input.attachmentId);
    if (!item || !item.path || !path.isAbsolute(item.path) || path.relative(dir, path.dirname(item.path))) {
      throw new Error('未找到该条目目录内已登记的附件');
    }
    leaf = path.basename(item.path);
    if (!validName(leaf)) throw new Error('附件名无效');
    name = item.fileName || leaf;
  }
  const parts = parent.concat(leaf);
  const file = await checkedPath(root, parts, create);
  return { root, parts, name, file, sensitive: privateName.test(name) || privateName.test(leaf),
    paperId: paper.id, attachmentId: item && item.id, title: paper.title };
}

/** 解析显式本机路径，相对路径以文档目录为基准。 */
function requestedPath(base, value) {
  if (typeof value !== 'string' || !value || value.length > 32760 || /^(?:[\\/]{2}|[a-z]:(?![\\/]))/i.test(value)) {
    throw new Error('请提供有效的本机文件路径');
  }
  const raw = path.isAbsolute(value) ? value.slice(path.parse(value).root.length) : value;
  if (raw.split(/[\\/]/).some(part => part && part !== '.' && part !== '..' && !validName(part))) throw new Error('文件路径包含无效名称');
  return path.resolve(base, value);
}

/** 将调研输出放在当前会话根目录。 */
async function sessionTarget(options, input, create) {
  const root = await options.sessionDir(input.sessionId);
  const preferred = input.fileName || '调研报告.md';
  if (!validName(preferred) || reservedOutput(preferred)) throw new Error('会话文件名无效或与内建文件重名');
  const name = create && !input.fixedName ? await availableName(root, preferred) : preferred;
  const file = await checkedPath(root, [name], create);
  return { name, file, sessionFile: name, sensitive: privateName.test(name) };
}

/** 显式路径优先，论文与调研分别使用各自目录。 */
async function resolveTarget(options, input, create) {
  if (input.path == null || input.path === '') {
    if (input.paperId) return itemTarget(options, input, create);
    if (!create && !input.fileName) throw new Error('请指定文件路径、会话文件名或条目附件');
    return sessionTarget(options, input, create);
  }
  let requested = requestedPath(options.documentsDir(), input.path);
  if (create) {
    const stat = await fs.stat(requested).catch(err => { if (err.code === 'ENOENT') return null; throw err; });
    if (stat?.isDirectory()) requested = path.join(requested, await availableName(await fs.realpath(requested), input.fileName || '调研报告.md'));
    else if (!stat && /[\\/]$/.test(input.path)) throw new Error('指定的文件夹不存在');
  }
  const name = path.basename(requested) || requested;
  const file = create ? path.join(await fs.realpath(path.dirname(requested)), name) : await fs.realpath(requested);
  const dirs = options.sensitiveDirs();
  if (options.sessionDir && !path.relative(path.dirname(file), await options.sessionDir(input.sessionId))) {
    if (reservedOutput(name)) throw new Error('该文件由会话存储管理');
    return { name, file, requested, sessionFile: name, sensitive: privateName.test(name) };
  }
  return { name, file, requested, sensitive: sensitivePath(requested, dirs) || sensitivePath(file, dirs) };
}

/** 分页列举目录，不遍历子目录。 */
async function listDirectory(target, offset) {
  const entries = [];
  const dir = await fs.opendir(target.file);
  for await (const entry of dir) {
    if ((!entry.isDirectory() && !entry.isFile()) || !validName(entry.name)) continue;
    if (offset > 0) { offset--; continue; }
    if (entries.length === 32) return { entries, more: true };
    entries.push({ name: entry.name, directory: entry.isDirectory() });
  }
  return { entries, more: false };
}

module.exports = { checkedPath, resolveTarget, listDirectory, sensitivePath, regularDocument, validName, reservedOutput };

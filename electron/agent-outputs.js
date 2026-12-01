/* """登记真实写入的文件，按身份解析打开链接，随会话分支复制调研文档。""" */
'use strict';
const fs = require('node:fs/promises');
const path = require('node:path');
const crypto = require('node:crypto');
const { constants } = require('node:fs');
const links = require('../js/agentoutputs.js');
const { validName, reservedOutput } = require('./agent-file-paths.js');

/** 校验会话索引中的目录始终在真实根目录内。 */
async function directory(root, relative) {
  const base = await fs.realpath(root), dir = path.resolve(base, relative);
  const sub = path.relative(base, dir);
  if (!sub || sub === '..' || sub.startsWith('..' + path.sep) || path.isAbsolute(sub) ||
      path.relative(dir, await fs.realpath(dir))) throw new Error('会话目录无效');
  return dir;
}

/** 为成功的写入登记不可猜测的打开标识。 */
function record(doc, turnId, result) {
  const receipt = result.attachment ? { paperId: result.paperId, attachmentId: result.attachment.id }
    : result.sessionFile ? { sessionFile: result.sessionFile } : { path: result.path };
  if (!result.saved || !Object.values(receipt).every(Boolean)) throw new Error('缺少已保存文件');
  const list = Array.isArray(doc.fileOutputs) ? doc.fileOutputs : (doc.fileOutputs = []);
  let found = list.find(item => Object.keys(receipt).every(key => item[key] === receipt[key]));
  if (!found) {
    found = Object.assign({ id: 'o' + crypto.randomUUID().replace(/-/g, ''), turnId }, receipt);
    list.push(found);
  }
  return links.link(doc.id, found.id);
}

/** 按附件身份打开文件或网页快照入口。 */
function paperFile(item, db) {
  const paper = db.getPaper(item.paperId);
  const att = paper && !paper.deletedAt && paper.attachments.find(a => a.id === item.attachmentId);
  if (!att || !path.isAbsolute(String(att.path || ''))) throw new Error('条目附件已移除或不在本机');
  return att.kind === 'snapshot' ? path.join(att.path, 'index.html') : att.path;
}

/** 只解析当前登记记录，不接收链接中的本机路径。 */
async function resolve(url, sessions, db) {
  const ref = links.parse(url);
  if (!ref) throw new Error('文件链接无效');
  if (ref.paperId) return paperFile(ref, db);
  const doc = await sessions.read(ref.sessionId);
  if (!doc) throw new Error('会话不存在，无法打开文件');
  if (ref.file) {
    if (!(doc.attachments || []).some(a => String(a.file || '').replace(/\\/g, '/') === ref.file)) throw new Error('会话未登记该附件');
    const dir = await sessions.outputDirectory(ref.sessionId);
    return path.join(dir, '附件', path.basename(ref.file));
  }
  const output = (doc.fileOutputs || []).find(item => item.id === ref.id);
  if (!output) throw new Error('会话未登记该输出文件');
  if (output.paperId) return paperFile(output, db);
  if (output.sessionFile && validName(output.sessionFile) && !reservedOutput(output.sessionFile)) return path.join(await sessions.outputDirectory(ref.sessionId), output.sessionFile);
  if (output.path && path.isAbsolute(output.path)) return output.path;
  throw new Error('无效的输出文件记录');
}

/** 文档用系统默认程序打开，可执行类型仅定位。 */
async function open(url, sessions, db, shell) {
  const file = await resolve(url, sessions, db);
  if (path.relative(file, await fs.realpath(file)) || !(await fs.lstat(file)).isFile()) throw new Error('输出文件已移动或不再是普通文件');
  if (links.openAction(file) === 'reveal') {
    shell.showItemInFolder(file);
    return;
  }
  const error = await shell.openPath(file);
  if (error) throw new Error(error);
}

/** 复制分支中保留的会话根目录文档。 */
async function copySessionFiles(outputs, oldDir, newDir) {
  const files = new Set((outputs || []).map(item => item.sessionFile).filter(Boolean));
  for (const name of files) {
    if (!validName(name) || reservedOutput(name)) throw new Error('会话输出文件名无效');
    const file = path.join(oldDir, name);
    const stat = await fs.lstat(file).catch(err => { if (err.code === 'ENOENT') return null; throw err; });
    if (!stat) continue;
    if (!stat.isFile() || stat.nlink !== 1 || path.relative(file, await fs.realpath(file))) throw new Error('会话输出文件无效');
    await fs.copyFile(file, path.join(newDir, name), constants.COPYFILE_EXCL);
  }
}

module.exports = { directory, record, open, copySessionFiles };

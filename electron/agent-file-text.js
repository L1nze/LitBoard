/* """限量读取 UTF-8，生成精确替换结果和供用户审阅的差异。""" */
'use strict';

const fs = require('node:fs/promises');
const { constants } = require('node:fs');
const crypto = require('node:crypto');
const maxBytes = 1024 * 1024;

/** 读取普通文件并核对身份、长度和编码。 */
async function readState(file) {
  const stat = await fs.lstat(file);
  if (!stat.isFile() || stat.nlink !== 1 || stat.size > maxBytes) throw new Error('只支持 1 MiB 以内的普通文本文件');
  const fd = await fs.open(file, constants.O_RDONLY | (constants.O_NOFOLLOW || 0));
  try {
    const opened = await fd.stat();
    if (opened.dev !== stat.dev || opened.ino !== stat.ino || opened.nlink !== 1) throw new Error('文件已变更，请重新读取');
    const bytes = Buffer.alloc(stat.size + 1);
    let used = 0;
    while (used < bytes.length) {
      const part = await fd.read(bytes, used, bytes.length - used, used);
      if (!part.bytesRead) break;
      used += part.bytesRead;
    }
    if (used !== stat.size || (await fd.stat()).mtimeMs !== stat.mtimeMs) throw new Error('文件已变更，请重新读取');
    const raw = bytes.subarray(0, used);
    const text = new TextDecoder('utf-8', { fatal: true }).decode(raw);
    checkText(text);
    return { raw, text, bom: raw.subarray(0, 3).equals(Buffer.from([239, 187, 191])), mode: stat.mode,
      hash: crypto.createHash('sha256').update(raw).digest('hex'), identity: stat.dev + '/' + stat.ino, mtimeMs: stat.mtimeMs };
  } finally { await fd.close(); }
}

/** 拒绝无效 Unicode、二进制和超限正文。 */
function checkText(text) {
  if (typeof text !== 'string' || Buffer.byteLength(text) > maxBytes ||
      /[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]/.test(text) || !text.isWellFormed()) throw new Error('需要 1 MiB 以内的 UTF-8 文本');
}

/** 把规范化换行的偏移还原为原文偏移。 */
function rawOffset(text, offset) {
  let pos = 0;
  for (let n = 0; n < offset; n++, pos++) if (text.startsWith('\r\n', pos)) pos++;
  return pos;
}

/** 唯一匹配旧片段并保留周边换行。 */
function replaceText(text, oldText, newText) {
  checkText(oldText);
  if (!oldText && !text) return newText;
  if (!oldText) throw new Error('修改已有文件需要提供非空的 oldText');
  const normalized = text.replace(/\r\n/g, '\n'), needle = oldText.replace(/\r\n/g, '\n');
  const start = normalized.indexOf(needle);
  if (start < 0 || normalized.indexOf(needle, start + 1) >= 0) throw new Error('旧片段须精确且唯一，请重读并补足上下文');
  const left = rawOffset(text, start), right = rawOffset(text, start + needle.length);
  const ending = (text.slice(left, right).match(/\r?\n/) || text.match(/\r?\n/) || ['\n'])[0];
  return text.slice(0, left) + newText.replace(/\r?\n/g, ending) + text.slice(right);
}

/** 生成完整变更行与附近上下文。 */
function diff(before, after) {
  const a = before ? before.split(/\r?\n/) : [], b = after ? after.split(/\r?\n/) : [];
  let start = 0, end = 0;
  while (start < a.length && start < b.length && a[start] === b[start]) start++;
  while (end < a.length - start && end < b.length - start && a[a.length - 1 - end] === b[b.length - 1 - end]) end++;
  const removed = a.slice(start, a.length - end), added = b.slice(start, b.length - end);
  return ['@@ -' + (start + 1) + ',' + removed.length + ' +' + (start + 1) + ',' + added.length + ' @@']
    .concat(a.slice(Math.max(0, start - 2), start).map(x => '  ' + x), removed.map(x => '- ' + x),
      added.map(x => '+ ' + x), a.slice(a.length - end, a.length - end + 2).map(x => '  ' + x)).join('\n')
    .replace(/[\u061c\u200b-\u200f\u202a-\u202e\u2066-\u2069\ufeff]/g, ch => '\\u' + ch.charCodeAt(0).toString(16).padStart(4, '0'));
}

module.exports = { readState, checkText, replaceText, diff, maxBytes };

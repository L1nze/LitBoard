/* """用 ripgrep 遍历一次目录，按 glob 筛选，分批搜索可读取文本并限量返回命中行。""" */
'use strict';

const fs = require('node:fs/promises');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { maxBytes, readState } = require('./agent-file-text.js');
const paths = require('./agent-file-paths.js');
const binary = process.platform === 'win32'
  ? path.join(__dirname.replace(/([\\/]app\.asar)(?=[\\/])/, '$1.unpacked'), '../vendor/ripgrep/rg.exe')
  : '/usr/bin/rg';

/** 按边界流式拆分记录，提前退出时终止子进程。 */
async function* records(args, cwd, separator, signal, status) {
  signal.throwIfAborted();
  const child = spawn(binary, ['--no-config', ...args], { cwd, windowsHide: true, shell: false, stdio: ['ignore', 'pipe', 'pipe'], signal });
  let error, diagnostic = '', carry = '';
  child.on('error', e => { error = e; });
  const closed = new Promise(resolve => child.once('close', resolve));
  child.stderr.setEncoding('utf8').on('data', chunk => { diagnostic = (diagnostic + chunk).slice(-600); });
  try {
    for await (const chunk of child.stdout.setEncoding('utf8')) {
      const rows = (carry + chunk).split(separator);
      carry = rows.pop();
      yield* rows;
    }
    if (carry) yield carry;
    const code = await closed;
    signal.throwIfAborted();
    if (error) throw error;
    if (code === 2 && separator === '\n') throw new Error(diagnostic.trim() || '正文搜索失败');
    if (code === 2) status.partial = true;
    else if (code !== 0 && code !== 1) throw new Error('ripgrep 未正常完成搜索');
  } finally { child.kill(); await closed; }
}

/** 校验模型输入，只接受检索参数。 */
function searchOptions(input) {
  const { pattern, glob } = input;
  if (pattern !== undefined && (typeof pattern !== 'string' || !pattern || pattern.length > 2048 || /[\0\r\n]/.test(pattern))) {
    throw new Error('正文模式须为非空单行，最多 2048 字符');
  }
  if (glob !== undefined && (typeof glob !== 'string' || !glob || glob.length > 256 || /[\0\r\n]/.test(glob))) throw new Error('文件名模式无效');
  if (glob && (/\{[^}]*\.\.|[{}].*\{/.test(glob))) throw new Error('一次仅支持一组枚举扩展名，例如 *.{md,txt}');
  if (!pattern && !glob) throw new Error('请指定 glob 或正文 pattern');
  const limit = input.limit ?? 40;
  if (!Number.isInteger(limit) || limit < 1 || limit > 100) throw new Error('limit 必须是 1 到 100 的整数');
  return { pattern, glob: glob?.replaceAll('\\', '/'), limit, literal: input.literal === true, ignoreCase: input.ignoreCase === true };
}

/** 遍历一次，按文件名过滤并限制每批命令行长度。 */
async function* groups(root, files, opts, allowed, signal) {
  let batch = [], chars = 0;
  const groupSize = opts.pattern ? 128 : Math.min(128, opts.limit + 1);
  for await (const relative of files) {
    signal.throwIfAborted();
    const name = relative.replace(/^\.[\\/]/, '').split(path.sep).join('/');
    if (!name.split('/').every(paths.validName) || !allowed(path.join(root, name))) continue;
    if (opts.glob && !path.posix.matchesGlob(opts.glob.includes('/') ? name : path.posix.basename(name), opts.glob)) continue;
    if (batch.length && (batch.length >= groupSize || chars + name.length > 24000)) {
      yield batch; batch = []; chars = 0;
    }
    batch.push(name); chars += name.length + 5;
  }
  if (batch.length) yield batch;
}

/** 排除链接、特殊文件和超限正文。 */
async function candidate(root, name, opts, status) {
  const file = path.join(root, name);
  try {
    const stat = await fs.lstat(file);
    if (!stat.isFile() || stat.nlink !== 1 || (opts.pattern && stat.size > maxBytes)) return null;
    if (path.relative(file, await fs.realpath(file))) return null;
    return { name, stat };
  } catch (error) { status.partial = true; return null; }
}

/** 同时限制命中条数和序列化后的工具结果。 */
function addMatch(result, match, limit) {
  const cost = JSON.stringify(match).length + 1;
  if (result.matches.length >= limit || result.budget < cost) { result.truncated = true; return false; }
  result.matches.push(match);
  result.budget -= cost;
  return true;
}

/** 只从通过现有 UTF-8 读取校验的原文取片段。 */
async function matchedFile(root, name, stat, status) {
  const file = path.join(root, name);
  try {
    if (path.relative(file, await fs.realpath(file))) { status.partial = true; return null; }
    const data = await readState(file);
    if (data.identity !== stat.dev + '/' + stat.ino || data.mtimeMs !== stat.mtimeMs ||
        data.raw.length !== stat.size || path.relative(file, await fs.realpath(file))) { status.partial = true; return null; }
    return { text: data.text, line: 1, offset: 0 };
  } catch (error) { status.partial = true; return null; }
}

/** 按行递进，返回命中附近可供 read_file 续读的位置。 */
function excerpt(file, line, column) {
  while (file.line < line) {
    const end = file.text.indexOf('\n', file.offset);
    if (end < 0) return null;
    file.offset = end + 1; file.line++;
  }
  const end = file.text.indexOf('\n', file.offset);
  const source = file.text.slice(file.offset, end < 0 ? undefined : end).replace(/\r$/, '');
  const start = Math.max(0, Buffer.from(source).subarray(0, column - 1).toString('utf8').length - 60);
  return { line, offset: file.offset + start, text: (start ? '…' : '') + source.slice(start, start + 320) + (start + 320 < source.length ? '…' : '') };
}

/** 以原生正则匹配一批文件，复用已命中文件的行。 */
async function grepBatch(root, batch, opts, signal, result) {
  const approved = new Map(batch.map(({ name, stat }) => [name, stat]));
  const args = ['--crlf', '--no-heading', '--color=never', '--path-separator=/', '-nH', '--column', '--null', '--max-columns=1', '--max-filesize=1M'];
  if (opts.literal) args.push('--fixed-strings');
  if (opts.ignoreCase) args.push('--ignore-case');
  args.push('--regexp', opts.pattern, '--', ...(batch.length ? batch.map(item => './' + item.name) : ['-']));
  let last, file;
  for await (const record of records(args, root, '\n', signal, result)) {
    const hit = /^([^\0]+)\0(\d+):(\d+):/.exec(record);
    if (!hit) continue;
    const [, raw, line, column] = hit, name = raw.replace(/^\.\//, '');
    if (!approved.has(name)) continue;
    if (last !== name) { file = await matchedFile(root, name, approved.get(name), result); last = name; }
    const match = file && excerpt(file, Number(line), Number(column));
    if (match && !addMatch(result, { path: name, ...match }, opts.limit)) return;
  }
}

/** 按批校验候选，直接返回文件名或执行正文匹配。 */
async function collect(root, files, opts, allowed, signal, result) {
  let searched = false;
  for await (const group of groups(root, files, opts, allowed, signal)) {
    const items = (await Promise.all(group.map(name => candidate(root, name, opts, result)))).filter(Boolean);
    signal.throwIfAborted();
    if (!items.length) continue;
    if (opts.pattern) { await grepBatch(root, items, opts, signal, result); searched = true; }
    else for (const item of items) if (!addMatch(result, { path: item.name }, opts.limit)) return;
    if (result.truncated) return;
  }
  if (opts.pattern && !searched) await grepBatch(root, [], opts, signal, result);
}

/** 在遍历源头剪去已知敏感目录，保留逐文件权限核验。 */
function listArgs(root, protectedDirs) {
  const args = ['--files', '--null', '--no-require-git', '--glob', '!node_modules'];
  for (const dir of protectedDirs || []) {
    const rel = path.relative(root, dir);
    if (!rel || rel === '..' || rel.startsWith('..' + path.sep) || path.isAbsolute(rel)) continue;
    const literal = rel.split(path.sep).join('/').replace(/[[\]{}*?\\]/g, '\\$&');
    args.push('--glob', '!/' + literal);
  }
  return args.concat('--', '.');
}

/** 搜索指定目录或单个文件，支持停止和超时。 */
async function searchFiles(target, input, protectedDirs, signal) {
  const opts = searchOptions(input);
  const timer = AbortSignal.timeout(20000), stop = AbortSignal.any([signal, timer]);
  const dir = (await fs.lstat(target.file)).isDirectory();
  const root = dir ? target.file : path.dirname(target.file);
  const result = { root, matches: [], truncated: false, partial: false, budget: 10000 - JSON.stringify(root).length };
  const files = dir ? records(listArgs(root, protectedDirs), root, '\0', stop, result) : [path.basename(target.file)];
  const allowed = file => !protectedDirs || file === target.file || !paths.sensitivePath(file, protectedDirs);
  try {
    await collect(root, files, opts, allowed, stop, result);
    stop.throwIfAborted();
    delete result.budget;
    return result;
  } catch (error) {
    if (signal.aborted) throw new Error('该轮已停止');
    if (timer.aborted) throw new Error('文件检索超时，请缩小目录或文件名模式');
    throw error;
  }
}

module.exports = { searchFiles };

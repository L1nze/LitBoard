'use strict';

/* files:* + clipboard:* + csl:* —— 文件对话框、受管目录存储、剪贴板与 CSL 样式缓存
 * （自 main.js registerIpc 平移）。 */

const { clipboard, dialog, net, shell } = require('electron');
const fs = require('node:fs/promises');
const path = require('node:path');
const crypto = require('node:crypto');
const { storeFileInto, storeDirInto, resolveSnapshotEntry } = require('../integrations.js');
const { itemAttachmentDir, duplicatePdfPath, storeItemAttachment } = require('../item-storage.js');
const ctx = require('./context.js');
const itemStores = { storeFileInto, storeDirInto };
const pendingPdfWrites = new Map();

module.exports = { register: register };

function decodeImportText(bytes) {
  const buffer = Buffer.from(bytes || []);
  if (buffer.length >= 2 && buffer[0] === 0xff && buffer[1] === 0xfe) return buffer.subarray(2).toString('utf16le');
  if (buffer.length >= 2 && buffer[0] === 0xfe && buffer[1] === 0xff) {
    const swapped = Buffer.alloc(Math.max(0, buffer.length - 2));
    for (let i = 2; i + 1 < buffer.length; i += 2) {
      swapped[i - 2] = buffer[i + 1];
      swapped[i - 1] = buffer[i];
    }
    return swapped.toString('utf16le');
  }
  if (buffer.length >= 3 && buffer[0] === 0xef && buffer[1] === 0xbb && buffer[2] === 0xbf) {
    return buffer.subarray(3).toString('utf8');
  }
  return new TextDecoder('utf-8', { fatal: false }).decode(buffer);
}

function storageError(error) {
  if (error && error.message === 'INVALID_PAPER_ID') return ctx.T('无效的条目 ID');
  if (error && error.message === 'INVALID_SOURCE_PATH') return ctx.T('无效的源文件路径');
  if (error && error.message === 'ATTACHMENT_COPY_MISMATCH') return ctx.T('附件复制校验失败');
  return String(error && error.message || error);
}

function register() {
  ctx.handle('files:choose-import', async function () {
    const result = await dialog.showOpenDialog(ctx.mainWindow, {
      title: ctx.T('导入文献'),
      properties: ['openFile', 'multiSelections'],
      filters: [
        { name: ctx.T('支持的文献文件'), extensions: ['bib', 'bibtex', 'txt', 'json', 'ris', 'xml', 'pdf'] },
        { name: ctx.T('所有文件'), extensions: ['*'] }
      ]
    });
    if (result.canceled) return [];
    return Promise.all(result.filePaths.map(async function (filePath) {
      const ext = path.extname(filePath).toLowerCase();
      const item = { name: path.basename(filePath), path: filePath, extension: ext };
      try {
        if (ext !== '.pdf') item.text = decodeImportText(await fs.readFile(filePath));
      } catch (error) {
        item.error = String(error && error.message || error);
      }
      return item;
    }));
  });

  ctx.handle('files:save', async function (_event, options) {
    const result = await dialog.showSaveDialog(ctx.mainWindow, {
      title: ctx.T('导出 LitBoard 数据'),
      defaultPath: options && options.name ? options.name : 'litboard-export.txt',
      filters: options && Array.isArray(options.filters) ? options.filters : undefined
    });
    if (result.canceled || !result.filePath) return false;
    // 二进制导出（docx 等）走 bytes；文本走 content
    if (options && options.bytes && options.bytes.length) await fs.writeFile(result.filePath, Buffer.from(options.bytes));
    else await fs.writeFile(result.filePath, String(options.content || ''), 'utf8');
    return true;
  });

  ctx.handle('files:open-path', async function (_event, filePath) {
    if (typeof filePath !== 'string' || !path.isAbsolute(filePath)) return ctx.T('无效的文件路径');
    return shell.openPath(filePath);
  });
  // 在系统文件管理器中定位（并选中）文件：Zotero「Show File」式
  ctx.handle('files:reveal', async function (_event, filePath) {
    if (typeof filePath !== 'string' || !path.isAbsolute(filePath)) return ctx.T('无效的文件路径');
    try {
      await fs.access(filePath);
    } catch (error) {
      return ctx.T('文件不存在：') + filePath;
    }
    shell.showItemInFolder(filePath);
    return '';
  });
  ctx.handle('files:read-bytes', async function (_event, filePath) {
    if (typeof filePath !== 'string' || !path.isAbsolute(filePath)) throw new Error(ctx.T('无效的文件路径'));
    // 目录 → 找快照主入口（Zotero 快照是目录型附件，入口为 index.html；F12）
    filePath = await resolveSnapshotEntry(filePath);
    return new Uint8Array(await fs.readFile(filePath));
  });
  ctx.handle('clipboard:write', function (_event, value) {
    clipboard.writeText(String(value || ''));
    return true;
  });

  ctx.handle('files:choose-directory', async function (_event, options) {
    const result = await dialog.showOpenDialog(ctx.mainWindow, {
      title: options && options.title ? String(options.title) : ctx.T('选择目录'),
      defaultPath: options && options.defaultPath && path.isAbsolute(String(options.defaultPath))
        ? String(options.defaultPath) : undefined,
      properties: ['openDirectory', 'createDirectory']
    });
    return result.canceled || !result.filePaths[0] ? '' : result.filePaths[0];
  });

  // 拖入文件夹导入用：递归枚举目录树（跳过隐藏项；符号链接/junction 不跟随，天然防环）。
  // 超限（层级/文件数/字节数）如实报错，绝不静默截断
  ctx.handle('files:scan-folder', async function (_event, options) {
    const rootPath = String(options && options.path || '');
    if (!path.isAbsolute(rootPath)) return { error: ctx.T('无效的目录路径') };
    const MAX_DEPTH = 48, MAX_FILES = 5000, MAX_BYTES = 5 * 1024 * 1024 * 1024;
    const files = [], unreadable = [];
    let hiddenSkipped = 0, totalBytes = 0;
    async function walk(current, prefix, depth) {
      if (depth > MAX_DEPTH) throw new Error('TOO_DEEP');
      let entries;
      try { entries = await fs.readdir(current, { withFileTypes: true }); }
      catch (error) {
        if (!prefix) throw error;
        unreadable.push({ rel: prefix, error: String(error && error.message || error) });
        return;
      }
      for (const entry of entries) {
        if (entry.name.startsWith('.')) { hiddenSkipped++; continue; }
        const abs = path.join(current, entry.name);
        const rel = prefix ? prefix + '/' + entry.name : entry.name;
        if (entry.isDirectory()) { await walk(abs, rel, depth + 1); continue; }
        if (!entry.isFile()) continue;
        let stat;
        try { stat = await fs.stat(abs); }
        catch (error) {
          unreadable.push({ rel: rel, error: String(error && error.message || error) });
          continue;
        }
        const size = stat.size;
        totalBytes += size;
        const resolved = path.resolve(abs);
        const sourceKey = crypto.createHash('sha256').update(
          (process.platform === 'win32' ? resolved.toLowerCase() : resolved) + '\0' + size + '\0' + Math.trunc(stat.mtimeMs)).digest('hex');
        files.push({ rel: rel, name: entry.name, ext: path.extname(entry.name).toLowerCase(),
          abs: abs, size: size, sourceKey: sourceKey });
        if (files.length > MAX_FILES) throw new Error('TOO_MANY_FILES');
        if (totalBytes > MAX_BYTES) throw new Error('TOO_MANY_BYTES');
      }
    }
    try {
      const stat = await fs.stat(rootPath).catch(function () { return null; });
      if (!stat || !stat.isDirectory()) return { error: ctx.T('不是有效目录：') + rootPath };
      await walk(rootPath, '', 0);
    } catch (error) {
      const code = error && error.message;
      if (code === 'TOO_MANY_FILES' || code === 'TOO_MANY_BYTES') {
        return { error: ctx.T('文件夹过大（超过 {files} 个文件或 5 GB），请分批导入', { files: MAX_FILES }) };
      }
      if (code === 'TOO_DEEP') return { error: ctx.T('目录层级过深（超过 48 层），无法导入') };
      return { error: String(error && error.message || error) };
    }
    return { ok: true, rootName: path.basename(rootPath), rootPath: rootPath,
      files: files, hiddenSkipped: hiddenSkipped, unreadable: unreadable };
  });

  // 通用文件选择（添加附件用）
  ctx.handle('files:choose-files', async function (_event, options) {
    const result = await dialog.showOpenDialog(ctx.mainWindow, {
      title: options && options.title ? String(options.title) : ctx.T('选择文件'),
      properties: ['openFile', 'multiSelections']
    });
    if (result.canceled) return [];
    return result.filePaths.map(function (filePath) {
      return { name: path.basename(filePath), path: filePath, extension: path.extname(filePath).toLowerCase() };
    });
  });

  // 按模板重命名附件：同目录改名，冲突自动加 -2 后缀，不覆盖任何现有文件
  ctx.handle('files:rename', async function (_event, options) {
    try {
      const oldPath = String(options && options.path || '');
      const base = String(options && options.baseName || '').trim();
      let illegal = !base || base !== base.trim();
      for (let i = 0; i < base.length && !illegal; i++) {
        const code = base.charCodeAt(i);
        if (code < 0x20 || '\\/:*?"<>|'.indexOf(base[i]) !== -1) illegal = true;
      }
      if (!path.isAbsolute(oldPath) || illegal) return { error: ctx.T('无效的重命名请求') };
      const dir = path.dirname(oldPath);
      const ext = path.extname(oldPath);
      let target = path.join(dir, base + ext);
      if (path.resolve(target) === path.resolve(oldPath)) {
        return { path: oldPath, name: path.basename(oldPath), unchanged: true };
      }
      let counter = 2;
      while (true) {
        if (path.relative(oldPath, target) === '') return { path: oldPath, name: path.basename(oldPath), unchanged: true };
        try {
          await fs.access(target);
          target = path.join(dir, base + '-' + counter + ext);
          counter++;
        } catch (error) { break; }
      }
      await fs.rename(oldPath, target);
      return { path: target, name: path.basename(target) };
    } catch (error) { return { error: String(error && error.message || error) }; }
  });

  // 批量导出 PDF：把 sources 逐个复制到目标目录，重名自动加 -2/-3 后缀，不覆盖现有文件
  ctx.handle('files:export-pdfs', async function (_event, options) {
    try {
      const dir = String(options && options.dir || '');
      const files = Array.isArray(options && options.files) ? options.files : [];
      if (!path.isAbsolute(dir)) return { error: ctx.T('无效的目标目录') };
      if (!files.length) return { copied: [], failed: [] };
      await fs.mkdir(dir, { recursive: true });
      const copied = [];
      const failed = [];
      for (const file of files) {
        const src = String(file && file.path || '');
        let base = String(file && file.name || '').trim();
        if (!base) base = 'paper';
        if (!/\.pdf$/i.test(base)) base += '.pdf';
        if (/[\\/:*?"<>|\u0000-\u001f]/.test(base)) {
          failed.push({ name: base, reason: ctx.T('无效的文件路径') });
          continue;
        }
        if (!path.isAbsolute(src)) { failed.push({ name: base, reason: ctx.T('无效源路径') }); continue; }
        try { await fs.access(src); } catch (error) { failed.push({ name: base, reason: ctx.T('源文件不存在') }); continue; }
        const ext = path.extname(base);
        const stem = base.slice(0, base.length - ext.length);
        let target = path.join(dir, base);
        let counter = 2;
        try {
          while (true) {
            try {
              await fs.copyFile(src, target, fs.constants.COPYFILE_EXCL);
              break;
            } catch (error) {
              if (error.code !== 'EEXIST') throw error;
              target = path.join(dir, stem + '-' + counter + ext);
              counter++;
            }
          }
          copied.push({ name: path.basename(target) });
        } catch (error) {
          failed.push({ name: base, reason: String(error && error.message || error) });
        }
      }
      return { copied: copied, failed: failed };
    } catch (error) {
      return { error: String(error && error.message || error) };
    }
  });

  // 新附件按文献 ID 存进受管目录；未提供 ID 的旧调用方仍可写入旧平铺目录。
  ctx.handle('files:store-pdf', async function (_event, options) {
    try {
      const src = String(options && options.path || '');
      if (!path.isAbsolute(src)) return { error: ctx.T('无效的源文件路径') };
      try { await fs.access(src); } catch (error) { return { error: ctx.T('源文件不存在：') + src }; }
      if (options && options.paperId) {
        return await storeItemAttachment(ctx.dataPathState.configDir, options.paperId, src, '.pdf', false, itemStores);
      }
      return await storeFileInto(path.join(ctx.dataPathState.configDir, 'synced-attachments'), src, '.pdf');
    } catch (error) {
      return { error: storageError(error) };
    }
  });

  ctx.handle('files:store-attachment', async function (_event, options) {
    try {
      const src = String(options && options.path || '');
      if (!path.isAbsolute(src)) return { error: ctx.T('无效的源文件路径') };
      const duplicate = await duplicatePdfPath(src, options && options.existing);
      if (duplicate) return { path: duplicate, name: path.basename(duplicate), duplicate: true };
      return await storeItemAttachment(ctx.dataPathState.configDir, options && options.paperId,
        src, path.extname(src), false, itemStores);
    } catch (error) { return { error: storageError(error) }; }
  });

  // 旧库逐条迁移：只复制并逐字节校验，渲染层确认保存新路径后原件仍保留。
  ctx.handle('files:organize-item', async function (_event, options) {
    const paperId = String(options && options.paperId || '');
    const list = (Array.isArray(options && options.attachments) ? options.attachments : []).slice(0, 500);
    try { itemAttachmentDir(ctx.dataPathState.configDir, paperId); }
    catch (error) { return { error: storageError(error), updated: [], failed: [] }; }
    const updated = [], failed = [];
    for (const attachment of list) {
      if (!attachment || !attachment.id || !attachment.path) continue;
      try {
        const copied = await storeItemAttachment(ctx.dataPathState.configDir, paperId, attachment.path,
          path.extname(String(attachment.fileName || attachment.path)), true, itemStores);
        if (!copied.unchanged) updated.push({ id: String(attachment.id), from: String(attachment.path), path: copied.path });
      } catch (error) {
        failed.push({ id: String(attachment.id), error: storageError(error) });
      }
    }
    return { updated: updated, failed: failed };
  });

  // 在线获取 CSL 样式（缓存到配置目录/csl-styles/）
  ctx.handle('csl:fetch-style', async function (_event, styleId) {
    const id = String(styleId || '').trim().toLowerCase();
    if (!/^[a-z0-9][a-z0-9-]{1,80}$/.test(id)) throw new Error(ctx.T('无效的样式名'));
    const dir = path.join(ctx.dataPathState.configDir, 'csl-styles');
    await fs.mkdir(dir, { recursive: true });
    const target = path.join(dir, id + '.csl');
    try {
      return await fs.readFile(target, 'utf8');
    } catch (error) {}
    const response = await net.fetch('https://www.zotero.org/styles/' + encodeURIComponent(id));
    if (!response.ok) throw new Error(ctx.T('样式下载失败（') + response.status + '）');
    const text = await response.text();
    if (!/^\s*<\?xml[\s\S]*<style[\s>]/.test(text)) throw new Error(ctx.T('下载到的不是有效 CSL 样式'));
    await fs.writeFile(target, text, 'utf8');
    return text;
  });

  // 把修改后的 PDF 字节写回原文件（批注写回用；首次写前保留 .litbak 备份）
  ctx.handle('files:write-pdf', async function (_event, options) {
    const filePath = String(options && options.path || '');
    if (!path.isAbsolute(filePath) || !/\.pdf$/i.test(filePath)) return { error: ctx.T('无效的 PDF 路径') };
    const bytes = options && options.bytes;
    if (!bytes || !bytes.length) return { error: ctx.T('没有可写入的内容') };
    const resolved = path.resolve(filePath);
    const key = process.platform === 'win32' ? resolved.toLowerCase() : resolved;
    const previous = pendingPdfWrites.get(key) || Promise.resolve();
    // 同一 PDF 的写入按调用顺序执行，防止并发替换冲突和旧内容晚到覆盖。
    const writing = previous.then(async function () {
      const temp = filePath + '.' + crypto.randomUUID() + '.litwrite';
      try {
        const backup = filePath + '.litbak';
        try {
          await fs.copyFile(filePath, backup, fs.constants.COPYFILE_EXCL); // 首次写回前留底，并发时也不覆盖
        } catch (error) {
          if (error.code !== 'EEXIST') throw error;
        }
        await fs.writeFile(temp, Buffer.from(bytes), { flag: 'wx' });
        // 同目录 rename 原子替换；失败时原件必须仍在，不能先删除原文件。
        await fs.rename(temp, filePath);
        return { ok: true, backup: backup };
      } catch (error) {
        return { error: String(error && error.message || error) };
      } finally {
        await fs.rm(temp, { force: true }).catch(function () {});
      }
    });
    pendingPdfWrites.set(key, writing);
    try {
      return await writing;
    } finally {
      if (pendingPdfWrites.get(key) === writing) pendingPdfWrites.delete(key);
    }
  });

  // 笔记图片入库：复制/解码写入 <配置目录>/note-assets/<noteId>/（受管目录，登记过路径迁移/备份/同步）
  ctx.handle('files:store-note-image', async function (_event, options) {
    try {
      const noteId = String(options && options.noteId || '').replace(/[^A-Za-z0-9_-]/g, '');
      if (!noteId) return { error: ctx.T('无效的笔记 ID') };
      const dir = path.join(ctx.dataPathState.configDir, 'note-assets', noteId);
      await fs.mkdir(dir, { recursive: true });
      let buffer = null;
      let baseName = 'image';
      const dataUrl = String(options && options.dataUrl || '');
      if (dataUrl) {
        const match = dataUrl.match(/^data:image\/([a-z0-9+.-]+);base64,(.+)$/i);
        if (!match) return { error: ctx.T('无效的图片数据') };
        buffer = Buffer.from(match[2], 'base64');
        baseName = 'image.' + (/^svg/i.test(match[1]) ? 'svg' : match[1].replace(/\+/g, '.').replace(/[^a-z0-9.]/g, '') || 'png');
      } else {
        const src = String(options && options.path || '');
        if (!path.isAbsolute(src)) return { error: ctx.T('无效的源文件路径') };
        try { buffer = await fs.readFile(src); } catch (error) { return { error: ctx.T('源文件不存在：') + src }; }
        baseName = path.basename(src);
      }
      const safe = baseName.replace(/[\\/:*"<>\u0000-\u001f|-]/g, '_').slice(-80) || 'image.png';
      let target = path.join(dir, safe);
      let suffix = 0;
      while (true) {
        try { await fs.access(target); suffix++; target = path.join(dir, suffix + '-' + safe); }
        catch (error) { break; }
      }
      await fs.writeFile(target, buffer);
      const rel = 'note-assets/' + noteId + '/' + path.basename(target);
      return { path: target, rel: rel };
    } catch (error) { return { error: String(error && error.message || error) }; }
  });

  // 原子写入自动同步 .bib：先写同目录临时文件再 rename，避免 LaTeX 编译器读到半截内容
  ctx.handle('files:write-bib', async function (_event, options) {
    try {
      const target = String(options && options.filePath || '').trim();
      if (!path.isAbsolute(target) || !/\.bib$/i.test(target)) return { error: ctx.T('无效的 .bib 目标路径') };
      const content = String(options && options.content || '');
      const dir = path.dirname(target);
      await fs.mkdir(dir, { recursive: true });
      const tmp = path.join(dir, '.' + path.basename(target) + '.tmp-' + crypto.randomUUID());
      try {
        await fs.writeFile(tmp, content, { encoding: 'utf8', flag: 'wx' });
        await fs.rename(tmp, target);
      } finally { await fs.rm(tmp, { force: true }); }
      return { ok: true, path: target, bytes: Buffer.byteLength(content, 'utf8') };
    } catch (error) { return { error: String(error && error.message || error) }; }
  });

  ctx.handle('files:choose-bib-target', async function (_event, defaultPath) {
    const result = await dialog.showSaveDialog(ctx.mainWindow, {
      title: ctx.T('选择自动同步 .bib 文件'),
      defaultPath: defaultPath || 'litboard.bib',
      filters: [{ name: 'BibTeX', extensions: ['bib'] }]
    });
    return result.canceled ? '' : String(result.filePath || '');
  });
}

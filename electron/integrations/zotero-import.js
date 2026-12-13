/* """Zotero 导入和附件迁移。""" */
'use strict';
const fs = require('node:fs/promises');
const path = require('node:path');
const crypto = require('node:crypto');
const LitModel = require('../../js/model.js');
const LitZotero = require('../../js/zotero.js');
const LitNoteMl = require('../../js/noteml.js');
const { itemAttachmentDir } = require('../item-storage.js');
const { availablePdfPath } = require('../pdfdownload.js');

/** 绑定当前实例的运行依赖。 */
function create({ options, request, decrypt, loadRawConfig, basicAuth, joinUrl, throwIfWebDavRateLimited,
    emitSyncProgress, openZoteroDb, closeZoteroDb, notifyProgress, extractZoteroRaw, resolveZoteroDir,
    zoteroFileExists, extractFirstPdfFromZip, storeFileInto, storeDirInto }) {
  /** 执行导入：抽取 + 映射 + （可选）资产复制进受管目录，逐项失败不丢整批 */
  async function importZoteroLibrary(input) {
    const dir = await resolveZoteroDir(input);
    const copyFiles = !input || input.copyFiles !== false;
    const handle = await openZoteroDb(dir);
    let mapped;
    try {
      const raw = extractZoteroRaw(handle.db);
      mapped = LitZotero.mapLibrary(raw, { dataDir: dir, fileExists: zoteroFileExists(),
        sourceLibraryId: raw.libraryId, noteFormat: 'richtext', sanitizeHtml: LitNoteMl.sanitizeHtml });
    } catch (error) {
      throw new Error('无法读取 Zotero 数据库，请确认目录正确并关闭 Zotero 后重试');
    } finally {
      await closeZoteroDb(handle);
    }
    const report = mapped.report;
    report.imported.assetsCopied = 0;
    report.imported.assetsSkipped = 0;
    // 重复导入：本地已有同 zoteroKey 的附件/笔记/条目不再复制文件（合并层也会判重）
    const existing = input && input.existing && typeof input.existing === 'object' ? input.existing : {};
    const skipKeys = function (list) {
      const out = {};
      (Array.isArray(list) ? list : []).forEach(function (key) { out[String(key)] = true; });
      return out;
    };
    const skipAttachments = skipKeys(existing.attachmentKeys);
    const skipNotes = skipKeys(existing.noteKeys);
    const skipPapers = skipKeys(existing.paperKeys);
    if (copyFiles) {
      const attachmentsDir = path.join(options.baseDir, 'synced-attachments');
      const noteAssetsRoot = path.join(options.baseDir, 'note-assets');
      const annotationImagesDir = path.join(options.baseDir, 'annotation-images');
      await fs.mkdir(attachmentsDir, { recursive: true });
      const assetMapPath = path.join(attachmentsDir, '.zotero-assets.json');
      let assetMap = {};
      try {
        assetMap = JSON.parse(await fs.readFile(assetMapPath, 'utf8'));
      } catch (e) {
        assetMap = {};
      }
      const paperById = {};
      mapped.workspace.papers.forEach(function (paper) { paperById[paper.id] = paper; });
      const noteById = {};
      (mapped.workspace.notes || []).forEach(function (note) { noteById[note.id] = note; });
      const jobs = [];
      for (const job of mapped.assets) {
        if (!job.sourcePath && !job.dataUri) continue;
        if (job.kind === 'file' || job.kind === 'snapshot-dir') {
          if (skipAttachments[job.zoteroKey]) {
            const storedPath = assetMap[job.zoteroKey];
            let fileValid = false;
            if (storedPath) {
              try { await fs.access(storedPath); fileValid = true; } catch (e) {}
            }
            if (fileValid) {
              const paper = paperById[job.paperId];
              const attachment = paper && paper.attachments.find(function (att) { return att.id === job.attachmentId; });
              if (attachment) attachment.path = storedPath;
              report.imported.assetsSkipped++;
              continue;
            }
          }
        }
        if (job.kind === 'note-image' && skipNotes[job.zoteroKey]) {
          report.imported.assetsSkipped++; continue;
        }
        if (job.kind === 'annotation-image' && skipPapers[String(job.paperId || '').slice(1)]) {
          report.imported.assetsSkipped++; continue;
        }
        jobs.push(job);
      }
      let done = 0;
      notifyProgress('integrations:zotero-progress', { phase: 'copy', done: 0, total: jobs.length });
      for (const job of jobs) {
        try {
          if (job.kind === 'file') {
            const paper = paperById[job.paperId];
            const attachment = paper && paper.attachments.find(function (att) { return att.id === job.attachmentId; });
            if (!attachment) throw new Error('附件记录不存在');
            const stored = await storeFileInto(itemAttachmentDir(options.baseDir, job.paperId),
              job.sourcePath, path.extname(job.fileName));
            attachment.path = stored.path;
            if (job.zoteroKey) assetMap[job.zoteroKey] = stored.path;
          } else if (job.kind === 'snapshot-dir') {
            const paper = paperById[job.paperId];
            const attachment = paper && paper.attachments.find(function (att) { return att.id === job.attachmentId; });
            if (!attachment) throw new Error('快照附件记录不存在');
            const stored = await storeDirInto(itemAttachmentDir(options.baseDir, job.paperId), job.sourcePath);
            attachment.path = stored.path;
            if (job.zoteroKey) assetMap[job.zoteroKey] = stored.path;
          } else if (job.kind === 'note-image') {
            const note = noteById[job.noteId];
            if (!note) throw new Error('笔记记录不存在');
            const targetDir = path.join(noteAssetsRoot, note.id);
            await fs.mkdir(targetDir, { recursive: true });
            const target = path.join(targetDir, path.basename(job.fileName));
            if (job.dataUri) {
              const base64 = job.dataUri.replace(/^data:image\/[a-z0-9+.-]+\s*;base64,/i, '');
              await fs.writeFile(target, Buffer.from(base64, 'base64'));
            } else {
              await fs.copyFile(job.sourcePath, target);
            }
            const entry = (note.assets || []).find(function (asset) { return asset.fileName === job.fileName && !asset.path.startsWith(noteAssetsRoot); });
            if (entry) entry.path = target;
          } else if (job.kind === 'annotation-image') {
            const paper = paperById[job.paperId];
            const annotation = paper && (paper.pdfAnnotations || []).find(function (ann) { return ann.id === job.annotationId; });
            if (!annotation) throw new Error('批注记录不存在');
            await fs.mkdir(annotationImagesDir, { recursive: true });
            const ext = path.extname(job.fileName).toLowerCase() || '.png';
            let target = path.join(annotationImagesDir, job.annotationId + ext);
            let suffix = 0;
            while (true) {
              try { await fs.access(target); suffix++; target = path.join(annotationImagesDir, job.annotationId + '-' + suffix + ext); }
              catch (error) { break; }
            }
            await fs.copyFile(job.sourcePath, target);
            annotation.imagePath = target;
          } else {
            continue;
          }
          report.imported.assetsCopied++;
        } catch (error) {
          report.failures.push({ kind: 'asset', key: job.zoteroKey, message: String(error && error.message || error) });
        }
        done++;
        notifyProgress('integrations:zotero-progress', { phase: 'copy', done: done, total: jobs.length });
      }
      try {
        await fs.writeFile(assetMapPath, JSON.stringify(assetMap, null, 2), 'utf8');
      } catch (e) {}
    }
    return { dir: dir, workspace: mapped.workspace, report: report };
  }

  async function migrateZoteroCloudAttachments(value) {
    const config = await loadRawConfig();
    const password = decrypt(config.nutstorePassword);
    if (!config.nutstoreUser || !password) throw new Error('请先配置坚果云账号和应用密码');
    const headers = { Authorization: basicAuth(config.nutstoreUser, password) };
    const cloudFolder = joinUrl(config.nutstoreUrl || 'https://dav.jianguoyun.com/dav/', config.zoteroWebDavFolder || 'zotero');
    const workspace = LitModel.normalizeWorkspace(value);
    const candidates = workspace.papers.filter(function (paper) { return !!paper.zoteroAttachmentKey; });
    let cursor = 0, downloaded = 0, existing = 0, missing = 0, failed = 0;
    const total = candidates.length;
    // 与云端整理同一教训：分钟级的多请求循环必须有实时进度，且 429 不能静默计为失败
    const report = function () {
      const done = downloaded + existing + missing + failed;
      emitSyncProgress({ scope: 'zotero-migrate', phase: 'download', done: done, total: total,
        message: '正在从坚果云迁移 Zotero 附件（' + done + '/' + total + '）…' });
    };
    async function worker() {
      while (cursor < candidates.length) {
        const paper = candidates[cursor++];
        if (paper.pdfPath) {
          try { await fs.access(paper.pdfPath); existing++; report(); continue; } catch (error) { paper.pdfPath = ''; }
        }
        const response = await request(joinUrl(cloudFolder, paper.zoteroAttachmentKey + '.zip'), { method: 'GET', headers: headers });
        throwIfWebDavRateLimited(response);
        if (response.status === 404) { missing++; report(); continue; }
        if (!response.ok) { failed++; report(); continue; }
        try {
          const archive = Buffer.from(await response.arrayBuffer());
          const pdf = extractFirstPdfFromZip(archive);
          const targetDir = itemAttachmentDir(options.baseDir, paper.id);
          await fs.mkdir(targetDir, { recursive: true });
          const target = await availablePdfPath(targetDir, paper.id + '.pdf');
          await fs.writeFile(target, pdf.data);
          const primary = (paper.attachments || []).find(function (att) { return att && att.kind === 'pdf'; });
          if (primary) {
            primary.path = target;
            primary.fileName = pdf.name || primary.fileName || 'PDF';
          } else {
            paper.attachments = [LitModel.normalizeAttachment({
              id: 'at' + crypto.randomBytes(8).toString('hex'), kind: 'pdf',
              path: target, fileName: pdf.name || 'PDF'
            })].concat(paper.attachments || []);
          }
          const normalized = LitModel.normalizePaper(paper);
          workspace.papers[workspace.papers.indexOf(paper)] = normalized;
          downloaded++;
          report();
        } catch (error) { failed++; report(); }
      }
    }
    await Promise.all([worker(), worker(), worker(), worker()]);
    return { workspace: workspace, downloaded: downloaded, existing: existing, missing: missing, failed: failed };
  }

  return { importZoteroLibrary, migrateZoteroCloudAttachments };
}

module.exports = { create };

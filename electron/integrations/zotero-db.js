/* """本地 Zotero 目录探测和快照读取。""" */
'use strict';
const fs = require('node:fs/promises');
const path = require('node:path');
const LitModel = require('../../js/model.js');

/** 绑定当前实例的运行依赖。 */
function create({ options, loadRawConfig, saveConfig }) {
  async function detectZoteroDataDir() {
    const candidates = [path.join(options.homeDir, 'Zotero'), path.join(options.homeDir, 'Documents', 'Zotero')];
    const config = await loadRawConfig();
    if (config.zoteroDataDir) candidates.unshift(config.zoteroDataDir);
    if (options.appDataDir) {
      const profilesDir = path.join(options.appDataDir, 'Zotero', 'Zotero', 'Profiles');
      try {
        const profiles = await fs.readdir(profilesDir, { withFileTypes: true });
        for (const profile of profiles) {
          if (!profile.isDirectory()) continue;
          try {
            const prefs = await fs.readFile(path.join(profilesDir, profile.name, 'prefs.js'), 'utf8');
            const match = prefs.match(/extensions\.zotero\.dataDir",\s*"((?:\\.|[^"])*)"/);
            if (match) candidates.unshift(JSON.parse('"' + match[1] + '"'));
          } catch (error) {}
        }
      } catch (error) {}
    }
    for (const dir of candidates) {
      try { await fs.access(path.join(dir, 'zotero.sqlite')); await saveConfig({ zoteroDataDir: dir }); return dir; } catch (error) {}
    }
    return '';
  }
  async function setZoteroDataDir(dir) {
    await fs.access(path.join(dir, 'zotero.sqlite'));
    await saveConfig({ zoteroDataDir: dir });
    return dir;
  }

  function parseExtra(extra, paper) {
    const text = String(extra || '');
    const status = text.match(/^LitBoard Status:\s*(unread|reading|read)$/mi);
    const rating = text.match(/^LitBoard Rating:\s*([0-5])$/mi);
    const notes = text.match(/^LitBoard Markdown:\s*([A-Za-z0-9+/=]+)$/mi);
    if (status) paper.status = status[1];
    if (rating) paper.rating = Number(rating[1]);
    if (notes) { try { paper.notes = Buffer.from(notes[1], 'base64').toString('utf8'); } catch (error) {} }
  }

  /** 只读打开 zotero.sqlite；被占用/锁定时复制快照再读（含 WAL） */
  async function openZoteroDb(dir) {
    const { DatabaseSync } = require('node:sqlite');
    const source = path.join(dir, 'zotero.sqlite');
    let db = null, snapshot = '';
    try {
      db = new DatabaseSync(source, { readOnly: true });
      db.prepare('SELECT 1').get();
    } catch (error) {
      if (db) { try { db.close(); } catch (closeError) {} db = null; }
      await fs.mkdir(options.baseDir, { recursive: true });
      snapshot = path.join(options.baseDir, 'zotero-read-snapshot-' + process.pid + '-' + Date.now() + '.sqlite');
      await fs.copyFile(source, snapshot);
      try { await fs.copyFile(source + '-wal', snapshot + '-wal'); } catch (walError) {}
      db = new DatabaseSync(snapshot, { readOnly: true });
    }
    return { db: db, snapshot: snapshot };
  }

  async function closeZoteroDb(handle) {
    if (handle && handle.db) { try { handle.db.close(); } catch (error) {} }
    if (handle && handle.snapshot) {
      await fs.rm(handle.snapshot, { force: true }).catch(function () {});
      await fs.rm(handle.snapshot + '-wal', { force: true }).catch(function () {});
      await fs.rm(handle.snapshot + '-shm', { force: true }).catch(function () {});
    }
  }

  async function importZoteroLocal() {
    const dir = await detectZoteroDataDir();
    if (!dir) throw new Error('未找到 Zotero 数据目录');
    let handle = null;
    try {
      handle = await openZoteroDb(dir);
      const db = handle.db;
      const items = db.prepare(`
        SELECT i.itemID, i.key, it.typeName
        FROM items i JOIN itemTypes it ON it.itemTypeID = i.itemTypeID
        WHERE it.typeName NOT IN ('attachment','note','annotation') AND i.itemID NOT IN (SELECT itemID FROM deletedItems)
      `).all();
      const byItemId = {};
      const papers = items.map(function (item) {
        const paper = { id: 'z' + item.key, zoteroKey: item.key, entryType: ({ conferencePaper: 'inproceedings',
          book: 'book', bookSection: 'incollection', thesis: 'phdthesis' })[item.typeName] || 'article',
          title: '(无标题)', authors: [], tags: [], folderIds: [], status: 'unread', rating: 0, notes: '', addedAt: Date.now() };
        byItemId[item.itemID] = paper; return paper;
      });
      db.prepare(`
        SELECT d.itemID, f.fieldName, v.value
        FROM itemData d JOIN fields f ON f.fieldID = d.fieldID JOIN itemDataValues v ON v.valueID = d.valueID
      `).all().forEach(function (row) {
        const paper = byItemId[row.itemID]; if (!paper) return;
        const map = { title: 'title', abstractNote: 'abstract', DOI: 'doi', url: 'url', volume: 'volume', pages: 'pages' };
        if (map[row.fieldName]) paper[map[row.fieldName]] = row.value;
        else if (['publicationTitle', 'proceedingsTitle', 'conferenceName', 'bookTitle', 'publisher', 'university'].includes(row.fieldName) && !paper.venue) paper.venue = row.value;
        else if (row.fieldName === 'date') paper.year = Number(String(row.value).match(/\d{4}/)?.[0]) || null;
        else if (row.fieldName === 'extra') parseExtra(row.value, paper);
      });
      try {
        db.prepare(`SELECT ic.itemID, c.firstName, c.lastName FROM itemCreators ic
          JOIN creators c ON c.creatorID = ic.creatorID ORDER BY ic.itemID, ic.orderIndex`).all().forEach(function (row) {
          if (byItemId[row.itemID]) byItemId[row.itemID].authors.push([row.firstName, row.lastName].filter(Boolean).join(' '));
        });
      } catch (error) {}
      try {
        db.prepare('SELECT it.itemID, t.name FROM itemTags it JOIN tags t ON t.tagID = it.tagID').all().forEach(function (row) {
          if (byItemId[row.itemID]) byItemId[row.itemID].tags.push(row.name);
        });
      } catch (error) {}
      const folders = [];
      try {
        const folderByCollection = {};
        const collectionRows = db.prepare('SELECT collectionID, key, collectionName, parentCollectionID FROM collections').all();
        collectionRows.forEach(function (row) {
          const folder = { id: 'fzc' + row.key, name: row.collectionName, parentId: '' };
          folderByCollection[row.collectionID] = folder; folders.push(folder);
        });
        collectionRows.forEach(function (row) {
          if (row.parentCollectionID && folderByCollection[row.parentCollectionID]) {
            folderByCollection[row.collectionID].parentId = folderByCollection[row.parentCollectionID].id;
          }
        });
        db.prepare('SELECT collectionID, itemID FROM collectionItems').all().forEach(function (row) {
          const paper = byItemId[row.itemID], folder = folderByCollection[row.collectionID];
          if (paper && folder) paper.folderIds.push(folder.id);
        });
      } catch (error) {}
      try {
        db.prepare(`SELECT ia.parentItemID, ai.key, ia.path, ia.contentType FROM itemAttachments ia
          JOIN items ai ON ai.itemID = ia.itemID WHERE ia.parentItemID IS NOT NULL AND ia.contentType = 'application/pdf'`).all().forEach(function (row) {
          const paper = byItemId[row.parentItemID]; if (!paper) return;
          const filename = String(row.path || '').replace(/^storage:/, '');
          paper.pdfFileName = filename || 'PDF';
          paper.zoteroAttachmentKey = row.key;
          if (filename) {
            const candidate = path.join(dir, 'storage', row.key, filename);
            try { require('node:fs').accessSync(candidate); paper.pdfPath = candidate; } catch (error) {}
          }
        });
      } catch (error) {}
      return LitModel.normalizeWorkspace({ papers: papers, folders: folders });
    } catch (error) {
      throw new Error('无法读取 Zotero 数据库，请确认目录正确并关闭 Zotero 后重试');
    } finally {
      await closeZoteroDb(handle);
    }
  }

  return { detectZoteroDataDir, setZoteroDataDir, openZoteroDb, closeZoteroDb, importZoteroLocal };
}

module.exports = { create };

/* """Zotero 表结构、条目和批注读取。""" */
'use strict';
const fs = require('node:fs/promises');
const path = require('node:path');
const LitZotero = require('../../js/zotero.js');
const LitNoteMl = require('../../js/noteml.js');

/** 绑定当前实例的运行依赖。 */
function create({ detectZoteroDataDir, openZoteroDb, closeZoteroDb }) {
  function zoteroQuery(db, sql, failures, label) {
    try { return db.prepare(sql).all(); } catch (error) {
      if (Array.isArray(failures)) failures.push({ kind: 'query', query: label || sql, message: String(error && error.message || error) });
      return [];
    }
  }
  function zoteroTableColumns(db, table) {
    try { return db.prepare('PRAGMA table_info(' + table + ')').all().map(function (row) { return row.name; }); }
    catch (error) { return []; }
  }
  function zoteroKeyFromUri(value) {
    const match = /\/items\/([A-Za-z0-9_-]+)\/?$/.exec(String(value || ''));
    return match ? match[1] : '';
  }

  /** 从 zotero.sqlite 抽取纯 JSON 快照（所有新查询各自容错，旧库缺表不致命） */
  function extractZoteroRaw(db) {
    const raw = { queryFailures: [] };
    const failures = raw.queryFailures;
    const libraryColumns = zoteroTableColumns(db, 'libraries');
    const libraries = libraryColumns.length ? zoteroQuery(db,
      'SELECT libraryID' + (libraryColumns.includes('libraryType') ? ', libraryType' : '') + ' FROM libraries', failures, 'libraries') : [];
    raw.personalLibraryIds = libraries.filter(function (row) { return row.libraryType === 'user' || Number(row.libraryID) === 1; })
      .map(function (row) { return row.libraryID; });
    raw.libraryId = raw.personalLibraryIds.length ? String(raw.personalLibraryIds[0]) : '1';
    raw.allItems = zoteroQuery(db,
      'SELECT i.itemID, i.key, i.libraryID, it.typeName FROM items i JOIN itemTypes it ON it.itemTypeID = i.itemTypeID', failures, 'items');
    if (!raw.allItems.length) {
      var failedItemsQuery = failures.some(function (failure) { return failure.query === 'items'; });
      var legacyItems = zoteroQuery(db,
        'SELECT i.itemID, i.key, it.typeName FROM items i JOIN itemTypes it ON it.itemTypeID = i.itemTypeID', failures, 'items-legacy');
      if (legacyItems.length) {
        raw.allItems = legacyItems;
        if (failedItemsQuery) raw.queryFailures = failures.filter(function (failure) { return failure.query !== 'items'; });
      }
    }
    raw.deletedItemIDs = zoteroQuery(db, 'SELECT itemID FROM deletedItems', failures, 'deletedItems').map(function (row) { return row.itemID; });
    raw.itemData = zoteroQuery(db,
      'SELECT d.itemID, f.fieldName, v.value FROM itemData d ' +
      'JOIN fields f ON f.fieldID = d.fieldID JOIN itemDataValues v ON v.valueID = d.valueID', failures, 'itemData');
    raw.creators = zoteroQuery(db,
      'SELECT ic.itemID, ct.creatorType, c.firstName, c.lastName, c.fieldMode, ic.orderIndex ' +
      'FROM itemCreators ic JOIN creators c ON c.creatorID = ic.creatorID ' +
      'LEFT JOIN creatorTypes ct ON ct.creatorTypeID = ic.creatorTypeID ORDER BY ic.itemID, ic.orderIndex', failures, 'creators');
    if (!raw.creators.length) {
      raw.creators = zoteroQuery(db,
        'SELECT ic.itemID, \'author\' AS creatorType, c.firstName, c.lastName, 0 AS fieldMode, ic.orderIndex ' +
        'FROM itemCreators ic JOIN creators c ON c.creatorID = ic.creatorID ORDER BY ic.itemID, ic.orderIndex', failures, 'creators-legacy');
    }
    raw.tags = zoteroQuery(db, 'SELECT it.itemID, t.name FROM itemTags it JOIN tags t ON t.tagID = it.tagID', failures, 'tags');
    raw.collections = zoteroQuery(db,
      'SELECT collectionID, key, collectionName, parentCollectionID FROM collections', failures, 'collections')
      .map(function (row) {
        return { collectionID: row.collectionID, key: row.key, name: row.collectionName, parentCollectionID: row.parentCollectionID };
      });
    raw.collectionItems = zoteroQuery(db, 'SELECT collectionID, itemID FROM collectionItems', failures, 'collectionItems');
    raw.notes = zoteroQuery(db,
      'SELECT n.itemID, n.parentItemID, i.key, n.title, n.note FROM itemNotes n JOIN items i ON i.itemID = n.itemID', failures, 'itemNotes');

    // 批注（Zotero 7+ itemAnnotations；列集合随版本变化，防御式探测）
    const annotationColumns = zoteroTableColumns(db, 'itemAnnotations');
    raw.annotations = [];
    if (annotationColumns.length) {
      const wanted = ['type', 'text', 'comment', 'color', 'pageLabel', 'position', 'sortOrder']
        .filter(function (col) { return annotationColumns.indexOf(col) !== -1; });
      const hasImageRelPath = annotationColumns.indexOf('imageRelPath') !== -1;
      raw.annotations = zoteroQuery(db,
        'SELECT a.itemID, a.parentItemID, i.key' +
        (wanted.length ? ', ' + wanted.map(function (col) { return 'a.' + col; }).join(', ') : '') +
        (hasImageRelPath ? ', a.imageRelPath' : '') +
        ' FROM itemAnnotations a JOIN items i ON i.itemID = a.itemID', failures, 'itemAnnotations')
        .map(function (row) {
          // 区域批注的渲染图：Zotero 7 存放在 cache/library/<批注 key>.png
          row.imagePath = row.imageRelPath || (row.type === 'image' ? 'cache/library/' + row.key + '.png' : '');
          delete row.imageRelPath;
          return row;
        });
    }

    raw.attachments = zoteroQuery(db,
      'SELECT ia.itemID, ia.parentItemID, i.key, ia.linkMode, ia.contentType, ia.path ' +
      'FROM itemAttachments ia JOIN items i ON i.itemID = ia.itemID', failures, 'itemAttachments');
    const urlByItemId = {};
    raw.itemData.forEach(function (row) {
      if (row.fieldName === 'url') urlByItemId[row.itemID] = row.value;
    });
    raw.attachments.forEach(function (row) { row.url = urlByItemId[row.itemID] || ''; });

    // 关联条目（relations 表结构随版本变化：itemID 对或 URI 对，两者都识别）
    raw.relations = [];
    if (zoteroTableColumns(db, 'relations').length) {
      const keyToItemId = {};
      raw.allItems.forEach(function (item) { keyToItemId[item.key] = item.itemID; });
      zoteroQuery(db, 'SELECT * FROM relations', failures, 'relations').forEach(function (row) {
        const subjectRaw = row.subjectItemID != null ? row.subjectItemID : row.subject;
        const objectRaw = row.objectItemID != null ? row.objectItemID : row.object;
        const subjectKey = typeof subjectRaw === 'string' ? zoteroKeyFromUri(subjectRaw) : '';
        const subjectItemID = typeof subjectRaw === 'number' ? subjectRaw : keyToItemId[subjectKey];
        const objectKey = typeof objectRaw === 'number' ? '' : (zoteroKeyFromUri(objectRaw) || String(objectRaw || ''));
        if (subjectItemID != null && objectKey) {
          raw.relations.push({ subjectItemID: subjectItemID, objectKey: objectKey });
        }
      });
    }

    // 标签颜色（Zotero 7 存在 settings.tagColors JSON）
    raw.tagColors = [];
    zoteroQuery(db, "SELECT value FROM settings WHERE key = 'tagColors'", failures, 'tagColors').forEach(function (row) {
      try {
        JSON.parse(row.value).forEach(function (entry) {
          if (entry && entry.name) raw.tagColors.push({ name: entry.name, color: entry.color });
        });
      } catch (error) {}
    });
    return raw;
  }

  async function resolveZoteroDir(input) {
    const dir = String(input && input.dir || '').trim();
    if (dir) { await fs.access(path.join(dir, 'zotero.sqlite')); return dir; }
    const detected = await detectZoteroDataDir();
    if (!detected) throw new Error('未找到 Zotero 数据目录');
    return detected;
  }

  function zoteroFileExists() {
    const fsSync = require('node:fs');
    return function (target) {
      try { fsSync.accessSync(target); return true; } catch (error) { return false; }
    };
  }

  /** 扫描预览：只读抽取 + 映射，不复制任何文件 */
  async function scanZoteroLibrary(input) {
    const dir = await resolveZoteroDir(input);
    const handle = await openZoteroDb(dir);
    try {
      const raw = extractZoteroRaw(handle.db);
      const mapped = LitZotero.mapLibrary(raw, { dataDir: dir, fileExists: zoteroFileExists(),
        sourceLibraryId: raw.libraryId, noteFormat: 'richtext', sanitizeHtml: LitNoteMl.sanitizeHtml });
      return {
        dir: dir,
        stats: {
          source: mapped.report.source,
          imported: mapped.report.imported,
          missing: mapped.report.missing.length,
          failures: mapped.report.failures.length,
          unconverted: mapped.report.unconverted.length,
          queryFailures: mapped.report.queryFailures ? mapped.report.queryFailures.length : 0
        },
        report: mapped.report
      };
    } catch (error) {
      throw new Error('无法读取 Zotero 数据库，请确认目录正确并关闭 Zotero 后重试');
    } finally {
      await closeZoteroDb(handle);
    }
  }

  return { extractZoteroRaw, resolveZoteroDir, zoteroFileExists, scanZoteroLibrary };
}

module.exports = { create };

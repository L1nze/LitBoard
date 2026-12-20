'use strict';

/* 定义阶段 0 的隔离迁移样本数据：PDF/EPUB 批注、v8 工作区、v1 旧库 SQL、同步快照与 AI 会话。 */

const LitModel = require('../js/model.js');
const LitSync = require('../js/sync.js');

const FIXED_ISO = '2026-10-15T08:00:00.000Z';
const FP_PDF = 'a'.repeat(64);
const FP_EPUB = 'b'.repeat(64);
const FP_SNAP = 'c'.repeat(64);
const FP_ASSET = 'd'.repeat(64);
const FP_V1 = 'e'.repeat(64);

/** 构造 PDF 基础文字批注（高亮、下划线、便签）。 */
function buildTextPdfAnnotations() {
  return [
    {
      id: 'ann_pdf_hl', type: 'highlight', color: '#ffd400', attachmentId: 'att_pdf_1',
      tags: ['核心结论', '方法'], text: 'Local-first storage preserves full user control.',
      comment: '核对与 WAL 事务一致性', position: { pageIndex: 0, rects: [[72.5, 120, 412.25, 136.5]] },
      sourceLibraryId: 'zotero:1', zoteroKey: 'ZANN0001', createdAt: 1700000101000, updatedAt: 1700000102000
    },
    {
      id: 'ann_pdf_ul', type: 'underline', color: '#42a5f5', attachmentId: 'att_pdf_1',
      tags: [], text: 'Incremental entity signatures avoid redundant writes.', comment: '',
      position: { pageIndex: 1, rects: [[60, 200, 320, 214]] }, createdAt: 1700000103000, updatedAt: 1700000103000
    },
    {
      id: 'ann_pdf_note', type: 'note', color: '#66bb6a', attachmentId: 'att_pdf_1',
      tags: ['复核'], text: '', comment: '补充表 2 的基线对比参数',
      position: { pageIndex: 2, rects: [[100, 300, 124, 324]] }, sourceStatus: 'unresolved',
      createdAt: 1700000104000, updatedAt: 1700000105000
    }
  ];
}

/** 构造 PDF 截图、手写批注与 EPUB 锚点批注。 */
function buildRichAnnotations() {
  return [
    {
      id: 'ann_pdf_snap', type: 'snapshot', color: '#ff7043', attachmentId: 'att_pdf_1',
      tags: ['图表'], text: 'Fig. 1 Architecture', comment: '主链路结构图',
      position: { pageIndex: 3, rects: [[40, 80, 520, 340]] },
      imagePath: 'attachments/ann_pdf_snap.png', cloudName: 'ann_pdf_snap.png',
      cloudHash: FP_SNAP, cloudSize: 48210, createdAt: 1700000106000, updatedAt: 1700000106000
    },
    {
      id: 'ann_pdf_ink', type: 'ink', color: '#ab47bc', attachmentId: 'att_pdf_1',
      tags: [], text: '', comment: '手写圈注',
      position: { pageIndex: 4, rects: [], points: [[10, 20], [35.5, 48], [60, 25]] },
      createdAt: 1700000107000, updatedAt: 1700000107000
    },
    {
      id: 'ann_epub_cfi', type: 'highlight', color: '#ffd400', attachmentId: 'att_epub_1',
      tags: ['EPUB'], text: 'Cross-chapter anchors survive reflow.', comment: '验证 CFI 与 textAnchor',
      position: {
        pageIndex: null, rects: [], cfi: 'epubcfi(/6/8[chap02]!/4/2/1:0,/4/2/1:38)',
        textAnchor: { exact: 'Cross-chapter anchors survive reflow.', prefix: 'In practice, ', suffix: ' Even on mobile.' }
      },
      createdAt: 1700000108000, updatedAt: 1700000109000
    }
  ];
}

/** 构造规范化的批注样本及预期指纹。 */
function buildAnnotationsFixture() {
  const all = buildTextPdfAnnotations().concat(buildRichAnnotations());
  const normalized = LitModel.normalizePdfAnnotations(all, 1700000100000);
  return {
    schemaVersion: LitModel.SCHEMA_VERSION,
    annotations: normalized,
    fingerprints: normalized.map((ann) => ({ id: ann.id, fingerprint: LitModel.annotationFingerprint(ann) }))
  };
}

/** 构造主文献的 PDF 与 EPUB 多附件样本。 */
function buildSampleAttachments() {
  return [
    {
      id: 'att_pdf_1', kind: 'pdf', fileName: 'rust-arch.pdf', path: 'attachments/rust-arch.pdf',
      fingerprint: FP_PDF, cloudName: 'att_pdf_1.pdf', syncSignature: 'sig-pdf-1',
      sourceLibraryId: 'zotero:1', zoteroKey: 'ZATT0001', cloudHash: FP_PDF,
      cloudSize: 1048576, addedAt: 1700000010000
    },
    {
      id: 'att_epub_1', kind: 'epub', fileName: 'rust-arch.epub', path: 'attachments/rust-arch.epub',
      fingerprint: FP_EPUB, cloudName: 'att_epub_1.epub', syncSignature: 'sig-epub-1',
      sourceLibraryId: 'zotero:1', zoteroKey: 'ZATT0002', cloudHash: FP_EPUB,
      cloudSize: 524288, addedAt: 1700000011000
    }
  ];
}

/** 构造在库活跃文献样本。 */
function buildActivePaper() {
  return {
    id: 'p_active_1', key: 'zhang2025rust', keyPinned: true, entryType: 'article',
    sourceType: '', originalType: 'journalArticle', bibtexFlavor: 'bibtex',
    title: 'Local-First Rust Architecture for Literature Workspaces',
    creators: [
      { creatorType: 'author', family: '张三', given: '', name: '' },
      { creatorType: 'author', family: 'Smith', given: 'Alice', name: '' },
      { creatorType: 'editor', family: '', given: '', name: 'Open Research Lab' }
    ],
    date: '2025-06-15', accessDate: '2026-09-01', year: 2025, venue: 'Journal of Systems Craft',
    volume: '12', issue: '3', pages: '45-68', publisher: 'Academic Press', place: 'Beijing',
    series: 'Systems Series', journalAbbreviation: 'J. Syst. Craft', issn: '1234-5678',
    isbn: '', edition: '', language: 'en', bibtexExtra: { funding: 'NSFC-2025' },
    doi: '10.1000/litboard.2025.001', url: 'https://example.org/papers/rust-arch',
    abstract: 'A deterministic compatibility fixture covering multi-attachments and annotations.',
    citations: 42, citationSource: 'openalex', citationUpdatedAt: FIXED_ISO,
    oaUrl: 'https://example.org/oa/rust-arch.pdf', openalexId: 'https://openalex.org/W1234567890',
    attachments: buildSampleAttachments(), sourceLibraryId: 'zotero:1',
    sourceMeta: { provider: 'openalex', verified: true, score: 98 },
    zoteroKey: 'ZPAP0001', zoteroAttachmentKey: 'ZATT0001',
    folderIds: ['f_child', 'f_deleted'], relatedIds: ['p_deleted_1'],
    researchIds: ['W1234567890', 'local:seed_01'], tags: ['Rust', '架构', '重点'],
    status: 'reading', rating: 5, notes: '',
    pdfAnnotations: buildTextPdfAnnotations().concat(buildRichAnnotations()),
    journalRank: { abbr: 'JSC', jcr: 'Q1', cas: '1区', casTop: 'Top', xr: '', xrTop: '', beihe: '', imf: 6.4, jci: 1.8, updatedAt: 1700000020000 },
    journalRankCheckedAt: 1700000020000, addedAt: 1700000001000, updatedAt: 1700000090000, lastReadAt: 1700000095000, deletedAt: null
  };
}

/** 构造软删除墓碑文献样本。 */
function buildTombstonePaper() {
  return {
    id: 'p_deleted_1', key: 'tombstone2024', keyPinned: false, entryType: 'inproceedings',
    title: 'Archived Tombstone Entry',
    creators: [{ creatorType: 'author', family: 'Li', given: 'Bo', name: '' }],
    date: '2024', year: 2024, venue: 'ConfProc', tags: ['归档'], status: 'unread',
    rating: 2, folderIds: ['f_root'], attachments: [], pdfAnnotations: [],
    addedAt: 1700000002000, updatedAt: 1700000050000, lastReadAt: null, deletedAt: 1700000080000
  };
}

/** 构造独立笔记样本（文献笔记、主题富文本笔记与软删除笔记）。 */
function buildSampleNotes() {
  return [
    {
      id: 'n_paper_1', paperId: 'p_active_1', sourceLibraryId: 'zotero:1', zoteroKey: 'ZNOT0001',
      title: '精读笔记', content: '## 结论\n\n支持跨语言 SQLite 对拍。', format: 'markdown',
      sourceMarkdown: '', sourceHtml: '', sourceMeta: { kind: 'reading' },
      assets: [{ fileName: 'diagram.png', path: 'note-assets/diagram.png', cloudName: 'note_diagram.png', cloudHash: FP_ASSET, cloudSize: 12345, addedAt: 1700000030000 }],
      createdAt: 1700000030000, updatedAt: 1700000040000, deletedAt: null
    },
    {
      id: 'n_topic_1', paperId: '', title: '阶段 0 检查单',
      content: '<p>验证富文本与主题笔记保留。</p>', format: 'richtext',
      sourceMarkdown: '验证富文本与主题笔记保留。', sourceHtml: '<p>验证富文本与主题笔记保留。</p>',
      sourceMeta: { standalone: true }, assets: [],
      createdAt: 1700000035000, updatedAt: 1700000045000, deletedAt: null
    },
    {
      id: 'n_deleted_1', paperId: 'p_active_1', title: '已删草稿', content: '旧草稿',
      format: 'markdown', createdAt: 1700000025000, updatedAt: 1700000026000, deletedAt: 1700000060000
    }
  ];
}

/** 构造完整 v8 工作区输入样本。 */
function buildSampleWorkspaceInput() {
  return {
    papers: [buildActivePaper(), buildTombstonePaper()],
    notes: buildSampleNotes(),
    folders: [
      { id: 'f_root', name: 'Rust 迁移', parentId: '', sortIndex: 0, updatedAt: 1700000003000, deletedAt: null },
      { id: 'f_child', name: '阶段 0 基准', parentId: 'f_root', sortIndex: 1, updatedAt: 1700000004000, deletedAt: null },
      { id: 'f_deleted', name: '废弃目录', parentId: '', sortIndex: 2, updatedAt: 1700000005000, deletedAt: 1700000070000 }
    ],
    savedSearches: [
      {
        id: 'ss_active', name: 'Rust 精读', query: 'tag:Rust status:reading',
        ast: JSON.stringify({ version: 1, type: 'and', children: [{ type: 'field', field: 'tag', value: 'Rust' }] }),
        sortIndex: 0, updatedAt: 1700000006000, deletedAt: null
      },
      { id: 'ss_deleted', name: '旧检索', query: 'year:2020', ast: '', sortIndex: 1, updatedAt: 1700000007000, deletedAt: 1700000075000 }
    ],
    tagColorRecords: [
      { tag: 'Rust', color: '#e65100', updatedAt: 1700000008000, deletedAt: null },
      { tag: '旧标签', color: '#607d8b', updatedAt: 1700000009000, deletedAt: 1700000078000 }
    ]
  };
}

/** 构造符合 SYNC_VERSION=6 的同步快照与基线样本。 */
function buildSyncSnapshotFixture(workspace) {
  const envelope = LitSync.createSyncEnvelope(workspace);
  envelope.updatedAt = FIXED_ISO;
  return {
    syncVersion: LitSync.SYNC_VERSION,
    cloudEnvelope: envelope,
    syncBase: {
      version: LitSync.SYNC_VERSION, savedAt: FIXED_ISO, etag: '"etag-v6-fixture-001"',
      workspace: {
        papers: envelope.papers, notes: envelope.notes, folders: envelope.folders,
        savedSearches: envelope.savedSearches, tagColorRecords: envelope.tagColorRecords
      },
      pins: LitSync.extractWorkspacePins(workspace)
    },
    assetLedger: {
      version: 1, pausedUntil: 0,
      entries: {
        'att_pdf_1.pdf': { kind: 'attachment', paperId: 'p_active_1', attachmentId: 'att_pdf_1', status: 'uploaded', hash: FP_PDF, size: 1048576, updatedAt: 1700000090000 }
      }
    }
  };
}

/** 构造匹配 electron/sessions.js v1 格式的 AI 会话样本。 */
function buildAiSessionFixture() {
  const session = {
    v: 1, id: 's1122334455667788', title: 'Rust 架构迁移核对',
    createdAt: FIXED_ISO, updatedAt: '2026-10-15T08:05:00.000Z', model: 'gpt-5-mini',
    messages: [
      { role: 'user', content: '核对 p_active_1 的全文索引覆盖率' },
      {
        role: 'assistant', content: '', reasoning: '先读取文献详情再检查全文页。',
        tool_calls: [{ id: 'call_1', type: 'function', function: { name: 'get_paper', arguments: '{"paperId":"p_active_1"}' } }]
      },
      { role: 'tool', tool_call_id: 'call_1', name: 'get_paper', content: '{"id":"p_active_1","title":"Local-First Rust Architecture for Literature Workspaces"}' },
      { role: 'assistant', content: '已完成核对，该条目含 PDF 与 EPUB 双附件。', usage: { prompt_tokens: 320, completion_tokens: 48 } }
    ],
    attachments: [{ id: 'sa_1', name: 'notes.md', relPath: '附件/notes.md', mime: 'text/markdown', size: 128, addedAt: FIXED_ISO }]
  };
  return {
    index: {
      version: 1,
      sessions: [{ id: session.id, title: session.title, dir: '20261015/Rust 架构迁移核对 01', createdAt: session.createdAt, updatedAt: session.updatedAt, msgCount: session.messages.length }]
    },
    session
  };
}

/** 构造 v1 旧库的建表 DDL 语句列表。 */
function legacyV1SchemaLines() {
  return [
    'PRAGMA user_version = 1;',
    'CREATE TABLE papers(id TEXT PRIMARY KEY, citekey TEXT, entry_type TEXT, title TEXT, year INTEGER, venue TEXT, doi TEXT, citations INTEGER, rating INTEGER, status TEXT, added_at INTEGER, updated_at INTEGER, deleted_at INTEGER, hash TEXT NOT NULL, data TEXT NOT NULL);',
    'CREATE TABLE authors(paper_id TEXT NOT NULL, ord INTEGER NOT NULL, name TEXT NOT NULL, PRIMARY KEY(paper_id, ord));',
    'CREATE TABLE tags(paper_id TEXT NOT NULL, tag TEXT NOT NULL, PRIMARY KEY(paper_id, tag));',
    'CREATE TABLE tag_colors(tag TEXT PRIMARY KEY, color TEXT NOT NULL);',
    'CREATE TABLE folders(id TEXT PRIMARY KEY, name TEXT NOT NULL, parent_id TEXT, sort_index INTEGER, updated_at INTEGER, deleted_at INTEGER, hash TEXT NOT NULL);',
    'CREATE TABLE folder_items(paper_id TEXT NOT NULL, folder_id TEXT NOT NULL, PRIMARY KEY(paper_id, folder_id));',
    'CREATE TABLE attachments(id TEXT PRIMARY KEY, paper_id TEXT NOT NULL, kind TEXT, file_name TEXT, path TEXT, fingerprint TEXT, cloud_name TEXT, sync_signature TEXT, added_at INTEGER);',
    'CREATE TABLE annotations(id TEXT PRIMARY KEY, paper_id TEXT NOT NULL, type TEXT, color TEXT, page_index INTEGER, created_at INTEGER, updated_at INTEGER);',
    'CREATE TABLE saved_searches(id TEXT PRIMARY KEY, name TEXT NOT NULL, query TEXT NOT NULL, ast TEXT NOT NULL DEFAULT \'\', sort_index INTEGER);',
    'CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT);',
    'CREATE TABLE pdf_text(paper_id TEXT PRIMARY KEY, fingerprint TEXT, method TEXT, pages TEXT, updated_at INTEGER);',
    'CREATE VIRTUAL TABLE pdf_fts USING fts5(paper_id UNINDEXED, page UNINDEXED, text, tokenize=\'trigram\');',
    'CREATE TABLE paper_vec(paper_id TEXT PRIMARY KEY, vec BLOB);'
  ];
}

/** 构造 v1 旧库 SQL 迁移种子（含旧字段、无 notes 表与 paper_vec）。 */
function buildLegacyV1Sql() {
  const legacyPaper = JSON.stringify({
    id: 'p_v1_legacy', key: 'chen2023legacy', title: 'Legacy V1 SQLite Record',
    authors: ['Chen, Wei', 'Open Systems Institute'], year: 2023, venue: 'Old Venue',
    pdfFileName: 'legacy.pdf', pdfPath: 'attachments/legacy.pdf', pdfFingerprint: FP_V1,
    pdfAnnotations: [{ id: 'ann_v1_1', type: 'highlight', color: '#ffd400', text: 'Legacy quote', comment: '', position: { pageIndex: 0, rects: [[10, 20, 200, 34]] }, createdAt: 1700000001000, updatedAt: 1700000001000 }],
    folderIds: ['f_v1'], tags: ['Legacy'], status: 'read', rating: 4,
    notes: '这是一段 v1 旧格式纯文本笔记。', addedAt: 1700000001000, updatedAt: 1700000002000
  }).replaceAll('\'', '\'\'');
  return legacyV1SchemaLines().concat([
    `INSERT INTO papers VALUES('p_v1_legacy','chen2023legacy','article','Legacy V1 SQLite Record',2023,'Old Venue','',NULL,4,'read',1700000001000,1700000002000,NULL,'legacy-hash','${legacyPaper}');`,
    `INSERT INTO folders VALUES('f_v1','旧目录','',0,1700000001500,NULL,'folder-hash');`,
    `INSERT INTO saved_searches VALUES('ss_v1','旧收藏检索','tag:Legacy','',0);`,
    `INSERT INTO tag_colors VALUES('Legacy','#1976d2');`,
    `INSERT INTO pdf_text VALUES('p_v1_legacy','${FP_V1}','mupdf','["Legacy fulltext page 1 中文"]',1700000002500);`,
    `INSERT INTO pdf_fts(paper_id, page, text) VALUES('p_v1_legacy',1,'Legacy fulltext page 1 中文');`,
    `INSERT INTO paper_vec VALUES('p_v1_legacy',X'01020304');`,
    `INSERT INTO settings VALUES('readpos:p_v1_legacy','{"page":1,"scale":1.25}');`
  ]).join('\n') + '\n';
}

module.exports = {
  buildAnnotationsFixture, buildSampleWorkspaceInput, buildSyncSnapshotFixture,
  buildAiSessionFixture, buildLegacyV1Sql
};

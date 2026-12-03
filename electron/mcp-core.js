'use strict';

/* """从文献库只读检索元数据与全文，复用主库 BibTeX 序列化。""" */

const { createDataPathManager } = require('./data-paths.js');
const path = require('node:path');
const os = require('node:os');
const { createLibraryDb } = require('./db.js');
const LitBib = require('../js/bibtex.js');

const TOOLS = [
  {
    name: 'search_papers',
    description: 'Search papers in the local LitBoard library by keyword, year range, tag, or citekey.',
    inputSchema: {
      type: 'object',
      properties: {
        query: { type: 'string', description: 'Substring match on title, authors, venue, DOI, or citekey.' },
        yearFrom: { type: 'integer' },
        yearTo: { type: 'integer' },
        tag: { type: 'string' },
        limit: { type: 'integer', default: 20 }
      }
    }
  },
  {
    name: 'get_paper',
    description: 'Get full metadata, attachments, annotations, and linked notes for a paper by id or citekey.',
    inputSchema: {
      type: 'object',
      properties: {
        id: { type: 'string' },
        citekey: { type: 'string' }
      }
    }
  },
  {
    name: 'search_fulltext',
    description: 'Full-text search across indexed PDF/EPUB pages using SQLite FTS5.',
    inputSchema: {
      type: 'object',
      properties: {
        query: { type: 'string' },
        limit: { type: 'integer', default: 20 }
      },
      required: ['query']
    }
  },
  {
    name: 'read_paper_pages',
    description: 'Read indexed text pages of a paper attachment (1-based page range).',
    inputSchema: {
      type: 'object',
      properties: {
        paperId: { type: 'string' },
        attachmentId: { type: 'string' },
        fromPage: { type: 'integer', default: 1 },
        toPage: { type: 'integer', default: 5 }
      },
      required: ['paperId']
    }
  },
  {
    name: 'export_bibtex',
    description: 'Export BibTeX entries for specified paper IDs or the entire non-deleted library.',
    inputSchema: {
      type: 'object',
      properties: {
        ids: { type: 'array', items: { type: 'string' } }
      }
    }
  }
];

/** 读取桌面端已生效的库目录。 */
function resolveDataDir(overrideDir) {
  const explicit = String(overrideDir || process.env.LITBOARD_DATA_DIR || '').trim();
  if (explicit) return path.resolve(explicit);
  const appData = process.env.APPDATA || path.join(os.homedir(), 'AppData', 'Roaming');
  const defaultDir = path.join(appData, 'LitBoard');
  const state = createDataPathManager({ defaultDir }).getState();
  if (state.fatalError) throw new Error(state.migrationError);
  return state.libraryDir;
}

/** 投影文献搜索结果。 */
function paperSummary(p) {
  return {
    id: p.id,
    citekey: p.key || '',
    title: p.title || '',
    authors: p.authors || [],
    year: p.year != null ? p.year : null,
    venue: p.venue || '',
    doi: p.doi || '',
    tags: p.tags || [],
    attachmentCount: Array.isArray(p.attachments) ? p.attachments.length : 0
  };
}

/** 获取可见条目并保留主库排序。 */
function activePapers(state) {
  return state.papers.filter(p => !p.deletedAt);
}

/** 限制一次查询的结果数。 */
function resultLimit(args) {
  return Math.max(1, Math.min(100, Number(args.limit) || 20));
}

/** 按元数据筛选当前文献。 */
function searchPapers(db, args) {
  const query = String(args.query || '').trim().toLowerCase();
  const tag = String(args.tag || '').trim().toLowerCase();
  const matches = activePapers(db.loadState()).filter(p => {
    if (args.yearFrom != null && (p.year == null || p.year < args.yearFrom)) return false;
    if (args.yearTo != null && (p.year == null || p.year > args.yearTo)) return false;
    if (tag && !p.tags.some(t => t.toLowerCase() === tag)) return false;
    return !query || [p.title, p.authors.join(' '), p.venue, p.doi, p.key].join(' ').toLowerCase().includes(query);
  });
  return { total: matches.length, papers: matches.slice(0, resultLimit(args)).map(paperSummary) };
}

/** 按标识或引文键取文献和关联笔记。 */
function getPaper(db, args) {
  const state = db.loadState();
  const id = String(args.id || '').trim();
  const key = String(args.citekey || '').trim().toLowerCase();
  const paper = activePapers(state).find(p => p.id === id || (key && p.key.toLowerCase() === key));
  if (!paper) return { found: false };
  return { found: true, paper, notes: state.notes.filter(n => !n.deletedAt && n.paperId === paper.id) };
}

/** 搜索可见文献的全文索引。 */
async function searchFulltext(db, args) {
  const query = String(args.query || '').trim();
  const hits = query ? await db.pdfTextQuery(query) : [];
  return { query, hits: hits.slice(0, resultLimit(args)) };
}

/** 读取可见文献指定附件的分页正文。 */
async function readPaperPages(db, args) {
  const paperId = String(args.paperId || '').trim();
  if (!paperId) throw new Error('paperId is required');
  const paper = db.getPaper(paperId);
  const primary = paper?.attachments.find(a => a.kind === 'pdf' || a.kind === 'epub');
  const attachmentId = String(args.attachmentId || primary?.id || '').trim();
  const fromPage = Math.max(1, Math.trunc(args.fromPage) || 1);
  const toPage = Math.max(fromPage, Math.min(fromPage + 19, Math.trunc(args.toPage) || fromPage + 4));
  const readable = paper && !paper.deletedAt;
  const text = readable && await db.pdfTextGetRange(paperId, attachmentId, fromPage, toPage, undefined, 0,
    { legacyFallback: primary?.kind === 'pdf' && primary.id === attachmentId });
  return { paperId, attachmentId, fromPage, toPage, pages: text?.pages || [] };
}

/** 将可见文献序列化为 BibTeX。 */
function exportBibtex(db, args) {
  const ids = Array.isArray(args.ids) ? new Set(args.ids.map(String)) : null;
  const list = activePapers(db.loadState()).filter(p => !ids || ids.has(p.id));
  return { count: list.length, bibtex: list.map(p => LitBib.paperToBibtex(p)).join('\n\n') + (list.length ? '\n' : '') };
}

const handlers = new Map([
  ['search_papers', searchPapers], ['get_paper', getPaper], ['search_fulltext', searchFulltext],
  ['read_paper_pages', readPaperPages], ['export_bibtex', exportBibtex]
]);

/** 创建共享只读连接，打开失败可重试。 */
function createMcpHandlers(dataDir) {
  const resolvedDir = resolveDataDir(dataDir);
  const db = createLibraryDb(resolvedDir, { readOnly: true });
  let opening = null;
  async function callTool(name, args) {
    const handler = handlers.get(name);
    if (!handler) throw new Error('Unknown tool: ' + name);
    if (!opening) opening = db.open().catch(error => {
      opening = null;
      throw error;
    });
    await opening;
    return handler(db, args || {});
  }
  async function close() {
    if (opening) await opening;
    await db.close();
    opening = null;
  }
  return { dataDir: resolvedDir, tools: TOOLS, callTool, close };
}

module.exports = { TOOLS: TOOLS, resolveDataDir: resolveDataDir, createMcpHandlers: createMcpHandlers };

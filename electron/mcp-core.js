/* """登记本地 MCP 工具，通过共享只读连接访问 LitBoard。""" */
'use strict';

const { createDataPathManager } = require('./data-paths.js');
const path = require('node:path');
const os = require('node:os');
const { createLibraryDb } = require('./db.js');
const { searchPapers, getPaper } = require('./mcp-catalog.js');
const { searchFulltext, readPaperPages } = require('./mcp-reading.js');
const { exportBibtex } = require('./mcp-bibtex.js');

const offsetParam = { type: 'integer', minimum: 0, default: 0, description: 'Pass nextOffset with the same query or selection.' };
const limitParam = { type: 'integer', default: 20, description: 'Maximum rows requested, at most 100. Large responses may return fewer.' };
const charParam = { type: 'integer', minimum: 0, default: 0, description: 'Pass nextFromChar unchanged to continue (UTF-16 offset).' };

const TOOLS = [
  {
    name: 'search_papers',
    description: 'Search local paper metadata by substring, year range and exact tag. total counts all matching papers. Follow nextOffset until null. A summaryTruncated row can be read in full with get_paper.',
    inputSchema: {
      type: 'object',
      properties: {
        query: { type: 'string', description: 'Substring match on title, authors, venue, DOI, or citekey.' },
        yearFrom: { type: 'integer' }, yearTo: { type: 'integer' }, tag: { type: 'string' },
        offset: offsetParam, limit: limitParam
      }
    }
  },
  {
    name: 'get_paper',
    description: 'Get bibliographic and reading metadata, attachments (id, kind, fileName), annotations and linked notes by id or case-insensitive citekey. metadataIssues flags missing authors, missing abstracts and known or possible abstract previews. To read a deferredFields entry, pass its name in field and follow nextFromChar until null. Concatenate text before parsing a field with encoding=json.',
    inputSchema: {
      type: 'object',
      properties: {
        id: { type: 'string' }, citekey: { type: 'string' },
        field: { type: 'string', description: 'Exact deferred field name, e.g. paper.abstract or notes.' }, fromChar: charParam
      }
    }
  },
  {
    name: 'search_fulltext',
    description: 'Search indexed text across line breaks, discretionary hyphens and CJK spacing. auto matches one or two English letters as whole words. total groups attachments by stored SHA-256. Each attachment without a valid hash counts separately. matchedAttachments counts all matching attachments. Check coverage. Top-level truncated means candidate verification was capped and totalIsExact is false. Follow nextOffset and any nextPositionOffset. Each hit’s snippetStatus describes its excerpts. Use paperId, attachmentId and 1-based pages from locations with read_paper_pages.',
    inputSchema: {
      type: 'object',
      properties: {
        query: { type: 'string' }, matchMode: { type: 'string', enum: ['auto', 'word', 'substring'], default: 'auto' },
        offset: offsetParam, limit: limitParam,
        positionOffset: { type: 'integer', minimum: 0, description: 'Pass nextPositionOffset together with nextOffset when one hit has many locations.' }
      },
      required: ['query']
    }
  },
  {
    name: 'read_paper_pages',
    description: 'Read indexed PDF pages or EPUB spine chapters, numbered from 1. A call returns up to 20 pages and 3500 UTF-16 code units of source per page. Pass next directly to continue. A page with nextFromChar ends in an added …[截断] marker. Positive fromChar continues only the starting page unless toPage is supplied. indexed=false includes a reason. total is the indexed page count.',
    inputSchema: {
      type: 'object',
      properties: {
        paperId: { type: 'string' }, attachmentId: { type: 'string' }, fromPage: { type: 'integer', default: 1 },
        toPage: { type: 'integer', description: 'Inclusive end, defaults to 5 pages or only the starting page on continuation.' },
        fromChar: charParam
      },
      required: ['paperId']
    }
  },
  {
    name: 'export_bibtex',
    description: 'Export visible papers by ID or case-insensitive citekey, or the whole library when ids is omitted. Output is paged. Concatenate bibtex verbatim in order and repeat the same ids with nextOffset and nextFromChar until complete. total counts matched papers, count counts entries completed in this call. Unknown identifiers appear in missing (exceptionally long ones by original missingIndices).',
    inputSchema: {
      type: 'object',
      properties: {
        ids: { type: 'array', items: { type: 'string' } }, offset: offsetParam, fromChar: charParam,
        limit: { ...limitParam, default: 100 }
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

const handlers = new Map([
  ['search_papers', searchPapers], ['get_paper', getPaper], ['search_fulltext', searchFulltext],
  ['read_paper_pages', readPaperPages], ['export_bibtex', exportBibtex]
]);

/** 创建共享只读连接，打开失败可重试。 */
function createMcpHandlers(dataDir) {
  const resolvedDir = resolveDataDir(dataDir);
  const db = createLibraryDb(resolvedDir, { readOnly: true });
  let cached, version;
  /** 按只读连接观察到的提交版本复用列表和导出。 */
  function readCatalog() {
    const next = db.dataVersion();
    if (!cached || next !== version) {
      cached = db.loadState();
      version = next;
    }
    return cached;
  }
  const reader = { ...db, loadState: readCatalog };
  let opening = null;
  async function callTool(name, args) {
    const handler = handlers.get(name);
    if (!handler) throw new Error('Unknown tool: ' + name);
    if (!opening) opening = db.open().catch(error => {
      opening = null;
      throw error;
    });
    await opening;
    return handler(reader, args || {});
  }
  async function close() {
    if (opening) await opening;
    await db.close();
    cached = null;
    opening = null;
  }
  return { dataDir: resolvedDir, tools: TOOLS, callTool, close };
}

module.exports = { TOOLS: TOOLS, resolveDataDir: resolveDataDir, createMcpHandlers: createMcpHandlers };

/* """按可信标识认领调研身份，保留逐来源证据和批前状态。""" */
'use strict';

const { randomBytes } = require('node:crypto');
const research = require('../js/research.js');
const thesisTypes = new Set(['dissertation', 'master-thesis', 'doctoral-thesis']);

/** 复用同批查询所需的身份索引。 */
function prepareIdentityLookup(sqlite) {
  return {
    work: sqlite.prepare('SELECT * FROM works WHERE id = ?'),
    byDoi: sqlite.prepare('SELECT id FROM works WHERE doi = ? LIMIT 1'),
    byExt: sqlite.prepare('SELECT work_id FROM ext_ids WHERE kind = ? AND value = ?'),
    byTitle: sqlite.prepare('SELECT id, doi, type, source_name FROM works WHERE title_norm = ?'),
    aliases: sqlite.prepare('SELECT kind, value FROM ext_ids WHERE work_id = ?'),
    redirect: sqlite.prepare('SELECT new_id FROM merge_log WHERE old_id = ?')
  };
}

/** 沿历史归并记录读取存活行。 */
function readOwner(index, id) {
  for (let hops = 0; id && hops < 8; hops++) {
    const row = index.work.get(id);
    if (row) return row;
    id = index.redirect.get(id)?.new_id;
  }
  return null;
}

/** 区分期刊、预印本平台与检索数据库。 */
function venueRank(value) {
  const name = String(value || '').trim();
  if (!name) return 0;
  if (/^(?:pubmed(?: central)?|europe\s*pmc|ncbi|semantic scholar|openalex|crossref)$/i.test(name)) return 1;
  if (/^(?:(?:bio|med|chem|earth|psy|soc)?rxiv|arxiv|research square|ssrn|preprints\.org)\b/i.test(name)) return 2;
  return 3;
}

/** 判定来源明确标注的预印本或正式版。 */
function publicationForm(type, venue, aliases) {
  const kind = String(type || '').toLowerCase();
  if (thesisTypes.has(kind)) return kind;
  if (/preprint|posted[- ]content/.test(kind) || venueRank(venue) === 2) return 'preprint';
  if (/article|review|proceedings|book|chapter|editorial/.test(kind) || venueRank(venue) === 3) return 'published';
  return aliases.some(ext => ext.kind === 'arxiv' || ext.kind === 'ppr') ? 'preprint' : '';
}

/** 中文来源与其他已编号记录须有共同身份依据。 */
function compatibleChineseIds(ids, known) {
  const chinese = ext => Object.hasOwn(research.chineseIdFields, ext.kind);
  if (!ids.some(chinese) && !known.some(chinese)) return true;
  const native = ext => ext.kind !== 'url' && ext.kind !== 'doi';
  const incoming = ids.filter(native), stored = known.filter(native);
  return !incoming.length || !stored.length || incoming.some(ext => stored.some(old => old.kind === ext.kind && old.value === ext.value));
}

/** 阻止弱匹配跨越 DOI、同类编号或出版版本。 */
function compatibleOwner(index, row, ids, stored, titleOnly) {
  if (!stored || (row.doi && stored.doi && row.doi !== stored.doi)) return false;
  const known = index.aliases.all(stored.id);
  const priorForm = publicationForm(stored.type, stored.source_name, known);
  const nextForm = publicationForm(row.type, row.sourceName, ids);
  if (priorForm && nextForm && priorForm !== nextForm) return false;
  if (titleOnly && !compatibleChineseIds(ids, known)) return false;
  return ids.every(ext => {
    if (ext.kind === 'url') return true;
    const others = known.filter(item => item.kind === ext.kind);
    return !others.length || others.some(item => item.value === ext.value);
  });
}

/** 只认领唯一兼容的同题作品。 */
function titleOwner(index, row, ids) {
  const title = research.normalizeTitleKey(row.title);
  if (title.length < 8) return null;
  const matches = index.byTitle.all(title).filter(stored => compatibleOwner(index, row, ids, stored, true));
  return matches.length === 1 ? index.work.get(matches[0].id) : null;
}

/** 依次查找 DOI、代理键、原生别名与来源页。 */
function findOwner(index, row, id, ids, allowTitle) {
  if (row.doi) {
    const doiId = index.byExt.get('doi', row.doi)?.work_id || index.byDoi.get(row.doi)?.id;
    const owner = readOwner(index, doiId);
    if (owner) return owner;
  }
  const existing = readOwner(index, id);
  if (existing) return existing;
  for (const ext of ids) {
    if (ext.kind === 'doi') continue;
    const owner = readOwner(index, index.byExt.get(ext.kind, ext.value)?.work_id);
    if (!owner) continue;
    if (ext.kind === 'url') {
      if (compatibleOwner(index, row, ids, owner)) return owner;
    } else if (!row.doi || !owner.doi || row.doi === owner.doi) return owner;
  }
  return allowTitle ? titleOwner(index, row, ids) : null;
}

/** 为一条调研行确定稳定代理键及外部别名。 */
function resolveWorkIdentity(index, input, discovery) {
  const row = { ...input, doi: research.normalizeDoi(input.doi), sourceName: input.sourceName || input.venue || '' };
  let ids = research.extIdsForRow(row);
  if (row.pageUrl && !ids.some(ext => ext.kind === 'url')) row.pageUrl = '';
  let openAlex = research.openAlexWorkId(row.id);
  const supplied = String(row.id || '').trim();
  let requested = openAlex || (!discovery || supplied.startsWith('local:') ? supplied : '');
  if (requested && row.doi && ids.some(ext => Object.hasOwn(research.chineseIdFields, ext.kind))) {
    const bound = readOwner(index, requested) || (openAlex && readOwner(index, index.byExt.get('openalex', openAlex)?.work_id));
    if (bound?.doi && bound.doi !== row.doi) {
      requested = openAlex = '';
      ids = ids.filter(ext => ext.kind !== 'openalex');
    }
  }
  const previous = findOwner(index, row, requested, ids, discovery || !!openAlex);
  const id = previous?.id || requested || 'local:' + randomBytes(8).toString('hex');
  return { row, id, requested, previous, ids, openAlex };
}

/** 合流时保留完整摘要、期刊和更具体的文献类型。 */
function preferredMetadata(row, stored, merge = true) {
  if (!stored) return row;
  const draft = { ...row };
  if (thesisTypes.has(stored.type) && (!thesisTypes.has(row.type) || row.type === 'dissertation')) draft.type = stored.type;
  if (!merge) return draft;
  if ((stored.abstract || '').trim().length > String(row.abstract || '').trim().length) draft.abstract = stored.abstract;
  const oldRank = venueRank(stored.source_name);
  const newRank = venueRank(row.sourceName);
  if (oldRank > newRank) {
    draft.sourceName = stored.source_name;
    draft.sourceId = stored.source_id;
  }
  const priorForm = publicationForm(stored.type, stored.source_name, []);
  const published = priorForm === 'published' || thesisTypes.has(priorForm);
  const preprint = publicationForm(row.type, row.sourceName, []) === 'preprint';
  if (published && preprint) {
    draft.type = stored.type || row.type;
    draft.title = stored.title || row.title;
    draft.year = stored.year || row.year;
    draft.pubdate = stored.pubdate || row.pubdate;
    draft.pageUrl = stored.page_url || row.pageUrl;
  } else if (row.type === 'article' && stored.type && published && /review|proceedings|journal.article/i.test(stored.type)) {
    draft.type = stored.type;
  }
  return draft;
}

/** 返回本次命中的原始书目与证据。 */
function evidenceRow(row, identity) {
  const venue = row.sourceName || row.venue || '';
  return {
    id: identity.id, workId: identity.id, existed: identity.existed,
    doi: research.normalizeDoi(row.doi), title: row.title, year: row.year ?? null,
    pubdate: row.pubdate || '', sourceName: venue, venue, sourceId: row.sourceId || '', type: row.type || '',
    authors: Array.isArray(row.authors) ? row.authors : [], citedBy: Number(row.citedBy) || 0,
    abstract: row.abstract || '', snippet: row.snippet || '', isOa: !!row.isOa,
    pageUrl: row.pageUrl || '', oaUrl: row.oaUrl || '', ...identity.native
  };
}

/** 按输入位置返回候选和批前状态，空项占位。 */
function ingestCandidates(db, rows, options) {
  const items = Array.from(Array.isArray(rows) ? rows : [], row => row && String(row.title || '').trim() ? row : null);
  const valid = items.filter(Boolean);
  if (!valid.length) return items;
  const { identities } = db.upsertWorks(valid, { ...options, discovery: true });
  let offset = 0;
  return items.map(row => row && evidenceRow(row, identities[offset++]));
}

module.exports = { ingestCandidates, prepareIdentityLookup, resolveWorkIdentity, preferredMetadata };

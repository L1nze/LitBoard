/* """将论点分批召回，通过摘要核对证据并报告覆盖范围。""" */
'use strict';

const { withSignal } = require('./net-throttle.js');
const research = require('../js/research.js');
const evidence = require('../js/litsearch.js');
const { sourceNames } = require('../js/agentdiscovery.js');
const { recallForClaim } = require('./research-recall.js');
const { fitsYear, searchYears } = require('./research-paper-filter.js');
const { isInLibrary } = require('./research-discovery.js');

/** 从输入提取对齐的中英文论点。 */
function claimList(input) {
  const { claims, claimsEn } = evidence.claimInputs(input);
  const primary = claims.length ? claims : evidence.splitClaims(String(input.text || '')).map(claim => claim.text);
  return primary.map((text, index) => {
    const en = String(claimsEn[index] || '').trim();
    return { text, variants: en && en !== text ? [text, en] : [text] };
  });
}

/** 判定本地向量模型及索引是否匹配。 */
async function vectorStatus(ctx) {
  const target = await ctx.embedService.resolveTarget();
  const coverage = target.ok ? ctx.researchDb.vecCoverage({ model: target.model, recipe: research.EMBED_RECIPE })
    : { total: 0, matched: 0 };
  return { ...research.vectorReadiness(target, coverage), coverage };
}

/** 汇总各论点候选并保留真实来源。 */
function filterCandidates(db, batches, params) {
  const groups = batches.flatMap(batch => batch.groups);
  const hits = groups.flatMap(group => group.works);
  const ids = [...new Set(hits.map(hit => hit.id))];
  const resolved = db.resolveWorkIds(ids);
  const current = new Map(ids.map((id, index) => [id, resolved[index]]));
  for (const hit of hits) hit.id = hit.workId = current.get(hit.id);
  const rows = evidence.mergeCandidates(groups, { canonicalIds: true });
  const filtered = rows.filter(row => fitsYear(row, params));
  return { rows: filtered, dropped: rows.length - filtered.length,
    unknown: filtered.filter(row => !(Number(row.year) > 1000)).length };
}

/** 标注收藏状态并列出各条失败线路。 */
function attachRoutes(db, findings, batches, library) {
  const ids = new Set(findings.flatMap(finding => finding.candidates.map(row => row.workId)));
  const stored = library.size ? db.getWorks([...ids]) : [];
  const collected = new Set(stored.filter(row => isInLibrary(row, library)).map(row => row.id));
  const failures = [];
  findings.forEach((finding, index) => {
    finding.routes = batches[index].routes;
    finding.candidates.forEach(row => {
      row.inLibrary = collected.has(row.workId);
      row.inResearch = true;
    });
    finding.routes.filter(route => !route.ok).forEach(route => {
      failures.push({ claim: finding.claim.slice(0, 60), route: route.id, error: route.error });
    });
  });
  return failures;
}

/** 说明向量、网络和年份对本次召回的影响。 */
function coverageNotes(t, vector, params, merged, claimCount) {
  const notes = [];
  if (!vector.ready) notes.push(vector.reason === 'stale-model'
    ? t('本地向量索引不属于当前嵌入模型（库内 {n} 条向量来自其它模型）：本地召回走关键词。重建当前模型的向量可提升同义改写召回。', { n: vector.coverage.total })
    : t('本地向量检索未启用或索引为空：本地召回走关键词。配置嵌入模型并构建索引可提升同义改写召回。'));
  if (!params.web) notes.push(t('科研网页检索未开启，未参与召回。'));
  if (claimCount > params.budget) notes.push(t('远端召回只覆盖前 ') + params.budget + t(' 条论点（其余仅查本地库）；需要更多时把 text 拆小分次调用。'));
  if (params.yearFrom || params.yearTo) {
    notes.push(t('已按发表年份筛选。汇总时额外剔除 {d} 条，保留年份未知的 {u} 条。', { d: merged.dropped, u: merged.unknown }));
  }
  return notes;
}

/** 在既有远端预算内执行各论点检索。 */
async function findLiterature(input, ctx, libraryIndex, webEnabled, signal) {
  const claims = claimList(input);
  if (!claims.length) throw new Error(ctx.T('没有可检索的论点'));
  const years = searchYears(input);
  const vector = await withSignal(signal, () => vectorStatus(ctx));
  const budget = Math.max(1, Math.min(evidence.MAX_CLAIMS, Math.floor(Number(input.remoteClaimBudget) || 4)));
  const params = { ...years, budget, vectorReady: vector.ready, web: await withSignal(signal, webEnabled), signal };
  const batches = [];
  for (const claim of claims) {
    batches.push(await recallForClaim(ctx, claim, { ...params, remote: batches.length < budget }));
  }
  const library = await withSignal(signal, libraryIndex);
  signal.throwIfAborted();
  const merged = filterCandidates(ctx.researchDb, batches, params);
  const findings = evidence.buildFindings(claims, merged.rows, { perClaim: Math.max(1, Math.min(10, Number(input.perClaim) || 5)) });
  const failures = attachRoutes(ctx.researchDb, findings, batches, library);
  ctx.researchDb.recordSearch({ q: String(input.text || claims[0].text).slice(0, 500),
    filters: { source: 'find-literature', claims: claims.length }, count: merged.rows.length });
  const queried = new Set(batches.flatMap(batch => batch.routes.map(route => route.id)));
  const providerStats = Object.fromEntries(sourceNames.map(id => [id, queried.has(id === 'openalex' ? 'openalex-keyword' : id)]));
  return { claims: findings, providerStats: { ...providerStats, localVector: vector.ready, semanticscholar: true, web: params.web },
    remoteClaimsCovered: Math.min(budget, claims.length), remoteClaimsSkipped: Math.max(0, claims.length - budget),
    candidateTotal: merged.rows.length, routeFailures: failures, notes: coverageNotes(ctx.T, vector, params, merged, claims.length) };
}

module.exports = { findLiterature };

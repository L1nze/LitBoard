/* """将论点分批召回，通过摘要核对证据并报告覆盖范围。""" */
'use strict';

const research = require('../js/research.js');
const evidence = require('../js/litsearch.js');
const { sourceNames } = require('../js/agentdiscovery.js');
const { recallForClaim, fitsYear } = require('./research-recall.js');

/** 从输入提取对齐的中英文论点。 */
function claimList(input) {
  const provided = Array.isArray(input.claims) ? input.claims.map(text => String(text || '').trim()).filter(Boolean) : [];
  const primary = provided.length ? provided : evidence.splitClaims(String(input.text || '')).map(claim => claim.text);
  return primary.slice(0, evidence.MAX_CLAIMS).map((text, index) => {
    const en = Array.isArray(input.claimsEn) && String(input.claimsEn[index] || '').trim();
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
function filterCandidates(batches, params) {
  const groups = batches.map(batch => ({ works: batch.candidates }));
  const rows = evidence.mergeCandidates(groups, { canonicalIds: true });
  const filtered = rows.filter(row => fitsYear(row, params));
  return { rows: filtered, dropped: rows.length - filtered.length,
    unknown: filtered.filter(row => !(Number(row.year) > 1000)).length };
}

/** 标注收藏状态并列出各条失败线路。 */
function attachRoutes(findings, batches, library) {
  const failures = [];
  findings.forEach((finding, index) => {
    finding.routes = batches[index].routes;
    finding.candidates.forEach(row => {
      row.inLibrary = library.has(row.workId) || !!(row.doi && library.has('doi:' + research.normalizeDoi(row.doi)));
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
  const vector = await vectorStatus(ctx);
  const budget = Math.max(1, Math.min(evidence.MAX_CLAIMS, Math.floor(Number(input.remoteClaimBudget) || 4)));
  const params = { budget, vectorReady: vector.ready, web: await webEnabled(), signal,
    yearFrom: input.yearFrom > 1000 ? Math.floor(input.yearFrom) : null,
    yearTo: input.yearTo > 1000 ? Math.floor(input.yearTo) : null };
  const batches = [];
  for (const claim of claims) {
    batches.push(await recallForClaim(ctx, claim, { ...params, remote: batches.length < budget }));
  }
  const merged = filterCandidates(batches, params);
  const findings = evidence.buildFindings(claims, merged.rows, { perClaim: Math.max(1, Math.min(10, Number(input.perClaim) || 5)) });
  const failures = attachRoutes(findings, batches, await libraryIndex());
  signal.throwIfAborted();
  ctx.researchDb.recordSearch({ q: String(input.text || claims[0].text).slice(0, 500),
    filters: { source: 'find-literature', claims: claims.length }, count: merged.rows.length });
  const queried = new Set(batches.flatMap(batch => batch.routes.map(route => route.id)));
  const providerStats = Object.fromEntries(sourceNames.map(id => [id, queried.has(id === 'openalex' ? 'openalex-keyword' : id)]));
  return { claims: findings, providerStats: { ...providerStats, localVector: vector.ready, semanticscholar: true, web: params.web },
    remoteClaimsCovered: Math.min(budget, claims.length), remoteClaimsSkipped: Math.max(0, claims.length - budget),
    candidateTotal: merged.rows.length, routeFailures: failures, notes: coverageNotes(ctx.T, vector, params, merged, claims.length) };
}

module.exports = { findLiterature };

/* """在工具输出预算内按论点展示候选，保留证据原文、提供方和实际省略数量。""" */
'use strict';
{
  const discovery = typeof module === 'object' && module.exports ? require('./agentdiscovery.js') : window.LitAgentDiscovery;
  const { toolBudget, shortText, textPrefix, interleave, rowSize, budgetRows } = discovery;

  /** 保留论点匹配结果、原文和提供方。 */
  function candidateView(candidate) {
    const e = candidate.evidence || {};
    return {
      workId: candidate.workId, doi: candidate.doi, title: candidate.title, year: candidate.year,
      venue: candidate.venue, type: candidate.type ?? null, citedBy: candidate.citedBy, inLibrary: !!candidate.inLibrary,
      foundIn: (candidate.sources || []).filter(source => source && source !== 'all'),
      oaPdf: candidate.oaUrl || '', pageUrl: candidate.pageUrl || '',
      evidence: { verdict: e.verdict, source: e.source, provider: e.provider ?? null,
        text: e.text || '', polarityMismatch: e.polarityMismatch, note: e.note || '' }
    };
  }

  /** 列出本论点实际查询的中文站点与扫描范围。 */
  function claimCoverage(routes = []) {
    const domestic = routes.filter(route => discovery.domesticSources.includes(route.id));
    if (domestic.length) return domestic.map(route => ({ source: route.id, status: route.status, ...discovery.scanCoverage(route.coverage || {}) }));
  }

  /** 为全部论点和已知覆盖情况预留位置。 */
  function evidenceHeader(result, groups) {
    return {
      source: '按论点检索文献并核对证据原文', claimCount: groups.length,
      providerStats: result.providerStats, remoteClaimsCovered: result.remoteClaimsCovered,
      remoteClaimsSkipped: result.remoteClaimsSkipped, candidateTotal: result.candidateTotal,
      routeFailures: result.routeFailures || [], notes: result.notes || [],
      claimKey: {
        verdict: 'supports 表示词面匹配到可能支持论点的原文，引用前须核对上下文。partial 表示匹配较弱或方向存疑。none 表示本次未找到支持证据。',
        evidenceSource: 'abstract 为论文摘要，snippet 为网页片段或上游概述，title 为标题。provider 标明提供该段原文的渠道。'
      },
      omittedCandidates: groups.reduce((sum, group) => sum + group.length, 0),
      claims: result.claims.map((claim, index) => ({ claim: claim.claim, status: claim.summary?.status,
        statusNote: claim.summary?.note, coverage: claimCoverage(claim.routes), omittedCandidates: groups[index].length, candidates: [] }))
    };
  }

  /** 缩短过长的论点和诊断，记录省略量。 */
  function compactHeader(out, evidenceSize) {
    out.omittedRouteFailures = Math.max(0, out.routeFailures.length - 6);
    out.routeFailures = out.routeFailures.slice(0, 6).map(failure => ({
      claim: shortText(failure.claim, 60), route: failure.route, error: shortText(failure.error, 128)
    }));
    out.omittedNotes = Math.max(0, out.notes.length - 6);
    out.notes = out.notes.slice(0, 6).map(note => shortText(note, 100));
    const size = JSON.stringify(out).length;
    if (size <= toolBudget / 3 || size + evidenceSize <= toolBudget) return;
    const share = Math.floor(1800 / Math.max(1, out.claimCount));
    for (const item of out.claims) {
      const claim = textPrefix(item.claim, share);
      if (claim.length < item.claim.length) item.claimOmittedChars = item.claim.length - claim.length;
      item.claim = claim;
      if (item.statusNote) item.statusNote = shortText(item.statusNote, 80);
    }
  }

  /** 优先保留整段证据，节选时只取原文。 */
  function compactCandidate(row, allowance, first) {
    const brief = { workId: row.workId, title: shortText(row.title, 100), type: row.type, inLibrary: row.inLibrary,
      foundIn: row.foundIn, evidence: { ...row.evidence, note: shortText(row.evidence.note, 80) } };
    if (rowSize(brief) <= allowance) return brief;
    if (!first) return null;
    if (brief.workId) delete brief.title;
    delete brief.evidence.note;
    if (rowSize(brief) <= allowance) return brief;
    const original = brief.evidence.text;
    brief.evidence.text = '';
    brief.evidence.textOmittedChars = original.length;
    const prefix = textPrefix(original, allowance - rowSize(brief));
    if (!prefix.length) return null;
    brief.evidence.text = prefix;
    brief.evidence.textOmittedChars -= prefix.length;
    return brief;
  }

  /** 先保各论点首条证据，再轮流展示余项。 */
  function evidenceResult(result) {
    const groups = result.claims.map(claim => (claim.candidates || []).map(candidateView));
    const out = evidenceHeader(result, groups);
    const first = groups.map(group => group[0]).filter(Boolean);
    const headerSize = JSON.stringify(out).length;
    const evidenceSize = first.reduce((sum, row) => sum + rowSize(row), 0);
    if (headerSize > toolBudget / 3 && headerSize + evidenceSize > toolBudget) compactHeader(out, evidenceSize);
    const selected = budgetRows(interleave(groups), first, toolBudget - JSON.stringify(out).length, compactCandidate);
    out.claims.forEach((claim, index) => {
      claim.candidates = groups[index].filter(row => selected.has(row)).map(row => selected.get(row));
      claim.omittedCandidates -= claim.candidates.length;
      out.omittedCandidates -= claim.candidates.length;
    });
    return JSON.stringify(out);
  }

  if (typeof module === 'object' && module.exports) module.exports = { evidenceResult };
  else window.LitAgentEvidence = { evidenceResult };
}

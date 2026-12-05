/* """归并论点候选和检索来源，按证据原句与归属生成逐论点结果。""" */
'use strict';
{

  /** 提取 DOI、调研身份和规范化标题键。 */
  function identityKeys(work) {
    var w = work || {}, keys = [];
    var doi = String(w.doi || '').trim().toLowerCase().replace(/^(?:https?:\/\/(?:dx\.)?doi\.org\/|doi:\s*)/i, '');
    var id = String(w.id || w.workId || '').trim();
    var title = String(w.title || '').toLowerCase().replace(/[\p{P}\p{S}]+/gu, ' ').replace(/\s+/g, ' ').trim();
    if (doi) keys.push('doi:' + doi);
    if (id) keys.push('id:' + id);
    if (title.length >= 8) keys.push('t:' + title);
    return keys;
  }

  /** 为同一实际调研身份收集元数据与来源。 */
  function newCandidate() {
    return { workId: '', doi: '', title: '', year: null, venue: '', sourceName: '', abstract: '',
      snippet: '', pageUrl: '', oaUrl: '', citedBy: 0, type: '', sources: [], evidenceProviders: {} };
  }

  /** 在两轮归并中保留提供证据原文的渠道。 */
  function mergeText(target, work, field, provider) {
    var text = String(work[field] || '');
    if (!text) return;
    var origin = (work.evidenceProviders || {})[field] || provider;
    var previous = target[field];
    var prefix = previous.replace(/(?:…|\.{3})\s*$/, '').trimEnd();
    if (!previous || (field === 'abstract' && prefix && text.length > previous.length && text.startsWith(prefix))) {
      target[field] = text;
      target.evidenceProviders[field] = origin;
    } else if (target[field] === text && origin && !origin.startsWith('library') &&
        String(target.evidenceProviders[field] || '').startsWith('library')) {
      target.evidenceProviders[field] = origin;
    }
  }

  /** 填充书目字段并合并实际命中的来源。 */
  function mergeWork(target, work, provider) {
    target.workId = target.workId || String(work.id || work.workId || '');
    target.doi = target.doi || String(work.doi || '');
    target.venue = target.venue || String(work.sourceName || work.venue || '');
    target.sourceName = target.venue;
    target.year = target.year || Number(work.year) || null;
    target.citedBy = Math.max(target.citedBy, Number(work.citedBy) || 0);
    ['pageUrl', 'oaUrl', 'type'].forEach(key => { if (!target[key] && work[key]) target[key] = String(work[key]); });
    ['title', 'abstract', 'snippet'].forEach(key => mergeText(target, work, key, provider));
    var sources = (Array.isArray(work.sources) ? work.sources : []).concat(provider || []);
    sources.forEach(source => { if (source && !target.sources.includes(source)) target.sources.push(source); });
  }

  /** 按实际身份合并，标题冲突时保留独立条目。 */
  function mergeCandidates(groups, options) {
    var byKey = new Map(), order = [];
    (Array.isArray(groups) ? groups : []).forEach(function (group) {
      (group && Array.isArray(group.works) ? group.works : []).filter(Boolean).forEach(function (work) {
        var keys = identityKeys(work);
        if (options && options.canonicalIds && (work.id || work.workId)) keys = ['id:' + (work.id || work.workId)];
        var doiKey = keys.find(key => key.startsWith('doi:'));
        var target = keys.map(key => byKey.get(key)).find(function (row) {
          return row && (!doiKey || !row.doi || identityKeys(row).includes(doiKey));
        });
        if (!target) { target = newCandidate(); order.push(target); }
        mergeWork(target, work, group.provider);
        keys.forEach(function (key) {
          if (!byKey.has(key) || byKey.get(key) === target) byKey.set(key, target);
          else if (key.startsWith('t:')) byKey.set(key, null);
        });
      });
    });
    return order;
  }

  /** 按论点词覆盖、引用、摘要和来源数打分。 */
  function rank(termsOf, terms, work) {
    var hay = new Set(termsOf([work.title, work.abstract, work.snippet].join(' ')));
    var coverage = terms.length ? terms.filter(word => hay.has(word)).length / terms.length : 0;
    var cited = Math.log10(Math.max(1, Number(work.citedBy) || 0) + 1) / 4;
    var diversity = Math.min(0.1, 0.05 * ((work.sources || ['']).length - 1));
    return Math.round((coverage * 0.8 + cited * 0.1 + diversity + (work.abstract ? 0.05 : 0)) * 1000) / 1000;
  }

  /** 附上每句证据实际来自的字段与渠道。 */
  function evidenceResult(match, work) {
    var best = match.best || {}, providers = work.evidenceProviders || {};
    return { verdict: match.verdict, polarityMismatch: match.polarityMismatch,
      source: best.source || '', provider: providers[best.source] || '', text: best.text || '', score: best.score || 0,
      matchedVariant: match.matchedVariant || '', note: match.note || '',
      otherMatches: match.matches.slice(1).map(m => ({ source: m.source, provider: providers[m.source] || '', text: m.text, score: m.score })) };
  }

  /** 构造逐篇候选与证据。 */
  function scoreCandidate(work, score, evidence) {
    return { workId: work.workId || '', doi: work.doi || '', title: work.title || '', year: work.year == null ? null : work.year,
      venue: work.venue || work.sourceName || '', citedBy: Number(work.citedBy) || 0, type: work.type || '',
      pageUrl: work.pageUrl || '', oaUrl: work.oaUrl || '', sources: (work.sources || []).slice(),
      hasAbstract: !!work.abstract, score, evidence };
  }

  /** 汇总现有候选的支持与部分支持数。 */
  function verdictSummary(rows) {
    var supportedCount = rows.filter(row => row.evidence.verdict === 'supports').length;
    var partialCount = rows.filter(row => row.evidence.verdict === 'partial').length;
    if (supportedCount || partialCount) return { status: supportedCount ? 'supported' : 'partial', supportedCount, partialCount };
    return { status: 'not_found', supportedCount, partialCount, note: '本次返回的候选中未找到支撑该论点的可引用证据（不要用主题相近的文献充当依据）' };
  }

  /** 用给定的分词与证据判定生成逐论点结果。 */
  function create(termsOf, assessVariants) {
    const verdictRank = { supports: 0, partial: 1, none: 2 };
    const rankForClaim = (terms, work) => rank(termsOf, terms || [], work || {});
    /** 为各论点选取评分最高的候选。 */
    function buildFindings(claims, candidates, options) {
      const limit = Math.max(1, Number(options && options.perClaim) || 8);
      const list = Array.isArray(candidates) ? candidates : [];
      return (Array.isArray(claims) ? claims : []).map(function (claim) {
        const text = typeof claim === 'string' ? claim : String(claim?.text || '');
        const variants = [...new Set([text].concat(Array.isArray(claim?.variants) ? claim.variants : []))].filter(Boolean);
        const terms = termsOf(variants.join(' '));
        const scored = list.map(function (work) {
          const ev = evidenceResult(assessVariants(variants, work), work);
          return scoreCandidate(work, rankForClaim(terms, work), ev);
        });
        const top = scored.sort((a, b) => verdictRank[a.evidence.verdict] - verdictRank[b.evidence.verdict] || b.score - a.score).slice(0, limit);
        return { claim: text, terms: terms.slice(0, 12), candidates: top, summary: verdictSummary(top) };
      });
    }
    return { identityKeys, mergeCandidates, rankForClaim, buildFindings };
  }

  const api = { create };
  if (typeof module === 'object' && module.exports) module.exports = api;
  if (typeof window !== 'undefined' && window) window.LitSearchResults = api;
}

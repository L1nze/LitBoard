/* """统一检索与分页时的年份和文献类型筛选。""" */
'use strict';

const { documentTypes } = require('../js/agentdiscovery.js');
const typePatterns = {
  journal: /^(?:article|journal[- ]article|review|期刊(?:论文)?)$/i,
  master: /^(?:master(?:s)?[- ]?thesis|硕士(?:学位)?(?:论文)?)$/i,
  doctoral: /^(?:doctoral[- ]?thesis|phd[- ]?thesis|博士(?:学位)?(?:论文)?)$/i
};

/** 核对文献实际标注的年份和类型。 */
function fitsPaper(row, params, requireYear = false) {
  if (!row || !row.title) return false;
  if (params.documentType && !typePatterns[params.documentType]?.test(row.type || '')) return false;
  if (!params.yearFrom && !params.yearTo) return true;
  const year = Number(row.year);
  if (!(year > 1000)) return !requireYear;
  return (!params.yearFrom || year >= params.yearFrom) && (!params.yearTo || year <= params.yearTo);
}

module.exports = { documentTypes, fitsPaper };

/* """统一检索与分页时的年份和文献类型筛选。""" */
'use strict';

const { documentTypes } = require('../js/agentdiscovery.js');
const typePatterns = {
  journal: /^(?:article|journal[- ]article|review|期刊(?:论文)?)$/i,
  master: /^(?:master(?:s)?[- ]?thesis|硕士(?:学位)?(?:论文)?)$/i,
  doctoral: /^(?:doctoral[- ]?thesis|phd[- ]?thesis|博士(?:学位)?(?:论文)?)$/i
};

/** 在检索前统一校验发表年份区间。 */
function searchYears(input) {
  const [yearFrom, yearTo] = [input.yearFrom, input.yearTo].map(value => {
    const year = Math.floor(Number(value));
    if (year > 9999) throw new Error('检索年份范围无效');
    return year > 1000 ? year : null;
  });
  if (yearFrom && yearTo && yearFrom > yearTo) throw new Error('起始年份晚于终止年份');
  return { yearFrom, yearTo };
}

/** 核对年份范围，按来源决定是否保留未知年份。 */
function fitsYear(row, params, requireYear = false) {
  if (!params.yearFrom && !params.yearTo) return true;
  const year = Number(row.year);
  if (!(year > 1000)) return !requireYear;
  return (!params.yearFrom || year >= params.yearFrom) && (!params.yearTo || year <= params.yearTo);
}

/** 核对文献实际标注的年份和类型。 */
function fitsPaper(row, params, requireYear = false) {
  if (!row || !row.title) return false;
  if (params.documentType && !typePatterns[params.documentType]?.test(row.type || '')) return false;
  return fitsYear(row, params, requireYear);
}

module.exports = { documentTypes, fitsPaper, fitsYear, searchYears };

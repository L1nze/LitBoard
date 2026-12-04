'use strict';

/* """从原文 trigram 生成断词候选，在同一折叠文本上核验词界和生成片段。""" */

const cjkClass = '\\u3040-\\u30ff\\u3400-\\u4dbf\\u4e00-\\u9fff\\uf900-\\ufaff\\uff66-\\uff9f\\u{20000}-\\u{313ff}';
const cjkChar = new RegExp('[' + cjkClass + ']', 'u');
const cjkGap = new RegExp('(?<=[' + cjkClass + '])\\s+|\\s+(?=[' + cjkClass + '])', 'gu');
const latin = /\p{Script=Latin}/u;
const breakStarts = ['\n', '\r', ' ', '\t', '\u00a0', '\u2028', '\u2029'];
const wrap = '[ \\t\\u00a0]*[\\r\\n\\u2028\\u2029]\\s*';
const softBreak = new RegExp('(?<=' + latin.source + ')\\u00ad+(?:' + wrap + ')?(?=' + latin.source + ')', 'gu');
const hardHyphen = /[-\u2010]/u;
const hardBreak = new RegExp('(?<=' + latin.source + ')' + hardHyphen.source + wrap + '(?=' + latin.source + ')', 'gu');
const wordChar = '[\\p{Script=Latin}\\p{M}\\p{Nd}_\\n]';

/** 判断附件是否包含可折叠间隔的中日文。 */
function hasCjkPages(pages) {
  return pages.some(page => cjkChar.test(page)) ? 1 : 0;
}

/** 折叠原文空白，删除中日文旁的间隔。 */
function foldSpaces(text) {
  if (cjkChar.test(text)) text = text.replace(cjkGap, '');
  return text.replace(/\s+/g, ' ');
}

/** 用换行标记可保留的西文行尾连字符。 */
function foldText(text) {
  if (text.includes('\u00ad')) text = text.replace(softBreak, '');
  if (!hardHyphen.test(text)) return foldSpaces(text);
  return text.split(hardBreak).map(foldSpaces).join('\n');
}

/** 转义查询中的正则字面字符。 */
function escapeLiteral(text) {
  return text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

/** 将一个未显式加连字符的词段编为匹配式。 */
function segmentPattern(segment, wrapped) {
  let pattern = '', previous = '';
  for (const ch of segment) {
    if (wrapped && latin.test(previous) && latin.test(ch)) pattern += '\\n?';
    pattern += escapeLiteral(ch);
    previous = ch;
  }
  return pattern;
}

/** 编译普通页或含行尾断词页的核验式。 */
function pagePattern(parts, mode, wrapped) {
  let pattern = parts.map((part, i) => {
    if (i % 2 === 0) return '(' + segmentPattern(part, wrapped) + ')';
    if (part === '\n') return '([-\\u2010\\n]?)';
    return wrapped ? '(?:' + part + '|\\n)' : part;
  }).join('');
  if (mode === 'word') pattern = '(?<!' + wordChar + ')' + pattern + '(?!' + wordChar + ')';
  return new RegExp(pattern, 'iu');
}

/** 为原文中第一次断开的位置生成 trigram 前缀。 */
function addBreakTerms(terms, prefix, next) {
  if ([...prefix].length >= 2) {
    for (const mark of ['-', '\u2010', '\u00ad']) terms.add(prefix + mark);
    return;
  }
  for (const gap of breakStarts) {
    terms.add(prefix + '-' + gap);
    terms.add(prefix + '\u2010' + gap);
    if (latin.test(next)) terms.add(prefix + '\u00ad' + gap);
  }
  if (latin.test(next)) {
    terms.add(prefix + '\u00ad' + next);
    terms.add(prefix + '\u00ad\u00ad');
  }
}

/** 召回连续词段或首个断点，限制单词展开规模。 */
function tokenMatch(chars) {
  const terms = new Set([chars.join('')]);
  let prefix = chars[0];
  for (let i = 1; i < chars.length; i++) {
    if (latin.test(chars[i - 1]) && (latin.test(chars[i]) || hardHyphen.test(chars[i]))) {
      addBreakTerms(terms, prefix, chars[i]);
    }
    prefix += chars[i];
  }
  const phrases = [...terms].map(term => '"' + term.replace(/"/g, '""') + '"');
  return '(' + phrases.join(' OR ') + ')';
}

/** 去除窗口首位可能跨行的连字符。 */
function anchorChars(text) {
  return [...text.replace(/^[-\u2010](?=\p{Script=Latin})/u, '')];
}

/** 长词首尾都参与召回，避免常见前缀耗尽候选。 */
function tokenAnchors(chars) {
  const first = tokenMatch(chars.slice(0, 12));
  if (chars.length <= 12) return first;
  return first + ' AND ' + tokenMatch(anchorChars(chars.slice(-12).join('')));
}

/** 选择最长的索引锚点；短词和中文走分批扫描。 */
function candidateMatch(needle) {
  if (cjkChar.test(needle) || needle.includes('\0')) return '';
  const tokens = needle.split(/[ \n]+/u).map(anchorChars);
  return tokens.filter(chars => chars.length >= 3).sort((a, b) => b.length - a.length)
    .slice(0, 3).map(tokenAnchors).join(' AND ');
}

/** 在折叠后的原文中标出本次实际核验的拼写。 */
function snippetAround(text, match, parts) {
  const start = match.index, end = start + match[0].length;
  const before = text.slice(Math.max(0, start - 40), start).replace(/\n/g, '');
  const after = text.slice(end, end + 40).replace(/\n/g, '');
  let capture = 1;
  const marked = parts.map((part, i) => i % 2 && part !== '\n' ? part : match[capture++].replace(/\n/g, '')).join('');
  return (start > 40 ? '…' : '') + before + '⟪' + marked + '⟫' + after + (end + 40 < text.length ? '…' : '');
}

/** 共享候选核验与延迟片段的匹配规则。 */
function createMatcher(query, mode) {
  const needle = foldText(String(query || '')).trim();
  if (!needle) return null;
  const literal = cjkChar.exec(needle) || /[^\s\u2010-]/u.exec(needle);
  const probe = literal && new RegExp(escapeLiteral(literal[0]), 'iu');
  const parts = needle.split(/([-\u2010\n])/u);
  const plain = pagePattern(parts, mode, false), wrapped = pagePattern(parts, mode, true);
  /** 核验一页并按需返回高亮片段。 */
  function find(raw, snippet = false) {
    if (!raw || (probe && !probe.test(raw))) return null;
    const text = foldText(raw);
    const pattern = text.includes('\n') ? wrapped : plain;
    if (!snippet) return pattern.test(text);
    const match = pattern.exec(text);
    return match && snippetAround(text, match, parts);
  }
  return { cjk: cjkChar.test(needle), match: candidateMatch(needle), find };
}

module.exports = { createMatcher, hasCjkPages };

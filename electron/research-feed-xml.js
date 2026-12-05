/* """用锁定的 sax 读取学术 XML，保留混合内容顺序，并提取 Europe PMC 摘要中的 HTML 文本。""" */
'use strict';

const sax = require('../vendor/sax/sax.js');
const blocks = new Set(['p', 'br', 'div', 'sec', 'title', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'li']);

/** 折叠上游排版空白。 */
function compact(raw) {
  return String(raw ?? '').replace(/\s+/g, ' ').trim();
}

/** 构建单根 XML 树，保留命名空间和内联文本。 */
function parseXml(raw, source) {
  const parser = sax.parser(true, { xmlns: true, strictEntities: true });
  const stack = [];
  let root;
  parser.onerror = error => { throw error; };
  parser.onopentag = tag => {
    const node = { name: tag.local, uri: tag.uri, attrs: tag.attributes, parts: [] };
    if (stack.length >= 128) throw new Error('元素嵌套过深');
    if (stack.length) stack.at(-1).parts.push(node);
    else if (root) throw new Error('存在多处根元素');
    else root = node;
    stack.push(node);
  };
  parser.ontext = parser.oncdata = text => stack.at(-1)?.parts.push(text);
  parser.onclosetag = () => stack.pop();
  try {
    parser.write(raw).close();
    if (!root) throw new Error('缺少根元素');
    return root;
  } catch (error) { throw new Error(`${source} XML 格式错误：${error.message}`, { cause: error }); }
}

/** 查找同名直接子元素，可限定命名空间。 */
function children(node, name, uri) {
  return node?.parts.filter(part => part.name === name && (uri === undefined || uri === part.uri)) || [];
}

/** 沿直接子元素路径定位第一个节点。 */
function child(node, ...path) {
  return path.reduce((parent, name) => children(parent, name)[0], node);
}

/** 按原顺序拼接内联内容并分隔段落。 */
function rawText(node) {
  if (typeof node === 'string') return node;
  if (!node) return '';
  const body = node.parts.map(rawText).join('');
  return blocks.has(node.name) ? ` ${body} ` : body;
}

/** 取节点或路径下的连续正文。 */
function text(node, ...path) {
  return compact(rawText(child(node, ...path)));
}

/** 读取保留大小写的 XML 属性。 */
function attr(node, key) {
  return node?.attrs[key]?.value || '';
}

/** 从 HTML 片段解码实体，保留上下标和段落边界。 */
function htmlText(raw) {
  if (typeof raw !== 'string' || !/[<&]/.test(raw)) return compact(typeof raw === 'string' ? raw : '');
  const parser = sax.parser(false, { lowercase: true });
  const parts = [];
  parser.ontext = parser.oncdata = value => parts.push(value);
  parser.onopentag = tag => { if (blocks.has(tag.name)) parts.push(' '); };
  parser.onclosetag = name => { if (blocks.has(name)) parts.push(' '); };
  parser.write(`<div>${raw}</div>`).close();
  return compact(parts.join(''));
}

module.exports = { parseXml, children, child, text, attr, htmlText, compact };

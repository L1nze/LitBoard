/* """将离线题录片段解析为小型 DOM，提供测试所需的 CSS 选择、可见性、点击和变更通知。""" */
'use strict';

const { parseXml } = require('../../electron/research-feed-xml.js');

/** 核对单个属性选择器。 */
function matchAttribute(node, part) {
  const [, name, op, expected, insensitive] = /^\[([\w-]+)(?:(\*?=)"([^"]*)"( i)?)?\]$/.exec(part);
  const value = node.getAttribute(name);
  if (!op || value === null) return value !== null;
  const actual = insensitive ? value.toLowerCase() : value;
  const wanted = insensitive ? expected.toLowerCase() : expected;
  return op === '*=' ? actual.includes(wanted) : actual === wanted;
}

/** 匹配标签、标识、类、属性和首子节点。 */
function matchPart(node, selector) {
  return selector.match(/\[[^\]]+\]|:[\w-]+|[.#]?[\w-]+|\*/g).every(part => {
    if (part.startsWith('[')) return matchAttribute(node, part);
    if (part.startsWith('#')) return node.getAttribute('id') === part.slice(1);
    if (part.startsWith('.')) return (node.getAttribute('class') || '').split(/\s+/).includes(part.slice(1));
    if (part === ':first-child') return node.parentElement?.children[0] === node;
    if (part === '*') return true;
    return node.tag === part;
  });
}

/** 按 DOM 关系核对完整选择器。 */
function matchPath(node, path) {
  if (!node || !matchPart(node, path.at(-1))) return false;
  if (path.length === 1) return true;
  const relation = path.at(-2), parent = node.parentElement;
  if (relation === '>') return matchPath(parent, path.slice(0, -2));
  if (relation === '+') return matchPath(parent?.children[parent.children.indexOf(node) - 1], path.slice(0, -2));
  for (let ancestor = parent; ancestor; ancestor = ancestor.parentElement) {
    if (matchPath(ancestor, path.slice(0, -1))) return true;
  }
  return false;
}

class FixtureElement {
  /** 初始化节点及混排子节点。 */
  constructor(raw, parentElement) {
    this.tag = raw.name;
    this.attrs = Object.fromEntries(Object.entries(raw.attrs).map(([key, entry]) => [key, entry.value]));
    this.parentElement = parentElement;
    this.parts = raw.parts.map(part => typeof part === 'string' ? part : new FixtureElement(part, this));
    this.clicks = 0;
  }
  /** 读取直接子元素。 */
  get children() { return this.parts.filter(node => typeof node !== 'string'); }
  /** 读取混排文本。 */
  get textContent() { return this.parts.map(part => typeof part === 'string' ? part : part.textContent).join(''); }
  /** 读取排版文字。 */
  get innerText() { return this.textContent; }
  /** 读取表单字段。 */
  get value() { return this.getAttribute('value'); }
  /** 读取元标签内容。 */
  get content() { return this.getAttribute('content'); }
  /** 查找紧随的兄弟元素。 */
  get nextElementSibling() { const nodes = this.parentElement.children; return nodes[nodes.indexOf(this) + 1] || null; }
  /** 读取属性或空值。 */
  getAttribute(key) { return this.attrs[key] ?? null; }
  /** 核对任一选择器分支。 */
  matches(selector) { return selector.split(',').some(group => matchPath(this, group.match(/(?:\[[^\]]+\]|[^\s>+\[])+|[>+]/g))); }
  /** 向上查找匹配的节点。 */
  closest(selector) { return this.matches(selector) ? this : this.parentElement?.closest(selector) || null; }
  /** 按文档顺序查找匹配的后代。 */
  querySelectorAll(selector) { return this.children.flatMap(child => [...(child.matches(selector) ? [child] : []), ...child.querySelectorAll(selector)]); }
  /** 读取首个匹配后代。 */
  querySelector(selector) { return this.querySelectorAll(selector)[0] || null; }
  /** 核对本节点及祖先的测试样式。 */
  checkVisibility() { return !this.closest('[hidden],[style*="display:none"],[style*="visibility:hidden"],[style*="opacity:0"]'); }
  /** 记录点击并触发夹具回调。 */
  click() { this.clicks++; this.onClick?.(); }
}

/** 创建与真实站点结构同类的离线 DOM。 */
function fixtureDocument(markup) {
  const doc = new FixtureElement(parseXml('<html><body>' + markup + '</body></html>', 'Fixture'), null);
  doc.body = doc.querySelector('body');
  return doc;
}

/** 允许夹具在展开摘要时通知观察者。 */
class FixtureObserver {
  /** 登记通知函数。 */
  constructor(notify) { this.notify = notify; }
  /** 监听一个 DOM 片段。 */
  observe(area) { this.area = area; area.notify = this.notify; }
  /** 释放监听。 */
  disconnect() { delete this.area.notify; }
}

module.exports = { fixtureDocument, FixtureObserver };

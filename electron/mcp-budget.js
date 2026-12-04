/* """按 stdio 实际传输的 UTF-8 字节限定 MCP 窗口，游标只跨过已经返回的字符。""" */
'use strict';

const maxResponseBytes = 40000;

/** 为 JSON-RPC 外层与客户端保留余量。 */
function fitsResponse(value) {
  const text = JSON.stringify(value, null, 2);
  return Buffer.byteLength(JSON.stringify(text), 'utf8') <= maxResponseBytes;
}

/** 读取非负整数偏移。 */
function offsetOf(value) {
  return Number.isSafeInteger(value) && value > 0 ? value : 0;
}

/** 限定查询每页最多一百条。 */
function resultLimit(args) {
  return Math.max(1, Math.min(100, Math.trunc(args.limit) || 20));
}

/** 取能装入完整响应的最长 UTF-16 前缀。 */
function fittingEnd(text, start, acceptsEnd) {
  let low = start;
  let high = Math.min(text.length, start + maxResponseBytes);
  while (low < high) {
    const middle = low + Math.ceil((high - low) / 2);
    if (acceptsEnd(middle)) low = middle;
    else high = middle - 1;
  }
  if (low > start && low < text.length && /[\uD800-\uDBFF]/.test(text[low - 1]) && /[\uDC00-\uDFFF]/.test(text[low])) low--;
  return low;
}

module.exports = { maxResponseBytes, fitsResponse, offsetOf, resultLimit, fittingEnd };

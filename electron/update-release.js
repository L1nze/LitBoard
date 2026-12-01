/* """优先查询 GitHub API，失败后用正式发布页及其附件清单核对最新版本。""" */
'use strict';

const update = require('../js/update.js');
const i18n = require('../js/i18n.js');
const T = i18n.t.bind(i18n);
const apiUrl = 'https://api.github.com/repos/L1nze/LitBoard/releases/latest';
const latestUrl = update.releaseRoot + '/latest';
const stableTag = /^v?\d+\.\d+\.\d+$/;

/** 按 GitHub 响应头计算最早重试时间。 */
function retryTime(headers, now) {
  const retry = headers.get('retry-after');
  const after = retry && (/^\d+$/.test(retry) ? now + Number(retry) * 1000 : Date.parse(retry));
  const reset = headers.get('x-ratelimit-remaining') === '0' && Number(headers.get('x-ratelimit-reset')) * 1000;
  return Math.max(after || 0, reset || 0, now + 1000);
}

/** 区分限流、访问拒绝与其他 HTTP 错误。 */
async function httpError(response) {
  const { status, headers } = response;
  let detail = '';
  if (status === 403 || status === 429) {
    const json = await response.json().catch(() => null);
    if (typeof json?.message === 'string') detail = json.message.replace(/\s+/g, ' ').slice(0, 220);
    if (status === 429 || headers.get('x-ratelimit-remaining') === '0' || headers.has('retry-after') || /rate limit/i.test(detail)) {
      const now = Date.now();
      const until = headers.has('retry-after') || headers.get('x-ratelimit-reset') && headers.get('x-ratelimit-remaining') === '0'
        ? retryTime(headers, now) : now + 60000;
      const error = new Error(T('请求受限（HTTP {status}），可在 {time} 后重试', { status, time: new Date(until).toLocaleTimeString() }));
      error.retryAt = until;
      return error;
    }
  }
  const reason = status === 403 ? T('访问被拒绝') : status === 404 ? T('未找到发布资源') : response.statusText;
  return new Error([reason, 'HTTP ' + status, detail].filter(Boolean).join(' · '));
}

/** 保留可诊断的超时、DNS、代理和连接错误。 */
function failureReason(error) {
  const raw = [error?.message || String(error), error?.cause?.code].filter(Boolean).join(' · ');
  if (/TimeoutError|AbortError/.test(error?.name) || /TIMED?_?OUT/i.test(raw)) return T('连接超时');
  if (/ERR_NAME_NOT_RESOLVED|ENOTFOUND|EAI_AGAIN/.test(raw)) return T('DNS 解析失败') + ' · ' + raw;
  if (/ERR_(PROXY|TUNNEL)_CONNECTION_FAILED/.test(raw)) return T('代理连接失败') + ' · ' + raw;
  if (/ERR_CERT_|CERTIFICATE|SELF_SIGNED_CERT/i.test(raw)) return T('证书校验失败') + ' · ' + raw;
  return raw;
}

/** 按可信地址发起一次有超时的请求。 */
async function request(fetch, url, accept) {
  const response = await fetch(url, { headers: { Accept: accept, 'User-Agent': 'LitBoard' }, signal: AbortSignal.timeout(10000) });
  if (!response.ok) throw await httpError(response);
  return response;
}

/** 仅接受当前仓库正式发布页中的版本标签。 */
async function pageTag(response) {
  let url = response.url;
  if (!url || url === latestUrl) {
    const head = (await response.text()).split(/<\/head>/i, 1)[0];
    const meta = head.match(/<meta\s+property=["']og:url["']\s+content=["']([^"']+)["']/i);
    url = meta && new URL(meta[1], latestUrl).href;
  } else if (response.body) await response.body.cancel().catch(() => {});
  const prefix = update.releaseRoot + '/tag/';
  const tag = url?.startsWith(prefix) && url.slice(prefix.length);
  if (!tag || !stableTag.test(tag)) throw new Error(T('未识别到本仓库的正式版本标签'));
  return tag;
}

/** 从同一条附件记录提取下载文件名与摘要。 */
function pageAsset(html, tag, portable) {
  const asset = update.installerAsset(tag, portable);
  const relative = new URL(asset.browser_download_url).pathname;
  for (const [row] of html.matchAll(/<li\b[^>]*>[\s\S]*?<\/li>/gi)) {
    const matches = Array.from(row.matchAll(/<a\b[^>]*?\shref=["']([^"']+)["']/gi));
    if (!matches.some(m => m[1] === relative || m[1] === asset.browser_download_url)) continue;
    const digest = row.match(/>\s*(sha256:[a-f0-9]{64})\s*</i);
    return Object.assign(asset, { state: 'uploaded', digest: digest?.[1] });
  }
  throw new Error(T('发布页缺少对应的安装包：') + asset.name);
}

/** API 失败时从网站获取版本，限流窗口内复用备用线路。 */
function createReleaseFetcher(fetch) {
  let limited = null;
  return async function fetchRelease(current, portable) {
    let primary = limited;
    if (!limited || Date.now() >= limited.retryAt) {
      try {
        const res = await request(fetch, apiUrl, 'application/vnd.github+json');
        const release = await res.json().catch(() => null);
        if (!stableTag.test(release?.tag_name) || release.draft || release.prerelease) throw new Error(T('未识别到本仓库的正式版本标签'));
        if (update.newer(release.tag_name, current) && !update.releaseInfo(release, current, portable)) throw new Error(T('发布信息缺少对应的安装包'));
        limited = null;
        return release;
      } catch (error) { primary = error; limited = error.retryAt ? error : null; }
    }
    try {
      const tag = await pageTag(await request(fetch, latestUrl, 'text/html'));
      const assets = [];
      if (update.newer(tag, current)) {
        const res = await request(fetch, update.releaseRoot + '/expanded_assets/' + tag, 'text/html');
        if (res.url && res.url !== update.releaseRoot + '/expanded_assets/' + tag) throw new Error(T('附件列表跳转到非预期地址'));
        assets.push(pageAsset(await res.text(), tag, portable));
      }
      return { tag_name: tag, assets };
    } catch (error) {
      throw new Error(T('GitHub API：{api}。备用发布页：{page}。', { api: failureReason(primary), page: failureReason(error) }));
    }
  };
}

module.exports = { createReleaseFetcher };

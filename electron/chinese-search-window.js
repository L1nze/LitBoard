/* """创建临时隔离搜索窗，限制文档导航、表单新页、权限和下载，仅执行站点模块的固定函数。""" */
'use strict';

const { randomUUID } = require('node:crypto');
const { withSignal } = require('./net-throttle.js');
const worldId = 1001;
const frameRequests = { urls: ['<all_urls>'], types: ['mainFrame', 'subFrame'] };
const tabDispositions = new Set(['default', 'foreground-tab', 'background-tab', 'new-window']);

/** 生成供上层识别的检索错误。 */
function searchError(code, message) {
  return Object.assign(new Error(message), { code });
}

/** 只接受站点声明的 HTTPS 默认端口。 */
function siteUrl(raw, hosts, base) {
  if (typeof raw !== 'string' || !raw.trim()) return '';
  try {
    const url = new URL(raw, base);
    return url.protocol === 'https:' && !url.port && !url.username && !url.password && hosts.includes(url.hostname) ? url.href : '';
  } catch { return ''; }
}

/** 为普通读取或人工验证设置可撤销的期限。 */
function createDeadline(parent, ms) {
  const clock = new AbortController();
  let timer;
  /** 重设当前阶段的等待期限。 */
  function reset(duration = ms, error = searchError('timeout', '等待站点页面超时')) {
    clearTimeout(timer);
    timer = setTimeout(() => clock.abort(error), duration);
  }
  reset();
  return { signal: AbortSignal.any([parent, clock.signal]), reset, clear: () => clearTimeout(timer) };
}

/** 为每次检索分配独立的内存会话。 */
function windowOptions(parent) {
  return { parent, show: false, width: 1024, height: 760, autoHideMenuBar: true,
    webPreferences: { partition: 'litboard-chinese-' + randomUUID(), sandbox: true, contextIsolation: true,
      nodeIntegration: false, nodeIntegrationInSubFrames: false, webviewTag: false, webSecurity: true,
      allowRunningInsecureContent: false, devTools: false, disableDialogs: true, navigateOnDragDrop: false } };
}

/** 保留同站表单的来源、内容类型与原始字节。 */
function popupOptions({ referrer, postBody }, hosts) {
  const options = {};
  if (siteUrl(referrer?.url, hosts)) options.httpReferrer = referrer;
  if (!postBody) return options;
  if (!Array.isArray(postBody.data) || !postBody.data.every(part => part.type === 'rawData' && Buffer.isBuffer(part.bytes))) return null;
  let type = postBody.contentType;
  if (type === 'multipart/form-data' && /^[\w'()+,./:=?-]{1,70}$/.test(postBody.boundary || '')) {
    type += `; boundary="${postBody.boundary}"`;
  } else if (type !== 'application/x-www-form-urlencoded') return null;
  return { ...options, postData: postBody.data, extraHeaders: 'Content-Type: ' + type };
}

/** 从受信模块组装函数，参数仅以 JSON 字面值传入。 */
function isolatedCode(site, action, params) {
  const declarations = (site.helpers || []).map(helper => Function.prototype.toString.call(helper)).join('\n');
  const args = JSON.stringify(params).replace(/</g, '\\u003c');
  const allowed = JSON.stringify(site.hosts);
  return `(() => { 'use strict';\nif (location.protocol !== 'https:' || location.port || location.username || location.password || !${allowed}.includes(location.hostname)) throw Error('origin');\n${declarations}\nreturn (${Function.prototype.toString.call(site[action])})(${args});\n})()`;
}

/** 拒绝远程文档的权限、下载和外站文档请求。 */
function restrictSession(session, hosts) {
  session.setPermissionRequestHandler((_contents, _permission, reply) => reply(false));
  session.setPermissionCheckHandler(() => false);
  session.setDevicePermissionHandler(() => false);
  session.setDisplayMediaRequestHandler((_request, reply) => reply({}));
  session.on('will-download', preventEvent);
  session.webRequest.onBeforeRequest(frameRequests, (request, reply) => reply({ cancel: !siteUrl(request.url, hosts) }));
}

/** 阻止下载或远程页面拦截关闭。 */
function preventEvent(event) { event.preventDefault(); }

class SearchWindow {
  /** 保存本次窗口、站点和取消信号。 */
  constructor({ BrowserWindow, getParent }, site, parentSignal) {
    this.site = site;
    this.lifecycle = new AbortController();
    this.signal = parentSignal ? AbortSignal.any([parentSignal, this.lifecycle.signal]) : this.lifecycle.signal;
    this.signal.throwIfAborted();
    this.parent = getParent?.() || undefined;
    if (this.parent?.isDestroyed()) throw searchError('closed', '主窗口已关闭');
    this.win = new BrowserWindow(windowOptions(this.parent));
    this.contents = this.win.webContents;
    this.session = this.contents.session;
    this.revision = 0;
    this.onClosed = () => this.lifecycle.abort(searchError('closed', '检索窗口已关闭'));
  }

  /** 在首次导航前安装全部边界与生命周期监听。 */
  configure() {
    restrictSession(this.session, this.site.hosts);
    this.win.setMenu(null);
    this.win.once('closed', this.onClosed);
    this.parent?.once('closed', this.onClosed);
    const guard = (event, url) => { if (!siteUrl(event.url || url, this.site.hosts)) event.preventDefault(); };
    for (const name of ['will-navigate', 'will-frame-navigate', 'will-redirect']) this.contents.on(name, guard);
    this.contents.on('will-prevent-unload', preventEvent);
    this.contents.on('will-attach-webview', preventEvent);
    this.contents.on('did-start-navigation', (event, _url, _same, main) => { if (event.isMainFrame ?? main) this.revision++; });
    this.contents.once('render-process-gone', () => this.lifecycle.abort(searchError('upstream_error', '站点页面进程已退出')));
    this.contents.setWindowOpenHandler(details => this.openInPlace(details));
  }

  /** 将受信操作触发的同站新标签转到原窗口。 */
  openInPlace(details) {
    const url = siteUrl(details.url, this.site.hosts);
    if (!url || !tabDispositions.has(details.disposition) || !this.currentUrl()) return { action: 'deny' };
    if (this.receiveRowUrl) this.receiveRowUrl(url);
    else if (this.expectPopup) {
      const options = popupOptions(details, this.site.hosts);
      if (options) {
        this.expectPopup = false;
        this.revision++;
        queueMicrotask(() => this.load(url, options).catch(error => { this.popupError = error; }));
      }
    }
    return { action: 'deny' };
  }

  /** 串行截获条目点击的同站详情地址。 */
  async captureRow(row, params, signal, ms) {
    if (this.captureTimedOut) return null;
    const deadline = createDeadline(signal, ms);
    const receipt = Promise.withResolvers();
    this.expectPopup = false;
    this.receiveRowUrl = url => {
      try {
        const resolved = this.site.resolveRow(row, url);
        if (resolved) receipt.resolve(resolved);
      } catch { /* 站点未确认这条地址，继续等当前条目。 */ }
    };
    try {
      const clicked = await this.execute('openRow', { ...params, row }, deadline.signal);
      return clicked === false ? null : await withSignal(deadline.signal, () => receipt.promise);
    } catch (error) {
      signal.throwIfAborted();
      // 超时点击可能迟到，后面的条目不能认领其地址。
      if (deadline.signal.aborted) this.captureTimedOut = true;
      return null;
    } finally { this.receiveRowUrl = null; deadline.clear(); }
  }

  /** 以实际主文档地址核对执行与详情链接。 */
  currentUrl() {
    return this.win.isDestroyed() ? '' : siteUrl(this.contents.getURL(), this.site.hosts);
  }

  /** 加载允许的主文档，尊重站点自身的后续导航。 */
  async load(raw, options = {}) {
    this.signal.throwIfAborted();
    const url = siteUrl(raw, this.site.hosts);
    if (!url) throw searchError('upstream_error', '站点导航地址未获允许');
    try { await this.win.loadURL(url, options); }
    catch (error) { if (error.code !== 'ERR_ABORTED' && error.errno !== -3) throw error; }
  }

  /** 在隔离世界执行固定步骤，处理页面切换时的中断。 */
  async execute(action, params, signal) {
    signal.throwIfAborted();
    if (this.popupError) throw this.popupError;
    const operation = action === 'submit' || action === 'next';
    const pending = action === 'inspect' ? { state: 'loading' } : null;
    if (!this.currentUrl() || this.contents.isLoadingMainFrame()) return pending;
    if (operation) this.expectPopup = !this.captureTimedOut;
    const revision = this.revision;
    const code = isolatedCode(this.site, action, params);
    try { return await withSignal(signal, () => this.contents.executeJavaScriptInIsolatedWorld(worldId, [{ code }])); }
    catch (error) {
      signal.throwIfAborted();
      if (revision !== this.revision || this.contents.isLoadingMainFrame()) return operation || pending;
      throw error;
    }
  }

  /** 释放搜索窗、父窗监听及内存会话数据。 */
  async dispose() {
    this.parent?.removeListener('closed', this.onClosed);
    if (!this.win.isDestroyed()) this.win.destroy();
    this.session.removeListener('will-download', preventEvent);
    this.session.webRequest.onBeforeRequest(null);
    try { await this.session.clearData(); } catch { /* 窗口已销毁，分区不会被复用。 */ }
  }
}

module.exports = { SearchWindow, siteUrl, searchError, createDeadline };

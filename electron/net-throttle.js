/* """按主机控制请求间隔和并发，支持可取消排队、重试、文本和 JSON 正文读取。""" */
'use strict';

const { setTimeout: delay } = require('node:timers/promises');
const defaultPolicy = { concurrency: 2, minIntervalMs: 400 };
const maxAttempts = 3;
const quotaRetrySeconds = 120;
const quotaBlockMs = 30 * 60 * 1000;
const requestTimeoutMs = 20000;

/** 等待指定时间，取消时释放定时器。 */
function defaultSleep(ms, signal) {
  return delay(ms, undefined, { signal });
}

/** 让已有异步操作及时响应调用方的中止原因。 */
async function withSignal(signal, run) {
  if (!signal) return run();
  signal.throwIfAborted();
  const stopped = Promise.withResolvers();
  const stop = () => stopped.reject(signal.reason);
  signal.addEventListener('abort', stop, { once: true });
  try { return await Promise.race([stopped.promise, run()]); }
  finally { signal.removeEventListener('abort', stop); }
}

/** 计算 Retry-After 的秒数或 HTTP 日期间隔。 */
function retrySeconds(response, now) {
  const raw = response.headers?.get?.('retry-after');
  if (!raw) return 0;
  const seconds = Number(raw);
  if (Number.isFinite(seconds)) return Math.max(0, seconds);
  return Math.max(0, Math.ceil((Date.parse(raw) - now) / 1000)) || 0;
}

/** 长周期 429 保留配额重置时间。 */
function quotaError(host, seconds) {
  const hours = Math.max(1, Math.round(seconds / 3600));
  return Object.assign(new Error(`上游限流（HTTP 429）：${host} 免费配额已耗尽，约 ${hours} 小时后重置`), {
    status: 429, retryAfterSeconds: seconds
  });
}

/** 标注可重试的传输错误。 */
function networkError(host, cause) {
  return Object.assign(new Error(`网络请求失败（${host}）：${cause?.message || cause}`, { cause }), { retryable: true });
}

class HostQueue {
  /** 初始化独立主机状态和可注入时钟。 */
  constructor(host, fetch, opts) {
    this.host = host;
    this.fetch = fetch;
    this.now = opts.now || Date.now;
    this.sleep = opts.sleep || defaultSleep;
    this.onDispatch = opts.onDispatch;
    this.timeoutMs = Number(opts.timeoutMs) > 0 ? Number(opts.timeoutMs) : requestTimeoutMs;
    this.policy = defaultPolicy;
    this.waiters = new Set();
    this.running = 0;
    this.pumping = false;
    this.lastDispatch = -Infinity;
    this.blockedUntil = 0;
  }

  /** 登记 FIFO 等待项，取消时立即撤出队列。 */
  acquire(signal) {
    signal?.throwIfAborted();
    const ticket = { ...Promise.withResolvers(), signal };
    ticket.cancel = () => { this.waiters.delete(ticket); ticket.reject(signal.reason); };
    signal?.addEventListener('abort', ticket.cancel, { once: true });
    this.waiters.add(ticket);
    this.pump();
    return ticket.promise;
  }

  /** 按最小间隔将等待者送入空闲槽位。 */
  async pump() {
    if (this.pumping) return;
    this.pumping = true;
    try {
      while (this.waiters.size && this.running < this.policy.concurrency) {
        const ticket = this.waiters.values().next().value;
        const wait = this.lastDispatch + this.policy.minIntervalMs - this.now();
        try {
          if (wait > 0) await withSignal(ticket.signal, () => this.sleep(wait, ticket.signal));
          ticket.signal?.throwIfAborted();
          this.checkQuota();
          this.running++;
          this.lastDispatch = this.now();
          ticket.resolve(() => { this.running--; this.pump(); });
          try { this.onDispatch?.(this.host, this.lastDispatch); } catch { /* 观测钩子不影响调度 */ }
        } catch (error) { ticket.reject(error); }
        finally {
          this.waiters.delete(ticket);
          ticket.signal?.removeEventListener('abort', ticket.cancel);
        }
      }
    } finally { this.pumping = false; }
  }

  /** 在同主机配额冷却期间快速失败。 */
  checkQuota() {
    if (this.now() < this.blockedUntil) throw quotaError(this.host, this.quotaSeconds);
  }

  /** 按 HTTP 状态声明重试和冷却策略。 */
  responseError(response) {
    const status = response.status;
    const seconds = retrySeconds(response, this.now());
    if (status === 429 && seconds > quotaRetrySeconds) {
      this.quotaSeconds = seconds;
      this.blockedUntil = this.now() + Math.min(seconds * 1000, quotaBlockMs);
      return quotaError(this.host, seconds);
    }
    const retryable = status === 429 || status >= 500;
    const message = retryable ? `上游限流或服务异常（HTTP ${status}）：${this.host}` : `HTTP ${status}（${this.host}）`;
    return Object.assign(new Error(message), { status, retryable, retryAfterSeconds: seconds });
  }

  /** 先收响应头，再在同一信号下读取完整正文。 */
  async read(url, init, format) {
    let response;
    try { response = await this.fetch(url, init); }
    catch (error) { throw networkError(this.host, error); }
    init.signal.throwIfAborted();
    if (!format) return response;
    if (!response.ok) {
      response.body?.cancel?.()?.catch?.(() => {});
      throw this.responseError(response);
    }
    return response[format]();
  }

  /** 槽位持有到正文完成，沿用无外部信号的逐次兜底。 */
  async attempt(url, init, format) {
    this.checkQuota();
    const release = await this.acquire(init.signal);
    try {
      const signal = init.signal || AbortSignal.timeout(this.timeoutMs);
      try { return await withSignal(signal, () => this.read(url, { ...init, signal }, format)); }
      catch (error) {
        init.signal?.throwIfAborted();
        if (signal.aborted) throw networkError(this.host, signal.reason);
        throw error;
      }
    } finally { release(); }
  }

  /** 临时限流或传输故障最多尝试三次。 */
  async request(url, init, format) {
    for (let attempt = 1; ; attempt++) {
      init.signal?.throwIfAborted();
      try { return await this.attempt(url, init, format); }
      catch (error) {
        init.signal?.throwIfAborted();
        if (!error.retryable || attempt >= maxAttempts) throw error;
        const seconds = error.retryAfterSeconds;
        const ms = seconds > 0 && seconds <= quotaRetrySeconds ? seconds * 1000 : 2 ** attempt * 500 + Math.floor(Math.random() * 250);
        await withSignal(init.signal, () => this.sleep(ms, init.signal));
      }
    }
  }
}

/** 为请求客户端按主机共享队列与冷却状态。 */
function createThrottleQueue(fetch, options) {
  const hosts = new Map();
  /** 查找或创建主机队列。 */
  function hostState(host) {
    if (!hosts.has(host)) hosts.set(host, new HostQueue(host, fetch, options || {}));
    return hosts.get(host);
  }
  return {
    setPolicy(host, policy) {
      hostState(host).policy = {
        concurrency: Math.max(1, Number(policy?.concurrency) || 1),
        minIntervalMs: Math.max(0, Number(policy?.minIntervalMs) || 0)
      };
    },
    requestJson: (url, init) => hostState(new URL(url).host).request(url, init || {}, 'json'),
    requestText: (url, init) => hostState(new URL(url).host).request(url, init || {}, 'text'),
    fetchThrottled: (url, init) => hostState(new URL(url).host).attempt(url, init || {})
  };
}

/** 将连接测试错误归入设置页的固定状态码。 */
function classifyTestError(error) {
  const status = Number(error?.status) || 0;
  if (status === 401 || status === 403) return 'unauthorized';
  if (status === 429) return 'rate_limited';
  if (status === 404) return 'not_found';
  if (error?.code === 'NO_KEY') return 'missing_key';
  if (/网络请求失败/.test(String(error?.message || ''))) return 'network';
  return 'error';
}

module.exports = { createThrottleQueue, classifyTestError, defaultSleep, withSignal };

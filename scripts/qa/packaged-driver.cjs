/* """驱动独立发布包，使用临时配置和本机调试端口观察页面。""" */
'use strict';
const { performance } = require('node:perf_hooks');
const { WebSocket } = globalThis;
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { once } = require('node:events');
const wait = ms => new Promise(resolve => setTimeout(resolve, ms));

/** 等待可观测条件并保留超时原因。 */
async function until(check, name, ms = 20000) {
  const end = performance.now() + ms;
  while (performance.now() < end) {
    const value = await check();
    if (value) return value;
    await wait(12);
  }
  throw Error('Timeout: ' + name);
}

/** 仅连接此隔离实例的 LitBoard 页面。 */
async function pageTarget(dir, child) {
  return until(async () => {
    if (child.exitCode !== null) throw Error('early exit ' + child.exitCode);
    try {
      const port = Number(fs.readFileSync(path.join(dir, 'DevToolsActivePort'), 'utf8').split('\n')[0]);
      const targets = await (await fetch('http://127.0.0.1:' + port + '/json/list')).json();
      return targets.find(t => t.type === 'page' && t.url.startsWith('file:') && t.url.endsWith('/index.html'));
    } catch { return null; }
  }, 'page target');
}

/** 控制测试页面上的标准 DOM 操作。 */
async function connect(target) {
  const ws = new WebSocket(target.webSocketDebuggerUrl), pending = new Map();
  let next = 0;
  await once(ws, 'open');
  ws.onmessage = ({data}) => {
    const {id, result, error} = JSON.parse(data);
    if (!pending.has(id)) return;
    const {resolve, reject} = pending.get(id);
    pending.delete(id);
    if (error || result.exceptionDetails) reject(Error(error?.message || result.exceptionDetails.exception?.description || 'Page exception'));
    else resolve(result);
  };
  ws.onclose = () => { for (const p of pending.values()) p.reject(Error('Page closed')); pending.clear(); };
  const command = (method,params={}) => new Promise((resolve, reject) => {
    if(ws.readyState!==WebSocket.OPEN)return reject(Error('Page closed'));
    const id=++next, timer=setTimeout(()=>{pending.delete(id);reject(Error('CDP timeout '+method));},45000);
    pending.set(id,{resolve:v=>{clearTimeout(timer);resolve(v)},reject:e=>{clearTimeout(timer);reject(e)}});
    ws.send(JSON.stringify({id:next,method,params}));
  });
  const evaluate=async expression=>(await command('Runtime.evaluate',{expression,awaitPromise:true,returnByValue:true})).result.value;
  return {evaluate,command,disconnect:() => ws.close()};
}

/** 启动目标 EXE 并用同一时钟测量首行可操作。 */
async function launch(exe, dir) {
  fs.rmSync(path.join(dir, 'DevToolsActivePort'), {force:true});
  const env = {...process.env};
  for (const k of Object.keys(env)) if (k.startsWith('LITBOARD_') || k === 'ELECTRON_RUN_AS_NODE') delete env[k];
  const started = performance.now();
  const child = spawn(exe, ['--user-data-dir=' + dir, '--remote-debugging-address=127.0.0.1','--remote-debugging-port=0',
    '--proxy-server=http://127.0.0.1:9','--proxy-bypass-list=localhost;127.0.0.1','--disable-background-networking'],
    {env, stdio:'ignore', windowsHide:false});
  const ended = once(child, 'exit').then(([code,signal]) => ({code,signal,time:performance.now()}));
  try {
    const page = await connect(await pageTarget(dir,child));
    await page.command("Page.bringToFront");
    const selected = await until(() => page.evaluate(`(() => {
      const row=document.querySelector('#table-body tr.lit-row');
      if (!window.litboardReadyAt || !row || !row.getBoundingClientRect().height) return '';
      const cell=row.querySelector('.t-title') || row.cells[1];
      const r=cell.getBoundingClientRect(), hit=document.elementFromPoint(r.left+r.width/2,r.top+r.height/2);
      if (!hit || !cell.contains(hit)) return '';
      cell.click();
      return document.querySelector('#d-title').textContent.trim()===cell.textContent.trim() && row.dataset.id;
    })()`), 'interactive row');
    const startupMs=performance.now()-started;
    const visibility=await page.evaluate('document.visibilityState');
    if(visibility!=='visible')throw Error('Timing window is '+visibility);
    return {...page,dir,child,ended,selected,startupMs,visibility};
  } catch(e) { child.kill(); await ended; throw e; }
}

/** 点击窗口关闭并等待主进程退出。 */
async function close(app, before = '') {
  const start = performance.now();
  await app.evaluate(`(() => { ${before}; document.querySelector('#win-close').click(); return true; })()`).catch(e=>{
    if (!String(e).includes('Page closed')) throw e;
  });
  const timer = setTimeout(()=>app.child.kill(), 18000);
  try {
    const end = await app.ended;
    if (end.code !== 0 || end.signal) throw Error('Close failed ' + JSON.stringify(end));
    return {ms:end.time-start, exitCode:end.code};
  } finally { clearTimeout(timer); }
}
module.exports={launch,close,connect,until,wait};

/* """采集万篇库的进程树资源、20 次 PDF 开关及跨标签定位。""" */
'use strict';
const { performance } = require('node:perf_hooks');
const fs=require('node:fs'),os=require('node:os'),path=require('node:path'),assert=require('node:assert/strict');
const {execFileSync}=require('node:child_process');
const {launch,close,connect,wait,until}=require('./packaged-driver.cjs');
const {seed}=require('./packaged-fixtures.cjs');

/** 记录当前进程树资源，CPU 按单逻辑核计。 */
async function metrics(app) {
  const [port,route]=fs.readFileSync(path.join(app.dir,'DevToolsActivePort'),'utf8').trim().split(/\r?\n/);
  const browser=await connect({webSocketDebuggerUrl:'ws://127.0.0.1:'+port+route});
  try {
    const {processInfo}=await browser.command('SystemInfo.getProcessInfo');
    const pids=processInfo.map(p=>Number(p.id));
    assert.ok(pids.includes(app.child.pid) && pids.every(Number.isSafeInteger));
    const at=performance.now(),cpuSeconds=processInfo.reduce((n,p)=>n+p.cpuTime,0);
    const cmd='(Get-Process -Id '+pids.join(',')+' | Measure-Object WorkingSet64 -Sum).Sum';
    const bytes=Number(execFileSync('pwsh',['-NoProfile','-Command',cmd],{encoding:'utf8',windowsHide:true}).trim());
    assert.ok(bytes>0);
    return {pids,wsMiB:bytes/1048576,cpuSeconds,at};
  } finally {browser.disconnect();}
}

/** 真实切换同一篇文献的两个附件标签。 */
async function tabs(app){
  const open=async(id,name)=>{
    await app.evaluate(`document.querySelector('[data-att-action="open"][data-att-id="${id}"]').click();true`);
    await until(()=>app.evaluate(`document.querySelector('#pdf-title').textContent.includes('${name}') && !!document.querySelector('#pdf-scroll canvas.pdf-page')`),'PDF '+name);
  };
  await open('att-1','primary.pdf');await open('alt','secondary.pdf');
  for(const [i,name] of [[0,'primary.pdf'],[1,'secondary.pdf']]){
    const n=await app.evaluate(`(()=>{const tabs=[...document.querySelectorAll('#pdf-tabs .pdf-tab-title')].filter(b=>b.title==='QAAlphaMetadata');tabs[${i}].click();return tabs.length;})()`);
    assert.equal(n,2);
    await until(()=>app.evaluate(`document.querySelector('#pdf-title').textContent.includes('${name}')`),'tab '+name);
  }
}

/** 固定书页循环开关并观察回收后的工作集。 */
async function cycles(app,record){
  await app.evaluate(`(()=>{const s=document.querySelector('#search');s.value='QAAlphaMetadata';s.dispatchEvent(new Event('input',{bubbles:true}));})()`);
  await until(()=>app.evaluate("document.querySelector('#table-body .t-title')?.textContent==='QAAlphaMetadata'"),'fixture');
  await app.evaluate("document.querySelector('#table-body .t-title').click()");
  for(let i=1;i<=20;i++){
    const ms=await app.evaluate(`(async()=>{const t=performance.now();document.querySelector('[data-att-id="att-1"][data-att-action="open"]').click();
      while(performance.now()-t<12000){await new Promise(r=>requestAnimationFrame(r));const c=document.querySelector('#pdf-scroll canvas.pdf-page');if(!c?.height)continue;
        const a=c.getContext('2d').getImageData(0,0,c.width,c.height).data;let dark=0,light=0;
        for(let j=0;j<a.length;j+=16){if(a[j+3]&&a[j]<100)dark++;if(a[j]>200)light++;}if(dark>5&&light>100){await new Promise(r=>requestAnimationFrame(r));return performance.now()-t;}
      }throw Error('PDF first paint');})()`);
    const reading=i===1||i%5===0?await metrics(app):null;
    await app.evaluate("document.querySelector('#pdf-close').click()");await wait(500);
    record({cycle:i,paintMs:ms,reading,afterClose:await metrics(app)});
  }
  await wait(125000);record({recycled:await metrics(app)});
}

/** 测量稳定空闲与固定阅读样本。 */
async function main(){
  const [archive,out]=process.argv.slice(2).map(x=>path.resolve(x));fs.mkdirSync(out,{recursive:true});
  const record=v=>{fs.appendFileSync(path.join(out,'resources.jsonl'),JSON.stringify(v)+'\n');console.log(JSON.stringify(v));};
  const dir=fs.mkdtempSync(path.join(os.tmpdir(),'litboard-resource-'));let app;
  try{
    await seed(dir,archive);app=await launch(path.join(archive,'pkg/win-unpacked/LitBoard.exe'),dir);
    await wait(15000);const before=await metrics(app);record({idleStart:before});
    await wait(60000);const after=await metrics(app);assert.deepEqual([...before.pids].sort(),[...after.pids].sort());
    record({idleEnd:after,singleCorePercent:(after.cpuSeconds-before.cpuSeconds)*100000/(after.at-before.at)});
    await cycles(app,record);await tabs(app);record({twoPdfTabs:true});
  }finally{if(app&&app.child.exitCode===null)await close(app);if(path.dirname(dir)===path.resolve(os.tmpdir())&&path.basename(dir).startsWith('litboard-resource-'))fs.rmSync(dir,{recursive:true,force:true,maxRetries:8,retryDelay:150});}
}
main().catch(e=>{console.error(e);process.exitCode=1;});

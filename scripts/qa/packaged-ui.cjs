/* """通过发布包 DOM 验证检索、实际保存及阅读器异常恢复。""" */
'use strict';
const { performance } = require('node:perf_hooks');
const fs=require('node:fs'),path=require('node:path'),os=require('node:os'),assert=require('node:assert/strict');
const {DatabaseSync}=require('node:sqlite');
const {launch,close,until,wait}=require('./packaged-driver.cjs');
const {seed,digest}=require('./packaged-fixtures.cjs');

const helpers=`
window.qa={
 q:s=>document.querySelector(s),
 input(s,v){const e=this.q(s);e.value=v;e.dispatchEvent(new Event('input',{bubbles:true}));},
 open(id){this.q('[data-att-action="open"][data-att-id="'+id+'"]').click();},
 async ready(check){const end=performance.now()+18000; do{await new Promise(r=>requestAnimationFrame(r));if(check())return;}while(performance.now()<end);throw Error('UI timeout: '+check);},
 async lookup(v,predicate){const t=performance.now();this.input('#search',v);await this.ready(predicate);await new Promise(r=>requestAnimationFrame(r));return performance.now()-t;}
};true`;

/** 测量包含输入防抖与显示的查询时长。 */
async function searches(app,record){
  for(let i=0;i<20;i++){
    const name=i%2?'QAAlphaMetadata':'QABetaMetadata';
    const ms=await app.evaluate(`qa.lookup('${name}',()=>qa.q('#table-body .t-title')?.textContent==='${name}' && document.querySelectorAll('#table-body tr[data-id]').length===1)`);
    record('metadata',{query:name,ms});
  }
  await app.evaluate(`qa.q('#btn-ft').click();true`);
  for(let i=0;i<20;i++){
    const q=i%2?'Original embedded text font':'citation graph benchmark', count=i%2?101:100;
    const ms=await app.evaluate(`qa.lookup('${q}',()=>qa.q('#ft-status').textContent.includes('命中 ${count} 篇') && !!qa.q('#table-body [data-act="ft-open"]'))`);
    record('fulltext',{query:q,expectedPapers:count,ms});
  }
  await app.evaluate(`qa.q('#btn-ft').click();true`);
}

/** 翻页后校验列表页号和首条文献发生改变。 */
async function interactions(app,record) {
  for(let i=0;i<20;i++){
    const id=i%2?'table-page-prev':'table-page-next';
    const ms=await app.evaluate(`(async()=>{const old=qa.q('#table-body tr[data-id]').dataset.id;const t=performance.now();qa.q('#${id}').click();
      await qa.ready(()=>qa.q('#table-body tr[data-id]').dataset.id!==old);await new Promise(r=>requestAnimationFrame(r));return performance.now()-t;})()`);
    record('pageTurn',{ms});
  }
}

/** 定位含多种样本的条目。 */
async function select(app) {
  await app.evaluate(`(async()=>{await qa.lookup('QAAlphaMetadata',()=>!!qa.q('#table-body [data-id="syn-000001"]'));qa.q('#table-body [data-id="syn-000001"] .t-title').click();await qa.ready(()=>qa.q('[data-att-id="book-good"]'));})()`);
}

/** 从编辑确认到独立只读连接可见。 */
async function edits(app,dir,record) {
  const db=new DatabaseSync(path.join(dir,'litboard.sqlite'),{readOnly:true});
  const sql=db.prepare("SELECT title FROM papers WHERE id='syn-000001'");
  try{
    for(let i=1;i<=20;i++){
      const value='QAAlphaMetadata edited '+i;
      await app.evaluate(`qa.q('#d-edit').click();qa.q('#d-inline-title').value=${JSON.stringify(value)};true`);
      const t=performance.now();await app.evaluate("qa.q('#d-inline-save').click();true");
      await until(()=>sql.get().title===value,'committed edit');
      record('editSave',{title:value,ms:performance.now()-t});
    }
  }finally{db.close();}
}

/** 错书和缺入口快照后打开真书并高亮。 */
async function reader(app,record) {
  for(const id of ['book-bad','book-empty']){
    const err=await app.evaluate(`(async()=>{qa.open('${id}');await qa.ready(()=>qa.q('#epub-view').textContent.includes('打开失败'));const e=qa.q('#epub-view').textContent;qa.q('#epub-close').click();return e;})()`);
    record('epubError',{id,error:err});
  }
  await app.evaluate(`(async()=>{qa.open('snap-empty');await qa.ready(()=>document.querySelector('#toast-wrap')?.textContent.includes('快照读取失败') || [...document.querySelectorAll('.toast')].some(t=>t.textContent.includes('快照读取失败')));})()`);
  record('snapshotMissing',{visibleError:true});
  const result=await app.evaluate(`(async()=>{qa.open('book-good');await qa.ready(()=>qa.q('#epub-view foliate-view')&&qa.q('#epub-location').textContent);qa.input('#epub-search','采样定理');await qa.ready(()=>/^1\\/[1-9]/.test(qa.q('#epub-search-count').textContent));const count=qa.q('#epub-search-count').textContent;const layers=()=>qa.q('#epub-view foliate-view').renderer.getContents().map(c=>c.overlayer?.element?.childElementCount||0);
    await qa.ready(()=>layers().some(n=>n>0));qa.q('#epub-search-next').click();await qa.ready(()=>qa.q('#epub-search-count').textContent.startsWith('2/'));qa.input('#epub-search','zzNoMatch');await qa.ready(()=>qa.q('#epub-search-count').textContent==='无结果' && layers().every(n=>n===0));qa.q('#epub-close').click();return {count,next:true,cleared:true};})()`);
  record('epubRecovery',result);
}

/** 从打开 PDF 到实际绘出含文字的首页。 */
async function pdfPaint(app,record) {
  const ms=await app.evaluate(`(async()=>{const t=performance.now();qa.open('att-1');await qa.ready(()=>{const c=qa.q('#pdf-scroll canvas.pdf-page');if(!c||!c.width||!c.height)return false;const px=c.getContext('2d').getImageData(0,0,c.width,c.height).data;let dark=0,light=0;for(let i=0;i<px.length;i+=16){if(px[i+3]&&px[i]<100)dark++;if(px[i]>200)light++;}return dark>5&&light>100;});await new Promise(r=>requestAnimationFrame(r));const ms=performance.now()-t;qa.q('#pdf-close').click();return ms;})()`);
  record('pdfFirstPaint',{ms});
}

/** 执行互相独立的界面场景并保留失败证据。 */
async function main() {
  const [archive,out]=process.argv.slice(2).map(x=>path.resolve(x));
  fs.mkdirSync(out,{recursive:true});
  const root=fs.mkdtempSync(path.join(os.tmpdir(),'litboard-ui-cases-'));
  const record=(name,data)=>{const row={name,...data};fs.appendFileSync(path.join(out,'cases.jsonl'),JSON.stringify(row)+'\n');console.log(JSON.stringify(row));};
  const exe=path.join(archive,'pkg/win-unpacked/LitBoard.exe');
  let app;
  try{
    const queryOnly=process.argv[4]==='queries';
    await seed(root,archive,{withBooks:!queryOnly});app=await launch(exe,root);await app.evaluate(helpers);
    const base=path.join(root,'synced-attachments/items/syn-000001');
    if(queryOnly){await wait(2500);await interactions(app,record);await searches(app,record);return;}
    const before=['broken.epub','missing.epub','valid.epub'].map(n=>digest(fs.readFileSync(path.join(base,n))));
    for(const [name,fn] of Object.entries({searches,reader,pdfPaint,edits})){
      try{if(name!=='searches'){if(await app.evaluate("document.querySelector('#btn-ft').classList.contains('active')"))await app.evaluate("qa.q('#btn-ft').click()");await select(app);}
        await (name==='edits'?fn(app,root,record):fn(app,record));}
      catch(e){record('failure',{scenario:name,message:e.message});process.exitCode=1;}
    }
    assert.deepEqual(before,['broken.epub','missing.epub','valid.epub'].map(n=>digest(fs.readFileSync(path.join(base,n)))));
    record('sourceIntegrity',{matched:before});await close(app);app=null;
    app=await launch(exe,root);await app.evaluate(helpers);await select(app);
    const saved=await app.evaluate("qa.q('#d-title').textContent.trim()");assert.equal(saved,'QAAlphaMetadata edited 20');record('restart',{saved});
  } finally {if(app && app.child.exitCode===null)await close(app);if(path.dirname(root)===path.resolve(os.tmpdir())&&path.basename(root).startsWith('litboard-ui-cases-'))fs.rmSync(root,{recursive:true,force:true,maxRetries:8,retryDelay:120});}
}
main().catch(e=>{console.error(e);process.exitCode=1});

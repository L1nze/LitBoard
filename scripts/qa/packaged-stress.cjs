/* """在五万篇发布库中拖入真实目录，停止后重启核对数据。""" */
'use strict';
const fs=require('node:fs'),os=require('node:os'),path=require('node:path'),assert=require('node:assert/strict');
const crypto=require('node:crypto'),{DatabaseSync}=require('node:sqlite');
const {createLibraryDb}=require('../../electron/db');
const {generateSyntheticLibrary}=require('../gen-synthetic-lib.js');
const {launch,close,until}=require('./packaged-driver.cjs');

/** 核对原有文献身份及新增附件的原始字节。 */
function snapshot(dir,source) {
  const db=new DatabaseSync(path.join(dir,'litboard.sqlite'),{readOnly:true});
  const hash=crypto.createHash('sha256');let original=0,added=0;
  try {
    for(const row of db.prepare('SELECT id,data FROM papers ORDER BY id').iterate()){
      const p=JSON.parse(row.data);
      if(/^syn-\d+$/.test(p.id)){hash.update(JSON.stringify([p.id,p.title,p.attachments,p.folderIds,p.deletedAt]));original++;continue;}
      assert.equal(p.attachments.length,1);const a=p.attachments[0];
      const rel=path.relative(dir,a.path);assert.ok(rel&&!rel.startsWith('..')&&!path.isAbsolute(rel));
      assert.deepEqual(fs.readFileSync(a.path),fs.readFileSync(path.join(source,a.fileName)));added++;
    }
    return {original,added,dataHash:hash.digest('hex'),health:db.prepare('PRAGMA quick_check').get().quick_check};
  } finally {db.close();}
}

/** 投递 Chromium 目录拖放事件并在复制期点击停止。 */
async function cancelImport(app,dir,source) {
  await app.evaluate("document.querySelector('#table-page-next').click()");
  assert.match(await app.evaluate("document.querySelector('#table-page-info').textContent"),/50000/);
  await app.evaluate("(()=>{const e=document.querySelector('#search');e.value='QAStressNeedle';e.dispatchEvent(new Event('input',{bubbles:true}));})()");
  await until(()=>app.evaluate("!!document.querySelector('#table-body [data-id=\"syn-050000\"]') && document.querySelectorAll('#table-body [data-id]').length===1"),'50k filter');
  const point=await app.evaluate(`(()=>{const el=document.querySelector('#library-nav [data-folder="all"]'),r=el.getBoundingClientRect();return {x:r.left+r.width/2,y:r.top+r.height/2};})()`);
  for(const type of ['dragEnter','dragOver','drop'])await app.command('Input.dispatchDragEvent',{type,...point,data:{items:[],files:[source],dragOperationsMask:1}});
  const items=path.join(dir,'synced-attachments','items');
  await until(()=>fs.existsSync(items)&&fs.readdirSync(items).length>=2,'partial folder import',30000);
  assert.equal(await app.evaluate("document.querySelector('#more-stop-folder-import').hidden"),false);
  await app.evaluate("document.querySelector('#more-stop-folder-import').click()");
  await until(()=>app.evaluate("document.querySelector('#more-stop-folder-import').hidden"),'cancel finished',60000);
}

/** 用独立目录保存压力记录。 */
async function main(){
  const [archive,out]=process.argv.slice(2).map(v=>path.resolve(v));fs.mkdirSync(out,{recursive:true});
  const root=fs.mkdtempSync(path.join(os.tmpdir(),'litboard-50k-ui-')),dir=path.join(root,'ud'),source=path.join(root,'qa-rtf');
  const exe=path.join(archive,'pkg/win-unpacked/LitBoard.exe');let app;
  const log=v=>{fs.appendFileSync(path.join(out,'stress.jsonl'),JSON.stringify(v)+'\n');console.log(v);};
  try {
    fs.mkdirSync(source);for(let i=0;i<200;i++)fs.writeFileSync(path.join(source,'sample-'+i+'.rtf'),'{\\rtf1 fixture '+i+'}');
    await generateSyntheticLibrary(dir,50000);
    const fixture=createLibraryDb(dir);await fixture.open();
    const needle=fixture.getPaper('syn-050000');needle.title='QAStressNeedle';
    fixture.saveState({papers:[needle]});await fixture.close();
    const db=new DatabaseSync(path.join(dir,'litboard.sqlite'));
    for(const [k,v] of Object.entries({bridgeEnabled:false,agentSessionRoot:path.join(root,'sessions'),autoSyncEnabled:false}))
      db.prepare('INSERT OR REPLACE INTO settings VALUES (?,?)').run(k,JSON.stringify(v));
    db.close();const before=snapshot(dir,source);log({before});
    app=await launch(exe,dir);await cancelImport(app,dir,source);await close(app);app=null;
    app=await launch(exe,dir);await close(app);app=null;
    const after=snapshot(dir,source);log({after});
    assert.equal(after.original,50000);assert.equal(after.dataHash,before.dataHash);assert.equal(after.health,'ok');
    assert.ok(after.added>0&&after.added<200);log({pass:true,planned:200,committed:after.added});
  } finally {
    if(app&&app.child.exitCode===null)await close(app);
    if(path.dirname(root)===path.resolve(os.tmpdir())&&path.basename(root).startsWith('litboard-50k-ui-'))fs.rmSync(root,{recursive:true,force:true,maxRetries:10,retryDelay:150});
  }
}
main().catch(e=>{console.error(e);process.exitCode=1;});

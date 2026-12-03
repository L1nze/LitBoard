/* """用发布包和万篇隔离库采集可操作启动与两种关闭时间。""" */
'use strict';
const fs=require('node:fs'), os=require('node:os'), path=require('node:path'), assert=require('node:assert/strict');
const {DatabaseSync}=require('node:sqlite');
const {generateSyntheticLibrary}=require('../gen-synthetic-lib.js');
const {launch,close,wait}=require('./packaged-driver.cjs');
const [exeArg,outArg,roundArg]=process.argv.slice(2);
const exe=path.resolve(exeArg), out=path.resolve(outArg), rounds=Number(roundArg||20);
const root=fs.mkdtempSync(path.join(os.tmpdir(),'litboard-ui-clock-'));

/** 读取已落盘字段。 */
function title(dir,id) {
  const db=new DatabaseSync(path.join(dir,'litboard.sqlite'),{readOnly:true});
  try { return JSON.parse(db.prepare('SELECT data FROM papers WHERE id=?').get(id).data).title; }
  finally {db.close();}
}

/** 从只读种子复制独立配置。 */
function profile(name) {
  const dir=path.join(root,name);
  fs.mkdirSync(dir);
  fs.copyFileSync(path.join(root,'seed','litboard.sqlite'),path.join(dir,'litboard.sqlite'));
  const db=new DatabaseSync(path.join(dir,'litboard.sqlite'));
  for(const [k,v] of Object.entries({agentSessionRoot:path.join(dir,'sessions'),bridgeEnabled:false,autoSyncEnabled:false}))
    db.prepare('INSERT OR REPLACE INTO settings VALUES(?,?)').run(k,JSON.stringify(v));
  db.close();
  return dir;
}

/** 保存真实修改后立即关闭，通过 SQLite 复核。 */
async function sample(dir,mode,i,dirty) {
  const app=await launch(exe,dir);
  try {
    const id=app.selected, old=title(dir,id), wanted='Acceptance edit '+i+' '+mode;
    await wait(2100);
    if(dirty) {
      await app.evaluate(`document.querySelector('#d-edit').click();document.querySelector('#d-inline-title').value=${JSON.stringify(wanted)}; document.querySelector('#d-inline-save').click(); true`);
      assert.equal(title(dir,id),old,'edit should still be pending');
    }
    const exit=await close(app);
    assert.equal(title(dir,id),dirty?wanted:old);
    return {mode,round:i,id,startupMs:Math.round(app.startupMs),closeMs:Math.round(exit.ms),dirty,exitCode:exit.exitCode,verified:true};
  } finally {if(app.child.exitCode===null&&!app.child.signalCode)app.child.kill();}
}

/** 运行预热与两套独立样本。 */
async function main() {
  fs.mkdirSync(out,{recursive:true});
  await generateSyntheticLibrary(path.join(root,'seed'),10000);
  const warm=profile('warm');
  const preheat=await sample(warm,'warmup',0,false);
  fs.writeFileSync(path.join(out,'warmup.json'),JSON.stringify(preheat,null,2),{flag:'wx'});
  for(const mode of ['cold','warm']) for(let i=1;i<=rounds;i++){
    const dir=mode==='cold'?profile('cold-'+i):warm;
    const result=await sample(dir,mode,i,(i%2===0)===(mode==='warm'));
    fs.appendFileSync(path.join(out,'timings.jsonl'),JSON.stringify(result)+'\n');
    console.log(JSON.stringify(result));
  }
}
main().catch(e=>{console.error(e);process.exitCode=1}).finally(()=>{
  if(path.dirname(root)===path.resolve(os.tmpdir())&&path.basename(root).startsWith('litboard-ui-clock-'))
    fs.rmSync(root,{recursive:true,force:true,maxRetries:10,retryDelay:150});
});

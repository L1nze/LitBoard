/* """验证关闭前写入失败可取消、修复目标并重试，重启后数据一致。""" */
'use strict';
const fs=require('node:fs'),path=require('node:path'),os=require('node:os'),assert=require('node:assert/strict');
const {spawnSync}=require('node:child_process');
const {createLibraryDb}=require('../../electron/db');
const {launch,close,until}=require('./packaged-driver.cjs');

/** 以占用的导出路径制造可恢复的真实 I/O 错误。 */
async function setup(dir,bib){
  const db=createLibraryDb(dir);await db.open();
  try{
    db.replaceState({papers:[{id:'retry-paper',title:'Original retry fixture'}]});
    db.setSetting('agentSessionRoot',path.join(dir,'sessions'));db.setSetting('bridgeEnabled',false);
    db.setSetting('autoSyncEnabled',false);
  }finally{await db.close();}
  fs.mkdirSync(bib);
  fs.writeFileSync(path.join(dir,'integrations.json'),JSON.stringify({bibExportPath:bib}));
}

/** 点击保存、触发失败对话框，取消退出后重试。 */
async function retry(app,bib){
  await app.evaluate("document.querySelector('#d-edit').click();document.querySelector('#d-inline-title').value='Recovered close edit';document.querySelector('#d-inline-save').click();document.querySelector('#win-close').click();true");
  const msg=await until(()=>app.evaluate("!document.querySelector('#dlg-mask').hidden && document.querySelector('#dlg-body').textContent"),'write error dialog');
  assert.match(msg,/\.bib/);
  await app.evaluate("document.querySelector('#dlg-cancel').click();true");
  assert.equal(await app.evaluate("document.querySelector('#dlg-mask').hidden"),true);
  fs.rmdirSync(bib);
  const exit=await close(app);
  assert.match(fs.readFileSync(bib,'utf8'),/Recovered close edit/);
  return {message:msg,closeExit:exit.exitCode};
}

/** 损坏的隔离主库须停止加载并保留原文件。 */
function brokenDatabase(exe,dir,out){
  const profile=path.join(dir,'broken-db'), backup=path.join(profile,'backups');
  fs.mkdirSync(backup,{recursive:true});
  fs.writeFileSync(path.join(profile,'data-paths.json'),JSON.stringify({backupDir:backup}));
  const file=path.join(profile,'litboard.sqlite'), bytes=Buffer.from('unreadable local QA database');
  fs.writeFileSync(file,bytes);
  const resultFile=path.join(out,'db-failure.json');
  const r=spawnSync(exe,['--user-data-dir='+profile],{timeout:20000,encoding:'utf8',env:{...process.env,LITBOARD_SMOKE_TEST:'1',LITBOARD_SMOKE_RESULT:resultFile}});
  assert.notEqual(r.status,0);assert.deepEqual(fs.readFileSync(file),bytes);
  const error=JSON.parse(fs.readFileSync(resultFile)).error;assert.ok(error);
  return {exit:r.status,error,originalPreserved:true};
}

async function main(){
  const [archive,out]=process.argv.slice(2).map(v=>path.resolve(v));fs.mkdirSync(out,{recursive:true});
  const dir=fs.mkdtempSync(path.join(os.tmpdir(),'litboard-close-retry-')),bib=path.join(dir,'retry.bib');
  let app;
  try{
    await setup(dir,bib);const exe=path.join(archive,'pkg/win-unpacked/LitBoard.exe');
    const corrupted=brokenDatabase(exe,dir,out);
    app=await launch(exe,dir);const result=await retry(app,bib);result.corruptedDatabase=corrupted;app=null;
    app=await launch(exe,dir);
    result.restartedTitle=await app.evaluate("document.querySelector('#d-title').textContent");assert.equal(result.restartedTitle,'Recovered close edit');
    await close(app);app=null;fs.writeFileSync(path.join(out,'retry.json'),JSON.stringify(result,null,2),{flag:'wx'});
  }finally{if(app&&app.child.exitCode===null)app.child.kill();
    if(path.dirname(dir)===path.resolve(os.tmpdir())&&path.basename(dir).startsWith('litboard-close-retry-'))fs.rmSync(dir,{recursive:true,force:true,maxRetries:10,retryDelay:120});}
}
main().catch(e=>{console.error(e);process.exitCode=1});

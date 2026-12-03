/* """在发布包验证两会话、两附件、停止重试及重启后的引用。""" */
'use strict';
const fs=require('node:fs'),path=require('node:path'),os=require('node:os'),assert=require('node:assert/strict');
const {launch,close,until}=require('./packaged-driver.cjs');
const {seed,digest}=require('./packaged-fixtures.cjs');
const {replay}=require('./agent-replay.cjs');

/** 等待已渲染的界面状态。 */
const see=(app,expr,label)=>until(()=>app.evaluate(expr),label,25000);
const chat="document.querySelector('#agent-chat-root').innerText";
const click=(app,sel)=>app.evaluate(`document.querySelector(${JSON.stringify(sel)}).click();true`);

/** 经 React 编辑框和发送按钮发起测试轮次。 */
async function send(app,msg){
  await app.evaluate(`(()=>{const input=document.querySelector('.aui-composer .aui-input');Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(input,${JSON.stringify(msg)});input.dispatchEvent(new Event('input',{bubbles:true}));})()`);
  const btn='.aui-send[aria-label="发送"]';
  await see(app,`!!document.querySelector('${btn}:not([disabled])')`,'send enabled');
  await click(app,btn);
}

/** 经历史列表切换会话。 */
async function history(app,title){
  await click(app,'#agent-history-btn');
  const find=`[...document.querySelectorAll('.agent-history-item')].find(e=>e.querySelector('.agent-history-title')?.textContent===${JSON.stringify(title)})`;
  await see(app,'!!('+find+')','history '+title);
  await app.evaluate(find+'.click();true');
  await see(app,`document.querySelector('#agent-cur-title').textContent===${JSON.stringify(title)}`,'active '+title);
}

/** 配置测试专用的回环服务。 */
async function setup(app,base){
  const provider={id:'local-qa',name:'Local QA',baseUrl:base,apiKey:'dummy-fixture',dialect:'chat',models:['gpt-4o'],activeModel:'gpt-4o'};
  await app.evaluate(`(async()=>{await window.litboardDesktop.saveIntegrationConfig({agentProviders:[${JSON.stringify(provider)}],agentActiveProviderId:'local-qa'});await window.LitAgentUi.refreshConfig();})()`);
  await click(app,'#btn-agent');
  await see(app,"!!document.querySelector('.aui-input')",'composer');
}

/** 真实点击停止、重试与切换。 */
async function turns(app,server){
  await send(app,'QA_STOP_A');
  await see(app,chat+".includes('QA-HOLD')",'streamed fragment');
  await click(app,'.aui-send[aria-label="停止"]');
  await until(()=>server.ctx.aborted,'HTTP request aborted');
  await click(app,'#agent-new-btn');
  await see(app,"document.querySelector('#agent-cur-title').textContent==='新会话'",'new B');
  await send(app,'QA_READ_B');
  const retry="[...document.querySelectorAll('.aui-msg.error button')].find(b=>b.textContent==='重试')";
  await see(app,'!!('+retry+')','retry button');await app.evaluate(retry+'.click();true');
  await see(app,chat+".includes('QA-B-DONE')",'completed secondary attachment');
  assert.ok(!await app.evaluate(chat+".includes('QA-HOLD')"));
  await history(app,'QA_STOP_A');await send(app,'QA_READ_A');
  await see(app,chat+".includes('QA-A-DONE')",'primary physical page');
  assert.ok(!await app.evaluate(chat+".includes('QA-B-DONE')"));
}

/** 重开两份持久会话，校验图片文件和文字隔离。 */
async function restored(app,server,dir){
  await click(app,'#btn-agent');
  await history(app,'QA_READ_B');await see(app,chat+".includes('QA-B-DONE')",'restored B');
  assert.ok(!await app.evaluate(chat+".includes('QA-A-DONE')"));
  await history(app,'QA_STOP_A');await see(app,chat+".includes('QA-A-DONE')",'restored A');
  const docs=await app.evaluate(`(async()=>Promise.all((await window.litboardDesktop.sessionList()).map(async item=>({id:item.id,title:item.title,doc:await window.litboardDesktop.sessionRead(item.id)}))))()`);
  const b=docs.find(d=>d.title==='QA_READ_B'),a=docs.find(d=>d.title==='QA_STOP_A');
  assert.ok(a&&b&&a.id!==b.id);
  const ref='session:'+b.id+'|'+b.doc.attachments[0].file;
  assert.ok(JSON.stringify(b.doc.messages).includes(ref));assert.ok(!JSON.stringify(a.doc).includes(ref));
  const folder=path.join(dir,'sessions','会话记录');
  const png=fs.readdirSync(folder,{recursive:true}).filter(n=>n.endsWith('.png'));
  assert.equal(png.length,1);assert.equal(digest(fs.readFileSync(path.join(folder,png[0]))),server.ctx.pngHash);
  const control=async name=>{
    const pdf=path.join(dir,'synced-attachments','items','syn-000001',name);
    const uri=await app.evaluate(`window.LitPdf.renderPageToPng(${JSON.stringify(pdf)},1,1.6).then(v=>v.dataUrl)`);
    return digest(Buffer.from(uri.split(',')[1],'base64'));
  };
  const secondary=await control('secondary.pdf'),primary=await control('primary.pdf');
  assert.equal(secondary,server.ctx.pngHash);assert.notEqual(primary,secondary);
  return {sessionA:a.id,sessionB:b.id,ref,secondaryPageMatched:true,primaryPageDistinct:true,offset:server.ctx.offset,charTotal:server.ctx.charTotal,imageSha256:server.ctx.pngHash,requests:server.ctx.counts,stopped:server.ctx.aborted};
}

/** 运行本机回放并写独立证据。 */
async function main(){
  const [archive,out]=process.argv.slice(2).map(v=>path.resolve(v));fs.mkdirSync(out,{recursive:true});
  const log=row=>{fs.appendFileSync(path.join(out,'agent.jsonl'),JSON.stringify(row)+'\n');console.log(JSON.stringify(row));};
  const dir=fs.mkdtempSync(path.join(os.tmpdir(),'litboard-agent-accept-')),server=await replay(log);
  const exe=path.join(archive,'pkg/win-unpacked/LitBoard.exe');let app;
  try{
    await seed(dir,archive,{long:true});app=await launch(exe,dir);await setup(app,server.base);await turns(app,server);
    await close(app);app=null;app=await launch(exe,dir);
    const result=await restored(app,server,dir);log({pass:true,...result});
  }catch(e){log({pass:false,error:e.message,ui:app?await app.evaluate("document.querySelector('#agent-drawer').innerText.slice(-900)").catch(()=>null):null});throw e;}
  finally{server.stop();if(app&&app.child.exitCode===null)await close(app);
    if(path.dirname(dir)===path.resolve(os.tmpdir())&&path.basename(dir).startsWith('litboard-agent-accept-'))fs.rmSync(dir,{recursive:true,force:true,maxRetries:8,retryDelay:150});}
}
main().catch(e=>{console.error(e);process.exitCode=1;});

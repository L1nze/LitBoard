/* """仅在回环地址回放固定 SSE，对实际工具结果和图像做断言。""" */
'use strict';
const http=require('node:http'), assert=require('node:assert/strict'), crypto=require('node:crypto');
const {once}=require('node:events');

/** 发送一个兼容聊天增量。 */
function event(res,delta,finish=null) {
  res.write('data: '+JSON.stringify({choices:[{index:0,delta,finish_reason:finish}]})+'\n\n');
}

/** 结束固定响应。 */
function finish(res,reason) {event(res,{},reason);res.end('data: [DONE]\n\n');}

/** 用聊天协议请求真实的应用工具。 */
function tool(res,name,args,id) {
  event(res,{tool_calls:[{index:0,id,type:'function',function:{name,arguments:JSON.stringify({paperId:'syn-000001',...args})}}]});
  finish(res,'tool_calls');
}

/** 检查工具正文的附件、物理页和起始偏移。 */
function verifyRead(body,att,page,offset) {
  const m=body.messages.filter(m=>m.role==='tool').at(-1);
  const value=JSON.parse(m.content.slice(m.content.indexOf('{')));
  assert.equal(value.attachmentId,att);assert.equal(value.pages[0].page,page);
  assert.equal(value.pages[0].charOffset,offset);
  return value;
}

/** 模拟副附件续读与渲染。 */
function secondary(ctx,n,body,res) {
  const a={attachmentId:'alt',from:1,to:1};
  if(n===1){res.writeHead(400,{'Content-Type':'application/json'});res.end(JSON.stringify({error:{message:'QA retry fixture'}}));return;}
  if(n===2)return tool(res,'read_pdf_pages',a,'call_b1');
  if(n===3){
    const v=verifyRead(body,'alt',1,0);assert.match(v.pages[0].text,/Secondary/);assert.ok(v.nextFromChar>0);
    ctx.offset=v.nextFromChar;return tool(res,'read_pdf_pages',{...a,fromChar:ctx.offset},'call_b2');
  }
  if(n===4){
    const v=verifyRead(body,'alt',1,ctx.offset);assert.equal(v.nextFromChar,null);
    assert.ok(v.pages[0].text.includes('ENDROW'));ctx.charTotal=v.pages[0].charTotal;
    return tool(res,'render_pdf_pages',{attachmentId:'alt',pages:[1]},'call_img');
  }
  assert.equal(n,5);
  const last=body.messages.filter(m=>m.role==='tool').at(-1).content;
  const rendered=JSON.parse(last.slice(last.indexOf('{')));assert.deepEqual(rendered.pages,[1]);assert.equal(rendered.attachmentId,'alt');
  const parts=body.messages.flatMap(m=>Array.isArray(m.content)?m.content:[]);
  const uri=parts.find(p=>p.type==='image_url')?.image_url?.url || '';
  assert.match(uri,/^data:image\/png;base64,/);
  ctx.pngHash=crypto.createHash('sha256').update(Buffer.from(uri.split(',')[1],'base64')).digest('hex');
  event(res,{content:'QA-B-DONE'});finish(res,'stop');
}

/** 仅接收本地测试文本，记录请求顺序。 */
async function handle(ctx,req,res) {
  assert.equal(req.url,'/v1/chat/completions');
  const chunks=[];for await(const c of req)chunks.push(c);
  const body=JSON.parse(Buffer.concat(chunks));
  const texts=body.messages.filter(m=>m.role==='user').map(m=>typeof m.content==='string'?m.content:m.content.map(p=>p.text||'').join(''));
  const tag=texts.join('\n').match(/QA_(STOP_A|READ_B|READ_A)/g)?.at(-1);
  assert.ok(tag,'missing scenario');
  const n=ctx.counts[tag]=(ctx.counts[tag]||0)+1;
  ctx.log({tag,n,tools:body.messages.filter(m=>m.role==='tool').map(m=>m.tool_call_id)});
  if(tag==='QA_READ_B'&&n===1)return secondary(ctx,n,body,res);
  res.writeHead(200,{'Content-Type':'text/event-stream','Cache-Control':'no-cache'});
  if(tag==='QA_STOP_A'){event(res,{content:'QA-HOLD'});res.on('close',()=>{ctx.aborted=true;});return;}
  if(tag==='QA_READ_B')return secondary(ctx,n,body,res);
  if(n===1)return tool(res,'read_pdf_pages',{attachmentId:'att-1',from:2,to:2},'call_a');
  const v=verifyRead(body,'att-1',2,0);assert.match(v.pages[0].text,/Page 2/);
  assert.ok(!texts.some(s=>s.includes('QA_READ_B')));event(res,{content:'QA-A-DONE'});finish(res,'stop');
}

/** 分配临时本地端口。 */
async function replay(log){
  const ctx={counts:{},log};
  const server=http.createServer((req,res)=>handle(ctx,req,res).catch(e=>{ctx.error=e.message;log({fixtureError:e.message});res.end();}));
  server.listen(0,'127.0.0.1');await once(server,'listening');
  return {ctx,base:'http://127.0.0.1:'+server.address().port+'/v1',stop(){server.closeAllConnections();server.close();}};
}
module.exports={replay};

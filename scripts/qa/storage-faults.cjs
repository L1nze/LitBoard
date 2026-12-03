/* """验证文件读取中断、容量不足与截断归档后的原件和重试行为。""" */
'use strict';
const test=require('node:test'), assert=require('node:assert/strict');
const fs=require('node:fs/promises'),path=require('node:path'),os=require('node:os');
const {extractZipAll,zipStoreEntries,storeDirInto}=require('../../electron/integrations');

/** 为每条用例分配并回收隔离目录。 */
async function dirs(t) {
  const root=await fs.mkdtemp(path.join(os.tmpdir(),'litboard-qa-fault-'));
  t.after(()=>{if(path.dirname(root)===path.resolve(os.tmpdir())&&path.basename(root).startsWith('litboard-qa-fault-'))
    return fs.rm(root,{recursive:true,force:true});});
  const src=path.join(root,'source'),dst=path.join(root,'destination');
  await fs.mkdir(src);await fs.mkdir(dst);await fs.writeFile(path.join(src,'index.html'),'fixture');
  return {src,dst};
}
test('快照 ZIP 的真实字节截断后报错，完整包可再次读取',async()=>{
  const entries=[{name:'index.html',data:Buffer.from('fixture')}], archive=await zipStoreEntries(entries);
  await assert.rejects(extractZipAll(archive.subarray(0,archive.length-18)));
  assert.deepEqual(await extractZipAll(archive),entries);
});
test('快照目录超过测试容量后清理并可重试',async t=>{
  const {src,dst}=await dirs(t);
  await assert.rejects(storeDirInto(dst,src,{maxBytes:2}),/过大/);
  assert.deepEqual(await fs.readdir(dst),[]);
  const r=await storeDirInto(dst,src);assert.equal(await fs.readFile(path.join(r.path,'index.html'),'utf8'),'fixture');
});
for(const code of ['EIO','ENOSPC']) test('快照复制中途 '+code+' 后回滚并重试',async t=>{
  const {src,dst}=await dirs(t), original=fs.cp;
  const injected=t.mock.method(fs,'cp',async(from,to,opts)=>{
    if(from!==src)return original(from,to,opts);
    await fs.mkdir(to);await fs.writeFile(path.join(to,'index.html'),'fix');
    throw Object.assign(Error(code),{code});
  });
  await assert.rejects(storeDirInto(dst,src),{code});
  injected.mock.restore();
  assert.equal(await fs.readFile(path.join(src,'index.html'),'utf8'),'fixture');
  const residual=await fs.readdir(dst), retry=await storeDirInto(dst,src);
  assert.equal(await fs.readFile(path.join(retry.path,'index.html'),'utf8'),'fixture');
  assert.deepEqual(residual,[],'复制失败后仍有未登记的部分副本');
});

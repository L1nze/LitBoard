/* """建立含真实、缺件及损坏附件的万篇隔离库。""" */
'use strict';
const fs=require('node:fs'), path=require('node:path'), crypto=require('node:crypto');
const {buildSyntheticWorkspace}=require('../gen-synthetic-lib');
const {createLibraryDb}=require('../../electron/db');
const Zip=require('../../vendor/jszip/jszip.min');
const digest=b=>crypto.createHash('sha256').update(b).digest('hex');

/** 提取固定 PDF 的实际页文本。 */
async function pdf(file) {
  const m=await import('../../vendor/mupdf/mupdf.js');
  const bytes=fs.readFileSync(file),doc=m.Document.openDocument(bytes,'application/pdf'),pages=[];
  for(let i=0;i<doc.countPages();i++){
    const p=doc.loadPage(i), text=p.toStructuredText('');
    pages.push(text.asText());text.destroy();p.destroy();
  }
  doc.destroy();return {bytes,pages};
}

/** 将样本写入独立条目目录。 */
function attach(dir,p,id,name,kind,bytes) {
  const base=path.join(dir,'synced-attachments','items',p.id);
  fs.mkdirSync(base,{recursive:true});
  const file=path.join(base,name);
  if(bytes)fs.writeFileSync(file,bytes); else fs.mkdirSync(file);
  const att={id,kind,path:file,fileName:name,fingerprint:bytes?digest(bytes):''};
  p.attachments.push(att);return att;
}

/** 建立真实和无效 EPUB 以及空快照目录。 */
async function books(dir,p) {
  const book=fs.readFileSync(path.join(__dirname,'fixtures/reader.epub'));
  attach(dir,p,'book-good','valid.epub','epub',book);
  attach(dir,p,'book-bad','broken.epub','epub',book.subarray(0,24));
  const empty=new Zip();empty.file('mimetype','application/epub+zip');
  attach(dir,p,'book-empty','missing.epub','epub',await empty.generateAsync({type:'nodebuffer'}));
  attach(dir,p,'snap-empty','empty.snapshot','snapshot',null);
}

/** 登记 200 篇文献的实际 PDF 索引。 */
async function seed(dir,archive,{long=false,withBooks=true}={}) {
  const samples=[await pdf(path.join(archive,'samples/sample-20p.pdf')),await pdf(path.join(__dirname,'../../test/fixtures/embedded-formula.pdf'))];
  const ws=buildSyntheticWorkspace(10000),db=createLibraryDb(dir);
  ws.papers[0].title='QAAlphaMetadata';ws.papers[1].title='QABetaMetadata';
  await db.open();
  try {
    for(let i=0;i<200;i++){
      const p=ws.papers[i],s=samples[i%2];p.attachments=[];
      const a=attach(dir,p,'att-'+(i+1),'primary.pdf','pdf',s.bytes);
      await db.pdfTextPut({paperId:p.id,attachmentId:a.id,pages:s.pages,fingerprint:a.fingerprint,method:'mupdf'});
    }
    let second=samples[1];
    if(long){const file=path.join(dir,'long-fixture.pdf');fs.writeFileSync(file,require('./long-page.cjs')());second=await pdf(file);}
    const a=attach(dir,ws.papers[0],'alt','secondary.pdf','pdf',second.bytes);
    await db.pdfTextPut({paperId:ws.papers[0].id,attachmentId:a.id,pages:second.pages,fingerprint:a.fingerprint,method:'mupdf'});
    if(withBooks) await books(dir,ws.papers[0]);
    db.replaceState(ws);
    db.setSetting('agentSessionRoot',path.join(dir,'sessions')); db.setSetting('bridgeEnabled',false);
    db.setSetting('autoSyncEnabled',false); db.setSetting('agentPermissionMode','auto');
  } finally {await db.close();}
}
module.exports={seed,digest};

/* """为附件续读测试生成单页、超过万字的可渲染 PDF。""" */
'use strict';
module.exports=function longPage(){
  const lines=Array.from({length:130},(_,i)=>'BT /F1 4 Tf 15 '+(778-i*5)+' Td (Secondary '+i+' '+ 'abcdefghij'.repeat(10)+' ENDROW) Tj ET');
  const stream=lines.join('\n');
  const objects=['<< /Type /Catalog /Pages 2 0 R >>','<< /Type /Pages /Count 1 /Kids [3 0 R] >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>',
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>','<< /Length '+stream.length+' >>\nstream\n'+stream+'\nendstream'];
  let out='%PDF-1.4\n';const offsets=[0];
  objects.forEach((o,i)=>{offsets.push(out.length);out+=(i+1)+' 0 obj\n'+o+'\nendobj\n';});
  const xref=out.length;
  return Buffer.from(out+'xref\n0 6\n0000000000 65535 f \n'+offsets.slice(1).map(i=>String(i).padStart(10,'0')+' 00000 n \n').join('')+
    'trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n'+xref+'\n%%EOF');
};

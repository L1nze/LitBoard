//! 用真实 PDF 内容流和精确字框复测脚标、分式、表格、双栏、普通字符及超长页。
use litboard_pdf_sys::{AutoPdfBackend,PdfTextSource,RawTextLine,SamplePageSpec,build_sample_pdf,extract_pdf_plain_text_pages,research_page_text};

/// 构造指定字形基线和字号的视觉词。
fn word(text:&str,left:f32,y:f32,size:f32)->RawTextLine {
    let mut x=left;
    let mut quads=vec![];
    let mut sizes=vec![];
    for _ in text.chars() {
        let r=x+size*0.5;
        let t=y-size;
        quads.extend_from_slice(&[x,t,r,t,r,y,x,y]);
        sizes.push(size);
        x=r;
    }
    RawTextLine {text:text.into(),sizes,quads,bbox:[left.into(),(y-size).into(),x.into(),y.into()],font:String::new()}
}

/// 单元格乱序、不同行缺值、右对齐和中文表头。
#[test]
fn columns_do_not_slide_across_an_empty_cell() {
    let mut lines=vec![];
    for (i,row) in [["样品","容量","循环次数"],["A","12.5","120"],["B","","60"],["C","103.6","900"]].iter().enumerate() {
        let y=40.+14.*i as f32;
        for (k,text) in row.iter().enumerate().rev() {
            if text.is_empty(){continue;}
            let x=if k==0 {20.} else {50.+k as f32*65.-5.*text.chars().count() as f32};
            lines.push(word(text,x,y,10.));
        }
    }
    assert_eq!(research_page_text(&lines),"样品\t容量\t循环次数\nA\t12.5\t120\nB\t\t60\nC\t103.6\t900");
}

/// 可叠加脚标且保留同一基线的普通数字和 DOI。
#[test]
fn scientific_scripts_follow_the_base_and_preserve_numbers() {
    let lines=[word("x",20.,60.,10.),word("2",25.,56.,7.),word("i",25.,62.,7.),
        word("=",33.,60.,10.),word("H",42.,60.,10.),word("2",47.,62.,7.),
        word("O",51.,60.,10.),word("2026 DOI 10.1234/xyz",20.,80.,10.)];
    assert_eq!(research_page_text(&lines),"x_{i}^{2} = H_{2}O\n2026 DOI 10.1234/xyz");
}

/// 不把两栏长段落重排成表格。
#[test]
fn prose_columns_preserve_reading_order() {
    let mut lines=vec![];
    for n in 0..4 {
        let y=50.+14.*n as f32;
        lines.push(word(&format!("Left paragraph long enough {n}"),10.,y,10.));
        lines.push(word(&format!("Right paragraph long enough {n}"),220.,y,10.));
    }
    let text=research_page_text(&lines);
    assert!(!text.contains('\t'));
    assert!(text.find("long enough 3").unwrap()<text.find("Right").unwrap());
}

/// 几何损坏不丢原文。
#[test]
fn invalid_geometry_degrades_to_original() {
    let mut row=word("甲乙丙",20.,80.,10.);
    row.quads.pop();
    assert_eq!(research_page_text(&[row]),"甲乙丙");
}

/// 在等长测试流中放置真实脚标、分数横线和表格。
fn specimen()->Vec<u8>{
    let pad="x".repeat(2400);
    let pages=[SamplePageSpec::new(600.,800.,&[&pad]), SamplePageSpec::new(600.,800.,&[])];
    let mut doc=build_sample_pdf("Index sample",&pages,&[]);
    let start=doc.windows(7).position(|s|s==b"stream\n").unwrap()+7;
    let length=doc[start..].windows(9).position(|s|s==b"endstream").unwrap();
    let mut body=String::from("BT /F1 12 Tf 1 0 0 1 100 740 Tm (E = mc) Tj /F1 8 Tf 1 0 0 1 138 744 Tm (2) Tj ET\n");
    body.push_str("BT /F1 12 Tf 1 0 0 1 100 700 Tm (C =) Tj 1 0 0 1 123 708 Tm (Q) Tj 1 0 0 1 124 693 Tm (V) Tj ET\n");
    body.push_str("0.4 w 121 703 m 135 703 l S\n");
    for (i,row) in [["Test","Capacity","Cycles"],["Control","80.1","100"],["Material","", "500"]].iter().enumerate() {
        for (k,cell) in row.iter().enumerate().filter(|(_,s)|!s.is_empty()) {
            body.push_str(&format!("BT /F1 10 Tf 1 0 0 1 {} {} Tm ({cell}) Tj ET\n",90+k*100,630-i*15));
        }
    }
    assert!(body.len()<length);
    doc[start..start+length-1].fill(b' ');
    doc[start..start+body.len()].copy_from_slice(body.as_bytes());
    doc
}

/// 精读、批量抽取和建条读取同一正文，保留空页。
#[test]
fn native_page_stream_and_index_agree() {
    let bytes=specimen();
    let by_page=PdfTextSource::open(&bytes).unwrap();
    let all=extract_pdf_plain_text_pages(&bytes,10).unwrap();
    assert_eq!(all.len(),2);
    assert!(all[1].is_empty());
    let (body,raw)=by_page.read(0,true).unwrap();
    assert_eq!(body,all[0]);
    assert_eq!(body,by_page.page_text(0).unwrap());
    assert_eq!(body,by_page.page_text(0).unwrap());
    assert_eq!(PdfTextSource::from_bytes(bytes.clone()).unwrap().page_text(0).unwrap(),body);
    assert!(body.contains("mc^{2}"),"{body}");
    assert!(body.contains("Material\t\t500"),"{body}");
    if AutoPdfBackend::new().is_pdfium_active() { assert!(body.contains("(Q)/(V)"),"{body}"); }
    assert!(raw.iter().all(|r|r.quads.len()==r.text.chars().count()*8));
    assert!(by_page.page_text(2).is_err());
}

/// 不得因一个无效坐标丢失否定词。
#[test]
fn invalid_word_keeps_the_whole_sentence() {
    let words=[word("Drug does",20.,50.,10.),word("not",70.,f32::NAN,10.),word("work",90.,50.,10.)];
    assert!(research_page_text(&words).contains("not"));
}

/// 真实空格即使没有宽度也要保留。
#[test]
fn zero_width_explicit_space_is_preserved() {
    let mut left=word("no ",20.,50.,10.);
    left.quads[18]=30.;
    left.quads[20]=30.;
    let right=word("effect",30.,50.,10.);
    left.text.push_str(&right.text);
    left.quads.extend(right.quads);
    left.sizes.extend(right.sizes);
    assert_eq!(research_page_text(&[left]),"no effect");
}

/// 页面之外的文字不应污染可见内容。
#[test]
fn native_ignores_text_outside_the_page() {
    if !AutoPdfBackend::new().is_pdfium_active() {return;}
    let mut bytes=specimen();
    let start=bytes.windows(7).position(|s|s==b"stream\n").unwrap()+7;
    let count=bytes[start..].windows(9).position(|s|s==b"endstream").unwrap();
    let sample=b"BT /F1 10 Tf 1 0 0 1 30 730 Tm (visible = yes) Tj ET\nBT /F1 10 Tf 1 0 0 1 610 730 Tm (not) Tj ET\n";
    bytes[start..start+count-1].fill(b' ');
    bytes[start..start+sample.len()].copy_from_slice(sample);
    let text=PdfTextSource::open(&bytes).unwrap().page_text(0).unwrap();
    assert_eq!(text,"visible = yes");
}

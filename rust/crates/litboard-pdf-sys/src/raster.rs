//! 纯 Rust 页面软件光栅器与标准 PDF 测试样例构造器。

use crate::dict::encode_utf16_hex;
use crate::types::{RawPageInfo, RawPdfAnnotation, RawPixmap, RawTextLine};

/// 构造标准 PDF 样例时的单页描述。
#[derive(Debug, Clone)]
pub struct SamplePageSpec {
    /// 页面宽度（pt）。
    pub width: f64,
    /// 页面高度（pt）。
    pub height: f64,
    /// 该页文本行列表。
    pub lines: Vec<String>,
}

impl SamplePageSpec {
    /// 创建单页样例描述。
    pub fn new(width: f64, height: f64, lines: &[&str]) -> Self {
        Self {
            width,
            height,
            lines: lines.iter().map(|s| (*s).to_owned()).collect(),
        }
    }
}

/// 将页面内容与批注光栅化为 RGBA8888 像素缓冲。
pub(crate) fn render_page_rgba(
    info: &RawPageInfo,
    lines: &[RawTextLine],
    annotations: &[RawPdfAnnotation],
    scale: f64,
    rotation: u16,
) -> RawPixmap {
    let zoom = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let turn = ((rotation + info.rotate) / 90 * 90) % 360;
    let base_w = (info.bounds[2] - info.bounds[0]).max(1.0);
    let base_h = (info.bounds[3] - info.bounds[1]).max(1.0);
    let (vw, vh) = if turn == 90 || turn == 270 {
        (base_h * zoom, base_w * zoom)
    } else {
        (base_w * zoom, base_h * zoom)
    };
    let width = vw.round().max(1.0) as u32;
    let height = vh.round().max(1.0) as u32;
    let mut rgba = vec![255u8; (width as usize) * (height as usize) * 4];

    for ann in annotations {
        let color = parse_hex_rgba(&ann.color, 96);
        for rect in &ann.rects {
            let mu = [
                rect[0] - info.bounds[0],
                base_h - (rect[3] - info.bounds[1]),
                rect[2] - info.bounds[0],
                base_h - (rect[1] - info.bounds[1]),
            ];
            let mapped = transform_rect(mu, base_w, base_h, zoom, turn);
            blend_rect(&mut rgba, width, height, mapped, color);
        }
    }
    let _ = lines;
    RawPixmap { width, height, rgba }
}

/// 将页面坐标矩形映射到旋转缩放后的位图像素坐标。
fn transform_rect(rect: [f64; 4], w: f64, h: f64, zoom: f64, turn: u16) -> [i32; 4] {
    let corners = [
        (rect[0], rect[1]),
        (rect[2], rect[1]),
        (rect[0], rect[3]),
        (rect[2], rect[3]),
    ];
    let mut xs = [0.0f64; 4];
    let mut ys = [0.0f64; 4];
    for (i, (x, y)) in corners.into_iter().enumerate() {
        let (rx, ry) = match turn {
            90 => (h - y, x),
            180 => (w - x, h - y),
            270 => (y, w - x),
            _ => (x, y),
        };
        xs[i] = rx * zoom;
        ys[i] = ry * zoom;
    }
    [
        xs.into_iter().fold(f64::INFINITY, f64::min).floor() as i32,
        ys.into_iter().fold(f64::INFINITY, f64::min).floor() as i32,
        xs.into_iter().fold(f64::NEG_INFINITY, f64::max).ceil() as i32,
        ys.into_iter().fold(f64::NEG_INFINITY, f64::max).ceil() as i32,
    ]
}

/// 在位图上混合绘制半透明矩形。
fn blend_rect(rgba: &mut [u8], w: u32, h: u32, rect: [i32; 4], color: [u8; 4]) {
    let x0 = rect[0].max(0).min(w as i32) as u32;
    let y0 = rect[1].max(0).min(h as i32) as u32;
    let x1 = rect[2].max(0).min(w as i32) as u32;
    let y1 = rect[3].max(0).min(h as i32) as u32;
    let alpha = u16::from(color[3]);
    let inv = 255 - alpha;
    for y in y0..y1 {
        for x in x0..x1 {
            let idx = ((y * w + x) * 4) as usize;
            rgba[idx] = ((u16::from(color[0]) * alpha + u16::from(rgba[idx]) * inv) / 255) as u8;
            rgba[idx + 1] =
                ((u16::from(color[1]) * alpha + u16::from(rgba[idx + 1]) * inv) / 255) as u8;
            rgba[idx + 2] =
                ((u16::from(color[2]) * alpha + u16::from(rgba[idx + 2]) * inv) / 255) as u8;
        }
    }
}

/// 解析十六进制颜色并附加 alpha 通道。
fn parse_hex_rgba(hex: &str, alpha: u8) -> [u8; 4] {
    let h = hex.trim_start_matches('#');
    if h.len() != 6 {
        return [255, 212, 0, alpha];
    }
    let r = u8::from_str_radix(&h[0..2], 16).unwrap_or(255);
    let g = u8::from_str_radix(&h[2..4], 16).unwrap_or(212);
    let b = u8::from_str_radix(&h[4..6], 16).unwrap_or(0);
    [r, g, b, alpha]
}

/// 生成符合 PDF 1.7 规范的最小可用 PDF 文档字节流（支持中英文、多页与目录）。
pub fn build_sample_pdf(
    title: &str,
    pages: &[SamplePageSpec],
    outline: &[(&str, usize)],
) -> Vec<u8> {
    let mut objs: Vec<String> = Vec::new();
    let page_count = pages.len().max(1);
    let first_page_obj = 7u32;
    let page_objs: Vec<u32> = (0..page_count)
        .map(|i| first_page_obj + (i as u32) * 2)
        .collect();
    let outline_root = if outline.is_empty() {
        None
    } else {
        Some(first_page_obj + (page_count as u32) * 2)
    };
    let catalog_outline = outline_root
        .map(|id| format!(" /Outlines {id} 0 R"))
        .unwrap_or_default();
    objs.push(format!(
        "<< /Type /Catalog /Pages 2 0 R{catalog_outline} >>"
    ));
    let kids: Vec<String> = page_objs.iter().map(|id| format!("{id} 0 R")).collect();
    objs.push(format!(
        "<< /Type /Pages /Kids [{}] /Count {} >>",
        kids.join(" "),
        page_count
    ));
    objs.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_owned());
    objs.push(format!("<< /Title {} /Author (LitBoard) >>", encode_utf16_hex(title)));
    objs.push("<< /Type /Font /Subtype /Type0 /BaseFont /STSong-Light /Encoding /UniGB-UCS2-H /DescendantFonts [6 0 R] >>".to_owned());
    objs.push("<< /Type /Font /Subtype /CIDFontType0 /BaseFont /STSong-Light /CIDSystemInfo << /Registry (Adobe) /Ordering (GB1) /Supplement 2 >> /DW 1000 >>".to_owned());

    for (idx, spec) in pages.iter().enumerate() {
        let content_id = page_objs[idx] + 1;
        objs.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {:.1} {:.1}] /Resources << /Font << /F1 3 0 R /F2 5 0 R >> >> /Contents {content_id} 0 R >>",
            spec.width, spec.height
        ));
        let stream = build_page_content_stream(spec);
        objs.push(format!(
            "<< /Length {} >>\nstream\n{stream}endstream",
            stream.len()
        ));
    }

    if let Some(root_id) = outline_root {
        append_outline_objs(&mut objs, root_id, outline, &page_objs);
    }
    assemble_pdf_bytes(&objs)
}

/// 构造单页文本内容流（ASCII 用 WinAnsi 字面串，非 ASCII 用 CIDFont UniGB-UCS2-H）。
fn build_page_content_stream(spec: &SamplePageSpec) -> String {
    let mut s = String::from("BT\n");
    let mut y = spec.height - 72.0;
    for line in &spec.lines {
        if line.is_ascii() {
            let esc = escape_pdf_literal(line);
            s.push_str(&format!("/F1 12 Tf\n1 0 0 1 72.0 {y:.1} Tm\n({esc}) Tj\n"));
        } else {
            let hex = encode_utf16be_no_bom(line);
            s.push_str(&format!("/F2 12 Tf\n1 0 0 1 72.0 {y:.1} Tm\n{hex} Tj\n"));
        }
        y -= 18.0;
    }
    s.push_str("ET\n");
    s
}

/// 转义 PDF 字面字符串中的反斜杠与括号。
fn escape_pdf_literal(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        match c {
            '\\' | '(' | ')' => { out.push('\\'); out.push(c); }
            _ => out.push(c),
        }
    }
    out
}

/// 将字符串编码为不含 BOM 的 UTF-16BE 十六进制串（兼容 PDF CIDFont `UniGB-UCS2-H`）。
fn encode_utf16be_no_bom(raw: &str) -> String {
    let mut out = String::from("<");
    for unit in raw.encode_utf16() {
        out.push_str(&format!("{unit:04X}"));
    }
    out.push('>');
    out
}

/// 追加 PDF `/Outlines` 对象链表。
fn append_outline_objs(
    objs: &mut Vec<String>,
    root_id: u32,
    outline: &[(&str, usize)],
    page_objs: &[u32],
) {
    let first_item = root_id + 1;
    let last_item = first_item + (outline.len() as u32) - 1;
    objs.push(format!(
        "<< /Type /Outlines /First {first_item} 0 R /Last {last_item} 0 R /Count {} >>",
        outline.len()
    ));
    for (idx, &(label, page_idx)) in outline.iter().enumerate() {
        let cur = first_item + idx as u32;
        let next = if idx + 1 < outline.len() {
            format!(" /Next {} 0 R", cur + 1)
        } else {
            String::new()
        };
        let target_page = page_objs.get(page_idx).copied().unwrap_or(page_objs[0]);
        objs.push(format!(
            "<< /Title {} /Parent {root_id} 0 R /Dest [{target_page} 0 R /Fit]{next} >>",
            encode_utf16_hex(label)
        ));
    }
}

/// 组装完整 PDF 头部、对象表、xref 与 trailer。
fn assemble_pdf_bytes(objs: &[String]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets = Vec::with_capacity(objs.len());
    for (idx, body) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", idx + 1).as_bytes());
    }
    let xref_offset = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for off in offsets {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    let trailer = format!(
        "trailer\n<< /Size {} /Root 1 0 R /Info 4 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
        objs.len() + 1
    );
    out.extend_from_slice(trailer.as_bytes());
    out
}

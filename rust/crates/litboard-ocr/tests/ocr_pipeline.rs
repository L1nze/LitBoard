//! `litboard-ocr` 离线流水线单元测试：tar 解包、字典解析、SSRF 下载校验、DBNet 连通域排序与 CTC 解码。

#![forbid(unsafe_code)]

use litboard_net::UrlPolicy;
use litboard_ocr::{
    DetPostConfig, HttpModelDownloader, OcrModelSpec, PaddleOrtOcrEngine, TextBox, bitmap_to_rgb,
    check_model_status, ctc_greedy_decode, ensure_model_files, extract_model_tar,
    extract_model_tar_bytes, extract_text_boxes, join_boxes_into_lines, parse_character_dict,
    prepare_det_input, prepare_rec_input, sort_boxes_reading_order,
};
use litboard_reader_core::PageBitmap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use tempfile::tempdir;

/// 使用 `tar::Builder` 构造内存合成模型 `.tar` 包。
fn build_synthetic_tar(prefix: &str, onnx: &[u8], yml: &str) -> Vec<u8> {
    let mut builder = tar::Builder::new(Vec::new());
    let mut h1 = tar::Header::new_gnu();
    h1.set_size(onnx.len() as u64);
    h1.set_mode(0o644);
    h1.set_cksum();
    builder.append_data(&mut h1, format!("{prefix}/inference.onnx"), onnx).unwrap();

    let mut h2 = tar::Header::new_gnu();
    h2.set_size(yml.len() as u64);
    h2.set_mode(0o644);
    h2.set_cksum();
    builder.append_data(&mut h2, format!("{prefix}/inference.yml"), yml.as_bytes()).unwrap();
    builder.into_inner().unwrap()
}

/// 验证合成 `.tar` 解包与 `inference.yml` 中英文字典（含单双引号转义字符）解析。
#[test]
fn tar_extraction_and_yaml_character_dict_parsing() {
    let yml = "Global:\n  model_name: PP-OCRv5_mobile_rec\nPostProcess:\n  name: CTCLabelDecode\n  character_dict:\n    - L\n    - i\n    - t\n    - 文\n    - 献\n    - '-'\n    - ''''\n    - ' '\n    - \"\\u4e2d\"\nNextSection:\n  foo: bar\n";
    let tar_bytes = build_synthetic_tar("PP-OCRv5_mobile_rec_onnx_infer", b"FAKE_ONNX_BIN", yml);
    let bundle = extract_model_tar_bytes(&tar_bytes).unwrap();
    assert_eq!(bundle.onnx_bytes, b"FAKE_ONNX_BIN");

    let dict = parse_character_dict(&bundle.inference_yml).unwrap();
    assert_eq!(dict, vec!["L", "i", "t", "文", "献", "-", "'", " ", "中"]);

    let tmp = tempdir().unwrap();
    let tar_path = tmp.path().join("rec.tar");
    std::fs::write(&tar_path, &tar_bytes).unwrap();
    assert_eq!(extract_model_tar(&tar_path).unwrap().onnx_bytes, b"FAKE_ONNX_BIN");
}

/// 验证 DBNet 连通域提取、unclip 映射、从上到下/从左到右阅读顺序排序与多行拼接。
#[test]
fn dbnet_connected_components_reading_order_and_line_join() {
    let (w, h) = (64usize, 64usize);
    let mut prob = vec![0.0_f32; w * h];
    // 第二行左侧框 (x=4..20, y=40..50)
    for y in 40..50 {
        for x in 4..20 {
            prob[y * w + x] = 0.9;
        }
    }
    // 第一行右侧框 (x=36..56, y=8..18)
    for y in 8..18 {
        for x in 36..56 {
            prob[y * w + x] = 0.85;
        }
    }
    // 第一行左侧框 (x=4..24, y=10..19)
    for y in 10..19 {
        for x in 4..24 {
            prob[y * w + x] = 0.92;
        }
    }
    let boxes = extract_text_boxes(&prob, w, h, 640, 640, DetPostConfig::default());
    assert_eq!(boxes.len(), 3);
    assert!(boxes[0].x0 < boxes[1].x0, "top line left box must precede right box");
    assert!(boxes[1].y0 < boxes[2].y0, "top line must precede second line");

    let mut scrambled = vec![
        TextBox { x0: 200, y0: 100, x1: 300, y1: 130 },
        TextBox { x0: 10, y0: 105, x1: 120, y1: 135 },
        TextBox { x0: 20, y0: 12, x1: 140, y1: 40 },
    ];
    sort_boxes_reading_order(&mut scrambled);
    assert_eq!(scrambled[0].y0, 12);
    assert_eq!(scrambled[1].x0, 10);
    assert_eq!(scrambled[2].x0, 200);

    let joined = join_boxes_into_lines(&[
        (scrambled[0], "LitBoard".into()),
        (scrambled[1], "文献".into()),
        (scrambled[2], "看板".into()),
    ]);
    assert_eq!(joined, "LitBoard\n文献 看板");
}

/// 验证 CTC Greedy Decode（跳 blank=0、去连续重复、中英混排与尾部空格索引）。
#[test]
fn ctc_greedy_decode_handles_blanks_duplicates_and_cjk() {
    let dict: Vec<String> = ["L", "i", "t", "文", "献"].iter().map(|s| (*s).to_owned()).collect();
    // vocab_size = blank(0) + 5 chars + space(6) = 7
    let vocab = 7usize;
    let seq = [0, 1, 1, 0, 2, 3, 3, 6, 4, 0, 5, 5];
    let mut logits = vec![0.0_f32; seq.len() * vocab];
    for (t, &cls) in seq.iter().enumerate() {
        logits[t * vocab + cls] = 0.95;
    }
    let (decoded, avg_score) = ctc_greedy_decode(&logits, seq.len(), vocab, &dict);
    assert_eq!(decoded, "Lit 文献");
    assert!((avg_score - 0.95).abs() < 1e-4);
}

/// 验证预处理 32 倍数缩放对齐与 Rec 固定高度 48 裁剪张量形状。
#[test]
fn preprocess_aligns_det_32_and_rec_height_48() {
    let bmp = PageBitmap::new(100, 50, vec![240u8; 100 * 50 * 4], 1.0, 0).unwrap();
    let rgb = bitmap_to_rgb(&bmp).unwrap();
    let det = prepare_det_input(&rgb, 960);
    assert_eq!(det.det_w % 32, 0);
    assert_eq!(det.det_h % 32, 0);
    assert_eq!(det.tensor.shape(), &[1, 3, det.det_h as usize, det.det_w as usize]);

    let rec = prepare_rec_input(&rgb, TextBox { x0: 10, y0: 10, x1: 90, y1: 35 }, 48, 2048);
    assert_eq!(rec.shape()[1], 3);
    assert_eq!(rec.shape()[2], 48);
    assert!(rec.shape()[3] >= 320);
}

/// 验证 `HttpModelDownloader` 防 SSRF 拦截与本地回环原子落盘及进度回调。
#[test]
fn http_model_downloader_enforces_ssrf_and_streams_progress() {
    let strict = HttpModelDownloader::new();
    assert!(strict.download_url("det.tar", "http://127.0.0.1:9/det.tar").is_err());
    assert!(strict.download_url("det.tar", "file:///etc/passwd").is_err());
    assert!(strict.download_url("det.tar", "https://10.0.0.1/det.tar").is_err());

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut req = [0u8; 512];
            let _ = stream.read(&mut req);
            let body = b"SYNTHETIC_TAR_PAYLOAD";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.write_all(body);
        }
    });

    let hits = Arc::new(AtomicUsize::new(0));
    let hits_cb = Arc::clone(&hits);
    let dl = HttpModelDownloader::new()
        .with_url_policy(UrlPolicy::HttpsOrLocalhost)
        .with_progress_callback(Arc::new(move |_, _, _| {
            hits_cb.fetch_add(1, Ordering::SeqCst);
        }));
    let data = dl.download_url("det.tar", &format!("http://127.0.0.1:{port}/det.tar")).unwrap();
    assert_eq!(data, b"SYNTHETIC_TAR_PAYLOAD");
    assert!(hits.load(Ordering::SeqCst) >= 1);

    let tmp = tempdir().unwrap();
    let _ = ensure_model_files(tmp.path(), &StaticModelDl(data), |_| {}).unwrap();
    assert!(check_model_status(tmp.path()).ready);
    let engine = PaddleOrtOcrEngine::new(tmp.path());
    assert!(!engine.is_loaded());
    let _ = handle.join();
}

struct StaticModelDl(Vec<u8>);
impl litboard_ocr::ModelDownloader for StaticModelDl {
    fn download(&self, _spec: &OcrModelSpec) -> Result<Vec<u8>, litboard_ocr::OcrError> {
        Ok(self.0.clone())
    }
}

//! 基于 `ort`（ONNX Runtime）的真实 PaddleOCR PP-OCRv5 Mobile 两阶段本地识别引擎。

use crate::archive::{extract_model_tar, parse_character_dict};
use crate::postprocess::{DetPostConfig, ctc_greedy_decode, extract_text_boxes, join_boxes_into_lines};
use crate::preprocess::{TextBox, bitmap_to_rgb, prepare_det_input, prepare_rec_input};
use crate::{OcrEngine, OcrError, check_model_status};
use image::RgbImage;
use litboard_reader_core::PageBitmap;
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::TensorRef;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// PaddleOCR PP-OCRv5 Mobile 推理配置。
#[derive(Debug, Clone, Copy)]
pub struct PaddleOcrConfig {
    /// DBNet 检测最长边限制（默认 `960`）。
    pub det_max_side: u32,
    /// DBNet 后处理参数（阈值、框置信度与 unclip 系数）。
    pub det_post: DetPostConfig,
    /// Rec 识别固定高度（PP-OCRv5 Mobile 标准 `48`）。
    pub rec_height: u32,
    /// Rec 识别最大宽度上限（默认 `2048`）。
    pub rec_max_width: u32,
    /// 识别结果过滤最小平均分（默认 `0.35`）。
    pub rec_score_thresh: f32,
    /// ONNX Runtime CPU 算子内线程数（默认 `2`）。
    pub intra_threads: usize,
}

impl Default for PaddleOcrConfig {
    fn default() -> Self {
        Self {
            det_max_side: 960,
            det_post: DetPostConfig::default(),
            rec_height: 48,
            rec_max_width: 2048,
            rec_score_thresh: 0.35,
            intra_threads: 2,
        }
    }
}

/// 懒加载并复用的双模型 ONNX Runtime 会话与字典。
struct LoadedSessions {
    det: Session,
    rec: Session,
    dict: Vec<String>,
}

/// 真实本地 ONNX Runtime PaddleOCR PP-OCRv5 Mobile 识别引擎（支持懒加载与空闲释放）。
pub struct PaddleOrtOcrEngine {
    model_dir: PathBuf,
    config: PaddleOcrConfig,
    sessions: Mutex<Option<LoadedSessions>>,
}

impl PaddleOrtOcrEngine {
    /// 基于 `<config_dir>/ocr/paddle` 目录构造懒加载 PP-OCRv5 识别引擎。
    pub fn new(model_dir: impl Into<PathBuf>) -> Self {
        Self::with_config(model_dir, PaddleOcrConfig::default())
    }

    /// 使用自定义推理配置构造引擎。
    pub fn with_config(model_dir: impl Into<PathBuf>, config: PaddleOcrConfig) -> Self {
        Self { model_dir: model_dir.into(), config, sessions: Mutex::new(None) }
    }

    /// 返回底层模型目录路径。
    pub fn model_dir(&self) -> &Path {
        &self.model_dir
    }

    /// 查询 ONNX 会话当前是否已加载到内存。
    pub fn is_loaded(&self) -> bool {
        self.sessions.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    /// 主动释放空闲中的 ONNX 会话以回收内存（下次 `predict_page` 自动懒重建）。
    pub fn release_sessions(&self) {
        let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        *guard = None;
    }

    /// 确保 `det` 与 `rec` 会话已懒加载就绪，并执行单页两阶段 OCR。
    fn run_pipeline(&self, rgb: &RgbImage) -> Result<String, OcrError> {
        let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            *guard = Some(load_sessions(&self.model_dir, self.config.intra_threads)?);
        }
        let loaded = guard.as_mut().expect("sessions initialized");
        let boxes = detect_text_boxes(&mut loaded.det, rgb, self.config)?;
        if boxes.is_empty() {
            return Ok(String::new());
        }
        let mut recognized = Vec::with_capacity(boxes.len());
        for tb in boxes {
            let (text, score) = recognize_box(&mut loaded.rec, rgb, tb, &loaded.dict, self.config)?;
            if !text.trim().is_empty() && score >= self.config.rec_score_thresh {
                recognized.push((tb, text));
            }
        }
        Ok(join_boxes_into_lines(&recognized))
    }
}

impl OcrEngine for PaddleOrtOcrEngine {
    fn predict_page(&self, bitmap: &PageBitmap) -> Result<String, OcrError> {
        let rgb = bitmap_to_rgb(bitmap)?;
        self.run_pipeline(&rgb)
    }
}

/// 加载运行时、模型和字典。
fn load_sessions(model_dir: &Path, intra_threads: usize) -> Result<LoadedSessions, OcrError> {
    let status = check_model_status(model_dir);
    if !status.ready {
        return Err(OcrError::ModelsNotReady(status.missing));
    }
    let det_bundle = extract_model_tar(&model_dir.join("det.tar"))?;
    let rec_bundle = extract_model_tar(&model_dir.join("rec.tar"))?;
    let dict = parse_character_dict(&rec_bundle.inference_yml)?;
    crate::runtime::initialize(model_dir)?;
    let det = build_ort_session(&det_bundle.onnx_bytes, intra_threads)?;
    let rec = build_ort_session(&rec_bundle.onnx_bytes, intra_threads)?;
    Ok(LoadedSessions { det, rec, dict })
}

/// 从内存 ONNX 字节构建 CPU 推理会话。
fn build_ort_session(onnx_bytes: &[u8], intra_threads: usize) -> Result<Session, OcrError> {
    Session::builder()
        .map_err(|e| OcrError::Engine(format!("创建 ORT SessionBuilder 失败：{e}")))?
        .with_optimization_level(GraphOptimizationLevel::Level3)
        .map_err(|e| OcrError::Engine(format!("设置 ORT 优化等级失败：{e}")))?
        .with_intra_threads(intra_threads.max(1))
        .map_err(|e| OcrError::Engine(format!("设置 ORT 线程数失败：{e}")))?
        .commit_from_memory(onnx_bytes)
        .map_err(|e| OcrError::Engine(format!("加载 ONNX 模型失败：{e}")))
}

/// 阶段一：执行 DBNet `det` 推理并提取按阅读顺序排好序的文本框。
fn detect_text_boxes(
    det_session: &mut Session,
    rgb: &RgbImage,
    cfg: PaddleOcrConfig,
) -> Result<Vec<TextBox>, OcrError> {
    let (orig_w, orig_h) = rgb.dimensions();
    let input = prepare_det_input(rgb, cfg.det_max_side);
    let tensor_ref = TensorRef::from_array_view(&input.tensor)
        .map_err(|e| OcrError::Engine(format!("构造 det 输入张量失败：{e}")))?;
    let outputs = det_session
        .run(ort::inputs![tensor_ref])
        .map_err(|e| OcrError::Engine(format!("det 推理失败：{e}")))?;
    let (shape, data) = outputs[0]
        .try_extract_tensor::<f32>()
        .map_err(|e| OcrError::Engine(format!("提取 det 概率图失败：{e}")))?;
    let (out_h, out_w) = extract_hw_from_shape(shape, input.det_h as usize, input.det_w as usize);
    Ok(extract_text_boxes(data, out_w, out_h, orig_w, orig_h, cfg.det_post))
}

/// 阶段二：裁剪单个文本框执行 PP-OCRv5 `rec` 推理与 CTC Greedy Decode。
fn recognize_box(
    rec_session: &mut Session,
    rgb: &RgbImage,
    tb: TextBox,
    dict: &[String],
    cfg: PaddleOcrConfig,
) -> Result<(String, f32), OcrError> {
    let input = prepare_rec_input(rgb, tb, cfg.rec_height, cfg.rec_max_width);
    let tensor_ref = TensorRef::from_array_view(&input)
        .map_err(|e| OcrError::Engine(format!("构造 rec 输入张量失败：{e}")))?;
    let outputs = rec_session
        .run(ort::inputs![tensor_ref])
        .map_err(|e| OcrError::Engine(format!("rec 推理失败：{e}")))?;
    let (shape, data) = outputs[0]
        .try_extract_tensor::<f32>()
        .map_err(|e| OcrError::Engine(format!("提取 rec 输出张量失败：{e}")))?;
    let dims: Vec<usize> = shape.iter().map(|&d| d.max(0) as usize).collect();
    if dims.len() < 3 {
        return Err(OcrError::Engine(format!("rec 输出维度异常：{dims:?}")));
    }
    let timesteps = dims[dims.len() - 2];
    let vocab_size = dims[dims.len() - 1];
    Ok(ctc_greedy_decode(data, timesteps, vocab_size, dict))
}

/// 从 `[N, C, H, W]` 形状中读取输出高宽（异常时回退输入尺寸）。
fn extract_hw_from_shape(shape: &[i64], fallback_h: usize, fallback_w: usize) -> (usize, usize) {
    if shape.len() >= 2 {
        let h = shape[shape.len() - 2].max(0) as usize;
        let w = shape[shape.len() - 1].max(0) as usize;
        if h > 0 && w > 0 {
            return (h, w);
        }
    }
    (fallback_h, fallback_w)
}

//! PaddleOCR 模型资产检查与幂等补齐（对齐 `<configDir>/ocr/paddle/{det,rec}.tar`）。

use crate::OcrError;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// 单个 OCR 模型资产规格。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OcrModelSpec {
    /// 本地文件名。
    pub file_name: &'static str,
    /// 官方默认下载地址。
    pub url: &'static str,
}

/// PP-OCRv5 mobile 默认模型清单（对齐 `electron/ipc/ocr.js`）。
pub const OCR_MODEL_SPECS: [OcrModelSpec; 2] = [
    OcrModelSpec {
        file_name: "det.tar",
        url: "https://paddle-model-ecology.bj.bcebos.com/paddlex/official_inference_model/paddle3.0.0/PP-OCRv5_mobile_det_onnx_infer.tar",
    },
    OcrModelSpec {
        file_name: "rec.tar",
        url: "https://paddle-model-ecology.bj.bcebos.com/paddlex/official_inference_model/paddle3.0.0/PP-OCRv5_mobile_rec_onnx_infer.tar",
    },
];

/// 模型就绪状态（对齐 `ocr:status` 返回结构）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrDataStatus {
    /// 所有必需模型是否就绪。
    pub ready: bool,
    /// 模型所在目录路径。
    pub dir: PathBuf,
    /// 缺失的模型文件名列表。
    pub missing: Vec<String>,
}

/// 单个模型下载完成后的进度通知（对齐 `ocr:data-progress`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelDownloadProgress {
    /// 已就绪的模型文件名。
    pub name: String,
    /// 已写入字节数。
    pub bytes: usize,
}

/// 可注入的模型下载器 trait，隔离网络层并支持离线测试。
pub trait ModelDownloader {
    /// 下载指定规格的模型字节流。
    fn download(&self, spec: &OcrModelSpec) -> Result<Vec<u8>, OcrError>;
}

/// 检查模型目录内所需文件是否齐全。
pub fn check_model_status(model_dir: &Path) -> OcrDataStatus {
    let mut missing = Vec::new();
    for spec in OCR_MODEL_SPECS {
        if !model_dir.join(spec.file_name).is_file() {
            missing.push(spec.file_name.to_owned());
        }
    }
    OcrDataStatus {
        ready: missing.is_empty(),
        dir: model_dir.to_path_buf(),
        missing,
    }
}

/// 幂等补齐缺失的模型文件（已存在的文件直接跳过，采用临时文件原子落盘）。
pub fn ensure_model_files<D, F>(
    model_dir: &Path,
    downloader: &D,
    mut on_progress: F,
) -> Result<OcrDataStatus, OcrError>
where
    D: ModelDownloader,
    F: FnMut(ModelDownloadProgress),
{
    fs::create_dir_all(model_dir).map_err(|e| OcrError::Io(e.to_string()))?;
    for spec in OCR_MODEL_SPECS {
        let target = model_dir.join(spec.file_name);
        if target.is_file() {
            continue;
        }
        let bytes = downloader.download(&spec)?;
        let temp = model_dir.join(format!("{}.part", spec.file_name));
        fs::write(&temp, &bytes).map_err(|e| OcrError::Io(e.to_string()))?;
        fs::rename(&temp, &target).map_err(|e| OcrError::Io(e.to_string()))?;
        on_progress(ModelDownloadProgress {
            name: spec.file_name.to_owned(),
            bytes: bytes.len(),
        });
    }
    Ok(check_model_status(model_dir))
}

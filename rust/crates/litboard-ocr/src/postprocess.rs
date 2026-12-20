//! PaddleOCR PP-OCRv5 后处理：DBNet 连通域文本框提取、unclip 外扩、阅读顺序排序与 CTC Greedy Decode。

use crate::preprocess::TextBox;
use std::collections::VecDeque;

/// DBNet 检测后处理参数。
#[derive(Debug, Clone, Copy)]
pub struct DetPostConfig {
    /// 概率图二值化阈值（默认 `0.3`）。
    pub thresh: f32,
    /// 候选框平均置信度阈值（默认 `0.5`）。
    pub box_thresh: f32,
    /// DBNet unclip 外扩系数（默认 `1.6`）。
    pub unclip_ratio: f32,
}

impl Default for DetPostConfig {
    fn default() -> Self {
        Self { thresh: 0.3, box_thresh: 0.5, unclip_ratio: 1.6 }
    }
}

/// 单个连通域统计信息（位于概率图坐标系）。
struct ComponentStats {
    min_x: usize,
    min_y: usize,
    max_x: usize,
    max_y: usize,
    area: usize,
    score_sum: f32,
}

/// 对 DBNet 概率图执行二值化、4 连通域外接框提取、unclip 轻微外扩与阅读顺序排序。
pub fn extract_text_boxes(
    prob_map: &[f32],
    det_w: usize,
    det_h: usize,
    orig_w: u32,
    orig_h: u32,
    cfg: DetPostConfig,
) -> Vec<TextBox> {
    if det_w == 0 || det_h == 0 || prob_map.len() < det_w * det_h {
        return Vec::new();
    }
    let mut visited = vec![false; det_w * det_h];
    let mut boxes = Vec::new();
    for y in 0..det_h {
        for x in 0..det_w {
            let idx = y * det_w + x;
            if visited[idx] || prob_map[idx] < cfg.thresh {
                continue;
            }
            let comp = bfs_component(prob_map, &mut visited, det_w, det_h, x, y, cfg.thresh);
            if let Some(tb) = component_to_box(&comp, det_w, det_h, orig_w, orig_h, cfg) {
                boxes.push(tb);
            }
        }
    }
    sort_boxes_reading_order(&mut boxes);
    boxes
}

/// 迭代式 4 邻域 BFS 提取单个高概率文本连通域。
fn bfs_component(
    prob_map: &[f32],
    visited: &mut [bool],
    w: usize,
    h: usize,
    sx: usize,
    sy: usize,
    thresh: f32,
) -> ComponentStats {
    let mut queue = VecDeque::new();
    queue.push_back((sx, sy));
    visited[sy * w + sx] = true;
    let mut stats = ComponentStats {
        min_x: sx, min_y: sy, max_x: sx, max_y: sy, area: 0, score_sum: 0.0,
    };
    while let Some((cx, cy)) = queue.pop_front() {
        let p = prob_map[cy * w + cx];
        stats.area += 1;
        stats.score_sum += p;
        stats.min_x = stats.min_x.min(cx);
        stats.min_y = stats.min_y.min(cy);
        stats.max_x = stats.max_x.max(cx);
        stats.max_y = stats.max_y.max(cy);
        for (nx, ny) in neighbors_4(cx, cy, w, h) {
            let nidx = ny * w + nx;
            if !visited[nidx] && prob_map[nidx] >= thresh {
                visited[nidx] = true;
                queue.push_back((nx, ny));
            }
        }
    }
    stats
}

/// 返回合法的 4 邻域坐标列表。
fn neighbors_4(x: usize, y: usize, w: usize, h: usize) -> impl Iterator<Item = (usize, usize)> {
    let left = (x > 0).then(|| (x - 1, y));
    let right = (x + 1 < w).then(|| (x + 1, y));
    let up = (y > 0).then(|| (x, y - 1));
    let down = (y + 1 < h).then(|| (x, y + 1));
    [left, right, up, down].into_iter().flatten()
}

/// 对连通域执行面积/置信度过滤、DBNet unclip 外扩并映射回原图坐标系。
fn component_to_box(
    c: &ComponentStats,
    det_w: usize,
    det_h: usize,
    orig_w: u32,
    orig_h: u32,
    cfg: DetPostConfig,
) -> Option<TextBox> {
    let bw = (c.max_x - c.min_x + 1) as f32;
    let bh = (c.max_y - c.min_y + 1) as f32;
    if bw < 3.0 || bh < 3.0 || c.area < 9 {
        return None;
    }
    if (c.score_sum / c.area as f32) < cfg.box_thresh {
        return None;
    }
    let perim = 2.0 * (bw + bh);
    let dist = ((bw * bh) * cfg.unclip_ratio / perim).max(2.0);
    let pad_x = dist * 1.15;
    let pad_y = dist * 0.95;
    let sx = orig_w as f32 / det_w as f32;
    let sy = orig_h as f32 / det_h as f32;
    let x0 = ((c.min_x as f32 - pad_x).max(0.0) * sx).floor() as u32;
    let y0 = ((c.min_y as f32 - pad_y).max(0.0) * sy).floor() as u32;
    let x1 = (((c.max_x as f32 + 1.0 + pad_x) * sx).ceil() as u32).min(orig_w);
    let y1 = (((c.max_y as f32 + 1.0 + pad_y) * sy).ceil() as u32).min(orig_h);
    (x1 > x0 + 2 && y1 > y0 + 2).then_some(TextBox { x0, y0, x1, y1 })
}

/// 按人类阅读顺序（先分行从上到下，同行从左到右）排序文本框。
pub fn sort_boxes_reading_order(boxes: &mut [TextBox]) {
    boxes.sort_by_key(|b| (b.y0, b.x0));
    let n = boxes.len();
    for i in 0..n {
        for j in (i + 1)..n {
            let a = boxes[i];
            let b = boxes[j];
            let cy_diff = ((a.y0 + a.y1) as i64 - (b.y0 + b.y1) as i64).abs() / 2;
            let line_tol = (a.height().min(b.height()) as i64).max(8) / 2;
            if cy_diff <= line_tol && b.x0 < a.x0 {
                boxes.swap(i, j);
            }
        }
    }
}

/// 将已排序的文本框及对应文本按同行/换行关系拼接为可读多行文本。
pub fn join_boxes_into_lines(items: &[(TextBox, String)]) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut prev_box: Option<TextBox> = None;
    for (tb, text) in items {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        let same_line = prev_box.is_some_and(|p| {
            let cy_diff = ((p.y0 + p.y1) as i64 - (tb.y0 + tb.y1) as i64).abs() / 2;
            let tol = (p.height().min(tb.height()) as i64).max(8) / 2;
            cy_diff <= tol && tb.x0 >= p.x0
        });
        if same_line && let Some(last) = lines.last_mut() {
            last.push(' ');
            last.push_str(trimmed);
        } else {
            lines.push(trimmed.to_owned());
        }
        prev_box = Some(*tb);
    }
    lines.join("\n")
}

/// 执行 CTC Greedy Decode（跳 blank=0、去连续重复）并按字典还原中英文文本与平均置信度。
pub fn ctc_greedy_decode(
    logits: &[f32],
    timesteps: usize,
    vocab_size: usize,
    dict: &[String],
) -> (String, f32) {
    if timesteps == 0 || vocab_size == 0 || logits.len() < timesteps * vocab_size {
        return (String::new(), 0.0);
    }
    let mut text = String::new();
    let mut prev_idx = 0usize;
    let mut score_sum = 0.0_f32;
    let mut count = 0usize;
    for t in 0..timesteps {
        let slice = &logits[t * vocab_size..(t + 1) * vocab_size];
        let (best_idx, best_val) = argmax_slice(slice);
        if best_idx != 0
            && best_idx != prev_idx
            && let Some(ch) = lookup_ctc_token(best_idx, dict)
        {
            text.push_str(ch);
            score_sum += best_val;
            count += 1;
        }
        prev_idx = best_idx;
    }
    let avg = if count == 0 { 0.0 } else { score_sum / count as f32 };
    (text, avg)
}

/// 查 CTC 索引对应字符（0=blank，1..=N 对应 `dict`，N+1 对应空格）。
fn lookup_ctc_token(idx: usize, dict: &[String]) -> Option<&str> {
    if idx == 0 {
        return None;
    }
    if idx <= dict.len() {
        return Some(dict[idx - 1].as_str());
    }
    if idx == dict.len() + 1 {
        return Some(" ");
    }
    None
}

/// 查找浮点切片中的最大值索引与取值。
fn argmax_slice(slice: &[f32]) -> (usize, f32) {
    let mut best_idx = 0usize;
    let mut best_val = f32::NEG_INFINITY;
    for (i, &v) in slice.iter().enumerate() {
        if v > best_val {
            best_val = v;
            best_idx = i;
        }
    }
    (best_idx, best_val)
}

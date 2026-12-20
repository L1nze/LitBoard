//! PDF 视口坐标变换与页位图 LRU 缓存（对齐 8 页 / 64MB 淘汰策略）。

use litboard_pdf_sys::RawPageInfo;
use litboard_reader_core::PageBitmap;
use std::collections::{HashMap, VecDeque};

/// 默认位图 LRU 最大缓存页数。
pub const DEFAULT_LRU_MAX_ENTRIES: usize = 8;
/// 默认位图 LRU 最大内存占用（64 MiB）。
pub const DEFAULT_LRU_MAX_BYTES: usize = 64 * 1024 * 1024;

/// PDF 页面逻辑视口与坐标变换器。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PdfViewport {
    /// 逻辑宽度（px）。
    pub width: f64,
    /// 逻辑高度（px）。
    pub height: f64,
    /// 缩放倍率。
    pub scale: f64,
    /// 顺时针旋转角度（0/90/180/270）。
    pub rotation: u16,
    bounds: [f64; 4],
}

impl PdfViewport {
    /// 从原始页边界与缩放旋转构造视口。
    pub fn from_raw(info: &RawPageInfo, scale: f64, rotation: u16) -> Self {
        let zoom = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        let turn = ((rotation + info.rotate) / 90 * 90) % 360;
        let base_w = (info.bounds[2] - info.bounds[0]).max(1.0);
        let base_h = (info.bounds[3] - info.bounds[1]).max(1.0);
        let (width, height) = if turn == 90 || turn == 270 {
            (base_h * zoom, base_w * zoom)
        } else {
            (base_w * zoom, base_h * zoom)
        };
        Self {
            width,
            height,
            scale: zoom,
            rotation: turn,
            bounds: info.bounds,
        }
    }

    /// 将 PDF 坐标（左下角原点）转换为视口坐标（左上角原点）。
    pub fn pdf_to_viewport(&self, x: f64, y: f64) -> [f64; 2] {
        let base_w = (self.bounds[2] - self.bounds[0]).max(1.0);
        let base_h = (self.bounds[3] - self.bounds[1]).max(1.0);
        let mx = x - self.bounds[0];
        let my = base_h - (y - self.bounds[1]);
        let (rx, ry) = match self.rotation {
            90 => (base_h - my, mx),
            180 => (base_w - mx, base_h - my),
            270 => (my, base_w - mx),
            _ => (mx, my),
        };
        [rx * self.scale, ry * self.scale]
    }

    /// 将视口坐标反向转换回 PDF 坐标。
    pub fn viewport_to_pdf(&self, vx: f64, vy: f64) -> [f64; 2] {
        let base_w = (self.bounds[2] - self.bounds[0]).max(1.0);
        let base_h = (self.bounds[3] - self.bounds[1]).max(1.0);
        let rx = vx / self.scale;
        let ry = vy / self.scale;
        let (mx, my) = match self.rotation {
            90 => (ry, base_h - rx),
            180 => (base_w - rx, base_h - ry),
            270 => (base_w - ry, rx),
            _ => (rx, ry),
        };
        [mx + self.bounds[0], self.bounds[1] + (base_h - my)]
    }

    /// 将 PDF 矩形 `[x0, y0, x1, y1]` 转换为视口矩形。
    pub fn pdf_rect_to_viewport(&self, rect: [f64; 4]) -> [f64; 4] {
        let corners = [
            self.pdf_to_viewport(rect[0], rect[1]),
            self.pdf_to_viewport(rect[0], rect[3]),
            self.pdf_to_viewport(rect[2], rect[1]),
            self.pdf_to_viewport(rect[2], rect[3]),
        ];
        let min_x = corners.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
        let max_x = corners.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max);
        let min_y = corners.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
        let max_y = corners.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max);
        [min_x, min_y, max_x, max_y]
    }
}

/// 位图 LRU 缓存键（由页索引、位图物理尺寸与旋转角度唯一确定）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BitmapCacheKey {
    /// 0 基页索引。
    pub page_index: usize,
    /// 位图物理像素宽度。
    pub width: u32,
    /// 位图物理像素高度。
    pub height: u32,
    /// 顺时针旋转角度。
    pub rotation: u16,
}

impl BitmapCacheKey {
    /// 构造缓存键。
    pub fn new(page_index: usize, width: u32, height: u32, rotation: u16) -> Self {
        Self {
            page_index,
            width,
            height,
            rotation,
        }
    }
}

/// 按条目数与总字节数受限的页位图 LRU 缓存。
pub struct BitmapLru {
    max_entries: usize,
    max_bytes: usize,
    total_bytes: usize,
    order: VecDeque<BitmapCacheKey>,
    entries: HashMap<BitmapCacheKey, PageBitmap>,
}

impl Default for BitmapLru {
    fn default() -> Self {
        Self::new(DEFAULT_LRU_MAX_ENTRIES, DEFAULT_LRU_MAX_BYTES)
    }
}

impl BitmapLru {
    /// 创建指定上限的位图 LRU 缓存。
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            max_entries: max_entries.max(1),
            max_bytes: max_bytes.max(4),
            total_bytes: 0,
            order: VecDeque::new(),
            entries: HashMap::new(),
        }
    }

    /// 命中时刷新热度并返回位图副本。
    pub fn get(&mut self, key: &BitmapCacheKey) -> Option<PageBitmap> {
        let bmp = self.entries.get(key)?.clone();
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            self.order.remove(pos);
            self.order.push_back(*key);
        }
        Some(bmp)
    }

    /// 写入缓存并在超限时淘汰最旧条目；单页超总上限则返回 false。
    pub fn put(&mut self, key: BitmapCacheKey, bitmap: PageBitmap) -> bool {
        let size = bitmap.rgba.len();
        if size == 0 || size > self.max_bytes {
            return false;
        }
        if let Some(old) = self.entries.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(old.rgba.len());
            if let Some(pos) = self.order.iter().position(|k| k == &key) {
                self.order.remove(pos);
            }
        }
        self.entries.insert(key, bitmap);
        self.order.push_back(key);
        self.total_bytes += size;
        self.evict();
        true
    }

    /// 清空全部缓存条目。
    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.total_bytes = 0;
    }

    /// 返回当前条目数。
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// 判断缓存是否为空。
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 按最旧优先淘汰超限条目。
    fn evict(&mut self) {
        while !self.order.is_empty()
            && (self.total_bytes > self.max_bytes || self.order.len() > self.max_entries)
        {
            if let Some(oldest) = self.order.pop_front()
                && let Some(removed) = self.entries.remove(&oldest)
            {
                self.total_bytes = self.total_bytes.saturating_sub(removed.rgba.len());
            }
        }
    }
}

//! 根据两侧文字的垂直重叠检测栏缝，按跨栏标题分段，保留原始文本项索引。
#![forbid(unsafe_code)]

use litboard_reader_core::TextGeometry;

/// 为每个跨栏标题之间的内容按栏排序。
pub(super) fn indices(geom: &TextGeometry) -> Vec<usize> {
    let mut order: Vec<_> = (0..geom.items.len()).collect();
    let Some(split) = gutter(geom) else { return order };
    order.sort_by(|&a, &b| {
        let (a, b) = (geom.items[a].bbox, geom.items[b].bbox);
        a[1].total_cmp(&b[1]).then_with(|| a[0].total_cmp(&b[0]))
    });
    let full_width = |&idx: &usize| {
        let r = geom.items[idx].bbox;
        r[0] < split && r[2] > split
    };
    for band in order.split_mut(full_width) {
        band.sort_by_key(|&idx| geom.items[idx].bbox[0] >= split);
    }
    order
}

/// 选择页面中部穿过文字最少的栏缝。
fn gutter(geom: &TextGeometry) -> Option<f64> {
    let width = geom.bounds[2] - geom.bounds[0];
    if geom.items.len() < 4 || width <= 0.0 { return None; }
    let candidates = (35_i32..=65).filter_map(|pct| {
        let split = width * f64::from(pct) / 100.;
        let mut ranges = [(f64::INFINITY, f64::NEG_INFINITY, 0_usize); 2];
        for line in &geom.items {
            let [x, y, right, bottom] = line.bbox;
            if line.quads.is_empty() || (x < split && right > split) { continue; }
            let range = &mut ranges[usize::from(x >= split)];
            range.0 = range.0.min(y);
            range.1 = range.1.max(bottom);
            range.2 += 1;
        }
        let [left, right] = ranges;
        let overlap = left.1.min(right.1) - left.0.max(right.0);
        if left.2.min(right.2) < 2 || overlap <= 0.0 { return None; }
        let mut count = [0_usize; 2];
        for line in &geom.items {
            let [x, y, end, bottom] = line.bbox;
            if y >= left.1.min(right.1) || bottom <= left.0.max(right.0) || line.quads.is_empty() { continue; }
            if end <= split { count[0] += 1; }
            if x >= split { count[1] += 1; }
        }
        Some(((count[0].min(count[1]), -(50 - pct).abs()), split))
    });
    candidates.max_by_key(|&(score, _)| score).map(|(_, split)| split)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::select_between_points;
    use litboard_reader_core::TextItem;

    /// 添加逐字等宽的合成视觉行。
    fn line(geom: &mut TextGeometry, x: f32, y: f32, text: &str) {
        let mut quads = Vec::new();
        let mut right = x;
        for _ in text.chars() {
            let left = right;
            right += 12.;
            quads.extend([left, y, right, y, right, y + 12., left, y + 12.]);
        }
        let bounds = [x, y, right, y + 12.].map(f64::from);
        geom.push_item(TextItem::new(text, quads, vec![], bounds, true, "").unwrap()).unwrap();
    }

    /// 验证左右栏同高时双向拖选与跨栏标题。
    #[test]
    fn right_column_with_axis_labels() {
        let mut geom = TextGeometry::new(0, [0., 0., 600., 840.]);
        line(&mut geom, 235., 15., "这是跨栏标题和副标题");
        for (i, (axis, body)) in [("0.10", "第一行"), ("0.08", "第二行"), ("0.06", "第三行")].into_iter().enumerate() {
            let y = 90. + i as f32 * 20.;
            line(&mut geom, 68., y, axis);
            line(&mut geom, 335., y, body);
        }
        line(&mut geom, 254., 180., "底部跨栏脚注");
        let (a, b) = ([352., 94.], [354., 134.]);
        let sel = select_between_points(&geom, a, b);
        assert_eq!(sel, select_between_points(&geom, b, a));
        assert_eq!(sel.text, "一行\n第二行\n第三");
        assert_eq!(sel.pdf_rects.len(), 3);
        assert!(sel.pdf_rects.iter().all(|r| r[0] >= 335. && r[2] <= 371.));
        assert_eq!(sel.pdf_rects[0][0], 347.);
        assert_eq!(sel.pdf_rects[2][2], 359.);
        assert_eq!(indices(&geom), [0, 1, 3, 5, 2, 4, 6, 7]);
    }
}

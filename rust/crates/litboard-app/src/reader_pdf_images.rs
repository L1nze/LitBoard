//! 校验受管截图并按页缓存，限制压缩及解码大小。

use cpui::Bitmap;
use litboard_ui::reader_types::ReaderImageSource;
use std::io::Read;
use std::path::{Component, Path, PathBuf, Prefix};

const MAX_BYTES: u64 = 12 * 1024 * 1024;
const MAX_PIXELS: usize = 4_000_000;

/// 仅在本地配置目录下解析截图。
fn managed_path(root: &Path, path: &str) -> Option<PathBuf> {
    let local = |path: &Path| match path.components().next() {
        Some(Component::Prefix(p)) => matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)),
        _ => true,
    };
    if !root.is_absolute() || !local(root) { return None; }
    let canonical = root.canonicalize().ok()?;
    if !local(&canonical) { return None; }
    let path = Path::new(path);
    let relative = if path.is_absolute() {
        path.strip_prefix(root).or_else(|_| path.strip_prefix(&canonical)).ok()?
    } else { path };
    let mut parts = relative.components();
    if parts.next()? != Component::Normal("annotation-images".as_ref()) { return None; }
    let mut target = canonical.join("annotation-images");
    if redirected(&target) { return None; }
    for part in parts {
        let Component::Normal(name) = part else { return None };
        if name.to_string_lossy().contains(':') { return None; }
        target.push(name);
        if redirected(&target) { return None; }
    }
    (target.canonicalize().ok()? == target).then_some(target)
}

/// 拒绝符号链接和重解析点。
fn redirected(path: &Path) -> bool {
    let Ok(meta) = path.symlink_metadata() else { return true };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    { meta.file_type().is_symlink() }
}

/// 核对登记大小以及云端或内容寻址哈希。
fn bytes(root: &Path, source: &ReaderImageSource) -> Option<Vec<u8>> {
    let path = managed_path(root, &source.path)?;
    let file = std::fs::File::open(&path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES || source.size.is_some_and(|n| n as u64 != meta.len()) { return None; }
    let mut data = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut data).ok()?;
    if data.len() as u64 != meta.len() { return None; }
    let stem = path.file_stem()?.to_str()?.split('-').next()?;
    let digest = litboard_reader_pdf::sha256_hex(&data);
    if stem.len() == 64 && !stem.eq_ignore_ascii_case(&digest) { return None; }
    if source.hash.as_ref().is_some_and(|h| !h.is_empty() && !h.eq_ignore_ascii_case(&digest)) { return None; }
    Some(data)
}

/// 在解码前限制 PNG 图像尺寸。
fn decode(data: &[u8], limit: usize) -> Option<Bitmap> {
    if !data.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") { return None; }
    let w = u32::from_be_bytes(data.get(16..20)?.try_into().ok()?);
    let h = u32::from_be_bytes(data.get(20..24)?.try_into().ok()?);
    if w == 0 || h == 0 || w > 8192 || h > 8192 || (w as usize) * (h as usize) > limit { return None; }
    Bitmap::from_png(data).ok()
}

/// 按当前方向预旋转截图并限制单页开销。
pub(super) fn load(root: &Path, sources: &[ReaderImageSource], rotation: u16) -> Vec<(ReaderImageSource, Bitmap)> {
    let mut remaining = MAX_PIXELS;
    let mut images = Vec::new();
    for source in sources.iter().take(32) {
        let Some(image) = bytes(root, source).and_then(|b| decode(&b, remaining)) else { continue };
        let (w, h) = image.size();
        remaining -= w as usize * h as usize;
        let image = if rotation == 0 { image } else {
            let (w, h, pixels) = crate::reader_services::rotate_rgba(image.rgba(), w, h, rotation);
            let Some(image) = Bitmap::from_rgba(w, h, pixels) else { continue };
            image
        };
        images.push((source.clone(), image));
    }
    images
}

/// 仅加载当前登记的真实截图。
#[test]
fn pdfsurface_rejects_unmanaged_or_replaced_images() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("annotation-images");
    std::fs::create_dir(&dir).unwrap();
    let pixels = litboard_reader_core::PageBitmap::new(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255], 1., 0).unwrap();
    let png = litboard_reader_pdf::encode_rgba_to_png(&pixels).unwrap();
    let path = dir.join("sample.png");
    std::fs::write(&path, &png).unwrap();
    let mut source = ReaderImageSource { annotation_id: "a".into(), path: path.to_string_lossy().into(),
        hash: Some(litboard_reader_pdf::sha256_hex(&png)), size: Some(png.len() as i64) };
    let images = load(root.path(), std::slice::from_ref(&source), 90);
    assert_eq!(images[0].1.size(), (1, 2));
    assert_eq!(images[0].1.rgba(), &[255, 0, 0, 255, 0, 0, 255, 255]);
    source.hash = Some("bad".into());
    assert!(bytes(root.path(), &source).is_none());
    source.path = "annotation-images/../sample.png".into();
    assert!(managed_path(root.path(), &source.path).is_none());
    assert!(decode(&png, 1).is_none());
}

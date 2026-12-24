//! 合成带链接、旋转和非零裁剪原点的双页 PDF。

use litboard_pdf_sys::{AutoPdfBackend, BuiltinPdfBackend, LinkTarget, PdfBackend};

/// 建立数种动作和真实交叉引用表。
pub fn document() -> Vec<u8> {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [10 20 410 620] /Rotate 90 /Annots [5 0 R 6 0 R 7 0 R 8 0 R 9 0 R 10 0 R 11 0 R] >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 600] >>",
        "<< /Type /Annot /Subtype /Link /Rect [20 30 80 50] /Dest [4 0 R /XYZ 50 150 null] >>",
        "<< /Type /Annot /Subtype /Link /Rect [20 60 80 90] /A << /S /URI /URI (https://example.invalid/article) >> >>",
        "<< /Type /Annot /Subtype /Link /Rect [20 100 80 130] /A << /S /URI /URI (file:///private.pdf) >> >>",
        "<< /Type /Annot /Subtype /Link /Rect [20 140 80 170] /A << /S /JavaScript /JS (alert) >> >>",
        "<< /Type /Annot /Subtype /Link /Rect [20 180 80 210] /A << /S /Launch /F (app.exe) >> >>",
        "<< /Type /Annot /Subtype /Link /Rect [20 220 80 250] /A << /S /GoToR /F (other.pdf) /D [0 /Fit] >> >>",
        "<< /Type /Annot /Subtype /Link /Rect [20 260 80 290] /A << /S /GoTo /D [3 0 R /FitH 320] >> >>",
    ];
    let mut bytes = String::from("%PDF-1.6\n");
    let mut xref = String::from("xref\n0 12\n0000000000 65535 f \n");
    for (i, obj) in objects.iter().enumerate() {
        xref.push_str(&format!("{:010} 00000 n \n", bytes.len()));
        bytes.push_str(&format!("{} 0 obj\n{obj}\nendobj\n", i + 1));
    }
    let start = bytes.len();
    bytes.push_str(&format!("{xref}trailer\n<< /Size 12 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n"));
    bytes.into_bytes()
}

/// 核对链接位置、页码和安全边界。
#[test]
fn pdfsurface_links() {
    let data = document();
    for backend in [&BuiltinPdfBackend::new() as &dyn PdfBackend, &AutoPdfBackend::new()] {
        let id = backend.open_document(&data).unwrap();
        let page = backend.page_links(id, 0).unwrap();
        assert_eq!(page.rotation, 90);
        assert_eq!(page.bounds, [10., 20., 410., 620.]);
        assert_eq!(page.links.len(), 3);
        assert_eq!(page.links[0].rect, [20., 30., 80., 50.]);
        assert_eq!(page.links[0].target, LinkTarget::Page(1, [Some(50.), Some(150.)]));
        assert_eq!(page.links[1].target, LinkTarget::Web("https://example.invalid/article".into()));
        assert_eq!(page.links[2].target, LinkTarget::Page(0, [None, Some(320.)]));
        assert!(backend.page_links(id, 1).unwrap().links.is_empty());
        assert!(backend.page_links(id, 2).is_err());
        backend.close_document(id).unwrap();
    }
}

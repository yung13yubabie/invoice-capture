use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use image::{Rgb, RgbImage};
use invoice_capture::pdf::{
    ExportDestination, InvoiceImagePage, PdfError, PositionedText, export_pdf,
};
use lopdf::{Document, content::Content};

fn font() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts/NotoSansTC-Regular.ttf")
}

fn image(path: &Path) {
    RgbImage::from_fn(120, 80, |x, _| {
        if x < 60 {
            Rgb([38, 167, 159])
        } else {
            Rgb([241, 86, 39])
        }
    })
    .save(path)
    .unwrap();
}

fn invoice(path: &Path) -> InvoiceImagePage {
    InvoiceImagePage {
        image_path: path.to_owned(),
        invoice_number: Some("AB00001234".into()),
        issued_date: Some("115年12月2日".into()),
        item: Some("精密零件".into()),
        total: Some("1,280".into()),
        reviewed: true,
        search_text: vec![
            PositionedText {
                text: "AB00001234".into(),
                source_box: [0.1, 0.2, 0.6, 0.3],
            },
            PositionedText {
                text: "精密零件".into(),
                source_box: [0.1, 0.4, 0.5, 0.5],
            },
            PositionedText {
                text: "1,280".into(),
                source_box: [0.4, 0.7, 0.8, 0.8],
            },
        ],
    }
}

#[test]
fn saves_colored_images_and_searchable_chinese_to_one_pdf() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("中文來源.png");
    let destination = dir.path().join("發票總覽.pdf");
    image(&source);
    let first = invoice(&source);
    let second = InvoiceImagePage {
        invoice_number: Some("CD00001235".into()),
        total: None,
        reviewed: false,
        search_text: Vec::new(),
        ..invoice(&source)
    };
    export_pdf(
        &destination,
        &font(),
        &[first, second],
        &AtomicBool::new(false),
    )
    .unwrap();

    let document = Document::load(&destination).unwrap();
    let pages = document.get_pages();
    assert_eq!(pages.len(), 3);
    let contents = document.get_page_content(pages[&2]).unwrap();
    let operations = Content::decode(&contents).unwrap().operations;
    assert!(operations.iter().any(|operator| operator.operator == "Do"));
    assert!(operations.iter().any(|operator| {
        operator.operator == "Tr" && operator.operands[0].as_i64().unwrap() == 3
    }));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);

    if let Ok(poppler) = Command::new("pdftotext")
        .arg("-layout")
        .arg(&destination)
        .arg("-")
        .output()
    {
        assert!(poppler.status.success());
        let text = String::from_utf8(poppler.stdout).unwrap();
        let mut pdf_pages = text.split('\x0c');
        let overview = pdf_pages.next().unwrap();
        assert!(overview.contains("發票欄位一覽"), "{overview}");
        assert!(overview.contains("AB00001234"), "{overview}");
        assert!(overview.contains("CD00001235"), "{overview}");
        assert!(overview.contains("待確認"), "{overview}");
        let first_image = pdf_pages.next().unwrap();
        assert!(first_image.contains("精密零件"), "{first_image}");
        assert!(first_image.contains("AB00001234"), "{first_image}");
        assert!(first_image.contains("1,280"), "{first_image}");
    }

    if Command::new("python")
        .args(["-c", "import pypdfium2; from PIL import Image"])
        .output()
        .is_ok_and(|output| output.status.success())
    {
        let check = Command::new("python").arg("-c").arg(r#"
import pypdfium2 as pdfium
import sys
pdf = pdfium.PdfDocument(sys.argv[1])
assert len(pdf) == 3
overview = pdf[0].get_textpage().get_text_range()
assert '發票欄位一覽' in overview and 'CD00001235' in overview and '待確認' in overview, overview
page = pdf[1]
textpage = page.get_textpage()
text = textpage.get_text_range()
assert '精密零件' in text and 'AB00001234' in text and '1,280' in text, text
left, bottom, right, top = textpage.get_charbox(text.index('AB00001234'))
width = page.get_width() - 2 * 34
height = width * 2 / 3
image_bottom = (page.get_height() - height) / 2
assert abs(left - (34 + 0.1 * width)) < 8, (left, width)
assert image_bottom + 0.7 * height - 1 < bottom < top < image_bottom + 0.8 * height + 1, (bottom, top)
pixels = page.render(scale=1).to_pil()
assert pixels.getpixel((100, 100))[:3] == (38, 167, 159), pixels.getpixel((100, 100))
assert pixels.getpixel((700, 100))[:3] == (241, 86, 39), pixels.getpixel((700, 100))
"#).arg(&destination).output().unwrap();
        assert!(
            check.status.success(),
            "{}",
            String::from_utf8_lossy(&check.stderr)
        );
    }
}

#[test]
fn a_pdf_created_after_confirmation_is_preserved() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("mock-paper.png");
    let destination = dir.path().join("mock-report.pdf");
    image(&source);
    let request = ExportDestination::inspect(destination.clone()).unwrap();
    assert!(!request.exists());
    fs::write(&destination, b"another export").unwrap();
    let result = request.export(&font(), &[invoice(&source)], &AtomicBool::new(false));
    assert!(
        matches!(result, Err(PdfError::Io(error)) if error.kind() == std::io::ErrorKind::AlreadyExists)
    );
    assert_eq!(fs::read(&destination).unwrap(), b"another export");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[test]
fn a_pdf_replaced_after_confirmation_is_preserved_until_confirmed_again() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("mock-paper.png");
    let destination = dir.path().join("mock-report.pdf");
    image(&source);
    fs::write(&destination, b"previous export").unwrap();

    let request = ExportDestination::inspect(destination.clone()).unwrap();
    assert!(request.exists());
    fs::remove_file(&destination).unwrap();
    fs::write(
        &destination,
        b"another export completed while the dialog was open",
    )
    .unwrap();

    let pages = [invoice(&source)];
    let cancel = AtomicBool::new(false);
    let result = request.export(&font(), &pages, &cancel);
    assert!(matches!(result, Err(PdfError::DestinationChanged)));
    assert_eq!(
        fs::read(&destination).unwrap(),
        b"another export completed while the dialog was open"
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);

    let confirmed = ExportDestination::inspect(destination.clone()).unwrap();
    confirmed.export(&font(), &pages, &cancel).unwrap();
    assert_eq!(Document::load(&destination).unwrap().get_pages().len(), 2);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[test]
fn cancellation_and_invalid_source_keep_the_previous_pdf() {
    let dir = tempfile::tempdir().unwrap();
    let destination = dir.path().join("existing.pdf");
    fs::write(&destination, b"previous PDF").unwrap();
    let private_marker = "MOCK_PRIVATE_IMAGE_MARKER";
    let source_path = dir.path().join(format!("{private_marker}.png"));
    let page = invoice(&source_path);
    let result = export_pdf(
        &destination,
        &font(),
        std::slice::from_ref(&page),
        &AtomicBool::new(true),
    );
    assert!(matches!(result, Err(PdfError::Cancelled)));
    assert_eq!(fs::read(&destination).unwrap(), b"previous PDF");

    let error = export_pdf(&destination, &font(), &[page], &AtomicBool::new(false)).unwrap_err();
    assert!(matches!(error, PdfError::Image { .. }));
    assert!(!error.to_string().contains(private_marker));
    assert!(!format!("{error:?}").contains(private_marker));
    assert_eq!(fs::read(&destination).unwrap(), b"previous PDF");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);

    image(&source_path);
    let cancel = AtomicBool::new(false);
    thread::scope(|scope| {
        let export = scope.spawn(|| {
            let pages = vec![invoice(&source_path); 100];
            export_pdf(&destination, &font(), &pages, &cancel)
        });
        let start = Instant::now();
        while fs::read_dir(dir.path()).unwrap().count() == 2 {
            assert!(
                !export.is_finished(),
                "export finished before creating a temporary file"
            );
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "export did not start"
            );
            thread::sleep(Duration::from_millis(2));
        }
        cancel.store(true, Ordering::Relaxed);
        assert!(matches!(export.join().unwrap(), Err(PdfError::Cancelled)));
    });
    assert_eq!(fs::read(&destination).unwrap(), b"previous PDF");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);

    export_pdf(
        &destination,
        &font(),
        &[invoice(&source_path)],
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(Document::load(&destination).unwrap().get_pages().len(), 2);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[test]
fn summary_continues_across_pages_and_points_to_the_image_page() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.png");
    let destination = dir.path().join("multi-page-summary.pdf");
    image(&source);
    let page = InvoiceImagePage {
        item: Some("測試物品明細\n".repeat(55)),
        ..invoice(&source)
    };
    export_pdf(&destination, &font(), &[page], &AtomicBool::new(false)).unwrap();
    let document = Document::load(&destination).unwrap();
    assert_eq!(document.get_pages().len(), 3);
    if let Ok(poppler) = Command::new("pdftotext")
        .arg("-layout")
        .arg(&destination)
        .arg("-")
        .output()
    {
        assert!(poppler.status.success());
        let text = String::from_utf8(poppler.stdout).unwrap();
        let mut pdf_pages = text.split('\x0c');
        let first = pdf_pages.next().unwrap();
        assert!(
            first
                .lines()
                .any(|line| line.contains("AB00001234") && line.trim_end().ends_with('3')),
            "{first}"
        );
        let second = pdf_pages.next().unwrap();
        assert!(second.contains("測試物品明細"), "{second}");
    }
}

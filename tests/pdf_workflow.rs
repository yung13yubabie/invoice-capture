use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use image::{Rgb, RgbImage};
use invoice_capture::model::FieldKey;
use invoice_capture::pdf::{
    ExportDestination, InvoiceImagePage, PdfError, ReviewedField, ReviewedFieldValue, export_pdf,
};
use lopdf::{Dictionary, Document, Object, content::Content};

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

fn confirmed(key: FieldKey, text: &str, source_box: Option<[f32; 4]>) -> ReviewedField {
    ReviewedField {
        key,
        value: ReviewedFieldValue::Confirmed {
            text: text.to_owned(),
            source_box,
        },
    }
}

fn invoice(path: &Path) -> InvoiceImagePage {
    InvoiceImagePage {
        image_path: path.to_owned(),
        source_timestamp_ms: 1_234,
        reviewed: true,
        fields: vec![
            confirmed(
                FieldKey::InvoiceNumber,
                "AB00001234",
                Some([0.1, 0.2, 0.6, 0.3]),
            ),
            confirmed(FieldKey::ItemText, "測試品名", Some([0.1, 0.4, 0.5, 0.5])),
            confirmed(FieldKey::TotalAmount, "1,280", Some([0.4, 0.7, 0.8, 0.8])),
            confirmed(FieldKey::IssuedDate, "115年12月2日", None),
            ReviewedField {
                key: FieldKey::Period,
                value: ReviewedFieldValue::ConfirmedBlank,
            },
        ],
    }
}

fn xmp<'a>(document: &'a Document, owner: &Dictionary) -> &'a str {
    let reference = owner.get(b"Metadata").unwrap().as_reference().unwrap();
    let stream = document.get_object(reference).unwrap().as_stream().unwrap();
    assert_eq!(
        stream.dict.get(b"Type").unwrap().as_name().unwrap(),
        b"Metadata"
    );
    assert_eq!(
        stream.dict.get(b"Subtype").unwrap().as_name().unwrap(),
        b"XML"
    );
    std::str::from_utf8(&stream.content).unwrap()
}

fn info_text(info: &Dictionary, key: &[u8]) -> String {
    let bytes = info.get(key).unwrap().as_str().unwrap();
    assert_eq!(&bytes[..2], &[0xfe, 0xff]);
    let utf16: Vec<_> = bytes[2..]
        .chunks_exact(2)
        .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
        .collect();
    String::from_utf16(&utf16).unwrap()
}

#[test]
fn one_colored_image_per_page_with_only_boxed_fields_searchable() {
    let dir = tempfile::tempdir().unwrap();
    let private_marker = "MOCK_PRIVATE_SOURCE_MARKER";
    let source = dir.path().join(format!("{private_marker}.png"));
    let destination = dir.path().join("mock-searchable.pdf");
    image(&source);
    let second = InvoiceImagePage {
        image_path: source.clone(),
        source_timestamp_ms: 9_876,
        reviewed: false,
        fields: Vec::new(),
    };
    export_pdf(
        &destination,
        &font(),
        &[invoice(&source), second],
        &AtomicBool::new(false),
    )
    .unwrap();

    let document = Document::load(&destination).unwrap();
    let pages = document.get_pages();
    assert_eq!(pages.len(), 2);
    let catalog_metadata = xmp(&document, document.catalog().unwrap());
    assert!(catalog_metadata.contains("<ic:profile>invoice-image-pages</ic:profile>"));
    assert!(catalog_metadata.contains("<ic:pageCount>2</ic:pageCount>"));
    assert!(!catalog_metadata.contains("AB00001234"));

    let info_id = document
        .trailer
        .get(b"Info")
        .unwrap()
        .as_reference()
        .unwrap();
    let info = document.get_dictionary(info_id).unwrap();
    assert_eq!(info_text(info, b"Title"), "發票截圖");
    assert_eq!(info_text(info, b"Subject"), "發票截圖與已核對欄位");
    assert_eq!(
        info.get(b"Creator").unwrap().as_str().unwrap(),
        b"InvoiceCapture"
    );

    for (index, expected_text_fields) in [(1, 3), (2, 0)] {
        let page = document.get_dictionary(pages[&index]).unwrap();
        let content = document.get_page_content(pages[&index]).unwrap();
        let operations = Content::decode(&content).unwrap().operations;
        assert_eq!(
            operations.iter().filter(|op| op.operator == "Do").count(),
            1
        );
        assert_eq!(
            operations.iter().filter(|op| op.operator == "Tj").count(),
            expected_text_fields
        );
        let text_modes: Vec<_> = operations
            .iter()
            .filter(|op| op.operator == "Tr")
            .map(|op| op.operands[0].as_i64().unwrap())
            .collect();
        assert_eq!(text_modes, vec![3; expected_text_fields]);
        let resources = page.get(b"Resources").unwrap().as_dict().unwrap();
        assert_eq!(
            resources.get(b"XObject").unwrap().as_dict().unwrap().len(),
            1
        );
        assert_eq!(resources.has(b"Font"), expected_text_fields > 0);

        let metadata = xmp(&document, page);
        assert!(metadata.contains("xmlns:ic=\"urn:invoice-capture:pdf:metadata:1\""));
        if index == 1 {
            assert!(metadata.contains("<ic:sourceTimestampMs>1234</ic:sourceTimestampMs>"));
            assert!(metadata.contains("<ic:reviewStatus>reviewed</ic:reviewStatus>"));
            assert!(metadata.contains("<ic:key>invoice_number</ic:key>"));
            assert!(metadata.contains("<ic:value>AB00001234</ic:value>"));
            assert!(metadata.contains(
                "<rdf:li>0.1</rdf:li><rdf:li>0.2</rdf:li><rdf:li>0.6</rdf:li><rdf:li>0.3</rdf:li>"
            ));
            assert!(metadata.contains(
                "<ic:key>period</ic:key><ic:status>confirmed_blank</ic:status></rdf:li>"
            ));
        } else {
            assert!(metadata.contains("<ic:sourceTimestampMs>9876</ic:sourceTimestampMs>"));
            assert!(metadata.contains("<ic:reviewStatus>pending</ic:reviewStatus>"));
            assert!(metadata.contains("<ic:fields><rdf:Bag></rdf:Bag></ic:fields>"));
        }
        assert!(!metadata.contains(private_marker));
    }
    let bytes = fs::read(&destination).unwrap();
    assert!(
        !bytes
            .windows(private_marker.len())
            .any(|part| part == private_marker.as_bytes())
    );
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
        let first_image = pdf_pages.next().unwrap();
        assert!(first_image.contains("測試品名"), "{first_image}");
        assert!(first_image.contains("AB00001234"), "{first_image}");
        assert!(first_image.contains("1,280"), "{first_image}");
        assert!(!first_image.contains("115年12月2日"), "{first_image}");
        assert!(pdf_pages.next().unwrap().trim().is_empty());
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
assert len(pdf) == 2
page = pdf[0]
textpage = page.get_textpage()
text = textpage.get_text_range()
assert '測試品名' in text and 'AB00001234' in text and '1,280' in text, text
assert '115年12月2日' not in text and pdf[1].get_textpage().get_text_range() == '', text
left, bottom, right, top = textpage.get_charbox(text.index('AB00001234'))
width = page.get_width() - 2 * 34
height = width * 2 / 3
image_bottom = (page.get_height() - height) / 2
assert abs(left - (34 + 0.1 * width)) < 8, (left, width)
assert image_bottom + 0.7 * height - 1 < bottom < top < image_bottom + 0.8 * height + 1, (bottom, top)
pixels = page.render(scale=1).to_pil()
assert pixels.getpixel((100, 100))[:3] == (38, 167, 159), pixels.getpixel((100, 100))
assert pixels.getpixel((700, 100))[:3] == (241, 86, 39), pixels.getpixel((700, 100))
assert pixels.tobytes() == pdf[1].render(scale=1).to_pil().tobytes()
"#).arg(&destination).output().unwrap();
        assert!(
            check.status.success(),
            "{}",
            String::from_utf8_lossy(&check.stderr)
        );
    }
}

#[test]
fn unboxed_field_is_escaped_in_xmp_and_needs_no_font() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("mock-paper.png");
    let destination = dir.path().join("mock-unboxed.pdf");
    image(&source);
    let unboxed = "測試𠮷 & <商品> \"款\" '次'\r\n末列";
    let page = InvoiceImagePage {
        fields: vec![confirmed(FieldKey::ItemText, unboxed, None)],
        ..invoice(&source)
    };

    let nonexistent_font = dir.path().join("mock-font-is-absent.ttf");
    export_pdf(
        &destination,
        &nonexistent_font,
        &[page],
        &AtomicBool::new(false),
    )
    .unwrap();
    let document = Document::load(&destination).unwrap();
    let pages = document.get_pages();
    assert_eq!(pages.len(), 1);
    let page = document.get_dictionary(pages[&1]).unwrap();
    let metadata = xmp(&document, page);
    assert!(
        metadata.contains("測試𠮷 &amp; &lt;商品&gt; &quot;款&quot; &apos;次&apos;&#13;\n末列")
    );
    assert!(!metadata.contains("ic:sourceBox"));
    assert!(!document.objects.values().any(|object| {
        object
            .as_dict()
            .is_ok_and(|dict| dict.get(b"Type").and_then(Object::as_name).ok() == Some(b"Font"))
    }));
    let operations = Content::decode(&document.get_page_content(pages[&1]).unwrap())
        .unwrap()
        .operations;
    assert_eq!(
        operations
            .iter()
            .map(|op| op.operator.as_str())
            .collect::<Vec<_>>(),
        ["q", "cm", "Do", "Q"]
    );

    if Command::new("python")
        .args(["-c", "import pypdf"])
        .output()
        .is_ok_and(|output| output.status.success())
    {
        let check = Command::new("python")
            .arg("-c")
            .arg(
                r#"
from pypdf import PdfReader
from xml.etree import ElementTree
import sys
pdf = PdfReader(sys.argv[1])
ns = {
    'ic': 'urn:invoice-capture:pdf:metadata:1',
    'rdf': 'http://www.w3.org/1999/02/22-rdf-syntax-ns#',
    'dc': 'http://purl.org/dc/elements/1.1/',
}
assert pdf.metadata.title == '發票截圖'
assert pdf.xmp_metadata.dc_title['x-default'] == '發票截圖'
page = pdf.pages[0]
xmp = ElementTree.fromstring(page['/Metadata'].get_data())
field = xmp.find('.//ic:fields/rdf:Bag/rdf:li', ns)
assert field.find('ic:value', ns).text == sys.argv[2]
assert field.find('ic:sourceBox', ns) is None
assert not page.extract_text()
"#,
            )
            .arg(&destination)
            .arg(unboxed)
            .output()
            .unwrap();
        assert!(
            check.status.success(),
            "{}",
            String::from_utf8_lossy(&check.stderr)
        );
    }
}

#[test]
fn invalid_metadata_preserves_preexisting_pdf() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("mock-paper.png");
    let destination = dir.path().join("mock-existing.pdf");
    image(&source);
    fs::write(&destination, b"previous mock export").unwrap();

    let mut invalid_xml = invoice(&source);
    invalid_xml.fields = vec![confirmed(FieldKey::ItemText, "bad\0value", None)];
    let mut duplicate_key = invoice(&source);
    duplicate_key
        .fields
        .push(confirmed(FieldKey::TotalAmount, "200", None));
    for page in [invalid_xml, duplicate_key] {
        let result = export_pdf(&destination, &font(), &[page], &AtomicBool::new(false));
        assert!(matches!(result, Err(PdfError::InvalidField { page: 1 })));
        assert_eq!(fs::read(&destination).unwrap(), b"previous mock export");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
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
    assert_eq!(Document::load(&destination).unwrap().get_pages().len(), 1);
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
    assert_eq!(Document::load(&destination).unwrap().get_pages().len(), 1);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

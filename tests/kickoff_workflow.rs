#![cfg(target_os = "linux")]

use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::AtomicBool;

use invoice_capture::model::{FieldKey, InvoicePage, NormalizedBox, ReviewStatus};
use invoice_capture::ocr::OcrEngine;
use invoice_capture::pdf::{InvoiceImagePage, PositionedText, export_pdf};
use invoice_capture::video::{analyze_video, capture_frame};

#[test]
fn hevc_capture_and_review_export_to_one_searchable_pdf() {
    check_hevc_workflow(None);
}

#[cfg(feature = "onnx-ocr")]
#[test]
#[ignore = "requires local verified PP-OCRv6 Small assets"]
fn hevc_capture_local_ocr_and_review_export_to_one_searchable_pdf() {
    let models = std::env::var_os("INVOICE_OCR_TEST_MODELS")
        .expect("set INVOICE_OCR_TEST_MODELS to the local model directory");
    let engine = OcrEngine::open(Path::new(&models)).unwrap();
    check_hevc_workflow(Some(&engine));
}

fn check_hevc_workflow(engine: Option<&OcrEngine>) {
    let temporary = tempfile::tempdir().unwrap();
    let video = temporary.path().join("合成存根.mov");
    let screenshot = temporary.path().join("來源影格.png");
    let pdf = temporary.path().join("發票.pdf");
    let font = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts/NotoSansTC-Regular.ttf");
    let filter = concat!(
        "drawbox=x=25:y=35:w=270:h=170:color=white:t=fill,",
        "drawtext=fontfile=fonts/NotoSansTC-Regular.ttf:text=AB00001234:x=56:y=54:fontsize=20:fontcolor=black,",
        "drawtext=fontfile=fonts/NotoSansTC-Regular.ttf:text=維修零件:x=56:y=95:fontsize=20:fontcolor=black"
    );
    let encoder = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x455466:s=320x240:r=20:d=1.5",
            "-vf",
            filter,
            "-c:v",
            "libx265",
            "-x265-params",
            "pools=1:frame-threads=1:log-level=error",
            "-tag:v",
            "hvc1",
        ])
        .arg(&video)
        .output()
        .unwrap();
    assert!(
        encoder.status.success(),
        "{}",
        String::from_utf8_lossy(&encoder.stderr)
    );
    let source_bytes = fs::read(&video).unwrap();

    let cancelled = AtomicBool::new(false);
    let analysis = analyze_video(&video, &cancelled, |_| {}).unwrap();
    assert_eq!(analysis.candidates.len(), 1);
    let candidate = &analysis.candidates[0];
    let capture = capture_frame(&video, candidate.best.timestamp_ms, &cancelled).unwrap();
    assert_eq!(capture.image.dimensions(), (320, 240));
    capture.image.save(&screenshot).unwrap();

    let mut page = InvoicePage::new(1, 1, candidate.id);
    for (key, expected, region) in [
        (
            FieldKey::InvoiceNumber,
            "AB00001234",
            NormalizedBox::new(0.16, 0.20, 0.40, 0.12).unwrap(),
        ),
        (
            FieldKey::ItemText,
            "維修零件",
            NormalizedBox::new(0.16, 0.38, 0.32, 0.12).unwrap(),
        ),
    ] {
        let evidence = if let Some(engine) = engine {
            let reading = engine
                .recognize_field(&capture.image, region, &cancelled)
                .unwrap()
                .unwrap();
            assert_eq!(reading.raw_text, expected);
            assert!(page.apply_ocr(key, page.source(), reading.region, reading.raw_text));
            reading.region
        } else {
            region
        };
        assert!(page.confirm(key, expected.into(), Some(evidence)));
    }
    let search_text =
        page.fields()
            .filter_map(|(_, field)| {
                let evidence = field.evidence?;
                let r = evidence.region;
                (field.review == ReviewStatus::HumanConfirmed && evidence.stamp == page.source())
                    .then(|| PositionedText {
                        text: field.chosen_value.clone().unwrap(),
                        source_box: [r.x, r.y, r.x + r.width, r.y + r.height],
                    })
            })
            .collect();
    export_pdf(
        &pdf,
        &font,
        &[InvoiceImagePage {
            image_path: screenshot,
            invoice_number: page
                .field(FieldKey::InvoiceNumber)
                .unwrap()
                .chosen_value
                .clone(),
            issued_date: None,
            item: page.field(FieldKey::ItemText).unwrap().chosen_value.clone(),
            total: None,
            reviewed: false,
            search_text,
        }],
        &cancelled,
    )
    .unwrap();

    let output = Command::new("pdftotext")
        .args(["-f", "2", "-l", "2"])
        .arg(&pdf)
        .arg("-")
        .output()
        .unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("AB00001234"));
    assert!(text.contains("維修零件"));
    assert_eq!(fs::read(video).unwrap(), source_bytes);
    assert_eq!(fs::read_dir(temporary.path()).unwrap().count(), 3);
}

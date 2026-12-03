use invoice_capture::model::{CopyRole, FieldKey, InvoiceKind, SourceStamp};
use invoice_capture::ocr::{
    DuplicateDecision, InvoiceIdentity, PaperAppearance, PaperRelationship, TotalsCheck,
    check_totals, classify_labels, decide_duplicate, locate_field, normalize_date,
    normalize_invoice_number, parse_amount,
};

fn stamp(page_id: u64) -> SourceStamp {
    SourceStamp {
        batch_id: 1,
        page_id,
        candidate_id: page_id,
        generation: 0,
    }
}

#[test]
fn amounts_and_dates_require_explicit_readable_digits() {
    assert_eq!(parse_amount("０元"), Some(0));
    assert_eq!(parse_amount("－ＮＴ＄１，００２．０５"), Some(-100_205));
    assert_eq!(parse_amount("-92233720368547758.08"), Some(i64::MIN));
    for amount in [
        "",
        "待確認",
        "1O0",
        "1,02",
        "1.",
        "1.001",
        "92233720368547758.08",
    ] {
        assert_eq!(parse_amount(amount), None, "{amount}");
    }
    assert_eq!(
        normalize_date("中華民國 １１３年 ２月 ２９日")
            .unwrap()
            .to_string(),
        "2024-02-29"
    );
    assert_eq!(
        normalize_date("2026/12/2").unwrap().to_string(),
        "2026-12-02"
    );
    for date in [
        "民國115年11月",
        "2026-02-29",
        "2026/12-02",
        "115/11/05",
        "12月2日",
    ] {
        assert_eq!(normalize_date(date), None, "{date}");
    }
}

#[test]
fn totals_are_checked_for_triplicate_values_with_one_current_source() {
    let original = stamp(1);
    assert_eq!(
        check_totals(
            InvoiceKind::Triplicate,
            Some(("2,857", original)),
            Some(("143", original)),
            Some(("3,000", original)),
        ),
        TotalsCheck::Consistent
    );
    assert_eq!(
        check_totals(
            InvoiceKind::Triplicate,
            Some(("2,857", original)),
            Some(("143", original)),
            Some(("3,001", original)),
        ),
        TotalsCheck::Inconsistent
    );
    let stale = SourceStamp {
        generation: 1,
        ..original
    };
    for other in [stamp(2), stale] {
        assert_eq!(
            check_totals(
                InvoiceKind::Triplicate,
                Some(("2,857", original)),
                Some(("143", other)),
                Some(("3,000", original)),
            ),
            TotalsCheck::NeedsReview,
        );
    }
    assert_eq!(
        check_totals(
            InvoiceKind::Triplicate,
            Some(("7", original)),
            None,
            Some(("7", original)),
        ),
        TotalsCheck::NeedsReview
    );
    assert_eq!(
        check_totals(InvoiceKind::Duplicate, None, None, Some(("0", original))),
        TotalsCheck::NotApplicable
    );
}

#[test]
fn confirmed_white_stub_requires_number_and_nonconflicting_paper_evidence() {
    assert_eq!(
        normalize_invoice_number("ｇｚ－０００１２３４５").as_deref(),
        Some("GZ00012345")
    );
    assert_eq!(normalize_invoice_number("GZ000I2345"), None);
    assert_eq!(normalize_invoice_number("GZ000 12345"), None);
    let stub = InvoiceIdentity {
        source: stamp(1),
        confirmed_number: Some("AA00000001"),
        confirmed_period: Some("115年11–12月"),
        confirmed_seller_tax_id: Some("00123456"),
        appearance: PaperAppearance::White,
        copy_role: CopyRole::Stub,
    };
    let mut other = InvoiceIdentity {
        source: stamp(2),
        confirmed_number: Some("AA-00000001"),
        confirmed_period: Some("115年11–12月"),
        confirmed_seller_tax_id: Some("00123456"),
        appearance: PaperAppearance::Red,
        copy_role: CopyRole::Receipt,
    };
    let verified = PaperRelationship::VerifiedCompanionCopies;
    assert_eq!(
        decide_duplicate(&other, &stub, verified),
        DuplicateDecision::KeepSecond
    );
    assert_eq!(
        decide_duplicate(&stub, &other, PaperRelationship::Uncertain),
        DuplicateDecision::NeedsReview
    );
    other.copy_role = CopyRole::Unknown;
    assert_eq!(
        decide_duplicate(&stub, &other, verified),
        DuplicateDecision::NeedsReview
    );
    other.copy_role = CopyRole::Receipt;
    other.confirmed_period = Some("114年11–12月");
    assert_eq!(
        decide_duplicate(&stub, &other, verified),
        DuplicateDecision::NeedsReview
    );
    other.confirmed_period = stub.confirmed_period;
    other.confirmed_seller_tax_id = Some("00543210");
    assert_eq!(
        decide_duplicate(&stub, &other, verified),
        DuplicateDecision::NeedsReview
    );
    other.confirmed_seller_tax_id = stub.confirmed_seller_tax_id;
    other.confirmed_number = Some("AA00000002");
    assert_eq!(
        decide_duplicate(&stub, &other, verified),
        DuplicateDecision::KeepBoth
    );
}

#[test]
fn provisional_templates_keep_dates_amounts_and_papers_separate() {
    use FieldKey::*;
    use InvoiceKind::*;

    let page = stamp(1);
    let date = locate_field(page, Triplicate, IssuedDate).unwrap();
    let period = locate_field(page, Triplicate, Period).unwrap();
    let total = locate_field(page, Triplicate, TotalAmount).unwrap();
    let tax = locate_field(page, Triplicate, TaxAmount).unwrap();
    assert_eq!(date.stamp, page);
    assert!(date.region.y >= period.region.y + period.region.height);
    assert!(total.region.y >= tax.region.y + tax.region.height);
    assert!(locate_field(page, Duplicate, TaxAmount).is_none());
    assert!(locate_field(page, Unknown, InvoiceNumber).is_none());
    assert_eq!(
        classify_labels("統一發票（三 聯 式）", "第一聯    存根聯"),
        (Triplicate, CopyRole::Stub)
    );
    assert_eq!(
        classify_labels("三聯式 二聯式", "收執聯 存根聯"),
        (Unknown, CopyRole::Unknown)
    );
}

#[cfg(feature = "onnx-ocr")]
#[test]
fn corrupted_local_model_reports_a_version_error_before_runtime_starts() {
    use invoice_capture::ocr::{OcrEngine, OcrError};
    use std::fs;

    let model_dir = tempfile::tempdir().unwrap();
    let runtime_name = if cfg!(target_os = "windows") {
        "onnxruntime.dll"
    } else if cfg!(target_os = "macos") {
        "libonnxruntime.dylib"
    } else {
        "libonnxruntime.so"
    };
    fs::write(model_dir.path().join(runtime_name), []).unwrap();
    fs::write(model_dir.path().join("pp-ocrv6_small_det.onnx"), b"corrupt").unwrap();
    assert!(matches!(
        OcrEngine::open(model_dir.path()),
        Err(OcrError::Initialization(message)) if message.contains("版本不符或檔案損毀")
    ));
}

#[cfg(feature = "onnx-ocr")]
#[test]
#[ignore = "requires local verified PP-OCRv6 Small assets"]
fn offline_ppocr_reads_only_selected_region_and_preserves_image() {
    use invoice_capture::model::NormalizedBox;
    use invoice_capture::ocr::{OcrEngine, OcrError};
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};

    let model_dir = std::env::var_os("INVOICE_OCR_TEST_MODELS").unwrap();
    let image = image::load_from_memory(include_bytes!("fixtures/mock-ocr-fields.png"))
        .unwrap()
        .to_rgb8();
    let engine = OcrEngine::open(Path::new(&model_dir)).unwrap();
    let cancel = AtomicBool::new(false);
    let source = image.clone();
    let text_box = NormalizedBox::new(0.04, 0.10, 0.42, 0.44).unwrap();
    let reading = engine
        .recognize_field(&image, text_box, &cancel)
        .unwrap()
        .unwrap();
    assert_eq!(reading.raw_text, "測試品名");
    assert!(reading.region.x >= text_box.x);
    assert!(reading.region.x + reading.region.width <= text_box.x + text_box.width);
    let number_box = NormalizedBox::new(0.51, 0.10, 0.46, 0.44).unwrap();
    let reading = engine
        .recognize_field(&image, number_box, &cancel)
        .unwrap()
        .unwrap();
    assert_eq!(
        normalize_invoice_number(&reading.raw_text).as_deref(),
        Some("AB00001234")
    );
    assert_eq!(image, source);
    cancel.store(true, Ordering::Relaxed);
    assert!(matches!(
        engine.recognize_field(&image, number_box, &cancel),
        Err(OcrError::Cancelled)
    ));
}

#[test]
fn field_candidates_do_not_copy_labels_or_pick_digits_from_unrelated_fields() {
    use FieldKey::*;
    use invoice_capture::ocr::field_candidate;
    for (key, text, expected) in [
        (BuyerTaxId, "買方統編：００１２３４５６", Some("00123456")),
        (BuyerTaxId, "統一編號\n00123456", Some("00123456")),
        (SellerTaxId, "賣方統一編號：00123456", Some("00123456")),
        (BuyerTaxId, "賣方統一編號：00123456", None),
        (BuyerTaxId, "買受人統一編號", None),
        (BuyerTaxId, "買方統編：00I23456", None),
        (BuyerTaxId, "00123456\n12345678", None),
        (SellerTaxId, "AB00123456", None),
        (
            InvoiceNumber,
            "發票號碼：ａｂ－００１２３４５６",
            Some("AB00123456"),
        ),
        (InvoiceNumber, "AB00123456 CD12345678", None),
        (
            IssuedDate,
            "開立日期：民國113年2月29日",
            Some("民國113年2月29日"),
        ),
        (IssuedDate, "開立日期：民國115年2月29日", None),
        (Period, "期別：民國115年11-12月", Some("民國115年11-12月")),
        (Period, "民國115年12月2日", None),
        (SalesAmount, "銷售額合計：1,250", Some("1,250")),
        (TaxAmount, "稅額：０", Some("0")),
        (TotalAmount, "稅額：250", None),
        (TotalAmount, "總額：1O0", None),
        (TotalAmount, "總額：", None),
        (SellerName, "測試文具有限公司", Some("測試文具有限公司")),
        (BuyerName, "買方名稱：合成研究室", Some("合成研究室")),
        (BuyerName, "賣方名稱：合成研究室", None),
        (BuyerName, "買方名稱：統一編號", None),
        (BuyerName, "買方名稱：測試公司\n統一編號：12345678", None),
        (ItemText, "品名：合成紙捲", Some("合成紙捲")),
        (ItemText, "測試品名", Some("測試品名")),
        (ItemText, "數量 單價 金額", None),
        (ItemText, "品名", None),
        (ItemText, "三聯式統一發票", None),
        (ItemText, "品名無分界", None),
        (ItemText, "AB00123456", None),
        (ItemText, "民國115年12月2日", None),
        (TaxType, "課稅別：免稅", Some("免稅")),
        (TaxType, "應稅 免稅 零稅率", None),
    ] {
        assert_eq!(
            field_candidate(key, text).as_deref(),
            expected,
            "{key:?} {text}"
        );
    }
}

#[test]
fn ocr_captions_can_be_spaced_or_wrapped_without_changing_value_digits() {
    use FieldKey::*;
    use invoice_capture::ocr::field_candidate;
    for (key, text, expected) in [
        (
            BuyerTaxId,
            "買　受 人\n統 一　編 號 ：００１２３４５６",
            Some("00123456"),
        ),
        (BuyerTaxId, "買　方 統 編 ：", None),
        (BuyerTaxId, "統　編：0012\n3456", None),
        (BuyerTaxId, "統　編：0012 3456", None),
        (BuyerTaxId, "備 註：買方統編：00123456", None),
        (TotalAmount, "總　金 額\n1,250元", Some("1,250元")),
        (TotalAmount, "總 金 額　1,250元備 註：另附", Some("1,250元")),
        (TotalAmount, "總 額：12\n00", None),
        (ItemText, "品　名：合成紙捲　數 量：2", Some("合成紙捲")),
        (
            ItemText,
            "品 名\n合成紙捲\n備 註：品名依原件",
            Some("合成紙捲"),
        ),
        (ItemText, "品　名　數 量　單 價", None),
        (ItemText, "品名：地址電話", None),
        (ItemText, "單 價　金 額", None),
        (ItemText, "存 根 聯", None),
        (ItemText, "品 名：品名", None),
        (ItemText, "品　名：合成紙捲\n第二張票名", None),
    ] {
        assert_eq!(
            field_candidate(key, text).as_deref(),
            expected,
            "{key:?} {text}"
        );
    }
}

#[test]
fn structured_ocr_uses_only_nearby_value_boxes_with_or_without_field_labels() {
    use invoice_capture::model::NormalizedBox;
    use invoice_capture::ocr::{OcrReading, OcrTextRegion};

    let block = |text: &str, x, y, width| OcrTextRegion {
        text: text.to_owned(),
        confidence: 0.9,
        region: NormalizedBox::new(x, y, width, 0.08).unwrap(),
    };
    let reading = |regions: Vec<OcrTextRegion>| {
        let raw_text = regions
            .iter()
            .map(|span| span.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        OcrReading {
            raw_text,
            confidence: 0.9,
            region: NormalizedBox::new(0.0, 0.0, 1.0, 1.0).unwrap(),
            regions,
        }
    };
    let field = block("合成紙捲", 0.21, 0.12, 0.18);
    let mixed = reading(vec![
        field.clone(),
        block("品 名：", 0.03, 0.14, 0.11),
        block("數量：", 0.46, 0.12, 0.09),
        block("2", 0.57, 0.12, 0.05),
        block("備　註：品名：勿改寫", 0.03, 0.24, 0.37),
    ]);
    let candidate = mixed.field_candidate(FieldKey::ItemText).unwrap();
    assert_eq!(candidate.value, "合成紙捲");
    assert_eq!(candidate.region, field.region);
    assert!(mixed.raw_text.contains("品 名：") && mixed.raw_text.contains("數量："));

    let digits = block("００１２３４５６", 0.05, 0.30, 0.21);
    let split_label = reading(vec![
        block("買 受 人", 0.04, 0.10, 0.20),
        block("統 一 編 號：", 0.03, 0.20, 0.25),
        digits.clone(),
    ]);
    let candidate = split_label.field_candidate(FieldKey::BuyerTaxId).unwrap();
    assert_eq!(candidate.value, "00123456");
    assert_eq!(candidate.region, digits.region);

    let raw_value = reading(vec![field]);
    assert_eq!(
        raw_value.field_candidate(FieldKey::ItemText).unwrap().value,
        "合成紙捲"
    );
    let unresolved = [
        (
            FieldKey::ItemText,
            vec![
                block("品名", 0.03, 0.12, 0.10),
                block("數量", 0.45, 0.12, 0.10),
                block("單價", 0.63, 0.12, 0.10),
                block("2", 0.45, 0.23, 0.05),
            ],
        ),
        (
            FieldKey::TotalAmount,
            vec![
                block("總額", 0.03, 0.12, 0.10),
                block("1200", 0.78, 0.47, 0.12),
            ],
        ),
        (
            FieldKey::BuyerTaxId,
            vec![
                block("買方統編", 0.03, 0.12, 0.19),
                block("0012", 0.24, 0.12, 0.12),
                block("3456", 0.39, 0.12, 0.12),
            ],
        ),
        (
            FieldKey::TotalAmount,
            vec![
                block("備註：", 0.03, 0.12, 0.11),
                block("總額：999", 0.19, 0.12, 0.23),
            ],
        ),
    ];
    for (key, boxes) in unresolved {
        let reading = reading(boxes);
        assert!(
            reading.field_candidate(key).is_none(),
            "{}",
            reading.raw_text
        );
    }
}

#[test]
fn page_layout_uses_shifted_captions_and_returns_only_values() {
    use FieldKey::*;

    for (dx, dy) in [(0.0_f32, 0.0_f32), (0.12, 0.10)] {
        let block = |text, x, y, width| layout_span(text, x + dx, y + dy, width);
        let serial = block("ＡＢ－００００１２３４", 0.10, 0.11, 0.17);
        let buyer_id = block("００１２３４５６", 0.27, 0.24, 0.15);
        let item = block("合成紙捲", 0.08, 0.47, 0.20);
        let sales = block("1,250", 0.64, 0.61, 0.10);
        let total = block("總額：1,300元", 0.53, 0.72, 0.21);
        let reading = layout_reading(vec![
            block("三聯式統一發票", 0.36, 0.10, 0.30),
            serial.clone(),
            block("買受人：合成商行", 0.06, 0.19, 0.30),
            block("統一編號：", 0.06, 0.24, 0.16),
            buyer_id.clone(),
            block("日期：民國113年2月29日", 0.43, 0.24, 0.37),
            block("品名", 0.08, 0.42, 0.08),
            block("數量", 0.42, 0.42, 0.08),
            item.clone(),
            block("1", 0.44, 0.47, 0.03),
            block("銷售額", 0.17, 0.61, 0.12),
            sales.clone(),
            total.clone(),
            block("備註：稅額：888", 0.10, 0.83, 0.22),
        ]);
        let results = reading.layout_candidates(&[
            InvoiceNumber,
            IssuedDate,
            BuyerName,
            BuyerTaxId,
            SellerTaxId,
            ItemText,
            SalesAmount,
            TaxAmount,
            TotalAmount,
        ]);
        let get = |key| {
            results
                .iter()
                .find(|(field, _)| *field == key)
                .map(|(_, value)| value)
        };
        for (key, value, expected_region) in [
            (InvoiceNumber, "AB00001234", serial.region),
            (BuyerTaxId, "00123456", buyer_id.region),
            (ItemText, "合成紙捲", item.region),
            (SalesAmount, "1,250", sales.region),
            (TotalAmount, "1,300元", total.region),
        ] {
            let candidate = get(key).unwrap_or_else(|| panic!("missing {key:?} at ({dx}, {dy})"));
            assert_eq!(candidate.value, value);
            assert_eq!(candidate.region, expected_region);
        }
        assert_eq!(get(BuyerName).unwrap().value, "合成商行");
        assert_eq!(get(IssuedDate).unwrap().value, "民國113年2月29日");
        assert!(get(SellerTaxId).is_none());
        assert!(get(TaxAmount).is_none());
    }
}

#[test]
fn page_layout_leaves_conflicting_or_unassigned_values_empty() {
    use FieldKey::*;

    for (key, spans) in [
        (
            BuyerTaxId,
            vec![
                layout_span("統編", 0.06, 0.12, 0.09),
                layout_span("00001234", 0.23, 0.12, 0.14),
            ],
        ),
        (
            InvoiceNumber,
            vec![
                layout_span("AB00001234", 0.24, 0.12, 0.16),
                layout_span("CD00004321", 0.24, 0.22, 0.16),
            ],
        ),
        (
            ItemText,
            vec![
                layout_span("品名", 0.06, 0.16, 0.08),
                layout_span("數量", 0.22, 0.16, 0.08),
                layout_span("2", 0.24, 0.22, 0.03),
                layout_span("另一區文字", 0.59, 0.43, 0.18),
            ],
        ),
        (
            SalesAmount,
            vec![
                layout_span("銷售額", 0.09, 0.61, 0.12),
                layout_span("1,200", 0.28, 0.61, 0.09),
                layout_span("1,290", 0.57, 0.61, 0.10),
            ],
        ),
        (
            TotalAmount,
            vec![
                layout_span("備註", 0.05, 0.65, 0.10),
                layout_span("總額：1,300", 0.26, 0.65, 0.18),
            ],
        ),
        (
            TaxType,
            vec![
                layout_span("課稅別", 0.06, 0.70, 0.10),
                layout_span("應稅", 0.24, 0.70, 0.08),
            ],
        ),
        (
            BuyerTaxId,
            vec![
                layout_span("買方統編", 0.07, 0.19, 0.15),
                layout_span("0012", 0.23, 0.19, 0.09),
                layout_span("3456", 0.36, 0.19, 0.09),
            ],
        ),
    ] {
        assert!(
            layout_reading(spans).layout_candidates(&[key]).is_empty(),
            "{key:?}"
        );
    }
}

fn layout_span(text: &str, x: f32, y: f32, width: f32) -> invoice_capture::ocr::OcrTextRegion {
    invoice_capture::ocr::OcrTextRegion {
        text: text.to_owned(),
        confidence: 0.92,
        region: invoice_capture::model::NormalizedBox::new(x, y, width, 0.03).unwrap(),
    }
}

fn layout_reading(
    regions: Vec<invoice_capture::ocr::OcrTextRegion>,
) -> invoice_capture::ocr::OcrReading {
    invoice_capture::ocr::OcrReading {
        raw_text: regions
            .iter()
            .map(|region| region.text.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        confidence: 0.92,
        region: invoice_capture::model::NormalizedBox::new(0.0, 0.0, 1.0, 1.0).unwrap(),
        regions,
    }
}

#[test]
fn handwritten_editor_text_does_not_pass_through_ocr_caption_removal() {
    use invoice_capture::model::{InvoicePage, NormalizedBox};
    use invoice_capture::ocr::field_candidate;

    let mut invoice = InvoicePage::new(1, 1, 1);
    let key = FieldKey::ItemText;
    let region = NormalizedBox::new(0.1, 0.2, 0.3, 0.25).unwrap();
    let manual = "品　名：這是手輸文字　備註：逐字保留";
    let raw = "品 名：合成紙捲";
    assert!(invoice.confirm(key, manual.to_owned(), Some(region)));
    assert!(invoice.apply_ocr_candidate(
        key,
        invoice.source(),
        region,
        Some(raw.to_owned()),
        field_candidate(key, raw),
    ));
    let field = invoice.field(key).unwrap();
    assert_eq!(field.chosen_value.as_deref(), Some(manual));
    assert_eq!(field.raw_ocr.as_deref(), Some(raw));
}

#[cfg(feature = "onnx-ocr")]
#[test]
#[ignore = "requires local verified PP-OCRv6 Small assets"]
fn offline_ppocr_keeps_labelled_fields_and_adjacent_text_separate() {
    use invoice_capture::model::NormalizedBox;
    use invoice_capture::ocr::OcrEngine;
    use std::path::Path;
    use std::process::Command;
    use std::sync::atomic::AtomicBool;

    let model_dir = std::env::var_os("INVOICE_OCR_TEST_MODELS").unwrap();
    let filters = [
        (52, 60, "品 名："),
        (300, 60, "合成紙捲"),
        (825, 60, "數量："),
        (1040, 60, "2"),
        (52, 150, "備 註："),
        (300, 150, "僅供測試"),
        (52, 300, "買方統一編號："),
        (420, 300, "00123456"),
        (814, 300, "賣方統一編號："),
        (1175, 300, "00987654"),
    ]
    .map(|(x, y, text)| format!(
        "drawtext=fontfile=fonts/NotoSansTC-Regular.ttf:fontcolor=black:fontsize=40:text={text}:x={x}:y={y}"
    ))
    .join(",");
    let fixture = Command::new("ffmpeg")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "-hide_banner",
            "-nostdin",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=white:s=1500x454:r=1",
            "-vf",
            &filters,
            "-frames:v",
            "1",
            "-threads",
            "1",
            "-f",
            "image2pipe",
            "-vcodec",
            "png",
            "pipe:1",
        ])
        .output()
        .unwrap();
    assert!(
        fixture.status.success(),
        "{}",
        String::from_utf8_lossy(&fixture.stderr)
    );
    let image = image::load_from_memory(&fixture.stdout).unwrap().to_rgb8();
    let engine = OcrEngine::open(Path::new(&model_dir)).unwrap();
    let cancelled = AtomicBool::new(false);
    for (target, key, expected) in [
        (
            NormalizedBox::new(0.02, 0.10, 0.80, 0.44).unwrap(),
            FieldKey::ItemText,
            "合成紙捲",
        ),
        (
            NormalizedBox::new(0.02, 0.60, 0.94, 0.32).unwrap(),
            FieldKey::BuyerTaxId,
            "00123456",
        ),
        (
            NormalizedBox::new(0.02, 0.60, 0.94, 0.32).unwrap(),
            FieldKey::SellerTaxId,
            "00987654",
        ),
    ] {
        let reading = engine
            .recognize_field(&image, target, &cancelled)
            .unwrap()
            .unwrap();
        let candidate = reading
            .field_candidate(key)
            .unwrap_or_else(|| panic!("{key:?}: {reading:?}"));
        assert_eq!(candidate.value, expected);
        assert!(reading.raw_text.contains(expected));
        assert!(reading.regions.len() > 1);
        assert!(candidate.region.width < reading.region.width);
    }
    let layout = engine
        .recognize_layout(
            &image,
            &[
                FieldKey::ItemText,
                FieldKey::BuyerTaxId,
                FieldKey::SellerTaxId,
            ],
            &cancelled,
        )
        .unwrap();
    for (key, expected) in [
        (FieldKey::ItemText, "合成紙捲"),
        (FieldKey::BuyerTaxId, "00123456"),
        (FieldKey::SellerTaxId, "00987654"),
    ] {
        let value = layout
            .iter()
            .find(|(field, _)| *field == key)
            .unwrap_or_else(|| panic!("missing {key:?}: {layout:?}"));
        assert_eq!(value.1.value, expected);
    }
}

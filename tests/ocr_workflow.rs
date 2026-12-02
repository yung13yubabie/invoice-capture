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

use std::ffi::OsString;
use std::fs::File;
use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;

use image::RgbImage;
use invoice_capture::model::{FieldKey, NormalizedBox};
use invoice_capture::ocr::{OcrEngine, field_candidate};
use invoice_capture::pdf::{InvoiceImagePage, ReviewedField, ReviewedFieldValue, export_pdf};
use invoice_capture::video::{capture_frame, preview_video};
use lopdf::Document;

pub(super) fn run(arguments: impl Iterator<Item = OsString>) -> ExitCode {
    let arguments: Vec<_> = arguments.collect();
    match verify_arguments(&arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(stage) => {
            eprintln!("Offline verification failed: {stage}");
            ExitCode::FAILURE
        }
    }
}

fn verify_arguments(arguments: &[OsString]) -> Result<(), &'static str> {
    match arguments {
        [video, output] => verify(Path::new(video), Path::new(output), None, None),
        [video, output, item, number, size @ ..] if size.len() <= 1 => {
            let expected = item
                .to_str()
                .zip(number.to_str())
                .ok_or("Invalid expected text")?;
            let dimensions = size
                .first()
                .map(|value| {
                    let (width, height) = value.to_str()?.split_once('x')?;
                    let (width, height) = (width.parse().ok()?, height.parse().ok()?);
                    (width > 0 && height > 0).then_some((width, height))
                })
                .map(|dimensions| dimensions.ok_or("Invalid expected dimensions"))
                .transpose()?;
            verify(
                Path::new(video),
                Path::new(output),
                Some(expected),
                dimensions,
            )
        }
        _ => Err(
            "Usage: --verify-offline <video> <output.pdf> [<item> <invoice-number> [<width>x<height>]]",
        ),
    }
}

fn verify(
    video: &Path,
    output: &Path,
    expected: Option<(&str, &str)>,
    dimensions: Option<(u32, u32)>,
) -> Result<(), &'static str> {
    let executable = std::env::current_exe().map_err(|_| "Locating installed assets")?;
    let directory = executable.parent().ok_or("Locating installed assets")?;
    let decoder = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    if !directory.join(decoder).is_file() {
        return Err("Bundled FFmpeg is missing");
    }
    if !output
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
    {
        return Err("Output must have a .pdf extension");
    }

    let cancel = AtomicBool::new(false);
    let mut timestamp = None;
    preview_video(video, 250, &cancel, |frame| {
        timestamp = Some(frame.timestamp_ms);
        false
    })
    .map_err(|_| "Decoding preview")?;
    let timestamp = timestamp.filter(|&time| time >= 250).ok_or("Preview PTS")?;
    let frame = capture_frame(video, timestamp, &cancel).map_err(|_| "Capturing preview frame")?;
    if frame.timestamp_ms != timestamp {
        return Err("Captured PTS differs from preview PTS");
    }
    if dimensions.is_some_and(|expected| frame.image.dimensions() != expected) {
        return Err("Captured dimensions differ from the expected display dimensions");
    }

    let engine = OcrEngine::open(&directory.join("models")).map_err(|_| "Loading installed OCR")?;
    let item_region = NormalizedBox::new(0.04, 0.10, 0.42, 0.44).ok_or("Item region")?;
    let item = engine
        .recognize_field(&frame.image, item_region, &cancel)
        .map_err(|_| "Recognizing item")?
        .ok_or("Missing recognized item")?;
    let number_region = NormalizedBox::new(0.51, 0.10, 0.46, 0.44).ok_or("Number region")?;
    let number = engine
        .recognize_field(&frame.image, number_region, &cancel)
        .map_err(|_| "Recognizing invoice number")?
        .ok_or("Missing recognized invoice number")?;
    let item = item
        .field_candidate(FieldKey::ItemText)
        .ok_or("Recognized item format")?;
    let number = number
        .field_candidate(FieldKey::InvoiceNumber)
        .ok_or("Recognized number format")?;
    let (item_text, invoice_number) = (&item.value, &number.value);
    if expected.is_some_and(|(text, id)| item_text != text || invoice_number != id) {
        return Err("Recognized values differ from expected text");
    }
    if let Some((_, expected_number)) = expected {
        let detected = engine
            .recognize_layout(&frame.image, &[FieldKey::InvoiceNumber], &cancel)
            .map_err(|_| "Locating structured invoice fields")?;
        if !matches!(detected.as_slice(), [(FieldKey::InvoiceNumber, answer)] if answer.value == expected_number)
        {
            return Err(
                "Whole-page recognition did not place the expected value in the invoice number field",
            );
        }
    }
    if field_candidate(FieldKey::BuyerTaxId, "統編：00001234").as_deref() != Some("00001234")
        || field_candidate(FieldKey::BuyerTaxId, "統編：").is_some()
    {
        return Err("Synthetic tax ID label normalization failed");
    }

    let temporary = tempfile::tempdir().map_err(|_| "Creating verification workspace")?;
    let image_path = temporary.path().join("verification-frame.png");
    frame
        .image
        .save(&image_path)
        .map_err(|_| "Saving captured frame")?;
    let pdf_path = temporary.path().join("verification.pdf");
    let page = InvoiceImagePage {
        image_path,
        source_timestamp_ms: timestamp,
        reviewed: false,
        fields: vec![
            positioned_field(FieldKey::ItemText, item.region, item_text.clone()),
            positioned_field(
                FieldKey::InvoiceNumber,
                number.region,
                invoice_number.clone(),
            ),
        ],
    };
    export_pdf(
        &pdf_path,
        &directory.join("fonts/NotoSansTC-Regular.ttf"),
        &[page],
        &cancel,
    )
    .map_err(|_| "Exporting a searchable PDF")?;
    verify_pdf(
        &pdf_path,
        &frame.image,
        item_text,
        invoice_number,
        timestamp,
    )?;

    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut pending = tempfile::NamedTempFile::new_in(parent).map_err(|_| "Staging PDF output")?;
    let mut generated = File::open(pdf_path).map_err(|_| "Reading verified PDF")?;
    std::io::copy(&mut generated, &mut pending).map_err(|_| "Staging PDF output")?;
    pending
        .persist_noclobber(output)
        .map_err(|_| "Publishing verification PDF")?;
    Ok(())
}

fn positioned_field(key: FieldKey, region: NormalizedBox, text: String) -> ReviewedField {
    ReviewedField {
        key,
        value: ReviewedFieldValue::Confirmed {
            text,
            source_box: Some([
                region.x,
                region.y,
                region.x + region.width,
                region.y + region.height,
            ]),
        },
    }
}

fn verify_pdf(
    path: &Path,
    image: &RgbImage,
    item: &str,
    number: &str,
    timestamp: u64,
) -> Result<(), &'static str> {
    let document = Document::load(path).map_err(|_| "Reopening exported PDF")?;
    let pages = document.get_pages();
    if pages.len() != 1 {
        return Err("Unexpected PDF page count");
    }
    let text = document
        .extract_text(&[1])
        .map_err(|_| "Reading the PDF text layer")?;
    if !text.contains(item) || !text.contains(number) {
        return Err("PDF text differs from recognized values");
    }
    let page_id = *pages.get(&1).ok_or("Missing image page")?;
    let xmp = document
        .get_dictionary(page_id)
        .and_then(|page| page.get(b"Metadata"))
        .and_then(|reference| reference.as_reference())
        .and_then(|id| document.get_object(id))
        .and_then(|object| object.as_stream())
        .and_then(|stream| stream.get_plain_content())
        .map_err(|_| "Reading the page XMP metadata")?;
    let xmp = std::str::from_utf8(&xmp).map_err(|_| "Reading the page XMP text")?;
    if !xmp.contains("urn:invoice-capture:pdf:metadata:1")
        || !xmp.contains(number)
        || !xmp.contains(&format!(
            "<ic:sourceTimestampMs>{timestamp}</ic:sourceTimestampMs>"
        ))
    {
        return Err("Page metadata differs from the captured frame and confirmed values");
    }
    let images = document
        .get_page_images(page_id)
        .map_err(|_| "Reading the PDF image")?;
    let [embedded] = images.as_slice() else {
        return Err("Expected one image in the PDF");
    };
    if (embedded.width, embedded.height) != (i64::from(image.width()), i64::from(image.height()))
        || embedded.color_space.as_deref() != Some("DeviceRGB")
        || embedded.bits_per_component != Some(8)
    {
        return Err("Unexpected PDF image format");
    }
    let contents = document
        .get_object(embedded.id)
        .and_then(|object| object.as_stream())
        .and_then(|stream| stream.get_plain_content())
        .map_err(|_| "Decoding the PDF image")?;
    if contents.as_slice() != image.as_raw() {
        return Err("PDF pixels differ from the captured frame");
    }
    Ok(())
}

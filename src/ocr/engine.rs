use std::fmt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use image::RgbImage;

use crate::model::{FieldKey, NormalizedBox};

use super::normalize::candidate_from_regions;

#[derive(Clone, Debug, PartialEq)]
pub struct OcrTextRegion {
    pub text: String,
    pub confidence: f32,
    /// Region in the image passed to the OCR engine.
    pub region: NormalizedBox,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OcrFieldCandidate {
    pub value: String,
    /// Region covered by the detected text spans containing the value.
    pub region: NormalizedBox,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OcrReading {
    pub raw_text: String,
    pub confidence: f32,
    /// Bounding box in the image passed to `recognize_field`.
    pub region: NormalizedBox,
    pub regions: Vec<OcrTextRegion>,
}

impl OcrReading {
    /// Find the requested value by its detected label and text regions. Raw OCR remains unchanged.
    pub fn field_candidate(&self, key: FieldKey) -> Option<OcrFieldCandidate> {
        candidate_from_regions(key, &self.regions)
    }

    /// Locate named fields on one paper without assuming a fixed template or a user-selected box.
    pub fn layout_candidates(&self, keys: &[FieldKey]) -> Vec<(FieldKey, OcrFieldCandidate)> {
        super::layout::associate(&self.regions, keys)
    }
}

pub(super) fn enclosing_region(
    mut regions: impl Iterator<Item = NormalizedBox>,
) -> Option<NormalizedBox> {
    let first = regions.next()?;
    let Some(second) = regions.next() else {
        return Some(first);
    };
    let (mut left, mut top) = (first.x, first.y);
    let (mut right, mut bottom) = (first.x + first.width, first.y + first.height);
    for region in std::iter::once(second).chain(regions) {
        left = left.min(region.x);
        top = top.min(region.y);
        right = right.max(region.x + region.width);
        bottom = bottom.max(region.y + region.height);
    }
    NormalizedBox::new(left, top, right - left, bottom - top)
}

#[derive(Debug)]
pub enum OcrError {
    Unavailable,
    Cancelled,
    InvalidRegion,
    Initialization(String),
    Inference,
}

impl fmt::Display for OcrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable => write!(f, "此版本未啟用離線文字辨識"),
            Self::Cancelled => write!(f, "已取消文字辨識"),
            Self::InvalidRegion => write!(f, "請在發票截圖內選取有效的欄位範圍"),
            Self::Initialization(details) => write!(f, "無法啟用離線文字辨識（{details}）"),
            Self::Inference => write!(f, "欄位辨識失敗，仍可人工覆核"),
        }
    }
}

impl std::error::Error for OcrError {}

pub struct OcrEngine {
    #[cfg(feature = "onnx-ocr")]
    pipeline: oar_ocr::prelude::OAROCR,
    #[cfg(not(feature = "onnx-ocr"))]
    _disabled: std::convert::Infallible,
}

impl OcrEngine {
    #[cfg(any(feature = "desktop", feature = "onnx-ocr"))]
    const MAX_FIELD_SIDE: u32 = 2048;
    #[cfg(any(feature = "desktop", feature = "onnx-ocr"))]
    const TARGET_SMALL_SIDE: u32 = 96;

    /// Load the local PP-OCRv6 Small detection/recognition pair and matching dictionary.
    /// The same directory must contain the platform's ONNX Runtime library.
    #[cfg(feature = "onnx-ocr")]
    pub fn open(directory: &Path) -> Result<Self, OcrError> {
        use oar_ocr::core::config::OrtSessionConfig;
        use oar_ocr::domain::tasks::text_detection::TextDetectionConfig;
        use oar_ocr::prelude::OAROCRBuilder;

        let runtime = directory
            .join(runtime_filename())
            .canonicalize()
            .map_err(|error| {
                OcrError::Initialization(format!("無法讀取 {}：{error}", runtime_filename()))
            })?;
        let detector = checked_asset(
            directory,
            "pp-ocrv6_small_det.onnx",
            "d73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e",
        )?;
        let recognizer = checked_asset(
            directory,
            "pp-ocrv6_small_rec.onnx",
            "5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634",
        )?;
        let dictionary = checked_asset(
            directory,
            "ppocrv6_dict.txt",
            "b5f2bfe2bdd9448429e3e82b51c789775d9b42f2403d082b00662eb77e401c5d",
        )?;
        ort::init_from(runtime)
            .map_err(|_| OcrError::Initialization("本機 ONNX Runtime 動態庫無法載入".into()))?
            .with_telemetry(false)
            .commit();

        let session = OrtSessionConfig::new()
            .with_intra_threads(2)
            .with_inter_threads(1)
            .with_parallel_execution(false)
            .add_config_entry("session.intra_op.allow_spinning", "0")
            .add_config_entry("session.inter_op.allow_spinning", "0");
        let pipeline = OAROCRBuilder::new(detector, recognizer, dictionary)
            .text_detection_config(TextDetectionConfig {
                box_threshold: 0.45,
                max_side_len: Some(1536),
                ..TextDetectionConfig::default()
            })
            .ort_session(session)
            .image_batch_size(1)
            .region_batch_size(4)
            .build()
            .map_err(|_| OcrError::Initialization("模型與本機推論環境無法初始化".into()))?;
        Ok(Self { pipeline })
    }

    #[cfg(not(feature = "onnx-ocr"))]
    pub fn open(_directory: &Path) -> Result<Self, OcrError> {
        Err(OcrError::Unavailable)
    }

    /// Run on one selected field of one paper. The source image is borrowed and unchanged.
    /// Small fields are enlarged for detection while the returned box stays in source coordinates.
    /// Cancellation is observed at the boundary of an in-flight inference.
    pub fn recognize_field(
        &self,
        image: &RgbImage,
        region: NormalizedBox,
        cancelled: &AtomicBool,
    ) -> Result<Option<OcrReading>, OcrError> {
        self.recognize_with_sampling(image, region, cancelled, true)
    }

    /// Retry a field at its original scale, subject to the large-image memory limit.
    pub fn recognize_field_original(
        &self,
        image: &RgbImage,
        region: NormalizedBox,
        cancelled: &AtomicBool,
    ) -> Result<Option<OcrReading>, OcrError> {
        self.recognize_with_sampling(image, region, cancelled, false)
    }

    /// Detect text on the oriented invoice image and associate values with their printed fields.
    /// Candidate coordinates are relative to the supplied image.
    pub fn recognize_layout(
        &self,
        image: &RgbImage,
        keys: &[FieldKey],
        cancelled: &AtomicBool,
    ) -> Result<Vec<(FieldKey, OcrFieldCandidate)>, OcrError> {
        let whole_image = NormalizedBox {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        };
        let result = self.recognize_field_original(image, whole_image, cancelled)?;
        Ok(result.map_or_else(Vec::new, |reading| reading.layout_candidates(keys)))
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn can_enlarge_field(image: &RgbImage, region: NormalizedBox) -> bool {
        FieldPixels::from_region(image, region).is_some_and(|field| {
            field.width.min(field.height) < Self::TARGET_SMALL_SIDE
                && field.width.max(field.height) < Self::MAX_FIELD_SIDE
        })
    }

    /// Estimate edge sharpness to compare the same field across nearby frames at the
    /// same resolution. Printed lines and sensor noise can contribute to this score.
    pub fn field_sharpness(image: &RgbImage, region: NormalizedBox) -> Option<f32> {
        let FieldPixels {
            left,
            top,
            width,
            height,
        } = FieldPixels::from_region(image, region)?;
        if width < 3 || height < 3 {
            return None;
        }
        let step = width.max(height).div_ceil(192) as usize;
        let luma = |x, y| {
            let [red, green, blue] = image.get_pixel(x, y).0.map(f64::from);
            (54.0 * red + 183.0 * green + 19.0 * blue) / 256.0
        };
        let mut count = 0.0;
        let mut sum = 0.0;
        let mut squares = 0.0;
        let mut laplacian_squares = 0.0;
        for y in (top + 1..top + height - 1).step_by(step) {
            for x in (left + 1..left + width - 1).step_by(step) {
                let center = luma(x, y);
                let laplacian = 4.0 * center
                    - luma(x - 1, y)
                    - luma(x + 1, y)
                    - luma(x, y - 1)
                    - luma(x, y + 1);
                sum += center;
                squares += center * center;
                laplacian_squares += laplacian * laplacian;
                count += 1.0;
            }
        }
        let contrast = (squares / count - (sum / count).powi(2)).max(0.0).sqrt();
        Some(((laplacian_squares / count).sqrt() / contrast.max(12.0)) as f32)
    }

    fn recognize_with_sampling(
        &self,
        image: &RgbImage,
        region: NormalizedBox,
        cancelled: &AtomicBool,
        enlarge_small_field: bool,
    ) -> Result<Option<OcrReading>, OcrError> {
        if cancelled.load(Ordering::Relaxed) {
            return Err(OcrError::Cancelled);
        }
        let pixels = FieldPixels::from_region(image, region).ok_or(OcrError::InvalidRegion)?;
        self.recognize_valid_region(image, region, pixels, cancelled, enlarge_small_field)
    }

    #[cfg(not(feature = "onnx-ocr"))]
    fn recognize_valid_region(
        &self,
        _image: &RgbImage,
        _region: NormalizedBox,
        _pixels: FieldPixels,
        _cancelled: &AtomicBool,
        _enlarge_small_field: bool,
    ) -> Result<Option<OcrReading>, OcrError> {
        match self._disabled {}
    }

    #[cfg(feature = "onnx-ocr")]
    fn recognize_valid_region(
        &self,
        image: &RgbImage,
        region: NormalizedBox,
        pixels: FieldPixels,
        cancelled: &AtomicBool,
        enlarge_small_field: bool,
    ) -> Result<Option<OcrReading>, OcrError> {
        use image::GenericImageView;
        use image::imageops::{FilterType, resize};

        const MAX_ENLARGEMENT: f32 = 3.0;
        let FieldPixels {
            left,
            top,
            width,
            height,
        } = pixels;
        let (image_width, image_height) = (image.width() as f32, image.height() as f32);
        let view = image.view(left, top, width, height);
        let requested_scale = if enlarge_small_field {
            (Self::TARGET_SMALL_SIDE as f32 / width.min(height) as f32).clamp(1.0, MAX_ENLARGEMENT)
        } else {
            1.0
        };
        let scale = requested_scale.min(Self::MAX_FIELD_SIDE as f32 / width.max(height) as f32);
        let crop = if scale == 1.0 {
            view.to_image()
        } else {
            resize(
                &*view,
                (width as f32 * scale).round().max(1.0) as u32,
                (height as f32 * scale).round().max(1.0) as u32,
                if scale > 1.0 {
                    FilterType::CatmullRom
                } else {
                    FilterType::Triangle
                },
            )
        };
        if cancelled.load(Ordering::Relaxed) {
            return Err(OcrError::Cancelled);
        }
        let (crop_width, crop_height) = (crop.width() as f32, crop.height() as f32);
        let result = self.pipeline.predict(vec![crop]);
        if cancelled.load(Ordering::Relaxed) {
            return Err(OcrError::Cancelled);
        }
        let result = result.map_err(|_| OcrError::Inference)?;
        let translate_x = |x: f32| {
            ((left as f32 + x.clamp(0.0, crop_width) / crop_width * width as f32) / image_width)
                .clamp(region.x, region.x + region.width)
        };
        let translate_y = |y: f32| {
            ((top as f32 + y.clamp(0.0, crop_height) / crop_height * height as f32) / image_height)
                .clamp(region.y, region.y + region.height)
        };
        let mut raw_text = String::new();
        let mut confidence: f32 = 1.0;
        let mut regions = Vec::new();
        for line in result.into_iter().flat_map(|result| result.text_regions) {
            let Some((text, score)) = line.text_with_confidence() else {
                continue;
            };
            let (line_left, line_top, line_right, line_bottom) = line.bounding_box.aabb();
            if text.trim().is_empty()
                || !score.is_finite()
                || line_left >= line_right
                || line_top >= line_bottom
            {
                continue;
            }
            let x = translate_x(line_left);
            let y = translate_y(line_top);
            let width = translate_x(line_right) - x;
            let height = translate_y(line_bottom) - y;
            if let Some(region) = NormalizedBox::new(x, y, width, height) {
                if !raw_text.is_empty() {
                    raw_text.push('\n');
                }
                raw_text.push_str(text);
                confidence = confidence.min(score);
                regions.push(OcrTextRegion {
                    text: text.to_owned(),
                    confidence: score,
                    region,
                });
            }
        }
        Ok(
            enclosing_region(regions.iter().map(|item| item.region)).map(|region| OcrReading {
                raw_text,
                confidence,
                region,
                regions,
            }),
        )
    }
}

struct FieldPixels {
    left: u32,
    top: u32,
    width: u32,
    height: u32,
}

impl FieldPixels {
    fn from_region(image: &RgbImage, region: NormalizedBox) -> Option<Self> {
        if !region.is_valid() {
            return None;
        }
        let (image_width, image_height) = (image.width() as f32, image.height() as f32);
        let left = (region.x * image_width).floor() as u32;
        let top = (region.y * image_height).floor() as u32;
        let right = ((region.x + region.width) * image_width).ceil() as u32;
        let bottom = ((region.y + region.height) * image_height).ceil() as u32;
        let width = right.min(image.width()).saturating_sub(left);
        let height = bottom.min(image.height()).saturating_sub(top);
        (width > 0 && height > 0).then_some(Self {
            left,
            top,
            width,
            height,
        })
    }
}

#[cfg(feature = "onnx-ocr")]
fn checked_asset(
    directory: &Path,
    filename: &str,
    expected_sha256: &str,
) -> Result<std::path::PathBuf, OcrError> {
    use sha2::{Digest, Sha256};
    use std::{fs::File, io};

    let open_error = |error| OcrError::Initialization(format!("無法讀取 {filename}：{error}"));
    let path = directory
        .join(filename)
        .canonicalize()
        .map_err(open_error)?;
    let mut file = File::open(&path).map_err(open_error)?;
    let mut digest = Sha256::new();
    io::copy(&mut file, &mut digest).map_err(open_error)?;
    if format!("{:x}", digest.finalize()) != expected_sha256 {
        return Err(OcrError::Initialization(format!(
            "{filename} 版本不符或檔案損毀"
        )));
    }
    Ok(path)
}

#[cfg(feature = "onnx-ocr")]
fn runtime_filename() -> &'static str {
    if cfg!(target_os = "windows") {
        "onnxruntime.dll"
    } else if cfg!(target_os = "macos") {
        "libonnxruntime.dylib"
    } else {
        "libonnxruntime.so"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mock_fields() -> RgbImage {
        image::load_from_memory(include_bytes!("../../tests/fixtures/mock-ocr-fields.png"))
            .unwrap()
            .to_rgb8()
    }

    #[test]
    fn field_sharpness_prefers_same_text_before_blur() {
        let image = mock_fields();
        let blurrer = image::imageops::blur(&image, 2.5);
        let region = NormalizedBox::new(0.04, 0.1, 0.42, 0.44).unwrap();
        let sharp = OcrEngine::field_sharpness(&image, region).unwrap();
        let blurry = OcrEngine::field_sharpness(&blurrer, region).unwrap();
        assert!(sharp > blurry * 2.0, "{sharp:.3} / {blurry:.3}");
        assert_eq!(
            OcrEngine::field_sharpness(&RgbImage::new(0, 0), region),
            None
        );
    }

    #[cfg(feature = "onnx-ocr")]
    #[test]
    #[ignore = "requires local PP-OCRv6 Small assets"]
    fn synthetic_small_fields_before_and_after_sampling() {
        use image::{Rgb, imageops};

        let assets = std::env::var_os("INVOICE_OCR_TEST_MODELS").unwrap();
        let engine = OcrEngine::open(Path::new(&assets)).unwrap();
        let image = mock_fields();
        let cancel = AtomicBool::new(false);
        let fields = [
            (
                NormalizedBox::new(0.04, 0.10, 0.42, 0.44).unwrap(),
                "測試品名",
            ),
            (
                NormalizedBox::new(0.51, 0.10, 0.46, 0.44).unwrap(),
                "AB00001234",
            ),
        ];
        for (width, blur, faded) in [
            (1000, 0.0, false),
            (400, 0.0, false),
            (240, 0.0, false),
            (180, 0.0, false),
            (140, 0.0, false),
            (240, 0.5, true),
            (180, 0.65, true),
            (140, 0.8, true),
        ] {
            let mut sample = imageops::resize(
                &image,
                width,
                width * image.height() / image.width(),
                imageops::FilterType::Triangle,
            );
            if blur > 0.0 {
                sample = imageops::blur(&sample, blur);
            }
            if faded {
                for pixel in sample.pixels_mut() {
                    let [red, green, blue] = pixel.0.map(u16::from);
                    *pixel = Rgb([
                        (120 + red * 127 / 255) as u8,
                        (146 + green * 101 / 255) as u8,
                        (181 + blue * 66 / 255) as u8,
                    ]);
                }
            }
            let source = sample.clone();
            for (region, expected) in fields {
                let original = engine
                    .recognize_field_original(&sample, region, &cancel)
                    .unwrap();
                let resampled = engine.recognize_field(&sample, region, &cancel).unwrap();
                println!(
                    "{width}px blur={blur:.2} faded={faded} {expected}: original={:?}, resampled={:?}",
                    original
                        .as_ref()
                        .map(|reading| (&reading.raw_text, reading.confidence)),
                    resampled
                        .as_ref()
                        .map(|reading| (&reading.raw_text, reading.confidence)),
                );
                for reading in [original, resampled].into_iter().flatten() {
                    assert!(reading.region.x >= region.x && reading.region.y >= region.y);
                    assert!(reading.region.x + reading.region.width <= region.x + region.width);
                    assert!(reading.region.y + reading.region.height <= region.y + region.height);
                }
            }
            assert_eq!(sample, source);
        }
    }
}

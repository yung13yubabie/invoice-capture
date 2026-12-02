use std::fmt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use image::RgbImage;

use crate::model::NormalizedBox;

#[derive(Clone, Debug, PartialEq)]
pub struct OcrReading {
    pub raw_text: String,
    pub confidence: f32,
    /// Bounding box in the image passed to `recognize_field`.
    pub region: NormalizedBox,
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
    /// Cancellation is observed at the boundary of an in-flight inference.
    pub fn recognize_field(
        &self,
        image: &RgbImage,
        region: NormalizedBox,
        cancelled: &AtomicBool,
    ) -> Result<Option<OcrReading>, OcrError> {
        if cancelled.load(Ordering::Relaxed) {
            return Err(OcrError::Cancelled);
        }
        if !region.is_valid() || image.width() == 0 || image.height() == 0 {
            return Err(OcrError::InvalidRegion);
        }
        self.recognize_valid_region(image, region, cancelled)
    }

    #[cfg(not(feature = "onnx-ocr"))]
    fn recognize_valid_region(
        &self,
        _image: &RgbImage,
        _region: NormalizedBox,
        _cancelled: &AtomicBool,
    ) -> Result<Option<OcrReading>, OcrError> {
        match self._disabled {}
    }

    #[cfg(feature = "onnx-ocr")]
    fn recognize_valid_region(
        &self,
        image: &RgbImage,
        region: NormalizedBox,
        cancelled: &AtomicBool,
    ) -> Result<Option<OcrReading>, OcrError> {
        use image::GenericImageView;
        use image::imageops::{FilterType, resize};

        const MAX_FIELD_SIDE: u32 = 2048;
        let (image_width, image_height) = (image.width() as f32, image.height() as f32);
        let left = (region.x * image_width).floor() as u32;
        let top = (region.y * image_height).floor() as u32;
        let right = ((region.x + region.width) * image_width).ceil() as u32;
        let bottom = ((region.y + region.height) * image_height).ceil() as u32;
        let width = right.min(image.width()).saturating_sub(left);
        let height = bottom.min(image.height()).saturating_sub(top);
        if width == 0 || height == 0 {
            return Err(OcrError::InvalidRegion);
        }
        let view = image.view(left, top, width, height);
        let crop = if width.max(height) > MAX_FIELD_SIDE {
            let scale = MAX_FIELD_SIDE as f32 / width.max(height) as f32;
            resize(
                &*view,
                (width as f32 * scale).round().max(1.0) as u32,
                (height as f32 * scale).round().max(1.0) as u32,
                FilterType::Triangle,
            )
        } else {
            view.to_image()
        };
        let (crop_width, crop_height) = (crop.width() as f32, crop.height() as f32);
        let result = self.pipeline.predict(vec![crop]);
        if cancelled.load(Ordering::Relaxed) {
            return Err(OcrError::Cancelled);
        }
        let result = result.map_err(|_| OcrError::Inference)?;
        let mut raw_text = String::new();
        let mut confidence: f32 = 1.0;
        let mut x0 = crop_width;
        let mut y0 = crop_height;
        let mut x1: f32 = 0.0;
        let mut y1: f32 = 0.0;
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
            if !raw_text.is_empty() {
                raw_text.push('\n');
            }
            raw_text.push_str(text);
            confidence = confidence.min(score);
            x0 = x0.min(line_left);
            y0 = y0.min(line_top);
            x1 = x1.max(line_right);
            y1 = y1.max(line_bottom);
        }
        if raw_text.is_empty() {
            return Ok(None);
        }
        let translate_x = |x: f32| {
            ((left as f32 + x.clamp(0.0, crop_width) / crop_width * width as f32) / image_width)
                .clamp(region.x, region.x + region.width)
        };
        let translate_y = |y: f32| {
            ((top as f32 + y.clamp(0.0, crop_height) / crop_height * height as f32) / image_height)
                .clamp(region.y, region.y + region.height)
        };
        let (x0, y0, x1, y1) = (
            translate_x(x0),
            translate_y(y0),
            translate_x(x1),
            translate_y(y1),
        );
        let region = NormalizedBox::new(x0, y0, x1 - x0, y1 - y0).ok_or(OcrError::InvalidRegion)?;
        Ok(Some(OcrReading {
            raw_text,
            confidence,
            region,
        }))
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

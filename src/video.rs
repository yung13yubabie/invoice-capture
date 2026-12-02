//! Streaming scan and on-demand retrieval for local MP4/MOV footage.
//!
//! This development implementation uses the FFmpeg command-line decoder.
//! The cutter receives only small display-oriented luma images and timestamps.

mod cutter;
mod decoder;
mod enhance;

use std::fmt;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use image::{ImageFormat, ImageReader, RgbImage, imageops};

use cutter::PageCutter;
use decoder::{Decoder, Output};
pub use enhance::enhance_invoice_image;

const ANALYSIS_WIDTH: usize = 192;
const ANALYSIS_HEIGHT: usize = 128;
const PREVIEW_WIDTH: u32 = 720;
const PREVIEW_HEIGHT: u32 = 540;
const MAX_DECODE_PIXELS: u64 = 16_777_216;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameCandidate {
    pub timestamp_ms: u64,
    pub source_frame_index: Option<u64>,
    /// Clockwise corners from the top left, in fractions of the displayed frame.
    pub paper_quad: Option<[[f32; 2]; 4]>,
    pub score: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PageCandidate {
    pub id: u64,
    pub start_ms: u64,
    pub end_ms: u64,
    pub best: FrameCandidate,
    pub alternatives: Vec<FrameCandidate>,
    /// Visual similarity only. The review step must establish invoice identity.
    pub suspected_duplicate_of: Option<u64>,
}

#[derive(Debug)]
pub struct VideoAnalysis {
    pub duration_ms: Option<u64>,
    pub candidates: Vec<PageCandidate>,
}

#[derive(Clone, Copy, Debug)]
pub struct VideoProgress {
    pub timestamp_ms: u64,
    pub duration_ms: Option<u64>,
    pub candidates_found: usize,
}

#[derive(Debug)]
pub struct CapturedFrame {
    pub timestamp_ms: u64,
    pub image: RgbImage,
}

#[derive(Debug)]
pub enum VideoError {
    Cancelled,
    NotLocalVideo,
    Source(std::io::Error),
    DecoderUnavailable(std::io::Error),
    Decode(String),
    FrameUnavailable,
    CandidateLimit,
    EnhancementLimit,
}

impl fmt::Display for VideoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("已取消影片處理"),
            Self::NotLocalVideo => f.write_str("請選擇本機的 MP4 或 MOV 影片檔案"),
            Self::Source(err) => write!(f, "無法讀取來源影片（{err}）"),
            Self::DecoderUnavailable(err) => write!(f, "無法啟動 FFmpeg 解碼器（{err}）"),
            Self::Decode(err) => write!(f, "影片解碼失敗（{err}）"),
            Self::FrameUnavailable => f.write_str("這個時間點沒有可用的來源影格"),
            Self::CandidateLimit => f.write_str("影片中的候選截圖超過單批上限，請分段匯入"),
            Self::EnhancementLimit => f.write_str("影像超過本機畫質處理的大小上限"),
        }
    }
}

impl std::error::Error for VideoError {}

/// Scan stable paper intervals without storing full-resolution frames or running OCR.
pub fn analyze_video(
    path: &Path,
    cancel: &AtomicBool,
    mut progress: impl FnMut(VideoProgress),
) -> Result<VideoAnalysis, VideoError> {
    check_cancelled(cancel)?;
    let path = local_video_path(path)?;
    let mut decoder = Decoder::start(&path, Output::Analysis)?;
    let mut cutter = PageCutter::default();
    let mut timestamp_ms = 0;
    while let Some((info, frame)) = decoder.next_frame(cancel)? {
        timestamp_ms = info.timestamp_ms;
        cutter.observe(timestamp_ms, frame)?;
        progress(VideoProgress {
            timestamp_ms,
            duration_ms: decoder.duration_ms(),
            candidates_found: cutter.completed_count(),
        });
    }
    let duration_ms = decoder.duration_ms();
    let candidates = cutter.finish()?;
    progress(VideoProgress {
        timestamp_ms,
        duration_ms,
        candidates_found: candidates.len(),
    });
    Ok(VideoAnalysis {
        duration_ms,
        candidates,
    })
}

/// Stream display-oriented preview frames from a position measured from the
/// video's start. The caller handles playback timing. Return `false` from
/// `on_frame` to stop after a frame, for example after a timeline seek.
/// Use [`capture_frame`] with the actual PTS to retrieve a full-size image.
pub fn preview_video(
    path: &Path,
    timestamp_ms: u64,
    cancel: &AtomicBool,
    mut on_frame: impl FnMut(CapturedFrame) -> bool,
) -> Result<(), VideoError> {
    check_cancelled(cancel)?;
    let path = local_video_path(path)?;
    let mut decoder = Decoder::start(&path, Output::Preview { timestamp_ms })?;
    let mut observed_frame = false;
    while let Some((info, pixels)) = decoder.next_frame(cancel)? {
        let image = RgbImage::from_raw(PREVIEW_WIDTH, PREVIEW_HEIGHT, pixels)
            .ok_or_else(|| VideoError::Decode("預覽影格大小不符".into()))?;
        observed_frame = true;
        let keep_reading = on_frame(CapturedFrame {
            timestamp_ms: info.timestamp_ms,
            image,
        });
        check_cancelled(cancel)?;
        if !keep_reading {
            break;
        }
    }
    if observed_frame {
        Ok(())
    } else {
        Err(VideoError::FrameUnavailable)
    }
}

/// Retrieve a display-oriented color frame near a position measured from the
/// video's start. The image uses square pixels and the timestamp is the actual PTS.
pub fn capture_frame(
    path: &Path,
    timestamp_ms: u64,
    cancel: &AtomicBool,
) -> Result<CapturedFrame, VideoError> {
    check_cancelled(cancel)?;
    let path = local_video_path(path)?;
    let mut decoder = Decoder::start(&path, Output::Capture { timestamp_ms })?;
    let Some((info, png)) = decoder.next_frame(cancel)? else {
        return Err(VideoError::FrameUnavailable);
    };
    decoder.next_frame(cancel)?;
    check_cancelled(cancel)?;
    let image = ImageReader::with_format(Cursor::new(png), ImageFormat::Png)
        .decode()
        .map_err(|err| VideoError::Decode(err.to_string()))?
        .into_rgb8();
    check_cancelled(cancel)?;
    let (width, height) = square_pixel_dimensions(image.dimensions(), info.sample_aspect_ratio)
        .ok_or_else(|| VideoError::Decode("影格顯示比例超出可處理範圍".into()))?;
    // The resizer works vertically first. Shrink the width first when necessary
    // to keep its intermediate buffer within the same pixel budget.
    let image = if width < image.width() && height > image.height() {
        let image = imageops::resize(
            &image,
            width,
            image.height(),
            imageops::FilterType::Triangle,
        );
        check_cancelled(cancel)?;
        image
    } else {
        image
    };
    let image = if (width, height) == image.dimensions() {
        image
    } else {
        imageops::resize(&image, width, height, imageops::FilterType::Triangle)
    };
    check_cancelled(cancel)?;
    Ok(CapturedFrame {
        timestamp_ms: info.timestamp_ms,
        image,
    })
}

fn square_pixel_dimensions(
    (width, height): (u32, u32),
    (sar_num, sar_den): (u32, u32),
) -> Option<(u32, u32)> {
    let sar = f64::from(sar_num) / f64::from(sar_den);
    // Expand the undersampled axis to preserve the source detail when space allows.
    let width = f64::from(width) * sar.max(1.0);
    let height = f64::from(height) / sar.min(1.0);
    let limit = MAX_DECODE_PIXELS as f64;
    let (width, height) = if width.round() * height.round() <= limit {
        (width.round(), height.round())
    } else {
        let scale = (limit / (width * height)).sqrt();
        ((width * scale).floor(), (height * scale).floor())
    };
    (width >= 1.0 && height >= 1.0).then_some((width as u32, height as u32))
}

fn check_cancelled(cancel: &AtomicBool) -> Result<(), VideoError> {
    if cancel.load(Ordering::Relaxed) {
        Err(VideoError::Cancelled)
    } else {
        Ok(())
    }
}

fn local_video_path(path: &Path) -> Result<PathBuf, VideoError> {
    let extension = path.extension().and_then(|value| value.to_str());
    if !extension
        .is_some_and(|value| value.eq_ignore_ascii_case("mp4") || value.eq_ignore_ascii_case("mov"))
    {
        return Err(VideoError::NotLocalVideo);
    }
    #[cfg(windows)]
    if is_special_windows_path(path) {
        return Err(VideoError::NotLocalVideo);
    }
    let absolute = path.canonicalize().map_err(VideoError::Source)?;
    #[cfg(windows)]
    if is_special_windows_path(&absolute) {
        return Err(VideoError::NotLocalVideo);
    }
    if !absolute.metadata().map_err(VideoError::Source)?.is_file() {
        return Err(VideoError::NotLocalVideo);
    }
    Ok(absolute)
}

#[cfg(windows)]
fn is_special_windows_path(path: &Path) -> bool {
    use std::path::{Component, Prefix};

    matches!(
        path.components().next(),
        Some(Component::Prefix(prefix))
            if !matches!(prefix.kind(), Prefix::Disk(..) | Prefix::VerbatimDisk(..))
    )
}

#[cfg(test)]
mod tests {
    use super::{MAX_DECODE_PIXELS, square_pixel_dimensions};

    #[test]
    fn square_pixel_conversion_preserves_ratio_within_the_pixel_budget() {
        assert_eq!(
            square_pixel_dimensions((192, 128), (2, 1)),
            Some((384, 128))
        );
        assert_eq!(
            square_pixel_dimensions((192, 128), (3, 4)),
            Some((192, 171))
        );
        assert_eq!(
            square_pixel_dimensions((4096, 4096), (1, 1)),
            Some((4096, 4096))
        );
        let (width, height) = square_pixel_dimensions((4096, 4096), (4, 1)).unwrap();
        assert_eq!((width, height), (8192, 2048));
        assert_eq!(u64::from(width) * u64::from(height), MAX_DECODE_PIXELS);
        assert_eq!(
            square_pixel_dimensions((4096, 4096), (1, 4)),
            Some((2048, 8192))
        );
        assert_eq!(square_pixel_dimensions((192, 128), (u32::MAX, 1)), None);
    }
}

use std::borrow::Cow;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

use image::RgbImage;

use super::{FULL_PAGE, LocalVideo, Perspective, Progress, Source, rectify, rotate};
use crate::{
    model::{FieldKey, NormalizedBox},
    ocr::{OcrEngine, OcrError, OcrReading},
};

const NEARBY_MS: u64 = 125;
const MAX_FRAME_DISTANCE_MS: u64 = 375;
const FULL_FRAME: NormalizedBox = NormalizedBox {
    x: 0.0,
    y: 0.0,
    width: 1.0,
    height: 1.0,
};

pub(super) struct FieldResult {
    pub key: FieldKey,
    pub region: NormalizedBox,
    pub raw: Option<String>,
    pub candidate: Option<String>,
}

#[derive(Clone, Copy)]
pub(super) struct Target {
    pub key: FieldKey,
    pub region: NormalizedBox,
    // Template positions are on the corrected paper. User boxes are on the rotated frame.
    pub on_frame: bool,
}

pub(super) struct Scan {
    pub layout_keys: Vec<FieldKey>,
    pub regional: Vec<Target>,
}

struct Images<'a> {
    rotated: Cow<'a, RgbImage>,
    paper: Option<RgbImage>,
}

impl<'a> Images<'a> {
    fn new(frame: &'a RgbImage, source: Source, use_template: bool) -> Self {
        let rotated = if source.quarter_turns == 0 {
            Cow::Borrowed(frame)
        } else {
            Cow::Owned(rotate(frame, source.quarter_turns))
        };
        let paper = (use_template && source.corners != FULL_PAGE)
            .then(|| rectify(&rotated, source.corners));
        Self { rotated, paper }
    }

    fn for_target(&self, target: &Target) -> &RgbImage {
        if target.on_frame {
            &self.rotated
        } else {
            self.paper.as_ref().unwrap_or(&self.rotated)
        }
    }
}

pub(super) fn run(
    engine: &OcrEngine,
    frame: &RgbImage,
    video: &LocalVideo,
    source: Source,
    suggestions: &[Source],
    scan: &Scan,
    work: (&AtomicBool, &Mutex<Progress>),
) -> Result<(Vec<FieldResult>, usize), String> {
    let (cancel, progress) = work;
    video.assert_unchanged()?;
    let use_template =
        !scan.layout_keys.is_empty() || scan.regional.iter().any(|target| !target.on_frame);
    let selected = Images::new(frame, source, use_template);
    let transform = Perspective::new(source.corners);
    let mut fields = Vec::with_capacity(scan.layout_keys.len() + scan.regional.len());
    let mut failures = 0;
    if !scan.layout_keys.is_empty() {
        if let Ok(mut state) = progress.lock() {
            state.suffix = "正在定位票面欄位".into();
        }
        let paper = selected.paper.as_ref().unwrap_or(&selected.rotated);
        match engine.recognize_layout(paper, &scan.layout_keys, cancel) {
            Ok(candidates) => {
                for (key, candidate) in candidates {
                    if let Some(region) = transform.region_to_source(candidate.region) {
                        fields.push(FieldResult {
                            key,
                            region,
                            raw: None,
                            candidate: Some(candidate.value),
                        });
                    }
                }
            }
            Err(OcrError::Cancelled) => return Err(OcrError::Cancelled.to_string()),
            Err(_) => failures += 1,
        }
    }
    let targets: Vec<_> = scan
        .regional
        .iter()
        .copied()
        .filter(|target| !fields.iter().any(|field| field.key == target.key))
        .collect();
    let nearby = if targets.is_empty() {
        None
    } else {
        sharper_neighbor(
            frame,
            &selected,
            video,
            source,
            suggestions,
            &targets,
            cancel,
        )?
    };
    let sharper = nearby
        .as_ref()
        .map(|(frame, suitable)| (Images::new(frame, source, use_template), suitable));
    for (index, target) in targets.iter().enumerate() {
        let base = recognize(engine, selected.for_target(target), target, cancel);
        let alternate = sharper.as_ref().and_then(|(image, suitable)| {
            suitable[index].then(|| recognize(engine, image.for_target(target), target, cancel))
        });
        if cancel.load(Ordering::Relaxed) {
            return Err(OcrError::Cancelled.to_string());
        }
        failures += usize::from(base.is_err());
        let base = base.ok().flatten();
        let alternate = alternate.and_then(Result::ok).flatten();
        let base_value = base
            .as_ref()
            .and_then(|reading| reading.field_candidate(target.key));
        let alternate_value = alternate
            .as_ref()
            .and_then(|reading| reading.field_candidate(target.key));
        let (candidate, use_alternate) = select_value(
            base_value.as_ref().map(|candidate| candidate.value.clone()),
            alternate_value
                .as_ref()
                .map(|candidate| candidate.value.clone()),
        );
        let selected_value = if use_alternate {
            alternate_value
        } else {
            base_value
        };
        let region = selected_value.map_or(target.region, |candidate| candidate.region);
        let source_region = |region| {
            if target.on_frame {
                Some(region)
            } else {
                transform.region_to_source(region)
            }
        };
        if let Some(region) = source_region(region).or_else(|| source_region(target.region)) {
            fields.push(FieldResult {
                key: target.key,
                region,
                raw: if use_alternate {
                    alternate
                } else {
                    base.or(alternate)
                }
                .map(|reading| reading.raw_text),
                candidate,
            });
        }
        if let Ok(mut state) = progress.lock() {
            *state = Progress {
                completed: index + 1,
                total: Some(targets.len()),
                suffix: format!("已處理 {} / {} 欄", index + 1, targets.len()),
            };
        }
    }
    video.assert_unchanged()?;
    Ok((fields, failures))
}

fn recognize(
    engine: &OcrEngine,
    frame: &RgbImage,
    target: &Target,
    cancel: &AtomicBool,
) -> Result<Option<OcrReading>, OcrError> {
    let reading = engine.recognize_field(frame, target.region, cancel)?;
    if reading
        .as_ref()
        .is_some_and(|reading| reading.field_candidate(target.key).is_some())
        || !OcrEngine::can_enlarge_field(frame, target.region)
    {
        return Ok(reading);
    }
    let original = match engine.recognize_field_original(frame, target.region, cancel) {
        Err(OcrError::Inference) if reading.is_some() => return Ok(reading),
        result => result?,
    };
    Ok(
        if original
            .as_ref()
            .is_some_and(|reading| reading.field_candidate(target.key).is_some())
        {
            original
        } else {
            reading.or(original)
        },
    )
}

fn select_value(base: Option<String>, alternate: Option<String>) -> (Option<String>, bool) {
    match (base, alternate) {
        (Some(base), Some(alternate)) if base != alternate => (None, false),
        (None, Some(alternate)) => (Some(alternate), true),
        (base, _) => (base, false),
    }
}

fn sharper_neighbor(
    frame: &RgbImage,
    selected: &Images<'_>,
    video: &LocalVideo,
    source: Source,
    suggestions: &[Source],
    targets: &[Target],
    cancel: &AtomicBool,
) -> Result<Option<(RgbImage, Vec<bool>)>, String> {
    let time = source.timestamp_ms;
    let mut times: Vec<_> = suggestions
        .iter()
        .map(|source| source.timestamp_ms)
        .filter(|&other| other != time && other.abs_diff(time) <= MAX_FRAME_DISTANCE_MS)
        .collect();
    times.extend([
        time.saturating_sub(NEARBY_MS),
        time.saturating_add(NEARBY_MS),
    ]);
    times.sort_by_key(|&other| (time.abs_diff(other), other));
    times.dedup();
    let sharpness: Vec<_> = targets
        .iter()
        .map(|target| OcrEngine::field_sharpness(selected.for_target(target), target.region))
        .collect();
    let mut best = None;
    let mut best_count = 0;
    let mut last_time = None;
    for requested in times.into_iter().filter(|&other| other != time).take(2) {
        if cancel.load(Ordering::Relaxed) {
            return Err(OcrError::Cancelled.to_string());
        }
        let Ok(other) = video.capture(requested, cancel) else {
            continue;
        };
        if other.timestamp_ms == time
            || Some(other.timestamp_ms) == last_time
            || other.timestamp_ms.abs_diff(time) > MAX_FRAME_DISTANCE_MS
            || !similar_area(frame, &other.image, FULL_FRAME)
        {
            continue;
        }
        last_time = Some(other.timestamp_ms);
        let reference = Images::new(
            &other.image,
            source,
            targets.iter().any(|target| !target.on_frame),
        );
        let suitable: Vec<_> = targets
            .iter()
            .zip(&sharpness)
            .map(|(target, base)| {
                let original = selected.for_target(target);
                let alternate = reference.for_target(target);
                base.zip(OcrEngine::field_sharpness(alternate, target.region))
                    .is_some_and(|(base, other)| other > base * 1.25)
                    && similar_area(original, alternate, target.region)
            })
            .collect();
        let count = suitable.iter().filter(|&&accepted| accepted).count();
        if count > best_count {
            best = Some((other.image, suitable));
            best_count = count;
        }
    }
    Ok(best)
}

// Reject switches to another paper, movement, and local changes such as a different
// digit. A per-tile limit prevents one changed area from vanishing in the page mean.
fn similar_area(first: &RgbImage, second: &RgbImage, region: NormalizedBox) -> bool {
    if first.dimensions() != second.dimensions() || first.is_empty() || !region.is_valid() {
        return false;
    }
    let (width, height) = (first.width() as f32, first.height() as f32);
    let mut sum = 0;
    for tile_y in 0..8 {
        for tile_x in 0..8 {
            let mut difference = 0;
            for row in 0..8 {
                let y = (height
                    * (region.y + region.height * ((tile_y * 8 + row) as f32 + 0.5) / 64.0))
                    as u32;
                for col in 0..8 {
                    let x = (width
                        * (region.x + region.width * ((tile_x * 8 + col) as f32 + 0.5) / 64.0))
                        as u32;
                    let (x, y) = (x.min(first.width() - 1), y.min(first.height() - 1));
                    let channels = first
                        .get_pixel(x, y)
                        .0
                        .into_iter()
                        .zip(second.get_pixel(x, y).0);
                    difference += channels
                        .map(|(left, right)| u32::from(left.abs_diff(right)))
                        .sum::<u32>();
                }
            }
            if difference > 14 * 8 * 8 * 3 {
                return false;
            }
            sum += difference;
        }
    }
    sum <= 6 * 64 * 64 * 3
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::VideoRevision;
    use image::Rgb;
    use std::process::Command;

    #[test]
    fn selects_sharper_frame_from_a_synthetic_video_at_its_real_timestamp() {
        let directory = tempfile::tempdir().unwrap();
        let mut sharp = RgbImage::from_pixel(192, 128, Rgb([220; 3]));
        for x in (60..130).step_by(6) {
            for y in 47..78 {
                sharp.put_pixel(x, y, Rgb([201; 3]));
            }
        }
        let blurry = image::imageops::blur(&sharp, 1.7);
        for n in 0..4 {
            let frame = if n < 2 { &blurry } else { &sharp };
            frame
                .save(directory.path().join(format!("mock-{n}.png")))
                .unwrap();
        }
        let path = directory.path().join("mock-nearby.mp4");
        let status = Command::new("ffmpeg")
            .current_dir(directory.path())
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-framerate",
                "10",
                "-i",
                "mock-%d.png",
                "-c:v",
                "libx264",
                "-crf",
                "0",
                "-pix_fmt",
                "yuv444p",
            ])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        let video = LocalVideo {
            revision: VideoRevision::read(&path).unwrap(),
            path,
        };
        let cancel = AtomicBool::new(false);
        let selected = video.capture(100, &cancel).unwrap();
        let source = Source::new(selected.timestamp_ms, None);
        let target = Target {
            key: FieldKey::BuyerTaxId,
            region: NormalizedBox::new(0.3, 0.35, 0.4, 0.3).unwrap(),
            on_frame: true,
        };
        let (frame, fields) = sharper_neighbor(
            &selected.image,
            &Images::new(&selected.image, source, false),
            &video,
            source,
            &[Source::new(200, None)],
            &[target],
            &cancel,
        )
        .unwrap()
        .expect("use the sharper aligned frame");
        assert_eq!(fields, [true]);
        assert_eq!(frame, video.capture(200, &cancel).unwrap().image);
    }

    #[test]
    fn rejects_neighbor_with_a_locally_changed_field() {
        let source = RgbImage::from_pixel(384, 256, Rgb([225, 226, 228]));
        let mut neighbor = RgbImage::from_pixel(384, 256, Rgb([223, 224, 226]));
        let region = NormalizedBox::new(0.25, 0.25, 0.25, 0.2).unwrap();
        assert!(similar_area(&source, &neighbor, region));
        for y in 75..105 {
            for x in 110..116 {
                neighbor.put_pixel(x, y, Rgb([28, 38, 70]));
            }
        }
        assert!(!similar_area(&source, &neighbor, region));
    }

    #[test]
    fn only_uses_a_neighbor_as_fallback_and_leaves_conflicting_readings_empty() {
        let selected = "00001234".to_string();
        let neighbor = "00001235".to_string();
        assert_eq!(
            select_value(Some(selected.clone()), Some(neighbor.clone())),
            (None, false)
        );
        assert_eq!(
            select_value(None, Some(neighbor.clone())),
            (Some(neighbor), true)
        );
        assert_eq!(
            select_value(Some(selected.clone()), Some(selected.clone())),
            (Some(selected), false)
        );
    }
}

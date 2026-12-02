use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

use image::{Rgb, RgbImage};
use invoice_capture::video::{VideoError, analyze_video, capture_frame, preview_video};
use tempfile::TempDir;

const WIDTH: u32 = 192;
const HEIGHT: u32 = 128;

#[test]
fn hevc_stable_intervals_preserve_first_last_same_template_and_revisit() {
    let temp = TempDir::new().unwrap();
    let video = page_turn_fixture(temp.path());
    let original = std::fs::read(&video).unwrap();
    let cancel = AtomicBool::new(false);
    let mut timestamps = Vec::new();
    let analysis = analyze_video(&video, &cancel, |progress| {
        timestamps.push(progress.timestamp_ms);
        assert_eq!(progress.duration_ms, Some(3_700));
    })
    .unwrap();

    assert!(timestamps.windows(2).all(|pair| pair[0] <= pair[1]));
    assert_eq!(analysis.duration_ms, Some(3_700));
    assert_eq!(analysis.candidates.len(), 4, "{:?}", analysis.candidates);
    let ranges = [0..=800, 1_000..=1_800, 1_900..=2_800, 3_000..=3_600];
    for (candidate, expected_range) in analysis.candidates.iter().zip(ranges) {
        assert!(expected_range.contains(&candidate.start_ms));
        assert!(expected_range.contains(&candidate.end_ms));
        assert!(expected_range.contains(&candidate.best.timestamp_ms));
        assert!(candidate.best.paper_quad.is_some());
        assert!(!candidate.alternatives.is_empty());
        assert!(candidate.alternatives.len() <= 2);
        assert!(candidate.alternatives.iter().all(|frame| {
            expected_range.contains(&frame.timestamp_ms) && frame.score <= candidate.best.score
        }));
        let retrieved = capture_frame(&video, candidate.best.timestamp_ms, &cancel).unwrap();
        assert_eq!(retrieved.timestamp_ms, candidate.best.timestamp_ms);
        assert_eq!(retrieved.image.dimensions(), (WIDTH, HEIGHT));
    }
    assert_eq!(
        analysis.candidates[2].suspected_duplicate_of,
        Some(analysis.candidates[0].id)
    );
    // The different serial area doesn't cause the similar printed layout to be removed.
    assert_ne!(analysis.candidates[0].id, analysis.candidates[1].id);
    assert_eq!(analysis.candidates[1].suspected_duplicate_of, None);
    assert_eq!(std::fs::read(video).unwrap(), original);
}

#[test]
fn rotated_mov_manual_seek_returns_source_pts_and_display_orientation() {
    let temp = TempDir::new().unwrap();
    let base = temp.path().join("base.mp4");
    let rotated = temp.path().join("旋轉不定幀率.MOV");
    let mut image = invoice_image(0);
    for y in 2..15 {
        for x in 2..15 {
            image.put_pixel(x, y, Rgb([255, 0, 0]));
        }
    }
    encode_frames(&base, std::iter::repeat_n(&image, 30), false, true);
    rotate_metadata(&base, &rotated, "90");

    let cancel = AtomicBool::new(false);
    let frame = capture_frame(&rotated, 120, &cancel).unwrap();
    assert_eq!(frame.timestamp_ms, 133);
    assert_eq!(frame.image.dimensions(), (HEIGHT, WIDTH));
    let marker = frame.image.get_pixel(8, WIDTH - 1 - 8);
    assert!(
        marker[0] > 190 && marker[1] < 45 && marker[2] < 45,
        "{marker:?}"
    );
    let mut preview = None;
    preview_video(&rotated, 120, &cancel, |frame| {
        preview = Some(frame);
        false
    })
    .unwrap();
    let preview = preview.unwrap();
    assert_eq!(preview.timestamp_ms, frame.timestamp_ms);
    assert_eq!(preview.image.dimensions(), (720, 540));
    assert_eq!(*preview.image.get_pixel(170, 515), Rgb([0, 0, 0]));
    let marker = preview.image.get_pixel(202, 515);
    assert!(
        marker[0] > 190 && marker[1] < 45 && marker[2] < 45,
        "{marker:?}"
    );
    let analysis = analyze_video(&rotated, &cancel, |_| {}).unwrap();
    assert_eq!(analysis.candidates.len(), 1);
    assert_eq!(analysis.candidates[0].start_ms, 0);
    assert!(analysis.candidates[0].end_ms > 700);
}

#[test]
fn anamorphic_mp4_and_rotated_mov_match_capture_geometry_and_pts() {
    let temp = TempDir::new().unwrap();
    let cases = [
        ("2/1", (384, 128), (720, 240)),
        ("3/4", (192, 171), (608, 540)),
        ("1/64", (192, 8192), (13, 540)),
        ("64/1", (12288, 128), (720, 8)),
    ];
    for (index, (sar, capture_size, preview_size)) in cases.into_iter().enumerate() {
        let path = temp.path().join(format!("合成非方形像素-{index}.mp4"));
        encode_sample_aspect_fixture(&path, sar);
        assert_display_geometry(&path, capture_size, preview_size, sar == "2/1");
    }

    let base = temp.path().join("合成非方形像素-0.mp4");
    for (angle, capture_size, preview_size) in [
        ("90", (128, 384), (180, 540)),
        ("180", (384, 128), (720, 240)),
        ("270", (128, 384), (180, 540)),
    ] {
        let path = temp.path().join(format!("合成非方形像素旋轉-{angle}.mov"));
        rotate_metadata(&base, &path, angle);
        assert_display_geometry(&path, capture_size, preview_size, true);
    }
}

fn assert_display_geometry(
    path: &Path,
    capture_size: (u32, u32),
    preview_size: (u32, u32),
    check_square: bool,
) {
    let cancel = AtomicBool::new(false);
    let mut preview = None;
    preview_video(path, 120, &cancel, |frame| {
        preview = Some(frame);
        false
    })
    .unwrap();
    let preview = preview.unwrap();
    assert_eq!(preview.timestamp_ms, 133);
    let captured = capture_frame(path, preview.timestamp_ms, &cancel).unwrap();
    assert_eq!(captured.timestamp_ms, preview.timestamp_ms);
    assert_eq!(captured.image.dimensions(), capture_size);
    assert_eq!(preview.image.dimensions(), (720, 540));
    let (left, top, width, height) = color_bounds(&preview.image, |rgb| rgb != [0, 0, 0]);
    assert_eq!((width, height), preview_size);
    assert_eq!((left, top), ((720 - width) / 2, (540 - height) / 2));
    if check_square {
        for image in [&captured.image, &preview.image] {
            let (_, _, width, height) =
                color_bounds(image, |[r, g, b]| r > 180 && g < 60 && b < 60);
            assert!(
                width >= 20 && width.abs_diff(height) <= 2,
                "{width}×{height}"
            );
        }
    }
}

fn color_bounds(image: &RgbImage, matches_color: impl Fn([u8; 3]) -> bool) -> (u32, u32, u32, u32) {
    let mut left = image.width();
    let mut top = image.height();
    let mut right = 0;
    let mut bottom = 0;
    for (x, y, rgb) in image.enumerate_pixels() {
        if matches_color(rgb.0) {
            left = left.min(x);
            top = top.min(y);
            right = right.max(x);
            bottom = bottom.max(y);
        }
    }
    assert!(left <= right && top <= bottom, "expected visible pixels");
    (left, top, right - left + 1, bottom - top + 1)
}

#[test]
fn preview_stream_seeks_samples_source_pts_and_stops() {
    let temp = TempDir::new().unwrap();
    let video = page_turn_fixture(temp.path());
    let cancel = AtomicBool::new(false);
    let mut timestamps = Vec::new();
    preview_video(&video, 1_035, &cancel, |frame| {
        timestamps.push(frame.timestamp_ms);
        timestamps.len() < 4
    })
    .unwrap();
    assert_eq!(timestamps, [1_067, 1_133, 1_200, 1_267]);
    let captured = capture_frame(&video, timestamps[0], &cancel).unwrap();
    assert_eq!(captured.timestamp_ms, timestamps[0]);
    assert_eq!(captured.image.dimensions(), (WIDTH, HEIGHT));

    let mut tail = Vec::new();
    preview_video(&video, 3_600, &cancel, |frame| {
        tail.push(frame.timestamp_ms);
        true
    })
    .unwrap();
    assert_eq!(tail, [3_600, 3_667]);
    assert!(matches!(
        preview_video(&video, 4_000, &cancel, |_| unreachable!()),
        Err(VideoError::FrameUnavailable)
    ));

    assert!(matches!(
        preview_video(&video, 0, &cancel, |_| {
            cancel.store(true, Ordering::Relaxed);
            true
        }),
        Err(VideoError::Cancelled)
    ));
    let moved = temp.path().join("合成已停止預覽.mp4");
    std::fs::rename(video, &moved).unwrap();
    cancel.store(false, Ordering::Relaxed);
    assert_eq!(capture_frame(&moved, 0, &cancel).unwrap().timestamp_ms, 0);
}

#[test]
fn cancellation_after_decoding_start_releases_source_for_reuse() {
    let temp = TempDir::new().unwrap();
    let video = page_turn_fixture(temp.path());
    let cancel = AtomicBool::new(false);
    let result = analyze_video(&video, &cancel, |progress| {
        if progress.timestamp_ms >= 400 {
            cancel.store(true, Ordering::Relaxed);
        }
    });
    assert!(matches!(result, Err(VideoError::Cancelled)));
    let moved = temp.path().join("重新命名.mp4");
    std::fs::rename(video, &moved).unwrap();
    cancel.store(false, Ordering::Relaxed);
    assert_eq!(capture_frame(&moved, 0, &cancel).unwrap().timestamp_ms, 0);
}

#[test]
fn handles_empty_candidate_set_and_rejects_bad_media() {
    let temp = TempDir::new().unwrap();
    let dark = temp.path().join("dark.mp4");
    let background = RgbImage::from_pixel(WIDTH, HEIGHT, Rgb([25, 30, 35]));
    encode_frames(&dark, std::iter::repeat_n(&background, 30), false, false);
    let cancel = AtomicBool::new(false);
    assert!(
        analyze_video(&dark, &cancel, |_| {})
            .unwrap()
            .candidates
            .is_empty()
    );
    assert!(matches!(
        capture_frame(&dark, 2_000, &cancel),
        Err(VideoError::FrameUnavailable)
    ));

    let private_marker = "MOCK_PRIVATE_SOURCE_MARKER";
    let invalid = temp.path().join(format!("{private_marker}.mov"));
    std::fs::write(&invalid, b"not a MOV").unwrap();
    let error = analyze_video(&invalid, &cancel, |_| {}).unwrap_err();
    assert!(matches!(error, VideoError::Decode(_)));
    assert!(!error.to_string().contains(private_marker));
    assert!(!format!("{error:?}").contains(private_marker));
    assert!(matches!(
        analyze_video(
            Path::new("https://example.invalid/input.mov"),
            &cancel,
            |_| {}
        ),
        Err(VideoError::Source(_) | VideoError::NotLocalVideo)
    ));
}

fn page_turn_fixture(directory: &Path) -> PathBuf {
    let path = directory.join("合成翻頁測試.mp4");
    let first = invoice_image(0);
    let second = invoice_image(1);
    let last = invoice_image(2);
    let turning = RgbImage::from_pixel(WIDTH, HEIGHT, Rgb([33, 30, 29]));
    let footage = [
        (&first, 25),
        (&turning, 5),
        (&second, 27),
        // An immediate cut between similar templates must also split the run.
        (&first, 30),
        (&turning, 3),
        (&last, 21),
    ];
    encode_frames(
        &path,
        footage
            .into_iter()
            .flat_map(|(frame, count)| std::iter::repeat_n(frame, count)),
        true,
        false,
    );
    path
}

fn encode_sample_aspect_fixture(path: &Path, sar: &str) {
    let status = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=white:s=192x128:r=30:d=1",
            "-filter_threads",
            "1",
            "-vf",
            &format!(
                "select=not(mod(n\\,3))+not(mod(n\\,4)),\
                 drawbox=x=30:y=40:w=24:h=48:color=red:t=fill,setsar={sar}"
            ),
            "-fps_mode",
            "vfr",
            "-c:v",
            "libx264",
            "-threads",
            "1",
        ])
        .arg(path)
        .status()
        .unwrap();
    assert!(status.success());
}

fn rotate_metadata(input: &Path, output: &Path, angle: &str) {
    let status = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-display_rotation",
            angle,
            "-i",
        ])
        .arg(input)
        .args(["-c", "copy"])
        .arg(output)
        .status()
        .unwrap();
    assert!(status.success());
}

fn encode_frames<'a>(
    path: &Path,
    frames: impl Iterator<Item = &'a RgbImage>,
    hevc: bool,
    variable_frame_rate: bool,
) {
    let mut command = Command::new("ffmpeg");
    command.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgb24",
        "-video_size",
        "192x128",
        "-framerate",
        "30",
        "-i",
        "pipe:0",
        "-filter_threads",
        "1",
    ]);
    if variable_frame_rate {
        command.args([
            "-vf",
            "select=not(mod(n\\,3))+not(mod(n\\,4))",
            "-fps_mode",
            "vfr",
        ]);
    }
    if hevc {
        command.args([
            "-c:v",
            "libx265",
            "-preset",
            "ultrafast",
            "-x265-params",
            "pools=1:frame-threads=1:log-level=error",
            "-tag:v",
            "hvc1",
        ]);
    } else {
        command.args(["-c:v", "libx264", "-preset", "ultrafast"]);
    }
    let mut child = command
        .args(["-threads", "1", "-pix_fmt", "yuv420p"])
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("FFmpeg must be installed for video integration tests");
    let mut input = child.stdin.take().unwrap();
    for frame in frames {
        input.write_all(frame.as_raw()).unwrap();
    }
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn invoice_image(variation: u32) -> RgbImage {
    RgbImage::from_fn(WIDTH, HEIGHT, |x, y| {
        let paper = (20..174).contains(&x) && (14..115).contains(&y);
        let ruled = (31..164).contains(&x) && [46, 59, 72, 85, 98].contains(&y);
        let serial = (118..155).contains(&x)
            && (25..37).contains(&y)
            && (x / 3 + (y / 4) * variation).is_multiple_of(2 + variation);
        let handwriting =
            (42..105).contains(&x) && (65..82).contains(&y) && (x + 2 * y + variation * 7) % 17 < 3;
        if !paper {
            Rgb([32, 35, 35])
        } else if serial || ruled {
            Rgb([38, 38, 38])
        } else if handwriting {
            Rgb([40, 70, 134])
        } else {
            Rgb([237, 235, 232])
        }
    })
}

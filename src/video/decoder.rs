use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use super::{
    ANALYSIS_HEIGHT, ANALYSIS_WIDTH, MAX_DECODE_PIXELS, PREVIEW_HEIGHT, PREVIEW_WIDTH, VideoError,
    check_cancelled,
};

const ANALYSIS_FRAME_BYTES: usize = ANALYSIS_WIDTH * ANALYSIS_HEIGHT;
const PREVIEW_FRAME_BYTES: usize = PREVIEW_WIDTH as usize * PREVIEW_HEIGHT as usize * 3;
const MAX_PNG_BYTES: u64 = 4 * MAX_DECODE_PIXELS + 1_048_576;
const POLL_INTERVAL: Duration = Duration::from_millis(25);
const MAX_LOG_LINE_BYTES: usize = 8_192;

pub(super) enum Output {
    Analysis,
    Preview { timestamp_ms: u64 },
    Capture { timestamp_ms: u64 },
}

enum Notice {
    Duration(u64),
    Frame(FrameInfo),
}

pub(super) struct FrameInfo {
    pub(super) timestamp_ms: u64,
    pub(super) sample_aspect_ratio: (u32, u32),
}

pub(super) struct Decoder {
    child: Child,
    data: Option<Receiver<io::Result<Vec<u8>>>>,
    notices: Option<Receiver<Notice>>,
    data_worker: Option<JoinHandle<()>>,
    log_worker: Option<JoinHandle<()>>,
    duration_ms: Option<u64>,
}

impl Decoder {
    pub(super) fn start(path: &Path, output: Output) -> Result<Self, VideoError> {
        let mut command = ffmpeg();
        command.args([
            "-hide_banner",
            "-nostdin",
            "-nostats",
            "-loglevel",
            "info",
            "-xerror",
            "-copyts",
            "-start_at_zero",
            "-filter_threads",
            "1",
        ]);
        if let Output::Preview { timestamp_ms } | Output::Capture { timestamp_ms } = output {
            // Allow for the half-millisecond lost when a source PTS is rounded.
            let seek_us = timestamp_ms.saturating_mul(1000).saturating_sub(500);
            command.args([
                "-ss",
                &format!("{}.{:06}", seek_us / 1_000_000, seek_us % 1_000_000),
            ]);
        }
        command
            .args([
                "-f",
                "mov",
                "-protocol_whitelist",
                "file",
                "-enable_drefs",
                "0",
                "-use_absolute_path",
                "0",
                "-threads",
                "2",
                "-max_pixels",
            ])
            .arg(MAX_DECODE_PIXELS.to_string())
            .arg("-i")
            .arg(path)
            .args(["-map", "0:v:0", "-sn", "-dn", "-fps_mode", "passthrough"]);
        match output {
            Output::Analysis => {
                // Select only real frames. Timestamps survive variable frame rates.
                // FFmpeg applies the display matrix before this filter chain.
                command.args([
                    "-vf",
                    &format!(
                        "select=isnan(prev_selected_t)+gte(t-prev_selected_t+0.0001\\,0.10),scale={ANALYSIS_WIDTH}:{ANALYSIS_HEIGHT}:flags=area,format=gray,showinfo=checksum=0"
                    ),
                    "-threads:v",
                    "1",
                    "-f",
                    "rawvideo",
                ]);
            }
            Output::Preview { .. } => {
                // Sample existing PTS instead of duplicating or retiming frames.
                // Fit the display aspect ratio into a fixed-size RGB frame.
                command.args([
                    "-vf",
                    &format!(
                        "select=isnan(prev_selected_t)+gte(t-prev_selected_t+0.0001\\,1/15),\
                         scale=w='max(1,round(min({PREVIEW_WIDTH},{PREVIEW_HEIGHT}*dar)))':\
                         h='max(1,round(min({PREVIEW_HEIGHT},{PREVIEW_WIDTH}/dar)))':eval=frame,\
                         format=rgb24,setsar=1,pad={PREVIEW_WIDTH}:{PREVIEW_HEIGHT}:(ow-iw)/2:(oh-ih)/2:eval=frame,\
                         showinfo=checksum=0"
                    ),
                    "-threads:v",
                    "1",
                    "-f",
                    "rawvideo",
                ]);
            }
            Output::Capture { .. } => {
                command.args([
                    "-vf",
                    "format=rgb24,showinfo=checksum=0",
                    "-frames:v",
                    "1",
                    "-threads:v",
                    "1",
                    "-c:v",
                    "png",
                    "-f",
                    "image2pipe",
                ]);
            }
        }
        let child = command
            .arg("pipe:1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(VideoError::DecoderUnavailable)?;
        let mut decoder = Self {
            child,
            data: None,
            notices: None,
            data_worker: None,
            log_worker: None,
            duration_ms: None,
        };
        let (data_tx, data) = sync_channel(2);
        let (notice_tx, notices) = sync_channel(32);
        let stdout = decoder
            .child
            .stdout
            .take()
            .expect("FFmpeg stdout configured");
        let stderr = decoder
            .child
            .stderr
            .take()
            .expect("FFmpeg stderr configured");
        decoder.data = Some(data);
        decoder.notices = Some(notices);
        decoder.data_worker = Some(
            thread::Builder::new()
                .spawn(move || read_frames(stdout, data_tx, output))
                .map_err(VideoError::DecoderUnavailable)?,
        );
        decoder.log_worker = Some(
            thread::Builder::new()
                .spawn(move || read_notices(BufReader::new(stderr), notice_tx))
                .map_err(VideoError::DecoderUnavailable)?,
        );
        Ok(decoder)
    }

    pub(super) fn duration_ms(&self) -> Option<u64> {
        self.duration_ms
    }

    pub(super) fn next_frame(
        &mut self,
        cancel: &AtomicBool,
    ) -> Result<Option<(FrameInfo, Vec<u8>)>, VideoError> {
        let Some(data) = &self.data else {
            return Ok(None);
        };
        let Some(frame) = receive(data, cancel)? else {
            // Consume a duration even when FFmpeg returned no frames.
            while let Some(notice) = receive(self.notices.as_ref().unwrap(), cancel)? {
                self.record_notice(notice);
            }
            self.finish(cancel)?;
            return Ok(None);
        };
        let pixels = frame.map_err(|err| VideoError::Decode(err.to_string()))?;
        while let Some(notice) = receive(self.notices.as_ref().unwrap(), cancel)? {
            if let Some(frame) = self.record_notice(notice) {
                return Ok(Some((frame, pixels)));
            }
        }
        Err(VideoError::Decode("解碼器沒有回報影格時間".into()))
    }

    fn record_notice(&mut self, notice: Notice) -> Option<FrameInfo> {
        match notice {
            Notice::Duration(duration) => {
                self.duration_ms = Some(duration);
                None
            }
            Notice::Frame(frame) => Some(frame),
        }
    }

    fn finish(&mut self, cancel: &AtomicBool) -> Result<(), VideoError> {
        self.data.take();
        self.notices.take();
        let status = loop {
            check_cancelled(cancel)?;
            if let Some(status) = self
                .child
                .try_wait()
                .map_err(|err| VideoError::Decode(err.to_string()))?
            {
                break status;
            }
            thread::sleep(POLL_INTERVAL);
        };
        if status.success() {
            return Ok(());
        }
        // FFmpeg diagnostics can contain the source path and container metadata.
        Err(VideoError::Decode(format!("FFmpeg 結束狀態：{status}")))
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        self.data.take();
        self.notices.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(worker) = self.data_worker.take() {
            let _ = worker.join();
        }
        if let Some(worker) = self.log_worker.take() {
            let _ = worker.join();
        }
    }
}

fn ffmpeg() -> Command {
    let sibling = std::env::current_exe().ok().and_then(|path| {
        let name = if cfg!(windows) {
            "ffmpeg.exe"
        } else {
            "ffmpeg"
        };
        let path = path.parent()?.join(name);
        path.is_file().then_some(path)
    });
    let mut command = Command::new(sibling.as_deref().unwrap_or_else(|| Path::new("ffmpeg")));
    command.env_remove("FFREPORT").env("LC_ALL", "C");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;

        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

fn receive<T>(queue: &Receiver<T>, cancel: &AtomicBool) -> Result<Option<T>, VideoError> {
    loop {
        check_cancelled(cancel)?;
        match queue.recv_timeout(POLL_INTERVAL) {
            Ok(value) => return Ok(Some(value)),
            Err(RecvTimeoutError::Disconnected) => return Ok(None),
            Err(RecvTimeoutError::Timeout) => continue,
        }
    }
}

fn read_frames(input: impl Read, queue: SyncSender<io::Result<Vec<u8>>>, output: Output) {
    match output {
        Output::Analysis => read_raw_frames(input, queue, ANALYSIS_FRAME_BYTES),
        Output::Preview { .. } => read_raw_frames(input, queue, PREVIEW_FRAME_BYTES),
        Output::Capture { .. } => {
            let mut image = Vec::new();
            let result = input.take(MAX_PNG_BYTES + 1).read_to_end(&mut image);
            match result {
                Ok(0) => {}
                Ok(length) if length as u64 > MAX_PNG_BYTES => {
                    let err = io::Error::new(io::ErrorKind::InvalidData, "來源影格超過大小上限");
                    let _ = queue.send(Err(err));
                }
                Ok(_) => {
                    let _ = queue.send(Ok(image));
                }
                Err(err) => {
                    let _ = queue.send(Err(err));
                }
            }
        }
    }
}

fn read_raw_frames(
    mut input: impl Read,
    queue: SyncSender<io::Result<Vec<u8>>>,
    frame_bytes: usize,
) {
    loop {
        let mut frame = vec![0; frame_bytes];
        let result = match input.read(&mut frame[..1]) {
            Ok(0) => break,
            Ok(_) => input.read_exact(&mut frame[1..]).map(|()| frame),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => Err(err),
        };
        let failed = result.is_err();
        if queue.send(result).is_err() || failed {
            break;
        }
    }
}

fn read_notices(mut input: impl BufRead, queue: SyncSender<Notice>) {
    let mut line = Vec::new();
    let mut clock = None;
    while bounded_line(&mut input, &mut line).unwrap_or(false) {
        let decoded = String::from_utf8_lossy(&line);
        let line = decoded.trim();
        let notice = if let Some(duration) = line.strip_prefix("Duration: ") {
            parse_duration(duration).map(Notice::Duration)
        } else if line.starts_with("[Parsed_showinfo_") {
            if let Some((_, base)) = line.split_once("config in time_base: ") {
                clock = parse_time_base(base);
            }
            line.split_once(" pts:")
                .and_then(|(_, ticks)| timestamp_from_ticks(ticks, clock))
                .map(|timestamp_ms| {
                    Notice::Frame(FrameInfo {
                        timestamp_ms,
                        sample_aspect_ratio: sample_aspect_ratio(line).unwrap_or((1, 1)),
                    })
                })
        } else {
            None
        };
        if notice.is_some_and(|notice| queue.send(notice).is_err()) {
            break;
        }
    }
}

fn bounded_line(input: &mut impl BufRead, line: &mut Vec<u8>) -> io::Result<bool> {
    line.clear();
    loop {
        let buffer = input.fill_buf()?;
        if buffer.is_empty() {
            return Ok(!line.is_empty());
        }
        let newline = buffer.iter().position(|&byte| byte == b'\n');
        let to_consume = newline.map_or(buffer.len(), |index| index + 1);
        let to_copy = to_consume.min(MAX_LOG_LINE_BYTES - line.len());
        line.extend_from_slice(&buffer[..to_copy]);
        input.consume(to_consume);
        if newline.is_some() {
            return Ok(true);
        }
    }
}

fn parse_duration(value: &str) -> Option<u64> {
    let clock = value.split_once(',')?.0;
    let mut parts = clock.split(':');
    let hours = parts.next()?.parse::<u64>().ok()?;
    let minutes = parts.next()?.parse::<u64>().ok()?;
    let seconds = parts.next()?.parse::<f64>().ok()?;
    seconds.is_finite().then(|| {
        hours
            .saturating_mul(3_600_000)
            .saturating_add(minutes.saturating_mul(60_000))
            .saturating_add((seconds * 1000.0).round() as u64)
    })
}

fn parse_time_base(input: &str) -> Option<(i128, i128)> {
    let (num, den) = input.split_once(',')?.0.split_once('/')?;
    let numerator = num.parse::<i128>().ok()?;
    let denominator = den.parse::<i128>().ok()?;
    (numerator > 0 && denominator > 0).then_some((numerator, denominator))
}

fn sample_aspect_ratio(line: &str) -> Option<(u32, u32)> {
    let ratio = line.split_once(" sar:")?.1.split_whitespace().next()?;
    let (num, den) = ratio.split_once('/')?;
    let numerator = num.parse().ok()?;
    let denominator = den.parse().ok()?;
    (numerator > 0 && denominator > 0).then_some((numerator, denominator))
}

fn timestamp_from_ticks(input: &str, clock: Option<(i128, i128)>) -> Option<u64> {
    let ticks = input.split_whitespace().next()?.parse::<i64>().ok()?;
    let (numerator, denominator) = clock?;
    let ms = i128::from(ticks)
        .saturating_mul(numerator)
        .saturating_mul(1000);
    Some((ms.saturating_add(denominator / 2) / denominator).clamp(0, i128::from(u64::MAX)) as u64)
}

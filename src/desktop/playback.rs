use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Instant;

use super::{
    ACTION, Arc, AtomicBool, CapturedFrame, Duration, JoinHandle, LocalVideo, MUTED, Ordering,
    PENDING, RichText, egui, thread, to_color_image, video,
};

#[derive(Clone, Copy)]
pub(super) enum Action {
    Return,
    Add(u64),
    Replace(u64),
}

pub(super) struct VideoReview {
    position_ms: u64,
    duration_ms: Option<u64>,
    ready: bool,
    reached_end: bool,
    frame: Option<(u64, egui::TextureHandle)>,
    worker: Option<Worker>,
    error: Option<String>,
}

impl VideoReview {
    pub(super) fn open(
        context: &egui::Context,
        source: &LocalVideo,
        duration_ms: Option<u64>,
        position_ms: u64,
    ) -> Self {
        let mut review = Self {
            position_ms,
            duration_ms,
            ready: false,
            reached_end: false,
            frame: None,
            worker: None,
            error: None,
        };
        review.start(context, source, false);
        review
    }

    fn start(&mut self, context: &egui::Context, source: &LocalVideo, playing: bool) {
        self.stop();
        self.ready = false;
        self.reached_end = false;
        self.error = None;
        self.worker = Some(Worker::start(
            context.clone(),
            source.clone(),
            self.position_ms,
            self.duration_ms,
            playing,
        ));
    }

    fn stop(&mut self) {
        drop(self.worker.take());
    }

    fn poll(&mut self, context: &egui::Context) {
        let Some(worker) = &self.worker else { return };
        match worker.frames.try_recv() {
            Ok(frame) => {
                self.position_ms = frame.timestamp_ms;
                let image = to_color_image(&frame.image);
                if let Some((time, texture)) = &mut self.frame {
                    *time = frame.timestamp_ms;
                    texture.set(image, egui::TextureOptions::LINEAR);
                } else {
                    self.frame = Some((
                        frame.timestamp_ms,
                        context.load_texture("film-review", image, egui::TextureOptions::LINEAR),
                    ));
                }
                self.ready = true;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                let mut worker = self.worker.take().expect("active video preview worker");
                if let Some(handle) = worker.handle.take() {
                    match handle.join() {
                        Ok(Ok(())) => self.reached_end = worker.playing,
                        Ok(Err(error)) => {
                            self.ready = false;
                            self.error = Some(error);
                        }
                        Err(_) => {
                            self.ready = false;
                            self.error = Some("影片預覽意外停止，請重新選擇時間。".into());
                        }
                    }
                }
            }
        }
    }

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        source: &LocalVideo,
        enabled: bool,
        can_replace: bool,
    ) -> Option<Action> {
        let context = ui.ctx().clone();
        self.poll(&context);
        let playing = self.worker.as_ref().is_some_and(|worker| worker.playing);
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            ui.heading("影片擷取");
            if ui
                .add_enabled(enabled, egui::Button::new("返回欄位覆核"))
                .clicked()
            {
                action = Some(Action::Return);
            }
            let label = if playing { "暫停" } else { "播放" };
            if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                if playing {
                    self.stop();
                } else {
                    if self.reached_end {
                        self.position_ms = 0;
                    }
                    self.start(&context, source, true);
                }
            }
            let capture = self.frame.as_ref().map(|(timestamp, _)| *timestamp);
            if let Some(time) = capture.filter(|_| self.ready) {
                let label = RichText::new("擷取為新頁")
                    .strong()
                    .color(egui::Color32::from_rgb(10, 31, 38));
                if ui
                    .add_enabled(enabled, egui::Button::new(label).fill(ACTION))
                    .clicked()
                {
                    action = Some(Action::Add(time));
                }
                if ui
                    .add_enabled(enabled && can_replace, egui::Button::new("替換選取頁"))
                    .clicked()
                {
                    action = Some(Action::Replace(time));
                }
            } else {
                ui.add_enabled(false, egui::Button::new("擷取為新頁"));
                ui.add_enabled(false, egui::Button::new("替換選取頁"));
            }
        });
        if action.is_some() {
            self.stop();
        }

        ui.horizontal_wrapped(|ui| {
            let mut position = self.position_ms;
            if let Some(duration) = self.duration_ms.filter(|duration| *duration > 0) {
                ui.spacing_mut().slider_width = (ui.available_width() - 180.0).max(100.0);
                let response = ui.add_enabled(
                    enabled,
                    egui::Slider::new(&mut position, 0..=duration)
                        .show_value(false)
                        .clamping(egui::SliderClamping::Always),
                );
                if response.changed() {
                    self.stop();
                    self.ready = false;
                    self.position_ms = position;
                    if !response.dragged() && !response.drag_stopped() {
                        self.start(&context, source, false);
                    }
                }
                if response.drag_stopped() {
                    self.start(&context, source, false);
                }
                ui.label(
                    RichText::new(format!("{} / {}", clock(self.position_ms), clock(duration)))
                        .monospace()
                        .color(MUTED),
                );
            } else {
                let mut seconds = position as f64 / 1000.0;
                if ui
                    .add_enabled(
                        enabled,
                        egui::DragValue::new(&mut seconds)
                            .range(0.0..=f64::MAX)
                            .fixed_decimals(3)
                            .suffix(" 秒"),
                    )
                    .changed()
                {
                    self.position_ms = (seconds * 1000.0).round() as u64;
                    self.start(&context, source, false);
                }
                ui.label("來源影片時間");
            }
            if let Some(error) = &self.error {
                ui.label(RichText::new(error).color(PENDING));
            } else if self.worker.is_some() && !self.ready {
                ui.spinner();
            }
        });

        if let Some((_, texture)) = &self.frame {
            let size = texture.size_vec2();
            let scale = (ui.available_width() / size.x)
                .min(ui.available_height() / size.y)
                .max(0.01);
            ui.vertical_centered(|ui| {
                ui.image((texture.id(), size * scale));
            });
        }
        action
    }
}

struct Worker {
    playing: bool,
    frames: Receiver<CapturedFrame>,
    cancel: Arc<AtomicBool>,
    handle: Option<JoinHandle<Result<(), String>>>,
}

impl Worker {
    fn start(
        context: egui::Context,
        source: LocalVideo,
        position_ms: u64,
        duration_ms: Option<u64>,
        playing: bool,
    ) -> Self {
        let (sender, frames) = mpsc::sync_channel(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let token = Arc::clone(&cancel);
        let handle = thread::spawn(move || {
            let result = (|| {
                source.assert_unchanged()?;
                let mut beginning = None;
                let result = video::preview_video(&source.path, position_ms, &token, |frame| {
                    if playing {
                        let (first_pts, wall_time) =
                            *beginning.get_or_insert_with(|| (frame.timestamp_ms, Instant::now()));
                        let elapsed =
                            Duration::from_millis(frame.timestamp_ms.saturating_sub(first_pts));
                        while let Some(remaining) = elapsed
                            .checked_sub(wall_time.elapsed())
                            .filter(|time| !time.is_zero())
                        {
                            if token.load(Ordering::Relaxed) {
                                return false;
                            }
                            thread::sleep(remaining.min(Duration::from_millis(15)));
                        }
                    }
                    if token.load(Ordering::Relaxed) {
                        return false;
                    }
                    let _ = sender.try_send(frame);
                    context.request_repaint();
                    playing
                });
                if matches!(result, Err(video::VideoError::FrameUnavailable))
                    && duration_ms
                        .is_some_and(|duration| duration.saturating_sub(position_ms) < 1_000)
                {
                    // Container duration can extend past the last video PTS (for example, when audio is longer).
                    let mut tail = None;
                    video::preview_video(
                        &source.path,
                        position_ms.saturating_sub(1_000),
                        &token,
                        |frame| {
                            tail = Some(frame);
                            true
                        },
                    )
                    .map_err(|error| error.to_string())?;
                    if let Some(frame) = tail {
                        let _ = sender.try_send(frame);
                    }
                } else {
                    result.map_err(|error| error.to_string())?;
                }
                source.assert_unchanged()
            })();
            drop(sender);
            context.request_repaint();
            result
        });
        Self {
            playing,
            frames,
            cancel,
            handle: Some(handle),
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn clock(ms: u64) -> String {
    format!(
        "{:02}:{:02}.{:03}",
        ms / 60_000,
        (ms / 1000) % 60,
        ms % 1000
    )
}

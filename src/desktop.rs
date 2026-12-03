use std::{
    collections::{BTreeMap, VecDeque},
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, SystemTime},
};

use eframe::egui::{self, Color32, Pos2, Rect, RichText, Stroke, Vec2};
use image::{RgbImage, imageops};

use crate::{
    model::{
        CopyRole, FieldKey, FieldValue, InvoiceKind, InvoicePage, NormalizedBox, ReviewStatus,
        SourceStamp,
    },
    ocr::{
        self, DuplicateDecision, InvoiceIdentity, PaperAppearance, PaperRelationship, TotalsCheck,
    },
    pdf::{self, InvoiceImagePage, ReviewedField, ReviewedFieldValue},
    video::{self, CapturedFrame, PageCandidate, VideoAnalysis, VideoProgress},
};

mod exporting;
mod playback;
mod preview;
mod recognition;
mod review;
mod workbook;

const TITLE: &str = concat!("手開發票影片整理 ", env!("CARGO_PKG_VERSION"));
const ACTION: Color32 = Color32::from_rgb(0, 101, 95);
const MUTED: Color32 = Color32::from_rgb(71, 85, 105);
const PENDING: Color32 = Color32::from_rgb(126, 65, 18);
const TILE: Color32 = Color32::from_rgb(237, 242, 244);
const PANEL: Color32 = Color32::from_rgb(251, 252, 252);
const LINE: Color32 = Color32::from_rgb(203, 213, 218);
const INPUT_LINE: Color32 = Color32::from_rgb(113, 135, 148);
const SELECTED: Color32 = Color32::from_rgb(216, 240, 234);
const MARK: Color32 = Color32::from_rgb(55, 229, 186);
const MARK_PENDING: Color32 = Color32::from_rgb(255, 188, 59);
const PRIMARY_HEIGHT: f32 = 38.0;
const EDIT_HEIGHT: f32 = 38.0;
const CONTROL_HEIGHT: f32 = 36.0;
const MAX_TEMP_IMAGE_BYTES: u64 = 128 * 1024 * 1024;
const FULL_PAGE: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
const REQUIRED_FIELDS: [FieldKey; 4] = [
    FieldKey::InvoiceNumber,
    FieldKey::IssuedDate,
    FieldKey::ItemText,
    FieldKey::TotalAmount,
];
const OTHER_FIELDS: [FieldKey; 9] = [
    FieldKey::AccountingNote,
    FieldKey::Period,
    FieldKey::BuyerName,
    FieldKey::BuyerTaxId,
    FieldKey::SellerName,
    FieldKey::SellerTaxId,
    FieldKey::SalesAmount,
    FieldKey::TaxAmount,
    FieldKey::TaxType,
];

pub fn run() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1380.0, 850.0])
            .with_min_inner_size([760.0, 520.0])
            .with_icon(window_icon()),
        ..Default::default()
    };
    eframe::run_native(
        TITLE,
        options,
        Box::new(|creation| Ok(Box::new(Desktop::new(&creation.egui_ctx)))),
    )
}

fn window_icon() -> egui::IconData {
    let icon = image::load_from_memory(include_bytes!("../assets/invoice-capture.png"))
        .expect("packaged window icon is a valid PNG")
        .into_rgba8();
    egui::IconData {
        width: icon.width(),
        height: icon.height(),
        rgba: icon.into_raw(),
    }
}

fn portable_font() -> Option<PathBuf> {
    let executable = env::current_exe().ok();
    let beside_executable = executable.as_deref().and_then(Path::parent);
    let names = [
        "assets/NotoSansTC-Regular.ttf",
        "fonts/NotoSansTC-Regular.ttf",
        "NotoSansTC-Regular.ttf",
    ];
    names
        .iter()
        .filter_map(|name| beside_executable.map(|root| root.join(name)))
        .chain(names.iter().map(PathBuf::from))
        .find(|path| path.is_file())
}

fn style(context: &egui::Context, preferred_font: Option<&Path>) {
    let mut fonts = egui::FontDefinitions::default();
    let available_font = preferred_font
        .and_then(|path| fs::read(path).ok().map(|bytes| (bytes, 0)))
        .or_else(|| {
            let windows = env::var_os("WINDIR")
                .map(PathBuf::from)
                .map(|root| root.join("Fonts/msjh.ttc"));
            windows
                .and_then(|path| fs::read(path).ok().map(|bytes| (bytes, 0)))
                .or_else(|| {
                    fs::read("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc")
                        .ok()
                        .map(|bytes| (bytes, 3))
                })
        });
    if let Some((data, index)) = available_font {
        let mut font = egui::FontData::from_owned(data);
        font.index = index;
        fonts.font_data.insert("繁體中文".into(), Arc::new(font));
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            fonts
                .families
                .entry(family)
                .or_default()
                .push("繁體中文".into());
        }
    }
    context.set_fonts(fonts);
    let mut style = (*context.style()).clone();
    for (kind, size) in [
        (egui::TextStyle::Body, 15.0),
        (egui::TextStyle::Button, 14.0),
        (egui::TextStyle::Small, 12.0),
        (egui::TextStyle::Heading, 22.0),
    ] {
        style
            .text_styles
            .insert(kind, egui::FontId::proportional(size));
    }
    style.spacing.item_spacing = Vec2::new(6.0, 5.0);
    style.spacing.button_padding = Vec2::new(8.0, 5.0);
    style.spacing.interact_size.y = CONTROL_HEIGHT;
    style.spacing.text_edit_width = 260.0;
    style.visuals = egui::Visuals::light();
    style.visuals.panel_fill = PANEL;
    style.visuals.window_fill = PANEL;
    style.visuals.extreme_bg_color = Color32::WHITE;
    style.visuals.faint_bg_color = TILE;
    style.visuals.selection.bg_fill = SELECTED;
    style.visuals.selection.stroke = Stroke::new(1.5, ACTION);
    style.visuals.hyperlink_color = ACTION;
    style.visuals.widgets.inactive.weak_bg_fill = TILE;
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, LINE);
    style.visuals.widgets.hovered.weak_bg_fill = SELECTED;
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, ACTION);
    context.set_style(style);
}

fn primary_button(label: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).strong().color(Color32::WHITE))
        .fill(ACTION)
        .min_size(Vec2::new(0.0, PRIMARY_HEIGHT))
}

fn field_input(
    ui: &mut egui::Ui,
    text: &mut String,
    label: egui::Id,
    hint: &str,
) -> egui::Response {
    ui.scope(|ui| {
        ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, INPUT_LINE);
        ui.add(
            egui::TextEdit::singleline(text)
                .hint_text(hint)
                .char_limit(2048)
                .margin(egui::Margin::symmetric(8, 5))
                .min_size(Vec2::new(0.0, EDIT_HEIGHT))
                .desired_width(ui.available_width()),
        )
        .labelled_by(label)
    })
    .inner
}

fn workspace_widths(width: f32) -> (bool, f32, f32) {
    let use_rail = width >= 1060.0;
    let available = width - if use_rail { 208.0 } else { 0.0 };
    let max_inspector = (available - 356.0).clamp(298.0, 510.0);
    let default_inspector = (width * 0.32).clamp(330.0, 410.0).min(max_inspector);
    (use_rail, default_inspector, max_inspector)
}

#[derive(Clone, PartialEq, Eq)]
struct VideoRevision {
    size: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
    #[cfg(unix)]
    file_id: (u64, u64),
}

impl VideoRevision {
    fn read(path: &Path) -> Result<Self, String> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        let metadata = fs::metadata(path).map_err(|error| format!("無法讀取來源影片。{error}"))?;
        let modified = metadata
            .modified()
            .map_err(|error| format!("無法確認影片修改時間。{error}"))?;
        Ok(Self {
            size: metadata.len(),
            modified,
            created: metadata.created().ok(),
            #[cfg(unix)]
            file_id: (metadata.dev(), metadata.ino()),
        })
    }
}

#[derive(Clone)]
struct LocalVideo {
    path: PathBuf,
    revision: VideoRevision,
}

impl LocalVideo {
    fn assert_unchanged(&self) -> Result<(), String> {
        if VideoRevision::read(&self.path)? != self.revision {
            return Err("來源影片已被修改或更換。請重新匯入後再核對。".into());
        }
        Ok(())
    }

    fn capture(&self, time: u64, cancel: &AtomicBool) -> Result<CapturedFrame, String> {
        self.assert_unchanged()?;
        let frame = video::capture_frame(&self.path, time, cancel)
            .map_err(|error| format!("讀取來源影格失敗。{error}"))?;
        self.assert_unchanged()?;
        Ok(frame)
    }
}

fn fingerprint(frame: &RgbImage) -> u64 {
    let mut hash = DefaultHasher::new();
    frame.dimensions().hash(&mut hash);
    hash.write(frame.as_raw());
    hash.finish()
}

#[derive(Clone, Copy)]
struct Source {
    timestamp_ms: u64,
    quarter_turns: u8,
    corners: [[f32; 2]; 4],
}

#[derive(Clone, Copy)]
struct CornerDrag {
    index: usize,
    previous: Source,
    start: [f32; 2],
}

impl Source {
    fn new(timestamp_ms: u64, corners: Option<[[f32; 2]; 4]>) -> Self {
        Self {
            timestamp_ms,
            quarter_turns: 0,
            corners: corners.filter(valid_corners).unwrap_or(FULL_PAGE),
        }
    }
}

struct Page {
    id: u64,
    invoice: InvoicePage,
    source: Source,
    suggestions: Vec<Source>,
    reviewed_frame: Option<u64>,
    suspected_duplicate: bool,
    kind: InvoiceKind,
    copy_role: CopyRole,
    appearance: PaperAppearance,
    included: bool,
    duplicate_of: Option<u64>,
}

struct Preview {
    page_id: u64,
    frame: Arc<RgbImage>,
    texture: egui::TextureHandle,
}

struct Thumbnail {
    page_id: u64,
    generation: u64,
    texture: egui::TextureHandle,
}

enum Undo {
    Add(u64),
    Order {
        page_id: u64,
        previous: usize,
    },
    Include {
        page_id: u64,
        previous: bool,
        duplicate_of: Option<u64>,
    },
    Source {
        page_id: u64,
        previous: Source,
    },
}

enum Intent {
    Import(PathBuf),
    Close,
}

struct ExportPage {
    number: usize,
    source: Source,
    reviewed_frame: Option<u64>,
    record: InvoiceImagePage,
}

enum JobResult {
    Analysis {
        video: LocalVideo,
        analysis: VideoAnalysis,
    },
    Preview {
        page_id: u64,
        frame: CapturedFrame,
    },
    AddFrame(CapturedFrame),
    ChangeFrame {
        page_id: u64,
        frame: CapturedFrame,
    },
    Ocr {
        stamp: SourceStamp,
        fields: Vec<recognition::FieldResult>,
        failures: usize,
    },
    Export {
        path: PathBuf,
        files: usize,
        exported_all: bool,
    },
}

#[derive(Default)]
struct Progress {
    completed: usize,
    total: Option<usize>,
    suffix: String,
}

impl Progress {
    fn video(value: VideoProgress) -> Self {
        Self {
            completed: value.timestamp_ms as usize,
            total: value.duration_ms.map(|duration| duration as usize),
            suffix: format!("已找到 {} 個候選", value.candidates_found),
        }
    }
}

struct Job {
    label: &'static str,
    cancel: Arc<AtomicBool>,
    progress: Arc<Mutex<Progress>>,
    handle: JoinHandle<Result<JobResult, String>>,
}

struct Desktop {
    source_video: Option<LocalVideo>,
    duration_ms: Option<u64>,
    video_review: Option<playback::VideoReview>,
    pages: Vec<Page>,
    selected: Option<u64>,
    preview: Option<Preview>,
    thumbnails: VecDeque<Thumbnail>,
    batch_id: u64,
    next_id: u64,
    frame_time_ms: u64,
    zoom: f32,
    crop_editing: bool,
    show_corrected: bool,
    duplicate_target: Option<u64>,
    duplicate_relation: PaperRelationship,
    corner_drag: Option<CornerDrag>,
    field_drafts: BTreeMap<(u64, FieldKey), String>,
    region_edit: Option<FieldKey>,
    region_anchor: Option<[f32; 2]>,
    region: Option<(FieldKey, NormalizedBox)>,
    focused_field: Option<FieldKey>,
    field_to_focus: Option<FieldKey>,
    inspector_all_fields: bool,
    settings_to_focus: bool,
    show_invoice_settings: bool,
    page_picker_open: bool,
    batch_review: review::BatchReview,
    undo: VecDeque<Undo>,
    dirty: bool,
    job: Option<Job>,
    intent: Option<Intent>,
    export_request: Option<exporting::Options>,
    enhance_preview: bool,
    close_when_idle: bool,
    allow_close: bool,
    font_path: Option<PathBuf>,
    notice: String,
    error: Option<String>,
}

impl Desktop {
    fn new(context: &egui::Context) -> Self {
        let font_path = portable_font();
        style(context, font_path.as_deref());
        Self {
            source_video: None,
            duration_ms: None,
            video_review: None,
            pages: Vec::new(),
            selected: None,
            preview: None,
            thumbnails: VecDeque::new(),
            batch_id: 0,
            next_id: 1,
            frame_time_ms: 0,
            zoom: 1.0,
            crop_editing: false,
            show_corrected: false,
            duplicate_target: None,
            duplicate_relation: PaperRelationship::VerifiedCompanionCopies,
            corner_drag: None,
            field_drafts: BTreeMap::new(),
            region_edit: None,
            region_anchor: None,
            region: None,
            focused_field: None,
            field_to_focus: None,
            inspector_all_fields: true,
            settings_to_focus: false,
            show_invoice_settings: false,
            page_picker_open: false,
            batch_review: review::BatchReview::default(),
            undo: VecDeque::new(),
            dirty: false,
            job: None,
            intent: None,
            export_request: None,
            enhance_preview: false,
            close_when_idle: false,
            allow_close: false,
            font_path,
            notice: "選擇一部 MP4 或 MOV 影片開始處理。".into(),
            error: None,
        }
    }

    fn next_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn selected_index(&self) -> Option<usize> {
        self.selected.and_then(|id| self.page_index(id))
    }

    fn page_index(&self, id: u64) -> Option<usize> {
        self.pages.iter().position(|page| page.id == id)
    }

    fn remember(&mut self, action: Undo) {
        if self.undo.len() == 64 {
            self.undo.pop_front();
        }
        self.undo.push_back(action);
        self.dirty = true;
    }

    fn spawn_job(
        &mut self,
        context: &egui::Context,
        label: &'static str,
        work: impl FnOnce(&AtomicBool, &Mutex<Progress>) -> Result<JobResult, String> + Send + 'static,
    ) {
        if self.job.is_some() {
            return;
        }
        self.error = None;
        let context = context.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(Mutex::new(Progress::default()));
        let worker_cancel = Arc::clone(&cancel);
        let worker_progress = Arc::clone(&progress);
        let handle = thread::spawn(move || {
            let result = work(&worker_cancel, &worker_progress);
            context.request_repaint();
            result
        });
        self.job = Some(Job {
            label,
            cancel,
            progress,
            handle,
        });
    }

    fn start_import(&mut self, context: &egui::Context, path: PathBuf) {
        if !path
            .extension()
            .and_then(|value| value.to_str())
            .is_some_and(|value| {
                value.eq_ignore_ascii_case("mp4") || value.eq_ignore_ascii_case("mov")
            })
        {
            self.error = Some("請選擇 MP4 或 MOV 影片。".into());
            return;
        }
        self.video_review = None;
        if self.dirty {
            self.intent = Some(Intent::Import(path));
            return;
        }
        self.analyze(context, path);
    }

    fn analyze(&mut self, context: &egui::Context, path: PathBuf) {
        self.video_review = None;
        self.spawn_job(context, "正在自動切張", move |cancel, progress| {
            let revision = VideoRevision::read(&path)?;
            let video = LocalVideo { path, revision };
            let analysis = video::analyze_video(&video.path, cancel, |status| {
                if let Ok(mut guard) = progress.lock() {
                    *guard = Progress::video(status);
                }
            })
            .map_err(|error| format!("影片無法處理。{error}"))?;
            video.assert_unchanged()?;
            Ok(JobResult::Analysis { video, analysis })
        });
    }

    fn open_video_review(&mut self, context: &egui::Context) {
        if let Some(source) = &self.source_video {
            self.video_review = Some(playback::VideoReview::open(
                context,
                source,
                self.duration_ms,
                self.frame_time_ms,
            ));
        }
    }

    fn capture(&mut self, context: &egui::Context, target: FrameTarget, timestamp_ms: u64) {
        let Some(video) = self.source_video.clone() else {
            return;
        };
        let label = match target {
            FrameTarget::Preview(_) => "正在讀取發票截圖",
            FrameTarget::Add => "正在補切發票",
            FrameTarget::Change(_) => "正在更換來源影格",
        };
        self.spawn_job(context, label, move |cancel, _| {
            let frame = video.capture(timestamp_ms, cancel)?;
            Ok(match target {
                FrameTarget::Preview(page_id) => JobResult::Preview { page_id, frame },
                FrameTarget::Add => JobResult::AddFrame(frame),
                FrameTarget::Change(page_id) => JobResult::ChangeFrame { page_id, frame },
            })
        });
    }

    fn select_page(&mut self, context: &egui::Context, id: u64) {
        let Some(index) = self.page_index(id) else {
            return;
        };
        self.selected = Some(id);
        self.frame_time_ms = self.pages[index].source.timestamp_ms;
        self.clear_editor();
        if self
            .preview
            .as_ref()
            .is_none_or(|preview| preview.page_id != id)
        {
            self.preview = None;
            self.capture(context, FrameTarget::Preview(id), self.frame_time_ms);
        }
    }

    fn clear_editor(&mut self) {
        self.crop_editing = false;
        self.show_corrected = false;
        self.duplicate_target = None;
        self.corner_drag = None;
        self.region_edit = None;
        self.region_anchor = None;
        self.region = None;
        self.focused_field = None;
        self.field_to_focus = None;
    }

    fn finish_job(&mut self, context: &egui::Context) {
        if !self
            .job
            .as_ref()
            .is_some_and(|job| job.handle.is_finished())
        {
            return;
        }
        let job = self.job.take().expect("finished job exists");
        let cancelled = job.cancel.load(Ordering::Relaxed);
        let result = job
            .handle
            .join()
            .unwrap_or_else(|_| Err("背景工作意外停止，請重試。".into()));
        match result {
            Ok(JobResult::Export {
                path,
                files,
                exported_all,
            }) => {
                if exported_all {
                    self.dirty = self.has_unconfirmed_export_drafts();
                }
                self.notice = format!("已匯出 {files} 個 PDF。{}", path.display());
                if exported_all && !self.dirty {
                    self.continue_intent(context);
                }
            }
            _ if cancelled => self.notice = "已取消工作。".into(),
            Ok(JobResult::Analysis { video, analysis }) => {
                self.source_video = Some(video);
                self.duration_ms = analysis.duration_ms;
                self.batch_id += 1;
                self.pages.clear();
                self.field_drafts.clear();
                self.batch_review = review::BatchReview::default();
                self.undo.clear();
                self.selected = None;
                self.preview = None;
                self.thumbnails.clear();
                self.dirty = false;
                self.frame_time_ms = 0;
                self.notice = format!("已找到 {} 張發票候選。", analysis.candidates.len());
                for candidate in analysis.candidates {
                    self.add_candidate(candidate);
                }
                if !self.close_when_idle
                    && let Some(page_id) = self.pages.first().map(|page| page.id)
                {
                    self.select_page(context, page_id);
                }
            }
            Ok(JobResult::Preview { page_id, frame }) => {
                self.install_preview(context, page_id, frame)
            }
            Ok(JobResult::AddFrame(frame)) => {
                let id = self.next_id();
                self.pages.push(Page {
                    id,
                    invoice: InvoicePage::new(self.batch_id, id, id),
                    source: Source::new(frame.timestamp_ms, None),
                    suggestions: Vec::new(),
                    reviewed_frame: None,
                    suspected_duplicate: false,
                    kind: InvoiceKind::Unknown,
                    copy_role: CopyRole::Unknown,
                    appearance: PaperAppearance::Unknown,
                    included: true,
                    duplicate_of: None,
                });
                self.remember(Undo::Add(id));
                self.selected = Some(id);
                self.clear_editor();
                self.frame_time_ms = frame.timestamp_ms;
                self.install_preview(context, id, frame);
                self.notice = "已補切一張發票。".into();
            }
            Ok(JobResult::ChangeFrame { page_id, frame }) => {
                if let Some(index) = self.page_index(page_id) {
                    let previous = self.pages[index].source;
                    if frame.timestamp_ms == previous.timestamp_ms {
                        self.frame_time_ms = frame.timestamp_ms;
                        self.install_preview(context, page_id, frame);
                        self.notice = "已在此時間的來源影格。".into();
                        if self.close_when_idle {
                            self.request_close(context);
                        }
                        return;
                    }
                    let corners = self.pages[index]
                        .suggestions
                        .iter()
                        .find(|source| source.timestamp_ms == frame.timestamp_ms)
                        .map(|source| source.corners);
                    let source = Source::new(frame.timestamp_ms, corners);
                    self.change_source(index, source);
                    self.remember(Undo::Source { page_id, previous });
                    self.clear_editor();
                    self.frame_time_ms = frame.timestamp_ms;
                    self.install_preview(context, page_id, frame);
                    self.notice = "已更換影格，請重新核對欄位。".into();
                }
            }
            Ok(JobResult::Ocr {
                stamp,
                fields,
                failures,
            }) => {
                if let Some(index) = self.page_index(stamp.page_id) {
                    let page = &mut self.pages[index];
                    let mut found = 0;
                    for field in fields {
                        if page.invoice.apply_ocr_candidate(
                            field.key,
                            stamp,
                            field.region,
                            field.raw,
                            field.candidate,
                        ) && page
                            .invoice
                            .field(field.key)
                            .is_some_and(|value| value.review == ReviewStatus::Candidate)
                        {
                            found += 1;
                        }
                    }
                    self.notice = if found == 0 {
                        "未取得可帶入的欄位值。可框選欄位重試或手動輸入。".into()
                    } else {
                        format!("已帶入 {found} 個待確認欄位。")
                    };
                    if failures != 0 {
                        self.notice
                            .push_str(&format!(" {failures} 個欄位辨識失敗，可手動輸入。"));
                    }
                }
            }
            Err(error) => self.error = Some(error),
        }
        if self.close_when_idle && self.job.is_none() {
            self.request_close(context);
        }
    }

    fn add_candidate(&mut self, candidate: PageCandidate) {
        let id = self.next_id();
        let source = Source::new(candidate.best.timestamp_ms, candidate.best.paper_quad);
        let mut suggestions = vec![source];
        suggestions.extend(
            candidate
                .alternatives
                .into_iter()
                .map(|frame| Source::new(frame.timestamp_ms, frame.paper_quad)),
        );
        suggestions.sort_by_key(|source| source.timestamp_ms);
        suggestions.dedup_by_key(|source| source.timestamp_ms);
        self.pages.push(Page {
            id,
            invoice: InvoicePage::new(self.batch_id, id, id),
            source,
            suggestions,
            reviewed_frame: None,
            suspected_duplicate: candidate.suspected_duplicate_of.is_some(),
            kind: InvoiceKind::Unknown,
            copy_role: CopyRole::Unknown,
            appearance: PaperAppearance::Unknown,
            included: true,
            duplicate_of: None,
        });
    }

    fn install_preview(&mut self, context: &egui::Context, id: u64, frame: CapturedFrame) {
        if self.selected != Some(id) {
            return;
        }
        let Some(index) = self.page_index(id) else {
            return;
        };
        let captured_fingerprint = fingerprint(&frame.image);
        let page = &mut self.pages[index];
        if page
            .reviewed_frame
            .is_some_and(|reviewed| reviewed != captured_fingerprint)
        {
            self.error = Some("目前影格與先前核對的截圖不同。請重新匯入來源影片。".into());
            return;
        }
        page.reviewed_frame = Some(captured_fingerprint);
        page.source.timestamp_ms = frame.timestamp_ms;
        self.frame_time_ms = frame.timestamp_ms;
        let source = page.source;
        let display = render_preview(
            &frame.image,
            source,
            self.show_corrected && !self.crop_editing,
        );
        let display = preview_image_quality(display, self.enhance_preview && !self.crop_editing);
        let image = to_color_image(&display);
        self.set_thumbnail(context, index, &display);
        self.preview = Some(Preview {
            page_id: id,
            frame: Arc::new(frame.image),
            texture: context.load_texture("發票截圖", image, egui::TextureOptions::LINEAR),
        });
    }

    fn refresh_preview(&mut self, context: &egui::Context) {
        let Some(index) = self.selected_index() else {
            return;
        };
        let source = self.pages[index].source;
        if let Some(preview) = self.preview.as_mut() {
            let display = render_preview(
                &preview.frame,
                source,
                self.show_corrected && !self.crop_editing,
            );
            let display =
                preview_image_quality(display, self.enhance_preview && !self.crop_editing);
            preview
                .texture
                .set(to_color_image(&display), egui::TextureOptions::LINEAR);
            if !self.crop_editing {
                self.set_thumbnail(context, index, &display);
            }
            context.request_repaint();
        }
    }

    fn set_thumbnail(&mut self, context: &egui::Context, index: usize, image: &RgbImage) {
        let page = &self.pages[index];
        self.thumbnails.retain(|entry| entry.page_id != page.id);
        if self.thumbnails.len() == 64 {
            self.thumbnails.pop_front();
        }
        let thumb = fit_thumbnail(image, 96, 56);
        self.thumbnails.push_back(Thumbnail {
            page_id: page.id,
            generation: page.invoice.source().generation,
            texture: context.load_texture(
                "縮圖",
                to_color_image(&thumb),
                egui::TextureOptions::LINEAR,
            ),
        });
    }

    fn change_source(&mut self, index: usize, source: Source) {
        let id = self.next_id();
        self.reopen_duplicate_links(index);
        if self.pages[index].source.timestamp_ms != source.timestamp_ms {
            let page_id = self.pages[index].id;
            self.field_drafts.retain(|(id, _), _| *id != page_id);
            self.pages[index].reviewed_frame = None;
            self.pages[index].kind = InvoiceKind::Unknown;
            self.pages[index].copy_role = CopyRole::Unknown;
            self.pages[index].appearance = PaperAppearance::Unknown;
        }
        self.pages[index].source = source;
        self.pages[index].invoice.set_source(id);
        self.region = None;
        self.focused_field = None;
        self.region_edit = None;
    }

    fn update_geometry(&mut self, context: &egui::Context, index: usize, previous: Source) {
        let page_id = self.pages[index].id;
        self.change_source(index, self.pages[index].source);
        self.remember(Undo::Source { page_id, previous });
        self.refresh_preview(context);
    }

    fn undo(&mut self, context: &egui::Context) {
        let Some(action) = self.undo.pop_back() else {
            return;
        };
        match action {
            Undo::Add(id) => {
                if let Some(index) = self.page_index(id) {
                    self.pages.remove(index);
                    self.field_drafts.retain(|(page, _), _| *page != id);
                    self.batch_review.discard_page(id);
                    self.thumbnails.retain(|entry| entry.page_id != id);
                    if self.selected == Some(id) {
                        self.selected = None;
                        self.preview = None;
                        self.clear_editor();
                        if let Some(next) = self.pages.get(index).or(self.pages.last()) {
                            self.select_page(context, next.id);
                        }
                    }
                }
            }
            Undo::Order { page_id, previous } => {
                if let Some(index) = self.page_index(page_id) {
                    let page = self.pages.remove(index);
                    self.pages.insert(previous, page);
                }
            }
            Undo::Include {
                page_id,
                previous,
                duplicate_of,
            } => {
                if let Some(index) = self.page_index(page_id) {
                    self.pages[index].included = previous;
                    self.pages[index].duplicate_of = duplicate_of;
                }
            }
            Undo::Source { page_id, previous } => {
                if let Some(index) = self.page_index(page_id) {
                    let same_frame = self.pages[index].source.timestamp_ms == previous.timestamp_ms;
                    self.change_source(index, previous);
                    if self.selected == Some(page_id) {
                        self.clear_editor();
                        self.frame_time_ms = previous.timestamp_ms;
                        if same_frame {
                            self.refresh_preview(context);
                        } else {
                            self.preview = None;
                            self.capture(
                                context,
                                FrameTarget::Preview(page_id),
                                previous.timestamp_ms,
                            );
                        }
                    }
                }
            }
        }
        self.dirty = true;
        self.notice = "已撤銷上一步。".into();
    }

    fn export_dialog(&mut self) {
        self.export_request = Some(exporting::Options::new(self.enhance_preview));
    }

    fn choose_output(&mut self, mode: exporting::Mode) -> Option<exporting::Target> {
        if mode == exporting::Mode::Batches {
            return rfd::FileDialog::new()
                .set_title("選擇分批匯出的資料夾")
                .pick_folder()
                .map(exporting::Target::Folder);
        }
        let path = rfd::FileDialog::new()
            .set_title("匯出 PDF")
            .set_file_name("發票整理.pdf")
            .add_filter("PDF", &["pdf"])
            .save_file()?;
        let path = if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
        {
            path
        } else {
            path.with_extension("pdf")
        };
        match pdf::ExportDestination::inspect(path) {
            Ok(destination) => Some(exporting::Target::File(destination)),
            Err(error) => {
                self.error = Some(format!("無法確認 PDF 輸出位置。{error}"));
                None
            }
        }
    }

    fn choose_pdf_font(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("選擇 PDF 字型")
            .add_filter("TrueType 字型", &["ttf"])
            .pick_file()
        {
            self.font_path = Some(path);
        }
    }

    fn start_export(
        &mut self,
        context: &egui::Context,
        target: exporting::Target,
        numbers: &[usize],
        batch_size: usize,
        enhance: bool,
    ) {
        let (Some(video), Some(font)) = (self.source_video.clone(), self.font_path.clone()) else {
            return;
        };
        let pages: Vec<_> = self
            .pages
            .iter()
            .enumerate()
            .filter(|(index, page)| page.included && numbers.binary_search(&(index + 1)).is_ok())
            .map(|(index, page)| ExportPage {
                number: index + 1,
                source: page.source,
                reviewed_frame: page.reviewed_frame,
                record: export_record(page, !self.page_has_pending_reviews(page)),
            })
            .collect();
        if pages.is_empty() {
            return;
        }
        let exported_all = pages.len() == self.pages.iter().filter(|page| page.included).count();
        let plan = exporting::Plan {
            target,
            pages,
            batch_size: batch_size.max(1),
            enhance,
            exported_all,
        };
        self.spawn_job(context, "正在匯出 PDF", move |cancel, progress| {
            exporting::run(plan, &video, &font, cancel, progress)
        });
    }

    fn continue_intent(&mut self, context: &egui::Context) {
        match self.intent.take() {
            Some(Intent::Import(path)) => self.analyze(context, path),
            Some(Intent::Close) => {
                self.allow_close = true;
                context.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            None => {}
        }
    }

    fn request_close(&mut self, context: &egui::Context) {
        self.video_review = None;
        if let Some(job) = &self.job {
            job.cancel.store(true, Ordering::Relaxed);
            self.close_when_idle = true;
            return;
        }
        self.close_when_idle = false;
        if self.dirty {
            self.intent = Some(Intent::Close);
            return;
        }
        self.allow_close = true;
        context.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

#[derive(Clone, Copy)]
enum FrameTarget {
    Preview(u64),
    Add,
    Change(u64),
}

fn export_record(page: &Page, reviewed: bool) -> InvoiceImagePage {
    let fields = page
        .invoice
        .fields()
        .filter_map(|(key, field)| {
            let value = match field.review {
                ReviewStatus::HumanConfirmed => {
                    let source_box = field
                        .evidence
                        .filter(|proof| proof.stamp == page.invoice.source())
                        .map(|proof| {
                            let region = proof.region;
                            [
                                region.x,
                                region.y,
                                region.x + region.width,
                                region.y + region.height,
                            ]
                        });
                    ReviewedFieldValue::Confirmed {
                        text: field.chosen_value.clone()?,
                        source_box,
                    }
                }
                ReviewStatus::ConfirmedBlank => ReviewedFieldValue::ConfirmedBlank,
                _ => return None,
            };
            Some(ReviewedField { key, value })
        })
        .collect();
    InvoiceImagePage {
        image_path: PathBuf::new(),
        source_timestamp_ms: page.source.timestamp_ms,
        reviewed,
        fields,
    }
}

impl eframe::App for Desktop {
    fn update(&mut self, context: &egui::Context, _frame: &mut eframe::Frame) {
        self.finish_job(context);
        if context.input(|input| input.viewport().close_requested()) && !self.allow_close {
            context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.request_close(context);
        }
        if self.job.is_some() {
            context.request_repaint_after(Duration::from_millis(90));
        }
        if self.job.is_none()
            && self.intent.is_none()
            && self.export_request.is_none()
            && !self.batch_review.open
            && !self.page_picker_open
        {
            self.handle_shortcuts(context);
            if self.job.is_none()
                && self.intent.is_none()
                && self.export_request.is_none()
                && let Some(path) = context.input(|input| {
                    input
                        .raw
                        .dropped_files
                        .iter()
                        .find_map(|file| file.path.clone())
                })
            {
                self.start_import(context, path);
            }
        }
        let enabled = self.job.is_none()
            && self.intent.is_none()
            && self.export_request.is_none()
            && !self.batch_review.open
            && !self.page_picker_open;
        let (use_rail, inspector_width, inspector_max) =
            workspace_widths(context.content_rect().width());
        egui::TopBottomPanel::top("toolbar")
            .frame(
                egui::Frame::new()
                    .fill(PANEL)
                    .inner_margin(egui::Margin::symmetric(8, 4)),
            )
            .show(context, |ui| self.toolbar(context, ui, enabled, !use_rail));
        egui::TopBottomPanel::bottom("status")
            .frame(
                egui::Frame::new()
                    .fill(TILE)
                    .inner_margin(egui::Margin::symmetric(8, 3)),
            )
            .show(context, |ui| self.status(ui));
        if self.source_video.is_some() && self.video_review.is_none() {
            if use_rail {
                egui::SidePanel::left("pages")
                    .resizable(true)
                    .default_width(160.0)
                    .width_range(138.0..=208.0)
                    .show(context, |ui| self.page_list(context, ui, enabled));
            }
            egui::SidePanel::right("inspector")
                .resizable(true)
                .default_width(inspector_width)
                .width_range(298.0..=inspector_max)
                .show(context, |ui| self.inspector(context, ui, enabled));
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(TILE).inner_margin(7))
            .show(context, |ui| {
                let can_replace = self
                    .selected_index()
                    .is_some_and(|index| self.pages[index].included);
                if let (Some(review), Some(source)) = (&mut self.video_review, &self.source_video) {
                    match review.show(ui, source, enabled, can_replace) {
                        Some(playback::Action::Return) => self.video_review = None,
                        Some(playback::Action::Add(time)) => {
                            self.capture(context, FrameTarget::Add, time)
                        }
                        Some(playback::Action::Replace(time)) => {
                            if let Some(id) = self.selected {
                                self.capture(context, FrameTarget::Change(id), time);
                            }
                        }
                        None => {}
                    }
                } else {
                    self.canvas(context, ui, enabled);
                }
            });
        self.confirm_intent(context);
        self.confirm_export(context);
        self.show_batch_review(context);
        self.show_page_picker(context);
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        if let Some(job) = self.job.take() {
            job.cancel.store(true, Ordering::Relaxed);
            let _ = job.handle.join();
        }
    }
}

impl Desktop {
    fn pick_video(&mut self, context: &egui::Context) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("匯入發票影片")
            .add_filter("影片", &["mp4", "mov"])
            .pick_file()
        {
            self.start_import(context, path);
        }
    }

    fn handle_shortcuts(&mut self, context: &egui::Context) {
        if shortcut(context, egui::Key::O) {
            self.pick_video(context);
        }
        if self.video_review.is_some() {
            if context.input(|input| input.key_pressed(egui::Key::Escape)) {
                self.video_review = None;
            }
            return;
        }
        if shortcut(context, egui::Key::S) && self.pages.iter().any(|page| page.included) {
            self.export_dialog();
        }
        if context.wants_keyboard_input() {
            return;
        }
        if shortcut(context, egui::Key::Z) {
            self.undo(context);
        }
        let direction = context.input(|input| {
            if input.key_pressed(egui::Key::ArrowDown) {
                1
            } else if input.key_pressed(egui::Key::ArrowUp) {
                -1
            } else {
                0
            }
        });
        if direction != 0
            && let Some(index) = self
                .selected_index()
                .and_then(|index| index.checked_add_signed(direction))
            && let Some(page) = self.pages.get(index)
        {
            self.select_page(context, page.id);
        }
    }

    fn toolbar(
        &mut self,
        context: &egui::Context,
        ui: &mut egui::Ui,
        enabled: bool,
        compact: bool,
    ) {
        ui.horizontal(|ui| {
            if ui
                .add_enabled(enabled, egui::Button::new("匯入影片"))
                .clicked()
            {
                self.pick_video(context);
            }
            if ui
                .add_enabled(
                    enabled && self.source_video.is_some() && self.video_review.is_none(),
                    egui::Button::new("重新切張"),
                )
                .clicked()
            {
                self.open_video_review(context);
            }
            if ui
                .add_enabled(
                    enabled && self.video_review.is_none() && !self.undo.is_empty(),
                    egui::Button::new("撤銷"),
                )
                .clicked()
            {
                self.undo(context);
            }
            if compact
                && self.source_video.is_some()
                && self.video_review.is_none()
                && ui
                    .add_enabled(
                        enabled,
                        egui::Button::new(format!("截圖清單（{}）", self.pages.len())),
                    )
                    .clicked()
            {
                self.page_picker_open = true;
            }
            if ui
                .add_enabled(
                    enabled
                        && self.video_review.is_none()
                        && !self.crop_editing
                        && self.pages.iter().any(|page| page.included),
                    egui::Button::new("批量覆核"),
                )
                .clicked()
            {
                self.batch_review.open = true;
            }
            let ready = enabled
                && self.video_review.is_none()
                && self.pages.iter().any(|page| page.included);
            ui.add_enabled_ui(ready, |ui| {
                ui.menu_button("匯出 Excel", |ui| {
                    if ui.button("一般欄位表").clicked() {
                        ui.close();
                        self.export_reviewed_excel();
                    }
                    if ui
                        .button("大平台欄位對照（雙表）")
                        .on_hover_text("依法定來源與 WSTP 範本核對")
                        .clicked()
                    {
                        ui.close();
                        self.export_platform_workbook();
                    }
                });
            });
            if ui.add_enabled(ready, primary_button("匯出 PDF")).clicked() {
                self.export_dialog();
            }
            if ui.available_width() >= 160.0 {
                if let Some(video) = &self.source_video {
                    let name = video.path.file_name().unwrap_or_default().to_string_lossy();
                    let name_width = if self.duration_ms.is_some() {
                        ui.available_width() - 70.0
                    } else {
                        ui.available_width()
                    }
                    .min(235.0);
                    ui.add_sized(
                        [name_width, CONTROL_HEIGHT],
                        egui::Label::new(RichText::new(name).color(MUTED)).truncate(),
                    )
                    .on_hover_text(video.path.display().to_string());
                    if let Some(duration) = self.duration_ms {
                        ui.label(
                            RichText::new(format_time(duration))
                                .monospace()
                                .color(MUTED),
                        );
                    }
                } else {
                    ui.label(RichText::new("手開發票影片整理").strong());
                }
            }
        });
    }

    fn show_page_picker(&mut self, context: &egui::Context) {
        if !self.page_picker_open || self.intent.is_some() {
            return;
        }
        let result = egui::Modal::new(egui::Id::new("compact_page_picker")).show(context, |ui| {
            ui.set_width(340.0_f32.min(context.content_rect().width() - 24.0));
            let picked = ui
                .allocate_ui(
                    Vec2::new(
                        ui.available_width(),
                        (context.content_rect().height() * 0.55).min(530.0),
                    ),
                    |ui| self.page_list(context, ui, self.job.is_none()),
                )
                .inner;
            picked || ui.button("關閉清單").clicked()
        });
        if result.inner || result.should_close() {
            self.page_picker_open = false;
        }
    }

    fn status(&mut self, ui: &mut egui::Ui) {
        if self.job.is_none() && self.error.is_none() {
            ui.label(RichText::new(&self.notice).size(13.0));
            return;
        }
        ui.horizontal_wrapped(|ui| {
            if let Some(job) = &self.job {
                let cancelling = job.cancel.load(Ordering::Relaxed);
                ui.spinner();
                ui.label(if cancelling {
                    "正在取消工作"
                } else {
                    job.label
                });
                if let Ok(progress) = job.progress.lock() {
                    if let Some(total) = progress.total.filter(|total| *total > 0) {
                        ui.add(
                            egui::ProgressBar::new(
                                (progress.completed as f32 / total as f32).min(1.0),
                            )
                            .desired_width(120.0)
                            .fill(ACTION),
                        );
                    }
                    if !progress.suffix.is_empty() {
                        ui.label(progress.suffix.as_str());
                    }
                }
                if ui
                    .add_enabled(!cancelling, egui::Button::new("取消工作"))
                    .clicked()
                {
                    job.cancel.store(true, Ordering::Relaxed);
                }
            } else if let Some(error) = &self.error {
                ui.label(RichText::new(error).color(PENDING));
                if ui.small_button("關閉提示").clicked() {
                    self.error = None;
                }
            }
        });
    }

    fn page_list(&mut self, context: &egui::Context, ui: &mut egui::Ui, enabled: bool) -> bool {
        ui.set_min_width(128.0);
        ui.horizontal(|ui| {
            let count = self.pages.iter().filter(|page| page.included).count();
            ui.label(RichText::new(format!("發票截圖・{count}")).strong());
        });
        ui.separator();
        if self.pages.is_empty() {
            ui.label(RichText::new("沒有可用截圖。請在影片時間軸補切一頁。").color(MUTED));
            return false;
        }
        let selected_index = self.selected_index();
        ui.add_enabled_ui(enabled, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        selected_index.is_some_and(|index| index > 0),
                        egui::Button::new("上移"),
                    )
                    .clicked()
                {
                    self.move_selected(-1);
                }
                if ui
                    .add_enabled(
                        selected_index.is_some_and(|index| index + 1 < self.pages.len()),
                        egui::Button::new("下移"),
                    )
                    .clicked()
                {
                    self.move_selected(1);
                }
            });
        });
        let mut selected = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                for (index, page) in self.pages.iter().enumerate() {
                    let selected_here = self.selected == Some(page.id);
                    let bg = if selected_here { SELECTED } else { TILE };
                    egui::Frame::new()
                        .fill(bg)
                        .stroke(if selected_here {
                            Stroke::new(1.0, ACTION)
                        } else {
                            Stroke::NONE
                        })
                        .corner_radius(6)
                        .inner_margin(4)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let thumbnail = self.thumbnails.iter().find(|entry| {
                                    entry.page_id == page.id
                                        && entry.generation == page.invoice.source().generation
                                });
                                if let Some(thumbnail) = thumbnail {
                                    let texture = &thumbnail.texture;
                                    let original = texture.size_vec2();
                                    let scale = (41.0 / original.x).min(35.0 / original.y);
                                    if ui
                                        .add_enabled(
                                            enabled,
                                            egui::Image::new((texture.id(), original * scale))
                                                .sense(egui::Sense::click()),
                                        )
                                        .clicked()
                                    {
                                        selected = Some(page.id);
                                    }
                                } else {
                                    ui.allocate_space(Vec2::splat(36.0));
                                }
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 0.0;
                                    let text = format!("第 {} 張", index + 1);
                                    if ui
                                        .add_enabled(
                                            enabled,
                                            egui::Button::new(RichText::new(text).strong())
                                                .frame(false),
                                        )
                                        .on_hover_text(format_time(page.source.timestamp_ms))
                                        .clicked()
                                    {
                                        selected = Some(page.id);
                                    }
                                    let (label, color) = if !page.included {
                                        ("已排除", MUTED)
                                    } else if page.suspected_duplicate {
                                        ("疑似同張", PENDING)
                                    } else if !self.page_has_pending_reviews(page) {
                                        ("已核對", ACTION)
                                    } else {
                                        ("待確認", PENDING)
                                    };
                                    ui.label(RichText::new(label).size(12.0).color(color));
                                });
                            });
                        });
                }
            });
        if let Some(id) = selected.filter(|id| Some(*id) != self.selected) {
            self.select_page(context, id);
        }
        selected.is_some()
    }

    fn move_selected(&mut self, direction: isize) {
        let Some(index) = self.selected_index() else {
            return;
        };
        let Some(target) = index
            .checked_add_signed(direction)
            .filter(|target| *target < self.pages.len())
        else {
            return;
        };
        let page_id = self.pages[index].id;
        self.pages.swap(index, target);
        self.remember(Undo::Order {
            page_id,
            previous: index,
        });
    }

    fn inspector(&mut self, context: &egui::Context, ui: &mut egui::Ui, enabled: bool) {
        let Some(index) = self.selected_index() else {
            ui.label(RichText::new("選取一張截圖後可核對欄位。").color(MUTED));
            return;
        };
        if self
            .field_to_focus
            .is_some_and(|key| OTHER_FIELDS.contains(&key))
        {
            self.inspector_all_fields = true;
        }
        ui.add_enabled_ui(enabled, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("覆核第 {} 張", index + 1)).strong());
                ui.selectable_value(&mut self.inspector_all_fields, false, "常用欄位");
                ui.selectable_value(&mut self.inspector_all_fields, true, "所有欄位");
            });
        });
        egui::ScrollArea::vertical()
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                ui.add_enabled_ui(enabled && !self.crop_editing, |ui| {
                    let settings = ui.scope(|ui| self.invoice_kind_controls(context, ui, index));
                    if self.settings_to_focus && ui.is_enabled() {
                        self.settings_to_focus = false;
                        settings.response.scroll_to_me(Some(egui::Align::Min));
                    }
                    for key in REQUIRED_FIELDS {
                        self.field_row(context, ui, index, key);
                    }
                    let page = &self.pages[index];
                    let amount =
                        |key| current_value(page, key).map(|text| (text, page.invoice.source()));
                    if ocr::check_totals(
                        page.kind,
                        amount(FieldKey::SalesAmount),
                        amount(FieldKey::TaxAmount),
                        amount(FieldKey::TotalAmount),
                    ) == TotalsCheck::Inconsistent
                    {
                        ui.label(
                            RichText::new("銷售額加營業稅與總額不一致，請核對票面。")
                                .color(PENDING),
                        );
                    }
                    if self.inspector_all_fields {
                        ui.label(RichText::new("其他欄位").strong());
                        for key in OTHER_FIELDS {
                            self.field_row(context, ui, index, key);
                        }
                    }
                });
            });
    }

    fn invoice_kind_controls(&mut self, context: &egui::Context, ui: &mut egui::Ui, index: usize) {
        self.show_invoice_settings |= self.settings_to_focus;
        let mut kind = self.pages[index].kind;
        let old_kind = kind;
        ui.horizontal_wrapped(|ui| {
            ui.label("票面");
            egui::ComboBox::from_id_salt("template")
                .selected_text(kind_title(kind))
                .show_ui(ui, |ui| {
                    for choice in [
                        InvoiceKind::Unknown,
                        InvoiceKind::Duplicate,
                        InvoiceKind::Triplicate,
                        InvoiceKind::Other,
                    ] {
                        ui.selectable_value(&mut kind, choice, kind_title(choice));
                    }
                });
            if cfg!(feature = "onnx-ocr") {
                let page = &self.pages[index];
                let can_recognize = self
                    .preview
                    .as_ref()
                    .is_some_and(|preview| preview.page_id == page.id)
                    && page.included;
                if ui
                    .add_enabled(can_recognize, primary_button("辨識這張"))
                    .clicked()
                {
                    let targets = REQUIRED_FIELDS
                        .into_iter()
                        .chain(OTHER_FIELDS)
                        .filter(|&key| {
                            page.invoice.field(key).is_none_or(|field| {
                                !matches!(
                                    field.review,
                                    ReviewStatus::HumanConfirmed
                                        | ReviewStatus::ConfirmedBlank
                                        | ReviewStatus::NotApplicable
                                )
                            })
                        })
                        .map(|key| {
                            let known = page
                                .invoice
                                .field(key)
                                .filter(|field| {
                                    field.review == ReviewStatus::Unreadable
                                        && field.raw_ocr.is_none()
                                })
                                .and_then(|field| field.evidence)
                                .filter(|evidence| evidence.stamp == page.invoice.source())
                                .map(|evidence| evidence.region);
                            (key, known)
                        })
                        .collect();
                    self.pages[index].kind = kind;
                    self.recognize(context, index, targets);
                }
            }
            ui.toggle_value(&mut self.show_invoice_settings, "聯次與重複");
        });
        if old_kind != kind {
            let page = &mut self.pages[index];
            page.kind = kind;
            for key in REQUIRED_FIELDS.into_iter().chain(OTHER_FIELDS) {
                if page
                    .invoice
                    .field(key)
                    .is_some_and(|field| field.review == ReviewStatus::Candidate)
                {
                    page.invoice.mark(key, ReviewStatus::NotRecognized, None);
                }
            }
            self.dirty = true;
        }
        if !cfg!(feature = "onnx-ocr") {
            ui.label(
                RichText::new("此版本可手動核對欄位。")
                    .size(12.0)
                    .color(MUTED),
            );
        }
        if self.show_invoice_settings {
            self.duplicate_controls(ui, index);
        }
        ui.separator();
    }

    fn recognize(
        &mut self,
        context: &egui::Context,
        index: usize,
        targets: Vec<(FieldKey, Option<NormalizedBox>)>,
    ) {
        let page = &self.pages[index];
        let (stamp, source, kind) = (page.invoice.source(), page.source, page.kind);
        let Some(video) = self.source_video.clone() else {
            return;
        };
        if targets.is_empty() {
            self.notice = "這張發票的欄位已核對。".into();
            return;
        }
        let suggestions = page.suggestions.clone();
        let Some(frame) = self
            .preview
            .as_ref()
            .filter(|preview| preview.page_id == page.id)
            .map(|preview| Arc::clone(&preview.frame))
        else {
            return;
        };
        let layout_keys = targets
            .iter()
            .filter_map(|(key, manual)| manual.is_none().then_some(*key))
            .collect();
        let regional: Vec<_> = targets
            .into_iter()
            .filter_map(|(key, manual)| match manual {
                Some(region) => Some(recognition::Target {
                    key,
                    region,
                    on_frame: true,
                }),
                None => ocr::locate_field(stamp, kind, key).map(|evidence| recognition::Target {
                    key,
                    region: evidence.region,
                    on_frame: false,
                }),
            })
            .collect();
        let scan = recognition::Scan {
            layout_keys,
            regional,
        };
        self.spawn_job(context, "正在離線辨識", move |cancel, progress| {
            let models = env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(|directory| directory.join("models")))
                .filter(|directory| directory.is_dir())
                .unwrap_or_else(|| PathBuf::from("models"));
            let engine = ocr::OcrEngine::open(&models).map_err(|error| error.to_string())?;
            let (fields, failures) = recognition::run(
                &engine,
                &frame,
                &video,
                source,
                &suggestions,
                &scan,
                (cancel, progress),
            )?;
            Ok(JobResult::Ocr {
                stamp,
                fields,
                failures,
            })
        });
    }

    fn duplicate_controls(&mut self, ui: &mut egui::Ui, index: usize) {
        let page = &self.pages[index];
        let mut role = page.copy_role;
        let mut color = page.appearance;
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("copy-role")
                .selected_text(role_title(role))
                .show_ui(ui, |ui| {
                    for item in [
                        CopyRole::Unknown,
                        CopyRole::Stub,
                        CopyRole::Deduction,
                        CopyRole::Receipt,
                    ] {
                        ui.selectable_value(&mut role, item, role_title(item));
                    }
                });
            egui::ComboBox::from_id_salt("color")
                .selected_text(color_title(color))
                .show_ui(ui, |ui| {
                    for item in [
                        PaperAppearance::Unknown,
                        PaperAppearance::White,
                        PaperAppearance::Red,
                    ] {
                        ui.selectable_value(&mut color, item, color_title(item));
                    }
                });
        });
        let page = &mut self.pages[index];
        if role != page.copy_role || color != page.appearance {
            page.copy_role = role;
            page.appearance = color;
            self.reopen_duplicate_links(index);
            self.dirty = true;
        }
        if self.pages.iter().filter(|page| page.included).count() < 2 || !self.pages[index].included
        {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            let target = self
                .duplicate_target
                .and_then(|id| self.page_index(id))
                .map(|target| format!("第 {} 張", target + 1))
                .unwrap_or_else(|| "選擇另一張".into());
            egui::ComboBox::from_id_salt("duplicate-target")
                .selected_text(target)
                .show_ui(ui, |ui| {
                    for (other, page) in self.pages.iter().enumerate() {
                        if other != index && page.included {
                            ui.selectable_value(
                                &mut self.duplicate_target,
                                Some(page.id),
                                format!(
                                    "第 {} 張　{}",
                                    other + 1,
                                    format_time(page.source.timestamp_ms)
                                ),
                            );
                        }
                    }
                });
            egui::ComboBox::from_id_salt("duplicate-relation")
                .selected_text(relation_title(self.duplicate_relation))
                .show_ui(ui, |ui| {
                    for item in [
                        PaperRelationship::VerifiedCompanionCopies,
                        PaperRelationship::VerifiedSameSheet,
                    ] {
                        ui.selectable_value(
                            &mut self.duplicate_relation,
                            item,
                            relation_title(item),
                        );
                    }
                });
        });
        if let Some(target) = self
            .duplicate_target
            .and_then(|id| self.page_index(id))
            .filter(|target| *target != index && self.pages[*target].included)
            && ui.button("確認同一筆並保留一張").clicked()
        {
            let decision = ocr::decide_duplicate(
                &identity(&self.pages[index]),
                &identity(&self.pages[target]),
                self.duplicate_relation,
            );
            match decision {
                DuplicateDecision::KeepFirst => self.link_duplicates(index, target),
                DuplicateDecision::KeepSecond => self.link_duplicates(target, index),
                DuplicateDecision::KeepBoth => {
                    self.error = Some("完整發票號碼不同，已保留兩張。".into())
                }
                DuplicateDecision::NeedsReview => {
                    self.error = Some("請核對兩張的完整號碼、期別、賣方及聯次後再確認。".into())
                }
            }
        }
    }

    fn link_duplicates(&mut self, keep: usize, exclude: usize) {
        let keep_id = self.pages[keep].id;
        let page = &mut self.pages[exclude];
        let previous = page.included;
        let duplicate_of = page.duplicate_of.replace(keep_id);
        let page_id = page.id;
        page.included = false;
        self.remember(Undo::Include {
            page_id,
            previous,
            duplicate_of,
        });
        self.duplicate_target = None;
        self.notice = format!("保留第 {} 張，第 {} 張已排除。", keep + 1, exclude + 1);
    }

    fn reopen_duplicate_links(&mut self, index: usize) {
        let id = self.pages[index].id;
        for page in &mut self.pages {
            if (page.id == id && page.duplicate_of.is_some()) || page.duplicate_of == Some(id) {
                page.duplicate_of = None;
                page.included = true;
                page.suspected_duplicate = true;
            }
        }
    }

    fn field_row(
        &mut self,
        context: &egui::Context,
        ui: &mut egui::Ui,
        index: usize,
        key: FieldKey,
    ) {
        let page_id = self.pages[index].id;
        let value = self.pages[index].invoice.field(key);
        let active_edit = self.field_drafts.get(&(page_id, key));
        let is_draft = self.has_unconfirmed_export_draft(page_id, key);
        let mut text = active_edit
            .cloned()
            .or_else(|| {
                self.batch_draft_text(&self.pages[index], key)
                    .map(str::to_owned)
            })
            .or_else(|| value.and_then(editable_field_value).map(str::to_owned))
            .unwrap_or_default();
        let status = value
            .map(|field| field.review)
            .unwrap_or(ReviewStatus::NotRecognized);
        let raw = value.and_then(|field| field.raw_ocr.clone());
        let prior = value
            .filter(|field| field.review != ReviewStatus::HumanConfirmed)
            .and_then(|field| field.chosen_value.clone());
        let existing_region = value
            .and_then(|field| field.evidence.as_ref())
            .filter(|evidence| evidence.stamp == self.pages[index].invoice.source())
            .map(|evidence| evidence.region);
        let pending_region = self
            .region
            .filter(|(field, _)| *field == key)
            .map(|(_, region)| region);
        let active = self.region_edit == Some(key) || self.focused_field == Some(key);
        ui.push_id((page_id, key), |ui| {
            egui::Frame::new()
                .fill(Color32::WHITE)
                .stroke(Stroke::new(
                    if active { 1.5 } else { 1.0 },
                    if active { ACTION } else { LINE },
                ))
                .corner_radius(5)
                .inner_margin(egui::Margin::symmetric(6, 3))
                .show(ui, |ui| {
                    let response = ui
                        .horizontal(|ui| {
                            let label_id = ui
                                .allocate_ui_with_layout(
                                    Vec2::new(101.0, EDIT_HEIGHT),
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.y = 1.0;
                                        ui.set_max_width(101.0);
                                        ui.set_min_width(101.0);
                                        let field_label =
                                            ui.label(RichText::new(field_title(key)).strong());
                                        let (label, color) = if is_draft {
                                            (review::PendingState::ManualDraft.label(), PENDING)
                                        } else if matches!(
                                            status,
                                            ReviewStatus::HumanConfirmed
                                                | ReviewStatus::ConfirmedBlank
                                        ) {
                                            (review_title(status), ACTION)
                                        } else {
                                            (review_title(status), PENDING)
                                        };
                                        ui.label(RichText::new(label).size(12.0).color(color));
                                        field_label.id
                                    },
                                )
                                .inner;
                            field_input(ui, &mut text, label_id, "輸入票面文字")
                        })
                        .inner;
                    let changed = response.changed();
                    let enter = ui.is_enabled()
                        && response.lost_focus()
                        && ui.input(|input| input.key_pressed(egui::Key::Enter));
                    if self.field_to_focus == Some(key) && ui.is_enabled() {
                        self.field_to_focus = None;
                        self.focused_field = Some(key);
                        response.scroll_to_me(Some(egui::Align::Center));
                        response.request_focus();
                    }
                    if response.gained_focus() && self.region_edit.is_none() {
                        self.focused_field = Some(key);
                        if self.region.is_some_and(|(field, _)| field != key) {
                            self.region = None;
                        }
                    }
                    if changed {
                        self.batch_review.discard_field(page_id, key);
                        self.field_drafts.insert((page_id, key), text.clone());
                        self.dirty = true;
                    }
                    ui.horizontal_wrapped(|ui| {
                        let selected_region = pending_region.or(existing_region);
                        if ui
                            .add_enabled(!text.trim().is_empty(), primary_button("確認"))
                            .clicked()
                            || (enter && !text.trim().is_empty())
                        {
                            if self.pages[index]
                                .invoice
                                .confirm(key, text.clone(), selected_region)
                            {
                                if identity_field(key) {
                                    self.reopen_duplicate_links(index);
                                }
                                self.dirty = true;
                                self.field_drafts.remove(&(page_id, key));
                                self.batch_review.discard_field(page_id, key);
                                self.error = None;
                                self.notice = if unusual_field_format(key, &text) {
                                    format!("已保留{}原文。格式未能自動核對。", field_title(key))
                                } else {
                                    format!("已核對{}。", field_title(key))
                                };
                            } else {
                                self.error =
                                    Some(format!("無法確認{}，請檢查內容。", field_title(key)));
                            }
                        }
                        if key != FieldKey::AccountingNote && self.preview.is_some() {
                            if ui
                                .add(egui::Button::selectable(
                                    self.region_edit == Some(key),
                                    "框選來源",
                                ))
                                .clicked()
                            {
                                self.region_edit = if self.region_edit == Some(key) {
                                    None
                                } else {
                                    Some(key)
                                };
                                self.region_anchor = None;
                            }
                            let template_exists = ocr::locate_field(
                                self.pages[index].invoice.source(),
                                self.pages[index].kind,
                                key,
                            )
                            .is_some();
                            let manual_region = pending_region.or_else(|| {
                                (!template_exists).then_some(existing_region).flatten()
                            });
                            if cfg!(feature = "onnx-ocr")
                                && self.pages[index].included
                                && ui
                                    .add_enabled(
                                        self.pages[index].included,
                                        egui::Button::new("辨識此欄"),
                                    )
                                    .clicked()
                            {
                                self.recognize(context, index, vec![(key, manual_region)]);
                            }
                        }
                        ui.menu_button("更多", |ui| {
                            for (label, state) in [
                                ("確認空白", ReviewStatus::ConfirmedBlank),
                                ("不適用", ReviewStatus::NotApplicable),
                                ("有遮擋", ReviewStatus::Occluded),
                                ("待確認", ReviewStatus::Unreadable),
                            ] {
                                if ui.button(label).clicked() {
                                    if self.pages[index].invoice.mark(key, state, selected_region) {
                                        if identity_field(key) {
                                            self.reopen_duplicate_links(index);
                                        }
                                        self.dirty = true;
                                        self.field_drafts.remove(&(page_id, key));
                                        self.batch_review.discard_field(page_id, key);
                                    }
                                    ui.close();
                                }
                            }
                            if let Some(raw) = raw.as_deref().filter(|raw| *raw != text) {
                                ui.separator();
                                ui.label(RichText::new("辨識原文").strong());
                                ui.label(RichText::new(raw).color(MUTED));
                            }
                            if let Some(prior) = prior.as_deref() {
                                ui.separator();
                                ui.label(RichText::new("上一影格的核對值").strong());
                                ui.label(RichText::new(prior).color(MUTED));
                            }
                        })
                        .response
                        .on_hover_text("標記欄位，或查看辨識原文與上一影格的核對值");
                    });
                })
        });
    }

    fn canvas(&mut self, context: &egui::Context, ui: &mut egui::Ui, enabled: bool) {
        if self.source_video.is_none() {
            ui.centered_and_justified(|ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height().max(20.0) * 0.24);
                    ui.label(RichText::new("整理一段發票影片").size(29.0).strong());
                    ui.label(
                        RichText::new("拖放 MP4、MOV 或從本機選檔")
                            .size(15.0)
                            .color(MUTED),
                    );
                    ui.add_space(10.0);
                    if ui
                        .add_enabled(enabled, primary_button("選擇影片"))
                        .clicked()
                    {
                        self.pick_video(context);
                    }
                });
            });
            return;
        }
        let index = self.selected_index();
        ui.add_enabled_ui(enabled, |ui| self.image_toolbar(context, ui, index));
        let Some(index) = index else {
            ui.centered_and_justified(|ui| ui.label("從影片擷取一張發票後即可覆核欄位。"));
            return;
        };
        if self.preview.is_none() {
            ui.centered_and_justified(|ui| {
                if ui
                    .add_enabled(enabled, egui::Button::new("重新讀取截圖"))
                    .clicked()
                {
                    self.select_page(context, self.pages[index].id);
                }
            });
            return;
        }
        let mode_prompt = if self.crop_editing {
            Some("拖曳四角使框線貼合發票邊緣，再按完成裁切。")
        } else if let Some(key) = self.region_edit {
            ui.label(
                RichText::new(format!("拖曳框選「{}」的值", field_title(key)))
                    .strong()
                    .color(ACTION),
            );
            None
        } else {
            None
        };
        if let Some(prompt) = mode_prompt {
            ui.label(RichText::new(prompt).color(ACTION));
        }
        let editing = enabled && (self.crop_editing || self.region_edit.is_some());
        let sense = if editing {
            egui::Sense::drag()
        } else {
            egui::Sense::hover()
        };
        let texture = self
            .preview
            .as_ref()
            .expect("checked preview")
            .texture
            .clone();
        egui::ScrollArea::both()
            .id_salt(("invoice-image", self.pages[index].id))
            .auto_shrink([false, false])
            .scroll_source(egui::scroll_area::ScrollSource {
                drag: !editing,
                ..Default::default()
            })
            .show_viewport(ui, |ui, viewport| {
                let Some(response) =
                    preview::paint(ui, viewport.size(), &texture, self.zoom, sense)
                else {
                    return;
                };
                if enabled && self.crop_editing {
                    self.corners(context, ui, index, &response);
                } else if !self.crop_editing {
                    let corners = self.pages[index].source.corners;
                    if !self.show_corrected && corners != FULL_PAGE {
                        ui.painter()
                            .with_clip_rect(response.rect)
                            .add(egui::Shape::closed_line(
                                corners.map(|point| to_pos(response.rect, point)).to_vec(),
                                Stroke::new(1.5, MUTED),
                            ));
                    }
                    if self.region_edit.is_some()
                        || self.region.is_some()
                        || self.focused_field.is_some()
                    {
                        self.field_region(ui, index, &response, enabled);
                    }
                }
            });
    }

    fn image_toolbar(&mut self, context: &egui::Context, ui: &mut egui::Ui, index: Option<usize>) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("選擇影格").clicked() {
                self.open_video_review(context);
            }
            if self.preview.is_some() {
                self.zoom_controls(ui);
            }
            if let Some(index) = index {
                if self.crop_editing && ui.button("完成裁切").clicked() {
                    self.toggle_crop(context, index);
                }
                ui.menu_button("截圖工具", |ui| {
                    ui.set_max_width(272.0);
                    self.image_tools(context, ui, index);
                });
                let image_label = if self.show_corrected && !self.crop_editing {
                    "校正圖"
                } else {
                    "原圖"
                };
                let time = format_time(self.pages[index].source.timestamp_ms);
                let crop_note = if self.pages[index].source.corners != FULL_PAGE {
                    "\n框線內為 PDF 匯出範圍"
                } else {
                    ""
                };
                ui.label(RichText::new(image_label).color(MUTED))
                    .on_hover_text(format!("第 {} 張　{time}{crop_note}", index + 1));
            }
        });
    }

    fn image_tools(&mut self, context: &egui::Context, ui: &mut egui::Ui, index: usize) {
        ui.horizontal_wrapped(|ui| {
            let id = self.pages[index].id;
            let current = self.pages[index].source.timestamp_ms;
            let previous = self.pages[index]
                .suggestions
                .iter()
                .rev()
                .find(|source| source.timestamp_ms < current)
                .map(|source| source.timestamp_ms);
            let next = self.pages[index]
                .suggestions
                .iter()
                .find(|source| source.timestamp_ms > current)
                .map(|source| source.timestamp_ms);
            if ui
                .add_enabled(current > 0, egui::Button::new("前一幀"))
                .clicked()
            {
                ui.close();
                self.capture(
                    context,
                    FrameTarget::Change(id),
                    previous.unwrap_or(current.saturating_sub(50)),
                );
            }
            if ui
                .add_enabled(
                    current.saturating_add(1) < self.duration_ms.unwrap_or(u64::MAX),
                    egui::Button::new("下一幀"),
                )
                .clicked()
            {
                ui.close();
                self.capture(
                    context,
                    FrameTarget::Change(id),
                    next.unwrap_or(current.saturating_add(1)),
                );
            }
        });
        ui.horizontal_wrapped(|ui| {
            let ready = self.preview.is_some();
            let geometry_action = if self.crop_editing {
                "完成裁切"
            } else {
                "四角裁切"
            };
            if ui
                .add_enabled(ready, egui::Button::new(geometry_action))
                .clicked()
            {
                self.toggle_crop(context, index);
                ui.close();
            }
            if ready && !self.crop_editing && self.pages[index].source.corners != FULL_PAGE {
                let label = if self.show_corrected {
                    "顯示原圖"
                } else {
                    "顯示校正圖"
                };
                if ui.button(label).clicked() {
                    self.show_corrected = !self.show_corrected;
                    self.region_anchor = None;
                    self.refresh_preview(context);
                }
            }
            if ui.add_enabled(ready, egui::Button::new("旋轉")).clicked() {
                let previous = self.pages[index].source;
                let source = &mut self.pages[index].source;
                source.quarter_turns = (source.quarter_turns + 1) % 4;
                let [a, b, c, d] = source.corners.map(|[x, y]| [1.0 - y, x]);
                source.corners = [d, a, b, c];
                self.update_geometry(context, index, previous);
            }
            if self.crop_editing && ui.button("重設四角").clicked() {
                let previous = self.pages[index].source;
                self.pages[index].source.corners = FULL_PAGE;
                self.update_geometry(context, index, previous);
            }
            if ready
                && !self.crop_editing
                && ui
                    .checkbox(&mut self.enhance_preview, "清晰度增強")
                    .changed()
            {
                self.refresh_preview(context);
            }
            let page = &mut self.pages[index];
            let include_label = if page.included {
                "排除此頁"
            } else {
                "還原此頁"
            };
            if ui.button(include_label).clicked() {
                let previous = page.included;
                let duplicate_of = page.duplicate_of.take();
                page.included = !previous;
                let page_id = page.id;
                self.remember(Undo::Include {
                    page_id,
                    previous,
                    duplicate_of,
                });
                ui.close();
            }
        });
    }

    fn toggle_crop(&mut self, context: &egui::Context, index: usize) {
        self.crop_editing = !self.crop_editing;
        if !self.crop_editing {
            self.show_corrected = self.pages[index].source.corners != FULL_PAGE;
        }
        self.region_edit = None;
        self.region_anchor = None;
        self.refresh_preview(context);
    }

    fn zoom_controls(&mut self, ui: &mut egui::Ui) {
        if ui
            .add(egui::Button::new("−").min_size(Vec2::splat(CONTROL_HEIGHT)))
            .on_hover_text("縮小截圖")
            .clicked()
        {
            self.zoom = (self.zoom - 0.25).max(0.5);
        }
        if ui
            .add(egui::Button::new("＋").min_size(Vec2::splat(CONTROL_HEIGHT)))
            .on_hover_text("放大截圖")
            .clicked()
        {
            self.zoom = (self.zoom + 0.25).min(3.0);
        }
        if ui
            .button(format!("{:.0}%", self.zoom * 100.0))
            .on_hover_text("回到符合視窗大小")
            .clicked()
        {
            self.zoom = 1.0;
        }
    }

    fn corners(
        &mut self,
        context: &egui::Context,
        ui: &egui::Ui,
        index: usize,
        response: &egui::Response,
    ) {
        let rect = response.rect;
        let corners = self.pages[index].source.corners;
        if response.drag_started()
            && let Some(start) = ui.input(|input| input.pointer.press_origin())
            && let Some(corner) = corners
                .iter()
                .enumerate()
                .map(|(index, point)| (index, to_pos(rect, *point).distance(start)))
                .filter(|(_, distance)| *distance < 22.0)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(index, _)| index)
        {
            self.corner_drag = Some(CornerDrag {
                index: corner,
                previous: self.pages[index].source,
                start: image_pos(rect, start),
            });
        }
        if let Some(drag) = self.corner_drag {
            if let Some(pos) = response.interact_pointer_pos() {
                let mut next = self.pages[index].source.corners;
                let current = image_pos(rect, pos);
                next[drag.index] = std::array::from_fn(|axis| {
                    (drag.previous.corners[drag.index][axis] + (current[axis] - drag.start[axis]))
                        .clamp(0.0, 1.0)
                });
                if valid_corners(&next) {
                    self.pages[index].source.corners = next;
                }
            }
            if response.drag_stopped() {
                self.corner_drag = None;
                if drag.previous.corners != self.pages[index].source.corners {
                    self.update_geometry(context, index, drag.previous);
                }
            }
        }
        let points = self.pages[index]
            .source
            .corners
            .map(|point| to_pos(rect, point));
        draw_image_box(ui.painter(), &points, MARK);
        for point in points {
            ui.painter().circle_filled(point, 8.0, MARK);
            ui.painter()
                .circle_stroke(point, 8.0, Stroke::new(2.0, Color32::BLACK));
        }
    }

    fn field_region(
        &mut self,
        ui: &mut egui::Ui,
        index: usize,
        response: &egui::Response,
        enabled: bool,
    ) {
        let rect = response.rect;
        let transform = if self.show_corrected {
            Perspective::new(self.pages[index].source.corners)
        } else {
            Perspective::new(FULL_PAGE)
        };
        let painter = ui.painter().with_clip_rect(rect);
        let invoice = &self.pages[index].invoice;
        let region = self.region.map(|(_, region)| region).or_else(|| {
            let evidence = invoice.field(self.focused_field?)?.evidence?;
            (evidence.stamp == invoice.source()).then_some(evidence.region)
        });
        if let Some(region) = region {
            let source = box_corners(region);
            let positions: Vec<_> = source
                .iter()
                .filter_map(|point| transform.inverse(*point))
                .map(|point| to_pos(rect, point))
                .collect();
            if positions.len() == 4 {
                draw_image_box(&painter, &positions, MARK);
            }
        }
        let Some(key) = self.region_edit.filter(|_| enabled) else {
            return;
        };
        if response.drag_started() {
            self.region_anchor = ui
                .input(|input| input.pointer.press_origin())
                .map(|pos| from_pos(rect, pos));
        }
        if let (Some(anchor), Some(cursor)) = (self.region_anchor, response.interact_pointer_pos())
        {
            let region = Rect::from_two_pos(to_pos(rect, anchor), cursor).intersect(rect);
            let points = [
                region.left_top(),
                region.right_top(),
                region.right_bottom(),
                region.left_bottom(),
            ];
            draw_image_box(&painter, &points, MARK_PENDING);
            if response.drag_stopped() {
                self.region_anchor = None;
                if region.width() >= 4.0 && region.height() >= 4.0 {
                    let min = from_pos(rect, region.min);
                    let max = from_pos(rect, region.max);
                    let selection =
                        NormalizedBox::new(min[0], min[1], max[0] - min[0], max[1] - min[1]);
                    if let Some(region) =
                        selection.and_then(|region| transform.region_to_source(region))
                    {
                        self.region = Some((key, region));
                        self.region_edit = None;
                        self.notice = format!("已框選{}的來源，請核對欄位。", field_title(key));
                    }
                }
            }
        }
        if response.drag_stopped() {
            self.region_anchor = None;
        }
    }

    fn confirm_intent(&mut self, context: &egui::Context) {
        if self.intent.is_none() || self.export_request.is_some() || self.job.is_some() {
            return;
        }
        egui::Modal::new(egui::Id::new("unsaved")).show(context, |ui| {
            ui.heading("目前的修改尚未匯出");
            ui.label("要先匯出 PDF，還是捨棄這批修改？");
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        self.pages.iter().any(|page| page.included),
                        egui::Button::new("匯出 PDF"),
                    )
                    .clicked()
                {
                    self.export_dialog();
                }
                if ui.button("捨棄").clicked() {
                    self.continue_intent(context);
                }
                if ui.button("取消").clicked() {
                    self.intent = None;
                }
            });
        });
    }

    fn confirm_export(&mut self, context: &egui::Context) {
        let Some(mut request) = self.export_request.take() else {
            return;
        };
        let available: Vec<_> = self
            .pages
            .iter()
            .enumerate()
            .filter_map(|(index, page)| page.included.then_some(index + 1))
            .collect();
        let mut choose_font = false;
        let mut choose_output = false;
        let mut cancelled = false;
        let mut accepted = None;
        let mut goto = None;
        let modal = egui::Modal::new(egui::Id::new("export-confirmation")).show(context, |ui| {
            ui.set_width(470.0_f32.min(context.content_rect().width() - 28.0));
            ui.heading("匯出 PDF");
            let mut export_numbers = None;
            let mut has_pending = false;
            egui::ScrollArea::vertical()
                .id_salt("export-dialog-body")
                .auto_shrink([false, true])
                .max_height((context.content_rect().height() - 114.0).max(180.0))
                .show(ui, |ui| {
                    let previous_mode = request.mode;
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut request.mode, exporting::Mode::Single, "單檔");
                        ui.selectable_value(&mut request.mode, exporting::Mode::Batches, "分批");
                        ui.selectable_value(&mut request.mode, exporting::Mode::Selected, "指定頁面");
                    });
                    if request.mode != previous_mode {
                        request.target = None;
                    }
                    if request.mode == exporting::Mode::Batches {
                        ui.horizontal(|ui| {
                            ui.label("每份 PDF 的頁數");
                            ui.add(
                                egui::DragValue::new(&mut request.batch_size)
                                    .range(1..=pdf::MAX_IMAGE_PAGES),
                            );
                        });
                    }
                    let selected = if request.mode == exporting::Mode::Selected {
                        ui.horizontal(|ui| {
                            ui.label("左側發票截圖的頁碼");
                            ui.add(
                                egui::TextEdit::singleline(&mut request.range)
                                    .char_limit(512)
                                    .desired_width(220.0)
                                    .hint_text("例如 1,3-5"),
                            );
                        });
                        exporting::selected_numbers(&available, &request.range)
                    } else {
                        Ok(available.clone())
                    };
                    ui.checkbox(&mut request.enhance, "增強截圖清晰度");
                    ui.horizontal(|ui| {
                        choose_font = ui.small_button("更換 PDF 字型").clicked();
                        if let Some(name) = self.font_path.as_deref().and_then(Path::file_name) {
                            ui.label(name.to_string_lossy());
                        }
                    });

                    let has_selected = selected.as_ref().is_ok_and(|items| !items.is_empty());
                    choose_output = ui
                        .add_enabled(
                            has_selected,
                            egui::Button::new(if request.mode == exporting::Mode::Batches {
                                "選擇匯出資料夾"
                            } else {
                                "選擇 PDF 儲存位置"
                            }),
                        )
                        .clicked();
                    if let Some(target) = &request.target {
                        let path = target.path().display().to_string();
                        ui.add(egui::Label::new(&path).truncate()).on_hover_text(path);
                        if matches!(target, exporting::Target::File(destination) if destination.exists()) {
                            ui.label(
                                RichText::new("此處已有同名檔案，匯出成功後會取代它。").color(PENDING),
                            );
                        }
                    }
                    if let Ok(numbers) = selected {
                        let file_too_large = request.mode != exporting::Mode::Batches
                            && numbers.len() > pdf::MAX_IMAGE_PAGES;
                        if numbers.is_empty() {
                            ui.label("沒有可匯出的發票截圖。");
                        } else if file_too_large {
                            ui.label(format!(
                                "每份 PDF 可放 {} 頁。請改用分批匯出或縮小範圍。",
                                pdf::MAX_IMAGE_PAGES
                            ));
                        } else if request.mode == exporting::Mode::Batches {
                            ui.label(format!(
                                "{} 張截圖會分成 {} 個 PDF，放在新建的子資料夾。",
                                numbers.len(),
                                numbers.len().div_ceil(request.batch_size.max(1)),
                            ));
                        } else {
                            ui.label(format!("{} 張截圖，每張一頁。", numbers.len()));
                        }
                        let pending: Vec<_> = self
                            .pending_reviews()
                            .into_iter()
                            .filter(|item| numbers.binary_search(&item.page_number).is_ok())
                            .collect();
                        let has_draft = pending
                            .iter()
                            .any(|item| self.has_unconfirmed_export_draft(item.page_id, item.key));
                        if !pending.is_empty() {
                            ui.separator();
                            ui.label(
                                RichText::new(format!("{} 個欄位待確認。點選項目可定位。", pending.len()))
                                    .color(PENDING),
                            );
                            goto = review::show_pending(ui, &pending);
                            if has_draft {
                                ui.label("請先處理未確認的手動輸入。");
                            }
                        }
                        has_pending = !pending.is_empty();
                        if !numbers.is_empty()
                            && !file_too_large
                            && request.target.is_some()
                            && self.font_path.is_some()
                            && !has_draft
                        {
                            export_numbers = Some(numbers);
                        }
                    } else if let Err(error) = selected {
                        ui.label(RichText::new(error).color(PENDING));
                    }
                });
            ui.horizontal(|ui| {
                let label = if has_pending {
                    "略過待確認欄位並匯出"
                } else {
                    "匯出"
                };
                if ui
                    .add_enabled(export_numbers.is_some(), primary_button(label))
                    .clicked()
                {
                    accepted = export_numbers.take();
                }
                cancelled = ui.button("取消").clicked();
            });
        });
        if let Some((page, key)) = goto {
            self.intent = None;
            self.go_to_review_field(context, page, key);
            return;
        }
        if cancelled || modal.should_close() {
            return;
        }
        if choose_font {
            self.choose_pdf_font();
        }
        if choose_output && let Some(target) = self.choose_output(request.mode) {
            request.target = Some(target);
        }
        if let Some(numbers) = accepted
            && let Some(target) = request.target.take()
        {
            self.start_export(
                context,
                target,
                &numbers,
                request.batch_size,
                request.enhance,
            );
        } else {
            self.export_request = Some(request);
        }
    }
}

fn shortcut(context: &egui::Context, key: egui::Key) -> bool {
    context.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, key))
}

fn identity_field(key: FieldKey) -> bool {
    matches!(
        key,
        FieldKey::InvoiceNumber | FieldKey::Period | FieldKey::SellerTaxId
    )
}

fn current_value(page: &Page, key: FieldKey) -> Option<&str> {
    let value = page.invoice.field(key)?;
    (value.review == ReviewStatus::HumanConfirmed)
        .then_some(value.chosen_value.as_deref())
        .flatten()
}

fn editable_field_value(field: &FieldValue) -> Option<&str> {
    match field.review {
        ReviewStatus::HumanConfirmed => field.chosen_value.as_deref(),
        ReviewStatus::Candidate => field.ocr_candidate.as_deref(),
        _ => None,
    }
}

fn identity(page: &Page) -> InvoiceIdentity<'_> {
    InvoiceIdentity {
        source: page.invoice.source(),
        confirmed_number: current_value(page, FieldKey::InvoiceNumber),
        confirmed_period: current_value(page, FieldKey::Period),
        confirmed_seller_tax_id: current_value(page, FieldKey::SellerTaxId),
        appearance: page.appearance,
        copy_role: page.copy_role,
    }
}

fn unusual_field_format(key: FieldKey, text: &str) -> bool {
    match key {
        FieldKey::InvoiceNumber => ocr::normalize_invoice_number(text).is_none(),
        FieldKey::IssuedDate => ocr::normalize_date(text).is_none(),
        FieldKey::SalesAmount | FieldKey::TaxAmount | FieldKey::TotalAmount => {
            ocr::parse_amount(text).is_none()
        }
        _ => false,
    }
}

fn kind_title(kind: InvoiceKind) -> &'static str {
    match kind {
        InvoiceKind::Duplicate => "二聯式",
        InvoiceKind::Triplicate => "三聯式",
        InvoiceKind::Other => "其他票面",
        InvoiceKind::Unknown => "未指定",
    }
}

fn role_title(role: CopyRole) -> &'static str {
    match role {
        CopyRole::Stub => "存根聯",
        CopyRole::Deduction => "扣抵聯",
        CopyRole::Receipt => "收執聯",
        CopyRole::Unknown => "未指定聯次",
    }
}

fn color_title(color: PaperAppearance) -> &'static str {
    match color {
        PaperAppearance::White => "白紙",
        PaperAppearance::Red => "紅紙",
        PaperAppearance::Unknown => "未指定紙色",
    }
}

fn relation_title(relation: PaperRelationship) -> &'static str {
    match relation {
        PaperRelationship::VerifiedCompanionCopies => "同號紅白聯",
        PaperRelationship::VerifiedSameSheet => "同紙回翻",
        PaperRelationship::Uncertain => "待確認",
    }
}

fn format_time(milliseconds: u64) -> String {
    let total_seconds = milliseconds / 1_000;
    if total_seconds >= 3_600 {
        format!(
            "{:02}:{:02}:{:02}",
            total_seconds / 3_600,
            (total_seconds / 60) % 60,
            total_seconds % 60
        )
    } else {
        format!("{:02}:{:02}", total_seconds / 60, total_seconds % 60)
    }
}

fn field_title(key: FieldKey) -> &'static str {
    match key {
        FieldKey::InvoiceNumber => "發票號碼",
        FieldKey::Period => "印刷期別",
        FieldKey::IssuedDate => "開立日期",
        FieldKey::ItemText => "品名原文",
        FieldKey::AccountingNote => "會計摘要",
        FieldKey::SalesAmount => "銷售額",
        FieldKey::TaxAmount => "營業稅",
        FieldKey::TotalAmount => "總額",
        FieldKey::BuyerName => "買方名稱",
        FieldKey::BuyerTaxId => "買方統編",
        FieldKey::SellerName => "賣方名稱",
        FieldKey::SellerTaxId => "賣方統編",
        FieldKey::TaxType => "課稅別",
    }
}

fn review_title(status: ReviewStatus) -> &'static str {
    match status {
        ReviewStatus::HumanConfirmed => "已核對",
        ReviewStatus::ConfirmedBlank => "已確認空白",
        ReviewStatus::Candidate => "辨識候選待確認",
        ReviewStatus::StaleSource => "來源已變更",
        ReviewStatus::NotApplicable => "不適用",
        ReviewStatus::Occluded => "有遮擋",
        ReviewStatus::Conflicted => "資料有衝突",
        ReviewStatus::Unreadable | ReviewStatus::NotRecognized => "無值",
    }
}

fn to_color_image(image: &RgbImage) -> egui::ColorImage {
    egui::ColorImage::from_rgb(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    )
}

fn rotate(image: &RgbImage, turns: u8) -> RgbImage {
    match turns % 4 {
        1 => imageops::rotate90(image),
        2 => imageops::rotate180(image),
        3 => imageops::rotate270(image),
        _ => image.clone(),
    }
}

fn render_preview(image: &RgbImage, source: Source, corrected: bool) -> RgbImage {
    if corrected && source.corners != FULL_PAGE {
        if source.quarter_turns == 0 {
            return rectify_with_limit(image, source.corners, 1600);
        }
        let rotated = rotate(image, source.quarter_turns);
        return rectify_with_limit(&rotated, source.corners, 1600);
    }
    let preview = fit_thumbnail(image, 1600, 1600);
    if source.quarter_turns == 0 {
        preview
    } else {
        rotate(&preview, source.quarter_turns)
    }
}

fn preview_image_quality(original: RgbImage, enhance: bool) -> RgbImage {
    if enhance {
        video::enhance_invoice_image(&original, &AtomicBool::new(false)).unwrap_or(original)
    } else {
        original
    }
}

fn fit_thumbnail(image: &RgbImage, max_width: u32, max_height: u32) -> RgbImage {
    let (width, height) = image.dimensions();
    if width <= max_width && height <= max_height {
        return image.clone();
    }
    let scale =
        (f64::from(max_width) / f64::from(width)).min(f64::from(max_height) / f64::from(height));
    let fit = |side: u32| (f64::from(side) * scale).round().max(1.0) as u32;
    imageops::thumbnail(image, fit(width), fit(height))
}

fn to_pos(rect: Rect, [x, y]: [f32; 2]) -> Pos2 {
    Pos2::new(
        rect.left() + x * rect.width(),
        rect.top() + y * rect.height(),
    )
}

fn from_pos(rect: Rect, pos: Pos2) -> [f32; 2] {
    image_pos(rect, pos).map(|coordinate| coordinate.clamp(0.0, 1.0))
}

fn image_pos(rect: Rect, pos: Pos2) -> [f32; 2] {
    [
        (pos.x - rect.left()) / rect.width(),
        (pos.y - rect.top()) / rect.height(),
    ]
}

fn draw_image_box(painter: &egui::Painter, points: &[Pos2], color: Color32) {
    for stroke in [
        Stroke::new(5.0, Color32::from_black_alpha(210)),
        Stroke::new(2.5, color),
    ] {
        painter.add(egui::Shape::closed_line(points.to_vec(), stroke));
    }
}

fn box_corners(region: NormalizedBox) -> [[f32; 2]; 4] {
    let left = region.x;
    let top = region.y;
    let right = left + region.width;
    let bottom = top + region.height;
    [[left, top], [right, top], [right, bottom], [left, bottom]]
}

fn valid_corners(corners: &[[f32; 2]; 4]) -> bool {
    corners
        .iter()
        .flatten()
        .all(|coordinate| (0.0..=1.0).contains(coordinate))
        && (0..4).all(|index| {
            let [ax, ay] = corners[index];
            let [bx, by] = corners[(index + 1) % 4];
            let [cx, cy] = corners[(index + 2) % 4];
            (bx - ax) * (cy - by) - (by - ay) * (cx - bx) > 0.005
        })
}

fn bounding_region(points: [[f32; 2]; 4]) -> Option<NormalizedBox> {
    if !points.iter().flatten().all(|value| value.is_finite()) {
        return None;
    }
    let [left, top] = points.iter().fold([1.0_f32, 1.0_f32], |[x, y], point| {
        [x.min(point[0]), y.min(point[1])]
    });
    let [right, bottom] = points.iter().fold([0.0_f32, 0.0_f32], |[x, y], point| {
        [x.max(point[0]), y.max(point[1])]
    });
    let left = left.clamp(0.0, 1.0);
    let top = top.clamp(0.0, 1.0);
    NormalizedBox::new(
        left,
        top,
        right.clamp(0.0, 1.0) - left,
        bottom.clamp(0.0, 1.0) - top,
    )
}

struct Perspective {
    horizontal: [f32; 3],
    vertical: [f32; 3],
    divisor: [f32; 2],
}

impl Perspective {
    fn new([[x0, y0], [x1, y1], [x2, y2], [x3, y3]]: [[f32; 2]; 4]) -> Self {
        let dx1 = x1 - x2;
        let dx2 = x3 - x2;
        let dy1 = y1 - y2;
        let dy2 = y3 - y2;
        let dx3 = x0 - x1 + x2 - x3;
        let dy3 = y0 - y1 + y2 - y3;
        let det = dx1 * dy2 - dx2 * dy1;
        let g = (dx3 * dy2 - dx2 * dy3) / det;
        let h = (dx1 * dy3 - dx3 * dy1) / det;
        Self {
            horizontal: [x1 - x0 + g * x1, x3 - x0 + h * x3, x0],
            vertical: [y1 - y0 + g * y1, y3 - y0 + h * y3, y0],
            divisor: [g, h],
        }
    }

    fn map(&self, [u, v]: [f32; 2]) -> [f32; 2] {
        let [a, b, c] = self.horizontal;
        let [d, e, f] = self.vertical;
        let [g, h] = self.divisor;
        let denominator = g * u + h * v + 1.0;
        [
            (a * u + b * v + c) / denominator,
            (d * u + e * v + f) / denominator,
        ]
    }

    fn inverse(&self, [x, y]: [f32; 2]) -> Option<[f32; 2]> {
        let [a, b, c] = self.horizontal;
        let [d, e, f] = self.vertical;
        let [g, h] = self.divisor;
        let determinant = (a - x * g) * (e - y * h) - (b - x * h) * (d - y * g);
        if determinant.abs() < 1.0e-6 {
            return None;
        }
        Some([
            ((x - c) * (e - y * h) - (y - f) * (b - x * h)) / determinant,
            ((a - x * g) * (y - f) - (d - y * g) * (x - c)) / determinant,
        ])
    }

    fn region_to_source(&self, region: NormalizedBox) -> Option<NormalizedBox> {
        bounding_region(box_corners(region).map(|point| self.map(point)))
    }
}

fn rectify(image: &RgbImage, corners: [[f32; 2]; 4]) -> RgbImage {
    rectify_with_limit(image, corners, image.width().max(image.height()))
}

fn rectify_with_limit(image: &RgbImage, corners: [[f32; 2]; 4], max_side: u32) -> RgbImage {
    let project = Perspective::new(corners);
    let [a, b, c, d] = corners;
    let distance = |[x1, y1]: [f32; 2], [x2, y2]: [f32; 2]| {
        ((x1 - x2) * image.width() as f32).hypot((y1 - y2) * image.height() as f32)
    };
    let width = distance(a, b).max(distance(d, c));
    let height = distance(a, d).max(distance(b, c));
    let scale = (max_side as f32 / width.max(height)).min(1.0);
    let width = (width * scale).round().max(1.0) as u32;
    let height = (height * scale).round().max(1.0) as u32;
    let mut corrected = RgbImage::new(width, height);
    for (x, y, pixel) in corrected.enumerate_pixels_mut() {
        let [sample_x, sample_y] = project.map([
            (x as f32 + 0.5) / width as f32,
            (y as f32 + 0.5) / height as f32,
        ]);
        let source_x = ((sample_x * image.width() as f32) as u32).min(image.width() - 1);
        let source_y = ((sample_y * image.height() as f32) as u32).min(image.height() - 1);
        *pixel = *image.get_pixel(source_x, source_y);
    }
    corrected
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_editor_only_prefills_clean_candidates_and_current_manual_values() {
        let key = FieldKey::BuyerTaxId;
        let mut invoice = InvoicePage::new(1, 2, 3);
        let region = NormalizedBox::new(0.2, 0.3, 0.4, 0.1).unwrap();
        let stamp = invoice.source();
        for (raw, expected) in [("統編", None), ("統編：00001234", Some("00001234"))] {
            assert!(invoice.apply_ocr_candidate(
                key,
                stamp,
                region,
                Some(raw.to_owned()),
                ocr::field_candidate(key, raw),
            ));
            let field = invoice.field(key).unwrap();
            assert_eq!(field.raw_ocr.as_deref(), Some(raw));
            assert_eq!(editable_field_value(field), expected);
        }
        assert!(invoice.mark(key, ReviewStatus::ConfirmedBlank, Some(region)));
        assert_eq!(editable_field_value(invoice.field(key).unwrap()), None);
        assert!(invoice.confirm(key, "00004321".into(), Some(region)));
        assert_eq!(
            editable_field_value(invoice.field(key).unwrap()),
            Some("00004321")
        );
        invoice.set_source(4);
        assert_eq!(editable_field_value(invoice.field(key).unwrap()), None);
        assert_eq!(
            invoice.field(key).unwrap().chosen_value.as_deref(),
            Some("00004321")
        );
    }

    #[test]
    fn source_revision_changes_after_external_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("recording.mp4");
        fs::write(&path, b"initial").unwrap();
        let revision = VideoRevision::read(&path).unwrap();
        let video = LocalVideo {
            path: path.clone(),
            revision,
        };
        assert!(video.assert_unchanged().is_ok());
        fs::write(&path, b"revised recording").unwrap();
        assert!(video.assert_unchanged().is_err());
        let first = RgbImage::new(2, 2);
        let mut second = first.clone();
        second.put_pixel(0, 0, image::Rgb([1, 0, 0]));
        assert_ne!(fingerprint(&first), fingerprint(&second));
    }

    #[test]
    fn perspective_keeps_field_region_on_source_paper() {
        let corners = [[0.20, 0.15], [0.90, 0.20], [0.80, 0.90], [0.12, 0.75]];
        assert!(valid_corners(&corners));
        let transform = Perspective::new(corners);
        for (source, destination) in FULL_PAGE.into_iter().zip(corners) {
            let mapped = transform.map(source);
            let recovered = transform.inverse(mapped).unwrap();
            for axis in 0..2 {
                assert!((mapped[axis] - destination[axis]).abs() < 1.0e-5);
                assert!((recovered[axis] - source[axis]).abs() < 1.0e-5);
            }
        }
        let field = NormalizedBox::new(0.15, 0.2, 0.3, 0.4).unwrap();
        let original = transform.region_to_source(field).unwrap();
        assert!(original.x > 0.15 && original.y > 0.15);
    }

    #[test]
    fn mock_detected_corners_do_not_change_the_original_preview() {
        let image = RgbImage::from_fn(320, 180, |x, y| image::Rgb([(x % 255) as u8, y as u8, 0]));
        let corners = [[0.08, 0.18], [0.94, 0.24], [0.79, 0.89], [0.19, 0.78]];
        let mut source = Source::new(0, Some(corners));
        assert_eq!(render_preview(&image, source, false), image);

        let corrected = render_preview(&image, source, true);
        assert_eq!(corrected, rectify(&image, corners));
        assert_ne!(corrected.dimensions(), image.dimensions());

        source.quarter_turns = 1;
        assert_eq!(
            render_preview(&image, source, false).dimensions(),
            (180, 320)
        );
    }

    #[test]
    fn mock_full_hd_preview_and_list_thumbnail_keep_the_source_aspect_ratio() {
        let source = Source::new(0, None);
        let portrait = RgbImage::new(1080, 1920);
        let landscape = RgbImage::new(1920, 1080);
        assert_eq!(
            render_preview(&portrait, source, false).dimensions(),
            (900, 1600)
        );
        assert_eq!(
            render_preview(&landscape, source, false).dimensions(),
            (1600, 900)
        );
        assert_eq!(fit_thumbnail(&portrait, 96, 56).dimensions(), (32, 56));
        assert_eq!(fit_thumbnail(&landscape, 96, 56).dimensions(), (96, 54));
    }

    #[test]
    fn mock_source_box_coordinates_survive_preview_zoom_and_scroll() {
        let unit_points = [[0.21, 0.34], [0.69, 0.54]];
        for (origin, size) in [
            (Pos2::new(25.0, 100.0), Vec2::new(260.0, 340.0)),
            (Pos2::new(-75.0, -230.0), Vec2::new(648.0, 850.0)),
        ] {
            let rect = Rect::from_min_size(origin, size);
            for point in unit_points {
                let recovered = from_pos(rect, to_pos(rect, point));
                for axis in 0..2 {
                    assert!((recovered[axis] - point[axis]).abs() < 1.0e-6);
                }
            }
        }
    }

    #[test]
    fn replacing_a_frame_clears_only_its_unconfirmed_field_drafts() {
        let mut desktop = Desktop::new(&egui::Context::default());
        let candidate = PageCandidate {
            id: 1,
            start_ms: 0,
            end_ms: 100,
            best: video::FrameCandidate {
                timestamp_ms: 0,
                source_frame_index: None,
                paper_quad: None,
                score: 1.0,
            },
            alternatives: Vec::new(),
            suspected_duplicate_of: None,
        };
        desktop.add_candidate(candidate.clone());
        desktop.add_candidate(candidate);
        let first = (desktop.pages[0].id, FieldKey::InvoiceNumber);
        let other = (desktop.pages[1].id, FieldKey::InvoiceNumber);
        desktop.field_drafts.insert(first, "Mock A".into());
        desktop.field_drafts.insert(other, "Mock B".into());
        let mut rotated = desktop.pages[0].source;
        rotated.quarter_turns = 1;
        desktop.change_source(0, rotated);
        assert!(desktop.field_drafts.contains_key(&first));
        desktop.change_source(0, Source::new(80, None));
        assert!(!desktop.field_drafts.contains_key(&first));
        assert_eq!(desktop.field_drafts[&other], "Mock B");
    }

    #[test]
    fn pdf_keeps_confirmed_values_and_omits_unconfirmed_candidates() {
        let mut desktop = Desktop::new(&egui::Context::default());
        desktop.add_candidate(PageCandidate {
            id: 1,
            start_ms: 0,
            end_ms: 100,
            best: video::FrameCandidate {
                timestamp_ms: 0,
                source_frame_index: None,
                paper_quad: None,
                score: 1.0,
            },
            alternatives: Vec::new(),
            suspected_duplicate_of: None,
        });
        let page = &mut desktop.pages[0];
        let region = NormalizedBox::new(0.2, 0.2, 0.2, 0.1).unwrap();
        let stamp = page.invoice.source();
        page.invoice
            .apply_ocr(FieldKey::InvoiceNumber, stamp, region, "AB00009999".into());
        page.invoice
            .confirm(FieldKey::TotalAmount, "伍佰元整".into(), Some(region));
        page.invoice
            .confirm(FieldKey::ItemText, "合成品名".into(), None);
        page.invoice
            .confirm(FieldKey::AccountingNote, "合成內部摘要".into(), None);
        page.invoice
            .confirm(FieldKey::SellerName, "合成商家".into(), Some(region));
        let pdf = export_record(page, false);

        assert!(unusual_field_format(FieldKey::TotalAmount, "伍佰元整"));
        assert!(!pdf.reviewed);
        assert_eq!(pdf.fields.len(), 4);
        assert!(
            !pdf.fields
                .iter()
                .any(|field| field.key == FieldKey::InvoiceNumber)
        );
        assert!(pdf.fields.iter().any(|field| matches!(
            &field.value,
            ReviewedFieldValue::Confirmed { text, source_box: Some(_) } if text == "伍佰元整"
        )));
        assert!(pdf.fields.iter().any(|field| matches!(
            &field.value,
            ReviewedFieldValue::Confirmed { text, source_box: None } if text == "合成品名"
        )));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn desktop_export_uses_only_the_kept_cropped_paper() {
        use std::process::Command;
        use std::time::Instant;

        let directory = tempfile::tempdir().unwrap();
        let movie = directory.path().join("mock-paper.mp4");
        let status = Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-nostdin",
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=200x160:r=20:d=0.5",
                "-vf",
                "drawbox=x=50:y=40:w=100:h=80:c=white:t=fill",
                "-threads",
                "1",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&movie)
            .status()
            .unwrap();
        assert!(status.success());

        let context = egui::Context::default();
        let mut desktop = Desktop::new(&context);
        desktop.source_video = Some(LocalVideo {
            revision: VideoRevision::read(&movie).unwrap(),
            path: movie,
        });
        let candidate = PageCandidate {
            id: 1,
            start_ms: 0,
            end_ms: 100,
            best: video::FrameCandidate {
                timestamp_ms: 0,
                source_frame_index: None,
                paper_quad: None,
                score: 1.0,
            },
            alternatives: Vec::new(),
            suspected_duplicate_of: None,
        };
        desktop.add_candidate(candidate.clone());
        desktop.add_candidate(candidate);
        desktop.pages[0].source.corners = [[0.25, 0.25], [0.75, 0.25], [0.75, 0.75], [0.25, 0.75]];
        desktop.pages[0]
            .invoice
            .confirm(FieldKey::ItemText, "合成品名".into(), None);
        desktop.pages[0].invoice.confirm(
            FieldKey::TotalAmount,
            "伍佰元整".into(),
            NormalizedBox::new(0.34, 0.34, 0.2, 0.1),
        );
        desktop.pages[1].included = false;
        desktop.pages[1]
            .invoice
            .confirm(FieldKey::ItemText, "合成排除頁".into(), None);

        let destination = directory.path().join("mock-export.pdf");
        let request = pdf::ExportDestination::inspect(destination.clone()).unwrap();
        desktop.start_export(&context, exporting::Target::File(request), &[1], 1, false);
        let wait_for_export = |desktop: &mut Desktop| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while desktop.job.is_some() && Instant::now() < deadline {
                desktop.finish_job(&context);
                thread::sleep(Duration::from_millis(15));
            }
            assert!(desktop.job.is_none());
        };
        wait_for_export(&mut desktop);
        assert!(desktop.error.is_none(), "{:?}", desktop.error);
        let doc = lopdf::Document::load(&destination).unwrap();
        assert_eq!(doc.get_pages().len(), 1);
        let image = doc
            .objects
            .values()
            .find_map(|object| {
                let stream = object.as_stream().ok()?;
                (stream.dict.get(b"Subtype").ok()?.as_name().ok()? == b"Image").then_some(stream)
            })
            .unwrap();
        assert_eq!(image.dict.get(b"Width").unwrap().as_i64().unwrap(), 100);
        assert_eq!(image.dict.get(b"Height").unwrap().as_i64().unwrap(), 80);
        let text = Command::new("pdftotext")
            .arg(destination)
            .arg("-")
            .output()
            .unwrap();
        assert!(text.status.success());
        let text = String::from_utf8(text.stdout).unwrap();
        assert!(text.contains("伍佰元整"));
        assert!(!text.contains("合成排除頁"));

        desktop.pages[1].included = true;
        desktop.dirty = true;
        let selected = directory.path().join("mock-selected.pdf");
        desktop.start_export(
            &context,
            exporting::Target::File(pdf::ExportDestination::inspect(selected.clone()).unwrap()),
            &[2],
            1,
            false,
        );
        wait_for_export(&mut desktop);
        assert!(desktop.error.is_none(), "{:?}", desktop.error);
        assert!(desktop.dirty);
        assert!(
            !lopdf::Document::load(selected)
                .unwrap()
                .extract_text(&[1])
                .unwrap()
                .contains("伍佰元整")
        );

        desktop.start_export(
            &context,
            exporting::Target::Folder(directory.path().to_owned()),
            &[1, 2],
            1,
            true,
        );
        wait_for_export(&mut desktop);
        assert!(desktop.error.is_none(), "{:?}", desktop.error);
        let folder = fs::read_dir(directory.path())
            .unwrap()
            .map(Result::unwrap)
            .find(|entry| entry.path().is_dir())
            .unwrap()
            .path();
        for name in ["發票整理-001.pdf", "發票整理-002.pdf"] {
            assert_eq!(
                lopdf::Document::load(folder.join(name))
                    .unwrap()
                    .get_pages()
                    .len(),
                1
            );
        }
        assert!(!desktop.dirty);

        let failed_batch = directory.path().join("mock-failed-batch");
        fs::create_dir(&failed_batch).unwrap();
        desktop.pages[1].source.timestamp_ms = 9_000;
        desktop.start_export(
            &context,
            exporting::Target::Folder(failed_batch.clone()),
            &[1, 2],
            1,
            false,
        );
        wait_for_export(&mut desktop);
        assert!(desktop.error.is_some());
        assert_eq!(fs::read_dir(failed_batch).unwrap().count(), 0);
    }
}

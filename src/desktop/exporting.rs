use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

use super::{
    ExportPage, FULL_PAGE, JobResult, LocalVideo, MAX_TEMP_IMAGE_BYTES, Perspective, Progress,
    bounding_region, fingerprint, rectify, rotate,
};
use crate::{
    pdf::{self, ReviewedFieldValue},
    video,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Single,
    Batches,
    Selected,
}

pub(super) enum Target {
    File(pdf::ExportDestination),
    Folder(PathBuf),
}

impl Target {
    pub fn path(&self) -> &Path {
        match self {
            Self::File(destination) => destination.path(),
            Self::Folder(path) => path,
        }
    }
}

pub(super) struct Options {
    pub mode: Mode,
    pub range: String,
    pub batch_size: usize,
    pub enhance: bool,
    pub target: Option<Target>,
}

impl Options {
    pub fn new(enhance: bool) -> Self {
        Self {
            mode: Mode::Single,
            range: String::new(),
            batch_size: 10,
            enhance,
            target: None,
        }
    }
}

pub(super) fn selected_numbers(available: &[usize], input: &str) -> Result<Vec<usize>, String> {
    let mut numbers = BTreeSet::new();
    let max = available.last().copied().unwrap_or_default();
    let input: String = input
        .chars()
        .map(|ch| match ch {
            '０'..='９' => char::from_u32(ch as u32 - 0xfee0).unwrap_or(ch),
            '，' | '、' => ',',
            '－' | '–' => '-',
            _ => ch,
        })
        .collect();
    for item in input.split(',') {
        let read_number = |value: &str| value.trim().parse::<usize>().ok().filter(|&n| n > 0);
        let invalid = || "請輸入頁碼或範圍，例如 1,3-5。".to_owned();
        let (first, last) = if let Some((first, last)) = item.split_once('-') {
            (
                read_number(first).ok_or_else(invalid)?,
                read_number(last).ok_or_else(invalid)?,
            )
        } else {
            let number = read_number(item).ok_or_else(invalid)?;
            (number, number)
        };
        if first > last {
            return Err("範圍的起始頁碼須小於或等於結束頁碼。".into());
        }
        if last > max {
            return Err(format!("第 {last} 張不在可匯出的範圍內。"));
        }
        for number in first..=last {
            if available.binary_search(&number).is_err() {
                return Err(format!("第 {number} 張已排除。請移除該頁碼或先恢復保留。"));
            }
            numbers.insert(number);
        }
    }
    Ok(numbers.into_iter().collect())
}

pub(super) struct Plan {
    pub target: Target,
    pub pages: Vec<ExportPage>,
    pub batch_size: usize,
    pub enhance: bool,
    pub exported_all: bool,
}

pub(super) fn run(
    plan: Plan,
    video: &LocalVideo,
    font: &Path,
    cancel: &AtomicBool,
    progress: &Mutex<Progress>,
) -> Result<JobResult, String> {
    let Plan {
        target,
        mut pages,
        batch_size,
        enhance,
        exported_all,
    } = plan;
    let total = pages.len();
    let mut finished = 0;
    let mut write = |group: &mut [ExportPage], destination: &pdf::ExportDestination| {
        let stage = tempfile::tempdir().map_err(|error| format!("無法建立工作資料夾。{error}"))?;
        let mut temporary_bytes = 0;
        let mut records = Vec::with_capacity(group.len());
        for page in group {
            let frame = video
                .capture(page.source.timestamp_ms, cancel)
                .map_err(|error| format!("無法讀取第 {} 張發票。{error}", page.number))?;
            if page
                .reviewed_frame
                .is_some_and(|reviewed| reviewed != fingerprint(&frame.image))
            {
                return Err(format!(
                    "第 {} 張發票與先前核對的截圖不同。請重新匯入來源影片。",
                    page.number
                ));
            }
            let mut image = if page.source.quarter_turns == 0 {
                frame.image
            } else {
                rotate(&frame.image, page.source.quarter_turns)
            };
            if page.source.corners != FULL_PAGE {
                let project = Perspective::new(page.source.corners);
                for field in &mut page.record.fields {
                    if let ReviewedFieldValue::Confirmed { source_box, .. } = &mut field.value {
                        *source_box = source_box.and_then(|bounds| box_on_crop(&project, bounds));
                    }
                }
                image = rectify(&image, page.source.corners);
            }
            if enhance {
                image = video::enhance_invoice_image(&image, cancel)
                    .map_err(|error| error.to_string())?;
            }
            let path = stage.path().join(format!("{}.png", page.number));
            image
                .save(&path)
                .map_err(|error| format!("無法寫入工作影像。{error}"))?;
            temporary_bytes += fs::metadata(&path)
                .map_err(|error| format!("無法讀取工作影像大小。{error}"))?
                .len();
            if temporary_bytes > MAX_TEMP_IMAGE_BYTES {
                return Err(
                    "工作影像超過單份 PDF 的暫存上限，請減少每份頁數或改為分批匯出。".into(),
                );
            }
            page.record.image_path = path;
            page.record.source_timestamp_ms = frame.timestamp_ms;
            records.push(page.record.clone());
            finished += 1;
            if let Ok(mut value) = progress.lock() {
                *value = Progress {
                    completed: finished,
                    total: Some(total),
                    suffix: format!("已處理 {finished} / {total} 張發票"),
                };
            }
        }
        video.assert_unchanged()?;
        destination
            .export(font, &records, cancel)
            .map_err(pdf_error)
    };
    let (path, files) = match target {
        Target::File(destination) => {
            write(&mut pages, &destination)?;
            (destination.path().to_owned(), 1)
        }
        Target::Folder(directory) => {
            let output = tempfile::Builder::new()
                .prefix("發票整理-")
                .tempdir_in(directory)
                .map_err(|error| format!("無法建立分批匯出的資料夾。{error}"))?;
            let mut files = 0;
            for (index, group) in pages.chunks_mut(batch_size).enumerate() {
                let destination = pdf::ExportDestination::inspect(
                    output.path().join(format!("發票整理-{:03}.pdf", index + 1)),
                )
                .map_err(pdf_error)?;
                write(group, &destination)?;
                files += 1;
            }
            if cancel.load(Ordering::Relaxed) {
                return Err(pdf::PdfError::Cancelled.to_string());
            }
            (output.keep(), files)
        }
    };
    Ok(JobResult::Export {
        path,
        files,
        exported_all,
    })
}

fn pdf_error(error: pdf::PdfError) -> String {
    if matches!(
        error,
        pdf::PdfError::MissingGlyph(_) | pdf::PdfError::InvalidFont
    ) {
        format!("PDF 匯出失敗。{error}。請在匯出確認時更換 PDF 字型後重試。")
    } else {
        format!("PDF 匯出失敗。{error}")
    }
}

fn box_on_crop(project: &Perspective, [left, top, right, bottom]: [f32; 4]) -> Option<[f32; 4]> {
    let [Some(a), Some(b), Some(c), Some(d)] =
        [[left, top], [right, top], [right, bottom], [left, bottom]]
            .map(|point| project.inverse(point))
    else {
        return None;
    };
    let region = bounding_region([a, b, c, d])?;
    Some([
        region.x,
        region.y,
        region.x + region.width,
        region.y + region.height,
    ])
}

#[cfg(test)]
mod tests {
    use super::selected_numbers;

    #[test]
    fn page_selection_preserves_list_order_and_rejects_excluded_pages() {
        assert_eq!(
            selected_numbers(&[1, 3, 4, 5], "５、１，3－４,1").unwrap(),
            [1, 3, 4, 5]
        );
        assert!(
            selected_numbers(&[1, 3], "1-3")
                .unwrap_err()
                .contains("第 2 張")
        );
        for input in ["", "0", "2-1", "1,", "1-18446744073709551615"] {
            assert!(selected_numbers(&[1, 2], input).is_err(), "{input:?}");
        }
    }
}

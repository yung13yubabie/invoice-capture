use std::path::Path;

use rust_xlsxwriter::{Format, Workbook};

use super::{Desktop, Page, current_value};
use crate::{model::FieldKey, ocr::normalize_invoice_number};

mod platform;

const COLUMNS: [(FieldKey, &str); 13] = [
    (FieldKey::InvoiceNumber, "發票號碼"),
    (FieldKey::IssuedDate, "開立日期"),
    (FieldKey::BuyerTaxId, "買方統編"),
    (FieldKey::SellerTaxId, "賣方統編"),
    (FieldKey::SalesAmount, "銷售額"),
    (FieldKey::TaxAmount, "營業稅額"),
    (FieldKey::TotalAmount, "總額"),
    (FieldKey::TaxType, "課稅別"),
    (FieldKey::Period, "期別"),
    (FieldKey::BuyerName, "買方名稱"),
    (FieldKey::SellerName, "賣方名稱"),
    (FieldKey::ItemText, "品名原文"),
    (FieldKey::AccountingNote, "會計摘要"),
];

impl Desktop {
    pub(super) fn export_reviewed_excel(&mut self) {
        let rows = match self.workbook_rows() {
            Ok(rows) => rows,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        let Some(path) = pick_workbook_destination("匯出已核對的發票欄位", "發票欄位對照.xlsx")
        else {
            return;
        };
        match write_workbook(&path, &rows) {
            Ok(()) => {
                self.error = None;
                self.notice = format!("已匯出 {} 筆 Excel 欄位對照資料。", rows.len());
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn workbook_rows(&self) -> Result<Vec<[String; 13]>, String> {
        self.workbook_pages()?
            .map(|(position, page)| {
                let number = confirmed_invoice_number(position, page)?;
                let mut row =
                    COLUMNS.map(|(key, _)| current_value(page, key).unwrap_or_default().to_owned());
                row[0] = number;
                Ok(row)
            })
            .collect()
    }

    fn workbook_pages(&self) -> Result<impl Iterator<Item = (usize, &Page)>, String> {
        let pending = self.pending_reviews();
        if let Some(item) = pending
            .iter()
            .find(|item| self.has_unconfirmed_export_draft(item.page_id, item.key))
        {
            return Err(format!(
                "第 {} 張的{}有未確認的修改。請先完成覆核。",
                item.page_number,
                super::field_title(item.key)
            ));
        }
        let mut pages = self
            .pages
            .iter()
            .enumerate()
            .filter(|(_, page)| page.included)
            .map(|(index, page)| (index + 1, page))
            .peekable();
        if pages.peek().is_none() {
            return Err("請先保留至少一張發票。".into());
        }
        Ok(pages)
    }
}

fn confirmed_invoice_number(position: usize, page: &Page) -> Result<String, String> {
    current_value(page, FieldKey::InvoiceNumber)
        .and_then(normalize_invoice_number)
        .ok_or_else(|| format!("請先核對第 {position} 張的發票號碼，再匯出 Excel。"))
}

fn pick_workbook_destination(title: &str, name: &str) -> Option<std::path::PathBuf> {
    let path = rfd::FileDialog::new()
        .set_title(title)
        .set_file_name(name)
        .add_filter("Excel", &["xlsx"])
        .save_file()?;
    Some(
        if path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("xlsx"))
        {
            path
        } else {
            path.with_extension("xlsx")
        },
    )
}

fn write_workbook(path: &Path, rows: &[[String; 13]]) -> Result<(), String> {
    let mut workbook = Workbook::new();
    let sheet = workbook.add_worksheet();
    let heading = Format::new().set_bold();
    let mut populate = || -> Result<(), rust_xlsxwriter::XlsxError> {
        sheet.set_name("已核對發票")?.set_freeze_panes(1, 0)?;
        for (index, (_, name)) in COLUMNS.into_iter().enumerate() {
            sheet.write_string_with_format(0, index as u16, name, &heading)?;
        }
        for (index, row) in rows.iter().enumerate() {
            for (column, value) in row
                .iter()
                .enumerate()
                .filter(|(_, value)| !value.is_empty())
            {
                sheet.write_string((index + 1) as u32, column as u16, value)?;
            }
        }
        sheet.set_column_range_width(0, 8, 16)?;
        sheet.set_column_range_width(9, 12, 28)?;
        Ok(())
    };
    populate().map_err(workbook_error)?;
    save_workbook(&mut workbook, path)
}

fn workbook_error(error: rust_xlsxwriter::XlsxError) -> String {
    format!("建立 Excel 資料失敗。{error}")
}

fn save_workbook(workbook: &mut Workbook, path: &Path) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut pending = tempfile::NamedTempFile::new_in(parent)
        .map_err(|error| format!("無法準備 Excel 檔。{error}"))?;
    workbook
        .save_to_writer(pending.as_file_mut())
        .map_err(workbook_error)?;
    pending.persist_noclobber(path).map_err(|error| {
        if error.error.kind() == std::io::ErrorKind::AlreadyExists {
            "這個 Excel 檔名已存在。請選擇新的檔名。".into()
        } else {
            format!("儲存 Excel 資料失敗。{}", error.error)
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::ReviewStatus,
        video::{FrameCandidate, PageCandidate},
    };
    use std::io::{Cursor, Read};

    #[test]
    fn excel_rows_use_only_explicitly_confirmed_current_values() {
        let mut app = Desktop::new(&eframe::egui::Context::default());
        app.add_candidate(PageCandidate {
            id: 1,
            start_ms: 0,
            end_ms: 100,
            alternatives: Vec::new(),
            suspected_duplicate_of: None,
            best: FrameCandidate {
                timestamp_ms: 0,
                source_frame_index: None,
                paper_quad: None,
                score: 1.0,
            },
        });
        assert!(app.workbook_rows().is_err());
        let invoice = &mut app.pages[0].invoice;
        invoice.confirm(FieldKey::InvoiceNumber, "ＡＢ00001234".into(), None);
        invoice.confirm(FieldKey::BuyerTaxId, "00123456".into(), None);
        invoice.confirm(FieldKey::ItemText, "=1+1".into(), None);
        invoice.mark(FieldKey::SellerTaxId, ReviewStatus::Unreadable, None);
        let rows = app.workbook_rows().unwrap();
        assert_eq!(rows[0][0], "AB00001234");
        assert_eq!(rows[0][2], "00123456");
        assert!(rows[0][3].is_empty());
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("mock.xlsx");
        write_workbook(&path, &rows).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let mut file = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
        let mut strings = String::new();
        file.by_name("xl/sharedStrings.xml")
            .unwrap()
            .read_to_string(&mut strings)
            .unwrap();
        assert!(strings.contains("<t>00123456</t>"));
        assert!(strings.contains("<t>=1+1</t>"));
        let mut sheet = String::new();
        file.by_name("xl/worksheets/sheet1.xml")
            .unwrap()
            .read_to_string(&mut sheet)
            .unwrap();
        assert!(sheet.contains("<c r=\"C2\" t=\"s\">"));
        assert!(sheet.contains("<c r=\"L2\" t=\"s\">"));
        assert!(!sheet.contains("<f>"));
        assert!(write_workbook(&path, &rows).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }
}

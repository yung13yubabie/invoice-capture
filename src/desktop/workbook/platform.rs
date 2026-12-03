use std::path::Path;

use rust_xlsxwriter::{Format, Workbook, Worksheet, XlsxError};

use super::{confirmed_invoice_number, pick_workbook_destination, save_workbook, workbook_error};
use crate::desktop::{Desktop, Page, current_value, field_title};
use crate::{
    model::FieldKey,
    ocr::{normalize_date, parse_amount},
};

const MASTER_SHEET: &str = "btb411w_xls1";
const DETAIL_SHEET: &str = "btb411w_xls2";
const MASTER_HEADERS: [&str; 27] = [
    "發票號碼",
    "買受人註記",
    "格式代號",
    "發票狀態",
    "發票日期",
    "買方統一編號",
    "買方名稱",
    "賣方統一編號",
    "賣方名稱",
    "寄送日期",
    "銷售額合計",
    "應稅銷售額",
    "零稅銷售額",
    "免稅銷售額",
    "營業稅",
    "總計",
    "課稅別",
    "匯率\n",
    "載具類別編號",
    "載具號碼1",
    "載具號碼2",
    "總備註",
    "開立確認時間",
    "最後異動時間",
    "MIG訊息類別",
    "傳送方統編",
    "傳送方名稱",
];
const DETAIL_HEADERS: [&str; 10] = [
    "發票號碼",
    "發票日期",
    "序號",
    "品名",
    "數量",
    "單位",
    "單價",
    "金額",
    "單一欄位備註",
    "相關號碼",
];

struct PlatformInvoice {
    number: String,
    date: String,
    buyer_id: String,
    buyer: String,
    seller_id: String,
    seller: String,
    sale: String,
    tax: String,
    total: String,
    tax_type: String,
    item: String,
}

impl Desktop {
    pub(in super::super) fn export_platform_workbook(&mut self) {
        let invoices = match self.platform_invoices() {
            Ok(invoices) => invoices,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        let Some(path) =
            pick_workbook_destination("匯出大平台雙表欄位對照", "發票欄位對照-大平台雙表.xlsx")
        else {
            return;
        };
        match write_platform_workbook(&path, &invoices) {
            Ok(()) => {
                self.error = None;
                self.notice = format!("已匯出 {} 筆大平台雙表欄位對照。", invoices.len());
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn platform_invoices(&self) -> Result<Vec<PlatformInvoice>, String> {
        self.workbook_pages()?
            .map(|(position, page)| PlatformInvoice::from_page(position, page))
            .collect()
    }
}

impl PlatformInvoice {
    fn from_page(position: usize, page: &Page) -> Result<Self, String> {
        let value = |key| current_value(page, key).unwrap_or_default().trim();
        let id = |key| {
            let input = value(key);
            if input.is_empty() || (input.len() == 8 && input.bytes().all(|b| b.is_ascii_digit())) {
                Ok(input.to_owned())
            } else {
                Err(format!(
                    "第 {position} 張的{}須為八位數字。",
                    field_title(key)
                ))
            }
        };
        let amount = |key| {
            let input = value(key);
            if input.is_empty() {
                return Ok(String::new());
            }
            parse_amount(input)
                .map(decimal_amount)
                .ok_or_else(|| format!("第 {position} 張的{}須為有效數值。", field_title(key)))
        };
        let date = platform_date(value(FieldKey::IssuedDate))
            .ok_or_else(|| format!("請先核對第 {position} 張的開立日期，再匯出大平台雙表。"))?;
        let tax_type = value(FieldKey::TaxType);
        if !matches!(tax_type, "" | "應稅" | "零稅率" | "免稅") {
            return Err(format!("第 {position} 張的課稅別須為應稅、零稅率或免稅。"));
        }

        Ok(Self {
            number: confirmed_invoice_number(position, page)?,
            date,
            buyer_id: id(FieldKey::BuyerTaxId)?,
            buyer: value(FieldKey::BuyerName).into(),
            seller_id: id(FieldKey::SellerTaxId)?,
            seller: value(FieldKey::SellerName).into(),
            sale: amount(FieldKey::SalesAmount)?,
            tax: amount(FieldKey::TaxAmount)?,
            total: amount(FieldKey::TotalAmount)?,
            tax_type: tax_type.into(),
            item: value(FieldKey::ItemText).into(),
        })
    }

    fn master_row(&self) -> [&str; 27] {
        let sales_for = |kind| {
            if self.tax_type == kind {
                self.sale.as_str()
            } else {
                ""
            }
        };
        [
            &self.number,
            "", // 買受人註記
            "", // 格式代號
            "", // 發票狀態
            &self.date,
            &self.buyer_id,
            &self.buyer,
            &self.seller_id,
            &self.seller,
            "", // 寄送日期
            &self.sale,
            sales_for("應稅"),
            sales_for("零稅率"),
            sales_for("免稅"),
            &self.tax,
            &self.total,
            &self.tax_type,
            "", // 匯率
            "", // 載具類別編號
            "", // 載具號碼1
            "", // 載具號碼2
            "", // 總備註
            "", // 開立確認時間
            "", // 最後異動時間
            "", // MIG訊息類別
            "", // 傳送方統編
            "", // 傳送方名稱
        ]
    }

    fn detail_row(&self) -> [&str; 10] {
        [
            &self.number,
            &self.date,
            "0001", // This workbook's single recorded item row.
            &self.item,
            "", // 數量
            "", // 單位
            "", // 單價
            "", // 金額
            "", // 單一欄位備註
            "", // 相關號碼
        ]
    }
}

fn platform_date(input: &str) -> Option<String> {
    if let Some(date) = normalize_date(input) {
        return Some(date.to_string());
    }
    let (date, time) = input.rsplit_once([' ', 'T'])?;
    let mut parts = time.split(':');
    let valid = [24, 60, 60].into_iter().all(|maximum| {
        parts.next().is_some_and(|part| {
            part.len() == 2
                && part.bytes().all(|b| b.is_ascii_digit())
                && part.parse::<u32>().is_ok_and(|value| value < maximum)
        })
    });
    if !valid || parts.next().is_some() {
        return None;
    }
    Some(format!("{} {time}", normalize_date(date)?))
}

fn decimal_amount(cents: i64) -> String {
    let absolute = cents.unsigned_abs();
    if absolute.is_multiple_of(100) {
        return (cents / 100).to_string();
    }
    let sign = if cents < 0 { "-" } else { "" };
    format!("{sign}{}.{:02}", absolute / 100, absolute % 100)
}

fn write_platform_workbook(path: &Path, invoices: &[PlatformInvoice]) -> Result<(), String> {
    let temporary =
        tempfile::tempdir().map_err(|error| format!("無法建立 Excel 暫存目錄。{error}"))?;
    let mut workbook = Workbook::new();
    workbook
        .set_tempdir(temporary.path())
        .map_err(workbook_error)?;
    write_platform_sheets(&mut workbook, invoices).map_err(workbook_error)?;
    save_workbook(&mut workbook, path)
}

fn write_platform_sheets(
    workbook: &mut Workbook,
    invoices: &[PlatformInvoice],
) -> Result<(), XlsxError> {
    let master = workbook.add_worksheet_with_constant_memory()?;
    master.set_name(MASTER_SHEET)?;
    let general = Format::new().set_num_format("General");
    write_text_row(master, 0, MASTER_HEADERS, &general)?;
    master.write_blank(0, MASTER_HEADERS.len() as u16, &general)?;
    for (index, invoice) in invoices.iter().enumerate() {
        let row = (index + 1) as u32;
        write_text_row(master, row, invoice.master_row(), &general)?;
        master.write_blank(row, MASTER_HEADERS.len() as u16, &general)?;
    }

    let details = workbook.add_worksheet_with_constant_memory()?;
    details.set_name(DETAIL_SHEET)?;
    write_text_row(details, 0, DETAIL_HEADERS, &general)?;
    for (index, invoice) in invoices
        .iter()
        .filter(|invoice| !invoice.item.is_empty())
        .enumerate()
    {
        write_text_row(details, (index + 1) as u32, invoice.detail_row(), &general)?;
    }
    Ok(())
}

fn write_text_row<const N: usize>(
    sheet: &mut Worksheet,
    row: u32,
    values: [&str; N],
    general: &Format,
) -> Result<(), XlsxError> {
    for (index, value) in values.into_iter().enumerate() {
        let column = index as u16;
        if value.is_empty() {
            sheet.write_blank(row, column, general)?;
        } else {
            sheet.write_string(row, column, value)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::ReviewStatus,
        video::{FrameCandidate, PageCandidate},
    };
    use std::io::{Read, Seek};

    fn app_with_invoice() -> Desktop {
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
        app.pages[0]
            .invoice
            .confirm(FieldKey::InvoiceNumber, "AB00001234".into(), None);
        app
    }

    #[test]
    fn platform_dates_keep_the_documented_time_only_when_entered() {
        assert_eq!(
            platform_date("民國115年3月4日").as_deref(),
            Some("2026-03-04")
        );
        assert_eq!(
            platform_date("2026-03-04T12:15:59").as_deref(),
            Some("2026-03-04 12:15:59")
        );
        for invalid in [
            "2026-02-30",
            "2026-02-03 24:00:00",
            "2026-02-03 09:00",
            "2026-02-03 +1:00:00",
        ] {
            assert_eq!(platform_date(invalid), None);
        }
        assert_eq!(decimal_amount(i64::MIN), "-92233720368547758.08");
        assert_eq!(decimal_amount(300), "3");
        assert_eq!(decimal_amount(-5), "-0.05");
    }

    #[test]
    fn platform_validates_current_values_and_omits_unconfirmed_fields() {
        let mut app = app_with_invoice();
        assert!(app.platform_invoices().is_err());
        let invoice = &mut app.pages[0].invoice;
        invoice.confirm(FieldKey::IssuedDate, "2026-03-04".into(), None);
        invoice.confirm(FieldKey::BuyerTaxId, "123".into(), None);
        assert!(app.platform_invoices().is_err());
        let invoice = &mut app.pages[0].invoice;
        invoice.confirm(FieldKey::BuyerTaxId, "00123456".into(), None);
        invoice.confirm(FieldKey::SalesAmount, "一百元".into(), None);
        assert!(app.platform_invoices().is_err());
        let invoice = &mut app.pages[0].invoice;
        invoice.confirm(FieldKey::SalesAmount, "NT$1,234.00".into(), None);
        invoice.mark(FieldKey::SellerTaxId, ReviewStatus::Unreadable, None);
        let invoices = app.platform_invoices().unwrap();
        assert_eq!(invoices[0].master_row()[4], "2026-03-04");
        assert_eq!(invoices[0].master_row()[5], "00123456");
        assert!(invoices[0].master_row()[7].is_empty());
        assert_eq!(invoices[0].master_row()[10], "1234");
        assert!(invoices[0].master_row()[11].is_empty());
    }

    fn xml<R: Read + Seek>(zip: &mut zip::ZipArchive<R>, name: &str) -> String {
        let mut contents = String::new();
        zip.by_name(name)
            .unwrap()
            .read_to_string(&mut contents)
            .unwrap();
        contents
    }

    #[test]
    fn synthetic_platform_workbook_has_exact_schema_and_inline_text() {
        let mut app = app_with_invoice();
        let invoice = &mut app.pages[0].invoice;
        invoice.confirm(FieldKey::IssuedDate, "2026-03-04 12:15:59".into(), None);
        invoice.confirm(FieldKey::BuyerTaxId, "00123456".into(), None);
        invoice.confirm(FieldKey::ItemText, "=1+1".into(), None);
        invoice.confirm(FieldKey::SalesAmount, "123".into(), None);
        invoice.confirm(FieldKey::TaxType, "應稅".into(), None);
        let invoices = app.platform_invoices().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("mock-platform.xlsx");
        write_platform_workbook(&path, &invoices).unwrap();
        let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        let book = xml(&mut zip, "xl/workbook.xml");
        assert!(book.find(MASTER_SHEET).unwrap() < book.find(DETAIL_SHEET).unwrap());
        assert!(zip.by_name("xl/sharedStrings.xml").is_err());
        let master = xml(&mut zip, "xl/worksheets/sheet1.xml");
        let detail = xml(&mut zip, "xl/worksheets/sheet2.xml");
        assert!(master.contains("<dimension ref=\"A1:AB2\"/>"));
        assert!(detail.contains("<dimension ref=\"A1:J2\"/>"));
        for (table, headers) in [
            (&master, MASTER_HEADERS.as_slice()),
            (&detail, DETAIL_HEADERS.as_slice()),
        ] {
            let mut remaining = table.as_str();
            for header in headers {
                remaining = remaining.split_once(header).unwrap().1;
            }
            assert!(!table.contains("<f>"));
        }
        assert!(master.contains("匯率\n"));
        for (xml, coordinate, value) in [
            (&master, "A2", "AB00001234"),
            (&master, "E2", "2026-03-04 12:15:59"),
            (&master, "F2", "00123456"),
            (&master, "K2", "123"),
            (&master, "L2", "123"),
            (&detail, "B2", "2026-03-04 12:15:59"),
            (&detail, "C2", "0001"),
            (&detail, "D2", "=1+1"),
        ] {
            let cell = xml.split_once(&format!("<c r=\"{coordinate}\"")).unwrap().1;
            let body = cell.split_once("</c>").unwrap().0;
            assert!(body.contains("t=\"inlineStr\""));
            assert!(body.contains(&format!(">{value}</t>")));
        }
        for coordinate in ["C2", "D2", "J2", "W2", "X2", "Y2", "Z2", "AA2", "AB2"] {
            let cell = master
                .split_once(&format!("<c r=\"{coordinate}\""))
                .unwrap()
                .1;
            assert!(cell.split_once('>').unwrap().0.ends_with('/'));
        }
    }
}

use super::{fold_fullwidth, normalize_date, normalize_invoice_number, parse_amount};
use crate::model::FieldKey;

/// Suggest a value for the selected field. Raw OCR and manual text are held separately.
pub fn field_candidate(key: FieldKey, raw: &str) -> Option<String> {
    use FieldKey::*;
    let raw = raw.trim();
    let free_text = matches!(key, BuyerName | SellerName | ItemText | AccountingNote);
    let mut value = raw;
    let mut labelled = false;
    for &label in labels(key) {
        if let Some(rest) = raw.strip_prefix(label) {
            // A free-text value can itself start with a label, e.g. 品名牌.
            // Only strip an explicitly separated caption in those fields.
            if free_text && !rest.starts_with(separator) {
                return None;
            }
            value = rest.trim_start_matches(char::is_whitespace);
            value = value.strip_prefix([':', '：']).unwrap_or(value).trim();
            labelled = true;
            break;
        }
    }
    if value.is_empty() || value.chars().any(char::is_control) {
        return None;
    }
    if free_text {
        return text_candidate(key, value, labelled);
    }
    let value = fold_fullwidth(value);
    match key {
        InvoiceNumber => normalize_invoice_number(&value),
        BuyerTaxId | SellerTaxId => {
            (value.len() == 8 && value.bytes().all(|b| b.is_ascii_digit())).then_some(value)
        }
        IssuedDate => normalize_date(&value).map(|_| value),
        SalesAmount | TaxAmount | TotalAmount => parse_amount(&value).map(|_| value),
        Period => valid_period(&value).then_some(value),
        TaxType => matches!(value.as_str(), "應稅" | "免稅" | "零稅率").then_some(value),
        _ => None,
    }
}

fn separator(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, ':' | '：')
}

fn labels(key: FieldKey) -> &'static [&'static str] {
    use FieldKey::*;
    match key {
        InvoiceNumber => &["統一發票號碼", "發票字軌號碼", "發票號碼", "字軌號碼"],
        Period => &["發票期別", "印刷期別", "期別"],
        IssuedDate => &["發票開立日期", "開立日期", "發票日期", "日期"],
        ItemText => &["品名原文", "品名及規格", "品名"],
        AccountingNote => &["會計摘要", "摘要"],
        SalesAmount => &["銷售額合計", "銷售額"],
        TaxAmount => &["營業稅額", "營業稅", "稅額"],
        TotalAmount => &["含稅總額", "總計金額", "總金額", "總額", "總計"],
        BuyerName => &["買受人名稱", "買方名稱", "買受人", "買方"],
        SellerName => &["銷售人名稱", "營業人名稱", "賣方名稱", "銷售人", "賣方"],
        BuyerTaxId => &[
            "買受人統一編號",
            "買方統一編號",
            "買受人統編",
            "買方統編",
            "統一編號",
            "統編",
        ],
        SellerTaxId => &[
            "銷售人統一編號",
            "賣方統一編號",
            "營業人統一編號",
            "銷售人統編",
            "賣方統編",
            "統一編號",
            "統編",
        ],
        TaxType => &["課稅別", "稅別"],
    }
}

fn text_candidate(key: FieldKey, value: &str, labelled: bool) -> Option<String> {
    use FieldKey::*;
    // A crop can include adjacent headings, even if the OCR merged their lines.
    const HEADINGS: &[&str] = &[
        "買方統編",
        "賣方統編",
        "統一編號",
        "統編",
        "買受人",
        "銷售人",
        "買方名稱",
        "賣方名稱",
        "發票號碼",
        "開立日期",
        "銷售額",
        "營業稅",
        "總金額",
        "課稅別",
        "發票專用章",
        "統一發票",
        "二聯式",
        "三聯式",
    ];
    let comparison: String = value.chars().filter(|ch| !ch.is_whitespace()).collect();
    if !value.chars().any(char::is_alphabetic)
        || value.contains([':', '：', '|', '｜'])
        || normalize_invoice_number(value).is_some()
        || normalize_date(value).is_some()
        || parse_amount(value).is_some()
        || valid_period(value)
        || HEADINGS.iter().any(|heading| comparison.contains(heading))
        || [
            "數量",
            "單價",
            "金額",
            "總計",
            "備註",
            "地址",
            "電話",
            "品名",
            "品名及規格",
            "品名原文",
            "會計摘要",
            "買方",
            "賣方",
            "買方名稱",
            "賣方名稱",
            "有限公司",
            "股份有限公司",
            "公司",
            "名稱",
            "日期",
            "年",
            "月",
            "日",
        ]
        .contains(&comparison.as_str())
    {
        return None;
    }
    let valid = match key {
        BuyerName | SellerName => {
            labelled
                || [
                    "公司",
                    "商行",
                    "工作室",
                    "企業社",
                    "行號",
                    "有限公司",
                    "合作社",
                    "事務所",
                ]
                .iter()
                .any(|ending| value.ends_with(ending))
        }
        ItemText => !["數量", "單價", "金額"]
            .iter()
            .any(|header| comparison.starts_with(header) || comparison.ends_with(header)),
        AccountingNote => labelled,
        _ => false,
    };
    valid.then(|| value.to_owned())
}

// Invoice periods name two consecutive calendar months in one year.
// Keep the printed form, without inferring a period from a day or a single month.
fn valid_period(value: &str) -> bool {
    let Some((year, months)) = value.split_once('年') else {
        return false;
    };
    let year = year.trim();
    let roc = year
        .strip_prefix("中華民國")
        .or_else(|| year.strip_prefix("民國"));
    let year = roc.unwrap_or(year).trim();
    if !matches!(year.len(), 1..=4)
        || (roc.is_some() && year.len() > 3)
        || !year.bytes().all(|b| b.is_ascii_digit())
        || year.parse::<u16>().unwrap_or(0) == 0
    {
        return false;
    }
    let Some(months) = months.trim().strip_suffix('月') else {
        return false;
    };
    let Some((start, end)) = months.split_once(['-', '~', '至', '、', '－', '–']) else {
        return false;
    };
    let month = |s: &str| {
        let s = s.trim();
        (s.len() <= 2 && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse::<u8>().ok())
            .flatten()
    };
    matches!((month(start.trim().trim_end_matches('月')), month(end)), (Some(a @ (1 | 3 | 5 | 7 | 9 | 11)), Some(b)) if a+1==b)
}

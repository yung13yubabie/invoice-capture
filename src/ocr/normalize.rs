use std::ops::Range;

use super::engine::{OcrFieldCandidate, OcrTextRegion, enclosing_region};
use super::{fold_fullwidth, normalize_date, normalize_invoice_number, parse_amount};
use crate::model::{FieldKey, NormalizedBox};

/// Suggest a value for the selected field. Raw OCR and manual text are held separately.
pub fn field_candidate(key: FieldKey, raw: &str) -> Option<String> {
    parse_candidate(key, raw.trim(), false).map(|parsed| parsed.value)
}

pub(super) fn candidate_from_regions(
    key: FieldKey,
    regions: &[OcrTextRegion],
) -> Option<OcrFieldCandidate> {
    let mut regions: Vec<_> = regions
        .iter()
        .filter(|item| item.region.is_valid() && !item.text.trim().is_empty())
        .collect();
    regions.sort_by(|first, second| first.region.y.total_cmp(&second.region.y));
    let mut text = String::new();
    let mut spans: Vec<(Range<usize>, NormalizedBox)> = Vec::with_capacity(regions.len());
    let mut row_start = 0;
    while row_start < regions.len() {
        let anchor = regions[row_start].region;
        let row_length = 1 + regions[row_start + 1..]
            .iter()
            .take_while(|item| same_row(anchor, item.region))
            .count();
        let row = &mut regions[row_start..row_start + row_length];
        row.sort_by(|first, second| first.region.x.total_cmp(&second.region.x));
        for (column, item) in row.iter().enumerate() {
            if !text.is_empty() {
                text.push(if column == 0 { '\n' } else { ' ' });
            }
            let start = text.len();
            text.push_str(item.text.trim());
            spans.push((start..text.len(), item.region));
        }
        row_start += row_length;
    }
    let parsed = parse_candidate(key, &text, true)?;
    let boxes_for = |range: &Range<usize>| {
        spans
            .iter()
            .filter(move |(span, _)| span.start < range.end && range.start < span.end)
            .map(|(_, region)| *region)
            .collect::<Vec<_>>()
    };
    let value_boxes = boxes_for(&parsed.bytes);
    if value_boxes.len() > 1
        && (!is_free_text(key)
            || !value_boxes
                .windows(2)
                .all(|pair| nearby_successor(pair[0], pair[1])))
    {
        return None;
    }
    if let Some(caption) = parsed.caption {
        let caption_boxes = boxes_for(&caption);
        if !caption_boxes
            .windows(2)
            .all(|pair| nearby_successor(pair[0], pair[1]))
            || !nearby_successor(*caption_boxes.last()?, *value_boxes.first()?)
        {
            return None;
        }
    }
    Some(OcrFieldCandidate {
        value: parsed.value,
        region: enclosing_region(value_boxes.into_iter())?,
    })
}

pub(super) fn same_row(first: NormalizedBox, second: NormalizedBox) -> bool {
    let overlap = (first.y + first.height).min(second.y + second.height) - first.y.max(second.y);
    overlap > first.height.min(second.height) * 0.45
}

fn nearby_successor(first: NormalizedBox, second: NormalizedBox) -> bool {
    let horizontal_gap = second.x - (first.x + first.width);
    let vertical_gap = second.y - (first.y + first.height);
    let horizontal_overlap =
        (first.x + first.width).min(second.x + second.width) - first.x.max(second.x);
    (same_row(first, second)
        && second.x >= first.x
        && horizontal_gap <= first.width.max(second.width))
        || (second.y > first.y
            && vertical_gap >= -first.height.min(second.height) * 0.25
            && vertical_gap <= first.height.max(second.height)
            && horizontal_overlap >= first.width.min(second.width) * 0.3)
}

struct ParsedCandidate {
    value: String,
    bytes: Range<usize>,
    caption: Option<Range<usize>>,
}

pub(super) struct Caption {
    pub(super) name: &'static str,
    pub(super) start: usize,
    pub(super) end: usize,
}

fn parse_candidate(key: FieldKey, input: &str, has_regions: bool) -> Option<ParsedCandidate> {
    let captions = scan_captions(input);
    let captions = &captions[..captions
        .iter()
        .position(|caption| is_note(caption.name))
        .map_or(captions.len(), |index| index + 1)];
    let leading = captions.first().filter(|first| first.start == 0);
    let mut matches = captions
        .iter()
        .filter(|caption| labels(key).contains(&caption.name));
    let target = matches.next();
    if matches.next().is_some() {
        return None;
    }
    match (leading, target) {
        (None, Some(_)) | (Some(_), None) => return None,
        (Some(_), Some(target)) if !has_regions && target.start != 0 => return None,
        _ => {}
    }
    let start = match target {
        None => 0,
        Some(caption) => {
            let rest = &input[caption.end..];
            if is_free_text(key) && !rest.starts_with(separator) {
                return None;
            }
            let value = rest.trim_start_matches(separator);
            input.len() - value.len()
        }
    };
    let end = captions
        .iter()
        .find(|caption| {
            target.is_none_or(|target| caption.start != target.start) && caption.start >= start
        })
        .map_or(Some(input.len()), |following| {
            // Plain text provides no evidence tying separate lines to nearby fields.
            (is_note(following.name)
                || (target.is_some()
                    && (has_regions || !input[start..following.start].contains('\n'))))
            .then_some(following.start)
        })?;
    let remainder = input.get(start..end)?;
    let edge = |ch: char| ch.is_whitespace() || matches!(ch, '|' | '｜');
    let trimmed_start = remainder.trim_start_matches(edge);
    let value_start = start + remainder.len() - trimmed_start.len();
    let trimmed = trimmed_start.trim_end_matches(edge);
    let value_end = value_start + trimmed.len();
    let value = normalize_value(key, trimmed, target.is_some())?;
    Some(ParsedCandidate {
        value,
        bytes: value_start..value_end,
        caption: target.map(|caption| caption.start..caption.end),
    })
}

fn caption_names() -> impl Iterator<Item = &'static str> {
    const FIELD_KEYS: [FieldKey; 13] = [
        FieldKey::InvoiceNumber,
        FieldKey::Period,
        FieldKey::IssuedDate,
        FieldKey::ItemText,
        FieldKey::AccountingNote,
        FieldKey::SalesAmount,
        FieldKey::TaxAmount,
        FieldKey::TotalAmount,
        FieldKey::BuyerName,
        FieldKey::SellerName,
        FieldKey::BuyerTaxId,
        FieldKey::SellerTaxId,
        FieldKey::TaxType,
    ];
    const OTHER_CAPTIONS: &[&str] = &[
        "備註欄",
        "備註",
        "備考",
        "數量",
        "單價",
        "單位",
        "金額",
        "合計",
        "小計",
        "地址",
        "電話",
        "發票專用章",
        "統一發票",
        "二聯式",
        "三聯式",
        "存根聯",
        "扣抵聯",
        "收執聯",
    ];
    FIELD_KEYS
        .into_iter()
        .flat_map(|key| labels(key).iter().copied())
        .chain(OTHER_CAPTIONS.iter().copied())
}

fn longest_caption(input: &str) -> Option<(&'static str, &str)> {
    caption_names()
        .filter_map(|name| Some((name, strip_caption(input, name)?)))
        .max_by_key(|(name, _)| name.len())
}

pub(super) fn scan_captions(input: &str) -> Vec<Caption> {
    let mut captions = Vec::new();
    let mut boundary = true;
    let mut consumed = 0;
    for (start, ch) in input.char_indices() {
        if start >= consumed && !separator(ch) && (boundary || matches!(ch, '備')) {
            let suffix = &input[start..];
            if let Some((name, rest)) = longest_caption(suffix) {
                let explicit_note = is_note(name) && rest.trim_start().starts_with([':', '：']);
                if explicit_note
                    || (boundary
                        && (start == 0
                            || rest.is_empty()
                            || rest.starts_with(separator)
                            || rest.starts_with(numeric_start)))
                {
                    consumed = input.len() - rest.len();
                    captions.push(Caption {
                        name,
                        start,
                        end: consumed,
                    });
                }
            }
        }
        boundary = separator(ch);
    }
    captions
}

fn strip_caption<'a>(input: &'a str, label: &str) -> Option<&'a str> {
    let mut text = input.chars();
    for expected in label.chars() {
        let actual = text.by_ref().find(|ch| !ch.is_whitespace())?;
        if actual != expected {
            return None;
        }
    }
    Some(text.as_str())
}

fn headings_only(mut text: &str) -> bool {
    while let Some((_, rest)) = longest_caption(text) {
        text = rest.trim_start_matches(separator);
        if text.is_empty() {
            return true;
        }
    }
    false
}

fn numeric_start(ch: char) -> bool {
    matches!(ch, '0'..='9' | '０'..='９' | '$' | '＄' | '-' | '－' | '−')
}

pub(super) fn is_note(caption: &str) -> bool {
    matches!(caption, "備註" | "備註欄" | "備考")
}

fn is_free_text(key: FieldKey) -> bool {
    use FieldKey::*;
    matches!(key, BuyerName | SellerName | ItemText | AccountingNote)
}

pub(super) fn normalize_value(key: FieldKey, value: &str, labelled: bool) -> Option<String> {
    use FieldKey::*;
    if value.is_empty() || value.chars().any(char::is_control) {
        return None;
    }
    if is_free_text(key) {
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

pub(super) fn separator(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, ':' | '：' | '|' | '｜')
}

pub(super) fn labels(key: FieldKey) -> &'static [&'static str] {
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
        || headings_only(value)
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

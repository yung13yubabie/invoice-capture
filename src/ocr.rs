use std::fmt;

use crate::model::{CopyRole, FieldEvidence, FieldKey, InvoiceKind, NormalizedBox, SourceStamp};

mod engine;
mod layout;
mod normalize;
pub use engine::{OcrEngine, OcrError, OcrFieldCandidate, OcrReading, OcrTextRegion};
pub use normalize::field_candidate;

pub fn normalize_invoice_number(raw: &str) -> Option<String> {
    let input = fold_fullwidth(raw);
    let input = input.trim();
    let mut chars = input.char_indices();
    let (_, first) = chars.next()?;
    let (_, second) = chars.next()?;
    if !first.is_ascii_alphabetic() || !second.is_ascii_alphabetic() {
        return None;
    }
    let suffix = input[2..].trim();
    let digits = suffix.strip_prefix('-').unwrap_or(suffix).trim();
    if digits.len() != 8 || !digits.bytes().all(|digit| digit.is_ascii_digit()) {
        return None;
    }
    Some(format!(
        "{}{}{digits}",
        first.to_ascii_uppercase(),
        second.to_ascii_uppercase()
    ))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CalendarDate {
    pub year: u16,
    pub month: u8,
    pub day: u8,
}

impl fmt::Display for CalendarDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

/// Parse a complete date with an explicit calendar or an unmarked four-digit Gregorian year.
pub fn normalize_date(raw: &str) -> Option<CalendarDate> {
    let input = fold_fullwidth(raw);
    let input = input.trim();
    let roc_year = input
        .strip_prefix("中華民國")
        .or_else(|| input.strip_prefix("民國"));
    let date = roc_year
        .or_else(|| input.strip_prefix("西元"))
        .unwrap_or(input)
        .trim();
    let (year, month, day) = if let Some((year, rest)) = date.split_once('年') {
        let (month, day) = rest.split_once('月')?;
        (year, month, day.strip_suffix('日')?)
    } else {
        let separator = if date.contains('/') { '/' } else { '-' };
        let (year, rest) = date.split_once(separator)?;
        let (month, day) = rest.split_once(separator)?;
        (year, month, day)
    };
    let year_text = year.trim();
    let year: u16 = decimal(year_text)?;
    let year = if roc_year.is_some() {
        if year == 0 || year_text.len() > 3 {
            return None;
        }
        year + 1911
    } else {
        if year_text.len() != 4 || year < 1000 {
            return None;
        }
        year
    };
    let (month, day) = (month.trim(), day.trim());
    if month.len() > 2 || day.len() > 2 {
        return None;
    }
    let month: u8 = decimal(month)?;
    let day: u8 = decimal(day)?;
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    (day > 0 && day <= days).then_some(CalendarDate { year, month, day })
}

/// Parse an unambiguous decimal amount to hundredths of an NT dollar.
/// Text expressions and uncertain digits stay in the raw field for review.
pub fn parse_amount(raw: &str) -> Option<i64> {
    let input = fold_fullwidth(raw);
    let input = input.trim();
    let (sign, input) = input
        .strip_prefix('-')
        .or_else(|| input.strip_prefix('−'))
        .map_or((1, input), |rest| (-1, rest.trim_start()));
    let input = ["NT$", "$", "新臺幣", "新台幣"]
        .iter()
        .find_map(|prefix| input.strip_prefix(prefix))
        .unwrap_or(input)
        .trim();
    let input = input.strip_suffix('元').unwrap_or(input).trim();
    let (whole, fraction) = input
        .split_once('.')
        .map_or((input, None), |(whole, fraction)| (whole, Some(fraction)));
    let mut groups = whole.split(',');
    let first = groups.next()?;
    if whole.contains(',') && first.len() > 3 {
        return None;
    }
    let mut units = decimal::<i128>(first)?;
    for group in groups {
        if group.len() != 3 {
            return None;
        }
        units = units.checked_mul(1_000)?.checked_add(decimal(group)?)?;
    }
    let fraction = match fraction {
        None => 0,
        Some(part) if part.len() == 1 => decimal::<i128>(part)? * 10,
        Some(part) if part.len() == 2 => decimal(part)?,
        _ => return None,
    };
    i64::try_from(sign * units.checked_mul(100)?.checked_add(fraction)?).ok()
}

fn fold_fullwidth(input: &str) -> String {
    input
        .chars()
        .map(|ch| match ch {
            '！'..='～' => char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch),
            '　' => ' ',
            _ => ch,
        })
        .collect()
}

fn decimal<T: std::str::FromStr>(input: &str) -> Option<T> {
    if input.is_empty() || !input.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    input.parse().ok()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TotalsCheck {
    NotApplicable,
    NeedsReview,
    Consistent,
    Inconsistent,
}

/// The three values must all derive from the same paper and crop generation.
pub fn check_totals(
    kind: InvoiceKind,
    sales: Option<(&str, SourceStamp)>,
    tax: Option<(&str, SourceStamp)>,
    total: Option<(&str, SourceStamp)>,
) -> TotalsCheck {
    match kind {
        InvoiceKind::Triplicate => {}
        InvoiceKind::Duplicate => return TotalsCheck::NotApplicable,
        _ => return TotalsCheck::NeedsReview,
    }
    let (Some((sales, sales_stamp)), Some((tax, tax_stamp)), Some((total, total_stamp))) =
        (sales, tax, total)
    else {
        return TotalsCheck::NeedsReview;
    };
    if sales_stamp != tax_stamp || sales_stamp != total_stamp {
        return TotalsCheck::NeedsReview;
    }
    let (Some(sales), Some(tax), Some(total)) =
        (parse_amount(sales), parse_amount(tax), parse_amount(total))
    else {
        return TotalsCheck::NeedsReview;
    };
    if sales.checked_add(tax) == Some(total) {
        TotalsCheck::Consistent
    } else {
        TotalsCheck::Inconsistent
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaperAppearance {
    White,
    Red,
    Unknown,
}

/// Physical or reviewed evidence connecting the paper across frames.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaperRelationship {
    Uncertain,
    VerifiedSameSheet,
    VerifiedCompanionCopies,
}

pub struct InvoiceIdentity<'a> {
    pub source: SourceStamp,
    /// Identifiers are supplied only when currently confirmed against this source.
    pub confirmed_number: Option<&'a str>,
    pub confirmed_period: Option<&'a str>,
    pub confirmed_seller_tax_id: Option<&'a str>,
    pub appearance: PaperAppearance,
    pub copy_role: CopyRole,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DuplicateDecision {
    KeepBoth,
    NeedsReview,
    KeepFirst,
    KeepSecond,
}

pub fn decide_duplicate(
    first: &InvoiceIdentity<'_>,
    second: &InvoiceIdentity<'_>,
    relationship: PaperRelationship,
) -> DuplicateDecision {
    let (Some(first_number), Some(second_number)) = (
        first.confirmed_number.and_then(normalize_invoice_number),
        second.confirmed_number.and_then(normalize_invoice_number),
    ) else {
        return DuplicateDecision::NeedsReview;
    };
    if first_number != second_number {
        return DuplicateDecision::KeepBoth;
    }
    if first.source.batch_id != second.source.batch_id
        || first.source.page_id == second.source.page_id
        || conflicts(first.confirmed_period, second.confirmed_period)
        || conflicts(
            first.confirmed_seller_tax_id,
            second.confirmed_seller_tax_id,
        )
    {
        return DuplicateDecision::NeedsReview;
    }
    match relationship {
        PaperRelationship::VerifiedSameSheet if !conflicting_copy_roles(first, second) => {
            DuplicateDecision::KeepFirst
        }
        PaperRelationship::VerifiedCompanionCopies if is_white_stub_and_red_copy(first, second) => {
            DuplicateDecision::KeepFirst
        }
        PaperRelationship::VerifiedCompanionCopies if is_white_stub_and_red_copy(second, first) => {
            DuplicateDecision::KeepSecond
        }
        _ => DuplicateDecision::NeedsReview,
    }
}

fn conflicts(first: Option<&str>, second: Option<&str>) -> bool {
    match (first, second) {
        (Some(first), Some(second)) => {
            let first = fold_fullwidth(first);
            let second = fold_fullwidth(second);
            !first.trim().is_empty() && !second.trim().is_empty() && first.trim() != second.trim()
        }
        _ => false,
    }
}

fn conflicting_copy_roles(first: &InvoiceIdentity<'_>, second: &InvoiceIdentity<'_>) -> bool {
    first.copy_role != CopyRole::Unknown
        && second.copy_role != CopyRole::Unknown
        && first.copy_role != second.copy_role
}

fn is_white_stub_and_red_copy(stub: &InvoiceIdentity<'_>, copy: &InvoiceIdentity<'_>) -> bool {
    stub.appearance == PaperAppearance::White
        && stub.copy_role == CopyRole::Stub
        && copy.appearance == PaperAppearance::Red
        && matches!(copy.copy_role, CopyRole::Deduction | CopyRole::Receipt)
}

pub fn classify_labels(header: &str, footer: &str) -> (InvoiceKind, CopyRole) {
    let compact = |value: &str| {
        value
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect::<String>()
    };
    let header = compact(header);
    let footer = compact(footer);
    let kind = match (header.contains("二聯式"), header.contains("三聯式")) {
        (true, false) => InvoiceKind::Duplicate,
        (false, true) => InvoiceKind::Triplicate,
        _ => InvoiceKind::Unknown,
    };
    let role = match (
        footer.contains("存根聯"),
        footer.contains("扣抵聯"),
        footer.contains("收執聯"),
    ) {
        (true, false, false) => CopyRole::Stub,
        (false, true, false) if kind != InvoiceKind::Duplicate => CopyRole::Deduction,
        (false, false, true) => CopyRole::Receipt,
        _ => CopyRole::Unknown,
    };
    (kind, role)
}

/// Initial one-paper templates measured from S30/S31 of the engineering handbook.
/// Apply only to a rectified paper with a verified matching layout. The boxes
/// are in that rectified image; map them through the crop before storing original evidence.
pub fn locate_field(stamp: SourceStamp, kind: InvoiceKind, key: FieldKey) -> Option<FieldEvidence> {
    use FieldKey::*;
    use InvoiceKind::{Duplicate, Triplicate};

    let (x, y, width, height) = match (kind, key) {
        (Duplicate, InvoiceNumber) => (0.035, 0.025, 0.265, 0.090),
        (Duplicate, Period) => (0.412, 0.094, 0.344, 0.036),
        (Duplicate, IssuedDate) => (0.410, 0.130, 0.350, 0.075),
        (Duplicate, BuyerName) => (0.124, 0.140, 0.219, 0.077),
        (Duplicate, ItemText) => (0.013, 0.372, 0.250, 0.418),
        (Duplicate, TotalAmount) => (0.482, 0.805, 0.209, 0.067),
        (Triplicate, InvoiceNumber) => (0.005, 0.026, 0.252, 0.069),
        (Triplicate, Period) => (0.416, 0.090, 0.297, 0.041),
        (Triplicate, IssuedDate) => (0.456, 0.161, 0.352, 0.091),
        (Triplicate, BuyerName) => (0.119, 0.116, 0.303, 0.057),
        (Triplicate, BuyerTaxId) => (0.120, 0.173, 0.326, 0.064),
        (Triplicate, ItemText) => (0.008, 0.335, 0.265, 80.0 / 252.0),
        (Triplicate, SalesAmount) => (0.516, 0.677, 0.150, 0.059),
        (Triplicate, TaxAmount) => (0.516, 0.738, 0.150, 0.059),
        (Triplicate, TotalAmount) => (0.516, 0.801, 0.150, 0.062),
        _ => return None,
    };
    Some(FieldEvidence {
        stamp,
        region: NormalizedBox::new(x, y, width, height)?,
    })
}

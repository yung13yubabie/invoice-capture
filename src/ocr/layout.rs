use std::collections::{BTreeMap, BTreeSet};

use crate::model::{FieldKey, NormalizedBox};

use super::engine::{OcrFieldCandidate, OcrTextRegion};
use super::normalize::{
    Caption, is_note, labels, normalize_value, same_row, scan_captions, separator,
};

const MIN_CONFIDENCE: f32 = 0.55;

struct Span<'a> {
    text: &'a str,
    region: NormalizedBox,
    captions: Vec<Caption>,
}

impl Span<'_> {
    fn heading(&self) -> Option<&Caption> {
        self.captions.first().filter(|caption| caption.start == 0)
    }
}

struct Proposal {
    candidate: OcrFieldCandidate,
    span: usize,
    independent_value: bool,
}

pub(super) fn associate(
    regions: &[OcrTextRegion],
    keys: &[FieldKey],
) -> Vec<(FieldKey, OcrFieldCandidate)> {
    if keys.is_empty() {
        return Vec::new();
    }
    let spans: Vec<_> = regions
        .iter()
        .filter(|span| {
            span.region.is_valid()
                && span.confidence.is_finite()
                && span.confidence >= MIN_CONFIDENCE
        })
        .filter_map(|span| {
            let text = span.text.trim_start_matches(separator).trim_end();
            (!text.is_empty()).then(|| Span {
                text,
                region: span.region,
                captions: scan_captions(text),
            })
        })
        .collect();

    let mut proposals: BTreeMap<FieldKey, Vec<Proposal>> = BTreeMap::new();
    // Evaluate all anchors before filtering requested fields: an omitted field can still make
    // the same neighbouring value ambiguous.
    for (index, span) in spans.iter().enumerate() {
        if span.heading().is_none() || note_on_left(&spans, index) {
            continue;
        }
        for (column, caption) in span.captions.iter().enumerate() {
            if is_note(caption.name) {
                break;
            }
            let Some(key) = field_for_caption(&spans, index, caption) else {
                continue;
            };
            let following = span
                .captions
                .get(column + 1)
                .map_or(span.text.len(), |next| next.start);
            let suffix = &span.text[caption.end..following];
            // A printed tax option next to an empty checkbox does not establish the tax type.
            if key == FieldKey::TaxType && !suffix.trim_start().starts_with([':', '：']) {
                continue;
            }
            let inline = suffix.trim_matches(separator);
            let proposal = if inline.is_empty() {
                // Table headings and separate captions can use neighbouring boxes; do
                // not project the position of a caption inside a multi-caption OCR box.
                (span.captions.len() == 1 && key != FieldKey::TaxType)
                    .then(|| neighbour(&spans, index, key))
                    .flatten()
            } else {
                normalize_value(key, inline, true).map(|value| Proposal {
                    candidate: OcrFieldCandidate {
                        value,
                        region: span.region,
                    },
                    span: index,
                    independent_value: false,
                })
            };
            if let Some(proposal) = proposal {
                proposals.entry(key).or_default().push(proposal);
            }
        }
    }

    // Handwritten forms can print an invoice serial without a neighbouring caption.
    // Only use a complete serial in the header, and let competing serials block it.
    let serial = proposals.entry(FieldKey::InvoiceNumber).or_default();
    if serial.is_empty() {
        for (index, span) in spans.iter().enumerate() {
            if span.region.y > 0.40 || span.heading().is_some() || note_on_left(&spans, index) {
                continue;
            }
            if let Some(value) = normalize_value(FieldKey::InvoiceNumber, span.text, false) {
                serial.push(Proposal {
                    candidate: OcrFieldCandidate {
                        value,
                        region: span.region,
                    },
                    span: index,
                    independent_value: true,
                });
            }
        }
    }

    let mut claims = BTreeMap::<usize, BTreeSet<FieldKey>>::new();
    for (key, items) in &proposals {
        for item in items.iter().filter(|item| item.independent_value) {
            claims.entry(item.span).or_default().insert(*key);
        }
    }
    proposals
        .into_iter()
        .filter_map(|(key, mut items)| {
            if !keys.contains(&key) || items.len() != 1 {
                return None;
            }
            let item = items.pop()?;
            if claims.get(&item.span).is_some_and(|keys| keys.len() > 1) {
                return None;
            }
            Some((key, item.candidate))
        })
        .collect()
}

fn field_for_caption(spans: &[Span<'_>], index: usize, caption: &Caption) -> Option<FieldKey> {
    use FieldKey::*;
    if matches!(caption.name, "統編" | "統一編號") {
        return tax_role(spans, index, caption).map(|role| match role {
            BuyerName => BuyerTaxId,
            _ => SellerTaxId,
        });
    }
    [
        InvoiceNumber,
        Period,
        IssuedDate,
        ItemText,
        AccountingNote,
        SalesAmount,
        TaxAmount,
        TotalAmount,
        BuyerName,
        BuyerTaxId,
        SellerName,
        SellerTaxId,
        TaxType,
    ]
    .into_iter()
    .find(|key| labels(*key).contains(&caption.name))
}

fn tax_role(spans: &[Span<'_>], index: usize, caption: &Caption) -> Option<FieldKey> {
    let role = |name| {
        [FieldKey::BuyerName, FieldKey::SellerName]
            .into_iter()
            .find(|key| labels(*key).contains(&name))
    };
    let target = &spans[index];
    if let Some(role) = target
        .captions
        .iter()
        .take_while(|item| item.start < caption.start)
        .filter_map(|item| role(item.name))
        .last()
    {
        return Some(role);
    }
    let mut possible = spans
        .iter()
        .enumerate()
        .filter(|(other, _)| *other != index)
        .filter(|(_, span)| {
            right_gap(span.region, target.region).is_some()
                || below_gap(span.region, target.region).is_some()
        })
        .filter_map(|(_, span)| role(span.heading()?.name));
    let first = possible.next()?;
    possible.all(|other| other == first).then_some(first)
}

fn neighbour(spans: &[Span<'_>], index: usize, key: FieldKey) -> Option<Proposal> {
    let anchor = spans[index].region;
    let by_distance = |measure: fn(NormalizedBox, NormalizedBox) -> Option<f32>| {
        let mut neighbouring: Vec<_> = spans
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != index)
            .filter_map(|(index, span)| Some((measure(anchor, span.region)?, index, span)))
            .collect();
        neighbouring.sort_by(|a, b| a.0.total_cmp(&b.0));
        neighbouring
    };
    let horizontal = by_distance(
        if matches!(
            key,
            FieldKey::SalesAmount | FieldKey::TaxAmount | FieldKey::TotalAmount
        ) {
            amount_right_gap
        } else {
            right_gap
        },
    );
    let vertical = by_distance(below_gap);
    // Another heading is a boundary. A malformed value is not permission to
    // skip over it to a different cell or line.
    let closest = horizontal
        .first()
        .filter(|entry| entry.2.heading().is_none())
        .or_else(|| vertical.first().filter(|entry| entry.2.heading().is_none()))?;
    let value = normalize_value(key, closest.2.text, true)?;
    let competing_value = horizontal
        .iter()
        .chain(&vertical)
        .filter(|entry| entry.1 != closest.1 && entry.2.heading().is_none())
        .any(|entry| {
            let same_alternative_row = same_row(closest.2.region, entry.2.region)
                && !spans.iter().any(|span| {
                    span.heading().is_some()
                        && same_row(span.region, entry.2.region)
                        && span.region.x > closest.2.region.x.min(entry.2.region.x)
                        && span.region.x < closest.2.region.x.max(entry.2.region.x)
                });
            same_alternative_row && normalize_value(key, entry.2.text, true).is_some()
        });
    if competing_value {
        return None;
    }
    Some(Proposal {
        candidate: OcrFieldCandidate {
            value,
            region: closest.2.region,
        },
        span: closest.1,
        independent_value: true,
    })
}

fn note_on_left(spans: &[Span<'_>], index: usize) -> bool {
    let target = spans[index].region;
    spans
        .iter()
        .filter_map(|span| {
            let heading = span.heading()?;
            Some((right_gap(span.region, target)?, heading.name))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .is_some_and(|(_, name)| is_note(name))
}

fn right_gap(first: NormalizedBox, second: NormalizedBox) -> Option<f32> {
    row_gap(first, second)
        .filter(|gap| *gap <= (2.5 * first.width.max(second.width)).clamp(0.14, 0.48))
}

fn amount_right_gap(first: NormalizedBox, second: NormalizedBox) -> Option<f32> {
    // The value and its caption can be at opposite edges of a total cell.
    row_gap(first, second).filter(|gap| *gap <= 0.65)
}

fn row_gap(first: NormalizedBox, second: NormalizedBox) -> Option<f32> {
    (same_row(first, second) && second.x >= first.x + first.width * 0.65)
        .then_some(second.x - (first.x + first.width))
}

fn below_gap(first: NormalizedBox, second: NormalizedBox) -> Option<f32> {
    let gap = second.y - (first.y + first.height);
    let overlap = (first.x + first.width).min(second.x + second.width) - first.x.max(second.x);
    (!same_row(first, second)
        && second.y > first.y
        && gap <= (first.height.max(second.height) * 2.0).min(0.10)
        && overlap > first.width.min(second.width) * 0.40)
        .then_some(gap)
}

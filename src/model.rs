use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum FieldKey {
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
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum InvoiceKind {
    Duplicate,
    Triplicate,
    Other,
    #[default]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CopyRole {
    Stub,
    Deduction,
    Receipt,
    #[default]
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SourceStamp {
    pub batch_id: u64,
    pub page_id: u64,
    pub candidate_id: u64,
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NormalizedBox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl NormalizedBox {
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Option<Self> {
        let region = Self {
            x,
            y,
            width,
            height,
        };
        region.is_valid().then_some(region)
    }

    pub fn is_valid(self) -> bool {
        [self.x, self.y, self.width, self.height]
            .iter()
            .all(|value| value.is_finite())
            && self.x >= 0.0
            && self.y >= 0.0
            && self.width > 0.0
            && self.height > 0.0
            && self.x + self.width <= 1.0
            && self.y + self.height <= 1.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FieldEvidence {
    pub stamp: SourceStamp,
    pub region: NormalizedBox,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ReviewStatus {
    #[default]
    NotRecognized,
    Candidate,
    HumanConfirmed,
    ConfirmedBlank,
    NotApplicable,
    Occluded,
    Unreadable,
    Conflicted,
    StaleSource,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FieldValue {
    pub raw_ocr: Option<String>,
    pub ocr_candidate: Option<String>,
    pub chosen_value: Option<String>,
    pub evidence: Option<FieldEvidence>,
    pub review: ReviewStatus,
}

#[derive(Clone, Debug)]
pub struct InvoicePage {
    source: SourceStamp,
    fields: BTreeMap<FieldKey, FieldValue>,
}

impl InvoicePage {
    pub fn new(batch_id: u64, page_id: u64, candidate_id: u64) -> Self {
        Self {
            source: SourceStamp {
                batch_id,
                page_id,
                candidate_id,
                generation: 0,
            },
            fields: BTreeMap::new(),
        }
    }

    pub fn source(&self) -> SourceStamp {
        self.source
    }

    pub fn set_source(&mut self, candidate_id: u64) {
        self.source.candidate_id = candidate_id;
        self.source.generation = self
            .source
            .generation
            .checked_add(1)
            .expect("source generation exhausted");
        self.fields.retain(|_, field| {
            if field.chosen_value.is_some()
                || matches!(
                    field.review,
                    ReviewStatus::ConfirmedBlank | ReviewStatus::StaleSource
                )
            {
                field.review = ReviewStatus::StaleSource;
                field.raw_ocr = None;
                field.ocr_candidate = None;
                true
            } else {
                false
            }
        });
    }

    pub fn field(&self, key: FieldKey) -> Option<&FieldValue> {
        self.fields.get(&key)
    }

    pub fn fields(&self) -> impl Iterator<Item = (FieldKey, &FieldValue)> {
        self.fields.iter().map(|(&key, field)| (key, field))
    }

    pub fn confirm(&mut self, key: FieldKey, value: String, region: Option<NormalizedBox>) -> bool {
        if value.trim().is_empty() || region.is_some_and(|region| !region.is_valid()) {
            return false;
        }
        let field = self.fields.entry(key).or_default();
        field.chosen_value = Some(value);
        field.ocr_candidate = None;
        field.evidence = region.map(|region| FieldEvidence {
            stamp: self.source,
            region,
        });
        field.review = ReviewStatus::HumanConfirmed;
        true
    }

    pub fn mark(
        &mut self,
        key: FieldKey,
        status: ReviewStatus,
        region: Option<NormalizedBox>,
    ) -> bool {
        if matches!(
            status,
            ReviewStatus::Candidate | ReviewStatus::HumanConfirmed | ReviewStatus::StaleSource
        ) || region.is_some_and(|region| !region.is_valid())
        {
            return false;
        }
        let field = self.fields.entry(key).or_default();
        if status == ReviewStatus::NotRecognized {
            field.raw_ocr = None;
        }
        field.ocr_candidate = None;
        field.chosen_value = None;
        field.evidence = region.map(|region| FieldEvidence {
            stamp: self.source,
            region,
        });
        field.review = status;
        true
    }

    pub fn apply_ocr(
        &mut self,
        key: FieldKey,
        stamp: SourceStamp,
        region: NormalizedBox,
        raw: String,
    ) -> bool {
        if raw.trim().is_empty() {
            return false;
        }
        self.apply_ocr_candidate(key, stamp, region, Some(raw.clone()), Some(raw))
    }

    pub fn apply_ocr_candidate(
        &mut self,
        key: FieldKey,
        stamp: SourceStamp,
        region: NormalizedBox,
        raw: Option<String>,
        candidate: Option<String>,
    ) -> bool {
        if stamp != self.source || !region.is_valid() {
            return false;
        }
        let field = self.fields.entry(key).or_default();
        field.raw_ocr = raw.filter(|text| !text.trim().is_empty());
        let candidate = candidate.filter(|text| !text.trim().is_empty());
        if matches!(
            field.review,
            ReviewStatus::NotRecognized
                | ReviewStatus::Candidate
                | ReviewStatus::Unreadable
                | ReviewStatus::Conflicted
        ) || (field.review == ReviewStatus::StaleSource && candidate.is_some())
        {
            field.evidence = Some(FieldEvidence { stamp, region });
            field.ocr_candidate = candidate;
            field.review = if field.ocr_candidate.is_some() {
                ReviewStatus::Candidate
            } else {
                ReviewStatus::Unreadable
            };
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_results_do_not_cross_pages_or_replace_manual_edits() {
        let key = FieldKey::TotalAmount;
        let region = NormalizedBox::new(0.5, 0.7, 0.2, 0.1).unwrap();
        let mut page = InvoicePage::new(1, 2, 3);
        let old_stamp = page.source();
        let other_page = InvoicePage::new(1, 8, 3).source();
        assert!(!page.apply_ocr(key, other_page, region, "990".into()));
        assert!(page.confirm(key, "0".into(), Some(region)));
        assert!(page.apply_ocr(key, old_stamp, region, "90".into()));
        assert_eq!(page.field(key).unwrap().chosen_value.as_deref(), Some("0"));
        page.set_source(3);
        assert!(!page.apply_ocr(key, old_stamp, region, "990".into()));
        let field = page.field(key).unwrap();
        assert_eq!(field.review, ReviewStatus::StaleSource);
        assert_eq!(field.chosen_value.as_deref(), Some("0"));
        assert_eq!(field.raw_ocr, None);
    }

    #[test]
    fn confirmed_blank_survives_recognition_and_reopens_after_frame_change() {
        let key = FieldKey::TaxAmount;
        let region = NormalizedBox::new(0.3, 0.2, 0.1, 0.2).unwrap();
        let mut page = InvoicePage::new(1, 2, 3);
        assert!(page.mark(key, ReviewStatus::ConfirmedBlank, Some(region)));
        assert!(page.apply_ocr(key, page.source(), region, "0".into()));
        assert_eq!(
            page.field(key).unwrap().review,
            ReviewStatus::ConfirmedBlank
        );
        assert_eq!(page.field(key).unwrap().chosen_value, None);
        page.set_source(4);
        assert_eq!(page.field(key).unwrap().review, ReviewStatus::StaleSource);
    }

    #[test]
    fn fresh_ocr_offers_current_candidate_without_confirming_stale_value() {
        let key = FieldKey::InvoiceNumber;
        let region = NormalizedBox::new(0.2, 0.2, 0.2, 0.1).unwrap();
        let mut page = InvoicePage::new(1, 1, 1);
        assert!(page.confirm(key, "AB00001234".into(), Some(region)));
        page.set_source(2);
        assert!(page.apply_ocr_candidate(key, page.source(), region, None, None));
        assert_eq!(page.field(key).unwrap().review, ReviewStatus::StaleSource);
        assert!(page.apply_ocr(key, page.source(), region, "AB00001235".into()));
        let field = page.field(key).unwrap();
        assert_eq!(field.review, ReviewStatus::Candidate);
        assert_eq!(field.ocr_candidate.as_deref(), Some("AB00001235"));
        assert_eq!(field.chosen_value.as_deref(), Some("AB00001234"));
        assert_eq!(field.evidence.unwrap().stamp, page.source());
    }
}

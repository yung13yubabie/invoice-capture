use std::collections::BTreeMap;

use eframe::egui;

use crate::model::{FieldEvidence, FieldKey, FieldValue, InvoicePage, NormalizedBox, ReviewStatus};

use super::{
    Desktop, MUTED, OTHER_FIELDS, PENDING, Page, REQUIRED_FIELDS, field_title, identity_field,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum PendingState {
    Candidate,
    Missing,
    ManualDraft,
    ChangedSource,
    Occluded,
    Conflicted,
}

impl PendingState {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Candidate => "待確認",
            Self::Missing => "無值",
            Self::ManualDraft => "手動修改待確認",
            Self::ChangedSource => "來源已變更",
            Self::Occluded => "有遮擋",
            Self::Conflicted => "資料有衝突",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Candidate {
    value: String,
    evidence: FieldEvidence,
}

impl Candidate {
    fn read(invoice: &InvoicePage, key: FieldKey) -> Option<Self> {
        let field = invoice.field(key)?;
        let evidence = field.evidence?;
        if field.review != ReviewStatus::Candidate || evidence.stamp != invoice.source() {
            return None;
        }
        Some(Self {
            value: field
                .ocr_candidate
                .as_ref()
                .filter(|value| !value.trim().is_empty())?
                .clone(),
            evidence,
        })
    }
}

#[derive(Clone, Debug)]
pub(super) struct PendingField {
    pub page_id: u64,
    pub page_number: usize,
    pub key: FieldKey,
    pub state: PendingState,
    candidate: Option<Candidate>,
}

type FieldLocation = (u64, FieldKey);

struct BatchDraft {
    candidate: Candidate,
    text: String,
}

#[derive(Default)]
pub(super) struct BatchReview {
    pub open: bool,
    checked: BTreeMap<FieldLocation, Candidate>,
    edits: BTreeMap<FieldLocation, BatchDraft>,
}

impl BatchReview {
    pub(super) fn discard_field(&mut self, page_id: u64, key: FieldKey) {
        self.checked.remove(&(page_id, key));
        self.edits.remove(&(page_id, key));
    }

    pub(super) fn discard_page(&mut self, page_id: u64) {
        self.checked.retain(|(id, _), _| *id != page_id);
        self.edits.retain(|(id, _), _| *id != page_id);
    }
}

impl Desktop {
    pub(super) fn pending_reviews(&self) -> Vec<PendingField> {
        let mut pending = Vec::new();
        for (index, page) in self
            .pages
            .iter()
            .enumerate()
            .filter(|(_, page)| page.included)
        {
            for key in REQUIRED_FIELDS.into_iter().chain(OTHER_FIELDS) {
                let field = page.invoice.field(key);
                let draft = self.has_review_draft(page, key);
                let batch_draft = self.batch_review.edits.contains_key(&(page.id, key));
                if !pending_field(key, field, draft || batch_draft) {
                    continue;
                }
                let candidate = (!draft)
                    .then(|| Candidate::read(&page.invoice, key))
                    .flatten();
                let state = if draft || batch_draft {
                    PendingState::ManualDraft
                } else if candidate.is_some() {
                    PendingState::Candidate
                } else {
                    match field.map(|field| field.review) {
                        Some(ReviewStatus::StaleSource | ReviewStatus::Candidate) => {
                            PendingState::ChangedSource
                        }
                        Some(ReviewStatus::Occluded) => PendingState::Occluded,
                        Some(ReviewStatus::Conflicted) => PendingState::Conflicted,
                        _ => PendingState::Missing,
                    }
                };
                pending.push(PendingField {
                    page_id: page.id,
                    page_number: index + 1,
                    key,
                    state,
                    candidate,
                });
            }
        }
        pending
    }

    pub(super) fn page_has_pending_reviews(&self, page: &Page) -> bool {
        REQUIRED_FIELDS.into_iter().chain(OTHER_FIELDS).any(|key| {
            pending_field(
                key,
                page.invoice.field(key),
                self.has_review_draft(page, key)
                    || self.batch_review.edits.contains_key(&(page.id, key)),
            )
        })
    }

    pub(super) fn has_unconfirmed_export_draft(&self, page_id: u64, key: FieldKey) -> bool {
        self.field_drafts.contains_key(&(page_id, key))
            || self.batch_review.edits.contains_key(&(page_id, key))
    }

    pub(super) fn has_unconfirmed_export_drafts(&self) -> bool {
        !self.field_drafts.is_empty() || !self.batch_review.edits.is_empty()
    }

    pub(super) fn batch_draft_text(&self, page: &Page, key: FieldKey) -> Option<&str> {
        let draft = self.batch_review.edits.get(&(page.id, key))?;
        (Candidate::read(&page.invoice, key).as_ref() == Some(&draft.candidate))
            .then_some(draft.text.as_str())
    }

    fn has_review_draft(&self, page: &Page, key: FieldKey) -> bool {
        if self.field_drafts.contains_key(&(page.id, key)) {
            return true;
        }
        self.selected == Some(page.id)
            && self.region.is_some_and(|(field, region)| {
                field == key
                    && !page
                        .invoice
                        .field(key)
                        .and_then(|value| value.evidence)
                        .is_some_and(|evidence| {
                            evidence.stamp == page.invoice.source()
                                && contains_region(region, evidence.region)
                        })
            })
    }

    pub(super) fn go_to_review_field(
        &mut self,
        context: &egui::Context,
        page_id: u64,
        key: FieldKey,
    ) {
        self.batch_review.open = false;
        if self.selected != Some(page_id) || self.preview.is_none() {
            self.select_page(context, page_id);
        }
        if self.selected == Some(page_id) {
            if self.crop_editing {
                self.crop_editing = false;
                self.corner_drag = None;
                self.refresh_preview(context);
            }
            self.field_to_focus = Some(key);
            context.request_repaint();
        }
    }

    pub(super) fn show_batch_review(&mut self, context: &egui::Context) {
        if !self.batch_review.open
            || self.job.is_some()
            || self.intent.is_some()
            || self.export_request.is_some()
        {
            return;
        }
        let rows = self.pending_reviews();
        let selected_count = rows
            .iter()
            .filter(|row| {
                row.candidate.as_ref().is_some_and(|candidate| {
                    let location = (row.page_id, row.key);
                    self.batch_review.checked.get(&location) == Some(candidate)
                        && self.batch_review.edits.get(&location).is_none_or(|draft| {
                            draft.candidate == *candidate && !draft.text.trim().is_empty()
                        })
                })
            })
            .count();
        let mut destination = None;
        let mut accept = false;
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::new("batch-review")).show(context, |ui| {
            ui.set_width((context.content_rect().width() - 36.0).clamp(280.0, 620.0));
            ui.heading("批量覆核");
            if rows.is_empty() {
                ui.label("保留的頁面已完成覆核。");
            } else {
                ui.label("可修改辨識候選，勾選後一起確認。點欄位名稱可回到截圖。");
                issue_rows(ui, &rows, |ui, row| {
                    let location = (row.page_id, row.key);
                    let can_edit = row.candidate.as_ref().filter(|candidate| {
                        self.batch_review
                            .edits
                            .get(&location)
                            .is_none_or(|draft| draft.candidate == **candidate)
                    });
                    if let Some(candidate) = can_edit {
                        let mut checked =
                            self.batch_review.checked.get(&location) == Some(candidate);
                        if ui
                            .checkbox(&mut checked, "")
                            .on_hover_text("勾選此欄")
                            .changed()
                        {
                            if checked {
                                self.batch_review
                                    .checked
                                    .insert(location, candidate.clone());
                            } else {
                                self.batch_review.checked.remove(&location);
                            }
                        }
                    } else {
                        ui.add_space(ui.spacing().icon_width);
                    }
                    if issue_link(ui, row) {
                        destination = Some(location);
                    }
                    if let Some(candidate) = can_edit {
                        let mut value = self
                            .batch_review
                            .edits
                            .get(&location)
                            .map_or_else(|| candidate.value.clone(), |draft| draft.text.clone());
                        let input = egui::TextEdit::singleline(&mut value)
                            .hint_text("空白請逐欄確認")
                            .char_limit(2048)
                            .desired_width(ui.available_width().max(95.0));
                        if ui.add(input).changed() {
                            if value == candidate.value {
                                self.batch_review.edits.remove(&location);
                            } else {
                                self.batch_review.edits.insert(
                                    location,
                                    BatchDraft {
                                        candidate: candidate.clone(),
                                        text: value,
                                    },
                                );
                                self.dirty = true;
                            }
                        }
                    } else if let Some(draft) = self.batch_review.edits.get(&location)
                        && ui
                            .small_button("捨棄批量草稿")
                            .on_hover_text(format!("草稿需再核對　{}", draft.text))
                            .clicked()
                    {
                        self.batch_review.discard_field(location.0, location.1);
                    }
                });
            }
            ui.horizontal_wrapped(|ui| {
                accept = ui
                    .add_enabled(
                        selected_count > 0,
                        egui::Button::new(format!("確認已勾選的 {selected_count} 欄")),
                    )
                    .clicked();
                close = ui.button("關閉").clicked();
            });
        });
        if let Some((page_id, key)) = destination {
            self.go_to_review_field(context, page_id, key);
        } else if accept {
            let (confirmed, skipped) = self.confirm_checked_candidates();
            self.batch_review.open = false;
            self.notice = if skipped == 0 {
                format!("已確認 {confirmed} 欄。")
            } else {
                format!("已確認 {confirmed} 欄。另有 {skipped} 欄需重新核對。")
            };
            self.error = None;
            context.request_repaint();
        } else if close || modal.should_close() {
            self.batch_review.open = false;
        }
    }

    fn confirm_checked_candidates(&mut self) -> (usize, usize) {
        let checks = std::mem::take(&mut self.batch_review.checked);
        let total = checks.len();
        let mut confirmed = 0;
        for ((page_id, key), selected) in checks {
            let Some(index) = self.page_index(page_id) else {
                continue;
            };
            if !self.pages[index].included || self.has_review_draft(&self.pages[index], key) {
                continue;
            }
            let invoice = &mut self.pages[index].invoice;
            if Candidate::read(invoice, key).as_ref() != Some(&selected) {
                continue;
            }
            let value = if let Some(draft) = self.batch_review.edits.get(&(page_id, key)) {
                if draft.candidate != selected || draft.text.trim().is_empty() {
                    continue;
                }
                draft.text.clone()
            } else {
                selected.value
            };
            if invoice.confirm(key, value, Some(selected.evidence.region)) {
                self.batch_review.edits.remove(&(page_id, key));
                if identity_field(key) {
                    self.reopen_duplicate_links(index);
                }
                confirmed += 1;
            }
        }
        self.dirty |= confirmed > 0;
        (confirmed, total - confirmed)
    }
}

fn contains_region(outer: NormalizedBox, inner: NormalizedBox) -> bool {
    const TOLERANCE: f32 = 1.0e-4;
    outer.x <= inner.x + TOLERANCE
        && outer.y <= inner.y + TOLERANCE
        && outer.x + outer.width + TOLERANCE >= inner.x + inner.width
        && outer.y + outer.height + TOLERANCE >= inner.y + inner.height
}

fn pending_field(key: FieldKey, field: Option<&FieldValue>, draft: bool) -> bool {
    if draft {
        return true;
    }
    if let Some(field) = field {
        !matches!(
            field.review,
            ReviewStatus::HumanConfirmed
                | ReviewStatus::ConfirmedBlank
                | ReviewStatus::NotApplicable
        )
    } else {
        REQUIRED_FIELDS.contains(&key)
    }
}

pub(super) fn show_pending(ui: &mut egui::Ui, rows: &[PendingField]) -> Option<FieldLocation> {
    let mut destination = None;
    issue_rows(ui, rows, |ui, row| {
        if issue_link(ui, row) {
            destination = Some((row.page_id, row.key));
        }
    });
    destination
}

fn issue_rows(
    ui: &mut egui::Ui,
    rows: &[PendingField],
    mut draw: impl FnMut(&mut egui::Ui, &PendingField),
) {
    let row_height = ui.spacing().interact_size.y;
    egui::ScrollArea::vertical()
        .id_salt("pending-review-rows")
        .auto_shrink([false, true])
        .max_height((ui.ctx().content_rect().height() * 0.47).min(400.0))
        .show_rows(ui, row_height, rows.len(), |ui, range| {
            for row in &rows[range] {
                ui.push_id((row.page_id, row.key), |ui| {
                    ui.horizontal(|ui| draw(ui, row));
                });
            }
        });
}

fn issue_link(ui: &mut egui::Ui, row: &PendingField) -> bool {
    let page = egui::RichText::new(format!("第 {} 張", row.page_number)).color(MUTED);
    ui.label(page);
    let clicked = ui.link(field_title(row.key)).clicked();
    ui.label(egui::RichText::new(row.state.label()).color(PENDING));
    clicked
}

#[cfg(test)]
mod tests {
    use super::super::Source;
    use super::*;
    use crate::{
        model::{CopyRole, InvoiceKind, NormalizedBox},
        ocr::PaperAppearance,
    };

    fn mock_page(id: u64, included: bool) -> Page {
        Page {
            id,
            invoice: InvoicePage::new(1, id, id + 100),
            source: Source::new(id * 500, None),
            suggestions: Vec::new(),
            reviewed_frame: None,
            suspected_duplicate: false,
            kind: InvoiceKind::Unknown,
            copy_role: CopyRole::Unknown,
            appearance: PaperAppearance::Unknown,
            included,
            duplicate_of: None,
        }
    }

    fn mock_reading(page: &mut Page, key: FieldKey, text: &str) -> Candidate {
        let region = NormalizedBox::new(0.1, 0.2, 0.3, 0.1).unwrap();
        let stamp = page.invoice.source();
        assert!(page.invoice.apply_ocr(key, stamp, region, text.into()));
        Candidate::read(&page.invoice, key).unwrap()
    }

    #[test]
    fn pending_list_distinguishes_mock_candidates_missing_drafts_and_confirmed_blanks() {
        let mut desktop = Desktop::new(&egui::Context::default());
        let mut first = mock_page(10, true);
        mock_reading(&mut first, FieldKey::InvoiceNumber, "AB00001234");
        assert!(
            first
                .invoice
                .mark(FieldKey::ItemText, ReviewStatus::ConfirmedBlank, None)
        );
        assert!(
            first
                .invoice
                .confirm(FieldKey::TotalAmount, "850".into(), None)
        );
        let excluded = mock_page(20, false);
        let mut last = mock_page(30, true);
        mock_reading(&mut last, FieldKey::BuyerTaxId, "00001234");
        desktop.pages = vec![first, excluded, last];
        desktop
            .field_drafts
            .insert((10, FieldKey::TotalAmount), "900".into());

        let pending = desktop.pending_reviews();
        assert!(pending.iter().all(|row| row.page_id != 20));
        let first = pending
            .iter()
            .filter(|row| row.page_id == 10)
            .map(|row| (row.key, row.state))
            .collect::<Vec<_>>();
        assert_eq!(
            first,
            [
                (FieldKey::InvoiceNumber, PendingState::Candidate),
                (FieldKey::IssuedDate, PendingState::Missing),
                (FieldKey::TotalAmount, PendingState::ManualDraft),
            ]
        );
        let optional = pending
            .iter()
            .find(|row| row.key == FieldKey::BuyerTaxId)
            .unwrap();
        assert_eq!(
            (optional.page_number, optional.state),
            (3, PendingState::Candidate)
        );
        assert!(desktop.page_has_pending_reviews(&desktop.pages[0]));
    }

    #[test]
    fn mock_batch_confirmation_requires_checked_current_values_and_preserves_edits() {
        let mut desktop = Desktop::new(&egui::Context::default());
        let mut first = mock_page(10, true);
        let selected = mock_reading(&mut first, FieldKey::InvoiceNumber, "AB00001234");
        mock_reading(&mut first, FieldKey::IssuedDate, "2026-12-02");
        let draft = mock_reading(&mut first, FieldKey::TotalAmount, "400");
        desktop
            .field_drafts
            .insert((10, FieldKey::TotalAmount), "350".into());
        let mut replaced = mock_page(20, true);
        let old_source = mock_reading(&mut replaced, FieldKey::TotalAmount, "800");
        replaced.invoice.set_source(999);
        mock_reading(&mut replaced, FieldKey::TotalAmount, "800");
        let earlier_reading = mock_reading(&mut replaced, FieldKey::InvoiceNumber, "AB00005670");
        mock_reading(&mut replaced, FieldKey::InvoiceNumber, "AB00005671");
        let mut excluded = mock_page(30, false);
        let unavailable = mock_reading(&mut excluded, FieldKey::ItemText, "Mock 品名");
        desktop.pages = vec![first, replaced, excluded];

        assert_eq!(desktop.confirm_checked_candidates(), (0, 0));
        desktop.batch_review.checked.extend([
            ((10, FieldKey::InvoiceNumber), selected),
            ((10, FieldKey::TotalAmount), draft),
            ((20, FieldKey::TotalAmount), old_source),
            ((20, FieldKey::InvoiceNumber), earlier_reading),
            ((30, FieldKey::ItemText), unavailable),
        ]);
        assert_eq!(desktop.confirm_checked_candidates(), (1, 4));
        let field = |index: usize, key| desktop.pages[index].invoice.field(key).unwrap();
        assert_eq!(
            field(0, FieldKey::InvoiceNumber).chosen_value.as_deref(),
            Some("AB00001234")
        );
        assert_eq!(
            field(0, FieldKey::IssuedDate).review,
            ReviewStatus::Candidate
        );
        assert_eq!(
            field(0, FieldKey::TotalAmount).review,
            ReviewStatus::Candidate
        );
        assert_eq!(
            field(1, FieldKey::TotalAmount).review,
            ReviewStatus::Candidate
        );
        assert_eq!(
            field(1, FieldKey::InvoiceNumber).ocr_candidate.as_deref(),
            Some("AB00005671")
        );
        assert_eq!(field(2, FieldKey::ItemText).review, ReviewStatus::Candidate);
        assert_eq!(desktop.field_drafts[&(10, FieldKey::TotalAmount)], "350");
        assert!(desktop.dirty);
    }

    #[test]
    fn pending_field_location_preserves_drafts_while_selecting_the_expected_mock_page() {
        let context = egui::Context::default();
        let mut desktop = Desktop::new(&context);
        desktop.pages = vec![mock_page(10, true), mock_page(20, true)];
        desktop.selected = Some(10);
        desktop.batch_review.open = true;
        desktop
            .field_drafts
            .insert((10, FieldKey::ItemText), "Mock 草稿".into());
        desktop.go_to_review_field(&context, 20, FieldKey::BuyerTaxId);
        assert_eq!(desktop.selected, Some(20));
        assert_eq!(desktop.field_to_focus, Some(FieldKey::BuyerTaxId));
        assert!(!desktop.batch_review.open);
        assert_eq!(desktop.field_drafts[&(10, FieldKey::ItemText)], "Mock 草稿");
    }
    #[test]
    fn mock_batch_inline_edits_remain_drafts_until_checked_and_nonempty() {
        let mut desktop = Desktop::new(&egui::Context::default());
        let mut page = mock_page(10, true);
        let item = mock_reading(&mut page, FieldKey::ItemText, "Mock 辨識品名");
        let amount = mock_reading(&mut page, FieldKey::TotalAmount, "500");
        let invoice_number = mock_reading(&mut page, FieldKey::InvoiceNumber, "AB00001234");
        desktop.pages.push(page);
        let item_key = (10, FieldKey::ItemText);
        let amount_key = (10, FieldKey::TotalAmount);
        let invoice_key = (10, FieldKey::InvoiceNumber);
        for (key, candidate, text) in [
            (item_key, item.clone(), "Mock 已校正品名"),
            (amount_key, amount.clone(), " "),
            (invoice_key, invoice_number, "AB00001235"),
        ] {
            desktop.batch_review.edits.insert(
                key,
                BatchDraft {
                    candidate,
                    text: text.into(),
                },
            );
        }

        assert!(desktop.has_unconfirmed_export_draft(item_key.0, item_key.1));
        assert!(desktop.has_unconfirmed_export_drafts());
        let pending = desktop.pending_reviews();
        assert!(pending.iter().any(|row| row.key == item_key.1
            && row.state == PendingState::ManualDraft
            && row.candidate.is_some()));
        assert_eq!(desktop.confirm_checked_candidates(), (0, 0));
        desktop
            .batch_review
            .checked
            .extend([(item_key, item), (amount_key, amount)]);
        assert_eq!(desktop.confirm_checked_candidates(), (1, 1));

        let invoice = &desktop.pages[0].invoice;
        assert_eq!(
            invoice.field(item_key.1).unwrap().chosen_value.as_deref(),
            Some("Mock 已校正品名")
        );
        assert_eq!(
            invoice.field(amount_key.1).unwrap().review,
            ReviewStatus::Candidate
        );
        assert_eq!(
            invoice.field(invoice_key.1).unwrap().review,
            ReviewStatus::Candidate
        );
        assert!(!desktop.has_unconfirmed_export_draft(item_key.0, item_key.1));
        assert!(desktop.has_unconfirmed_export_draft(amount_key.0, amount_key.1));
        assert!(desktop.has_unconfirmed_export_draft(invoice_key.0, invoice_key.1));
    }
}

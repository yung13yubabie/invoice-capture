use std::collections::BTreeMap;

use eframe::egui;

use crate::model::{FieldKey, FieldValue, NormalizedBox, ReviewStatus, SourceStamp};

use super::{
    ACTION, Desktop, LINE, MUTED, OTHER_FIELDS, PENDING, Page, REQUIRED_FIELDS, field_input,
    field_title, identity_field, primary_button,
};

type FieldLocation = (u64, FieldKey);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PendingState {
    Candidate,
    Missing,
    ManualDraft,
    ChangedSource,
    Occluded,
    Conflicted,
    Confirmed,
    ConfirmedBlank,
    NotApplicable,
}

impl PendingState {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Candidate => "辨識候選",
            Self::Missing => "待輸入",
            Self::ManualDraft => "修改未確認",
            Self::ChangedSource => "來源已變更",
            Self::Occluded => "有遮擋",
            Self::Conflicted => "資料衝突",
            Self::Confirmed => "已核對",
            Self::ConfirmedBlank => "已確認空白",
            Self::NotApplicable => "不適用",
        }
    }

    fn color(self) -> egui::Color32 {
        match self {
            Self::Confirmed | Self::ConfirmedBlank => ACTION,
            Self::NotApplicable => MUTED,
            _ => PENDING,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct PendingField {
    pub page_id: u64,
    pub page_number: usize,
    pub key: FieldKey,
    pub state: PendingState,
}

impl PendingField {
    fn location(&self) -> FieldLocation {
        (self.page_id, self.key)
    }
}

#[derive(Clone, Debug, PartialEq)]
struct BatchSnapshot {
    source: SourceStamp,
    field: Option<FieldValue>,
    manual: Option<String>,
    selected_box: Option<NormalizedBox>,
}

impl BatchSnapshot {
    fn initial_text(&self) -> &str {
        self.manual
            .as_deref()
            .or_else(|| self.field.as_ref().and_then(super::editable_field_value))
            .unwrap_or("")
    }

    fn region(&self) -> Option<NormalizedBox> {
        self.selected_box.or_else(|| {
            let evidence = self.field.as_ref()?.evidence?;
            (evidence.stamp == self.source).then_some(evidence.region)
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
enum BatchValue {
    Text(String),
    Mark(ReviewStatus),
}

impl BatchValue {
    fn ready(&self) -> bool {
        match self {
            Self::Text(text) => !text.trim().is_empty(),
            Self::Mark(_) => true,
        }
    }
}

struct BatchDraft {
    original: BatchSnapshot,
    value: BatchValue,
}

#[derive(PartialEq, Eq)]
struct BatchFilters {
    current_page: bool,
    only_pending: bool,
    field: Option<FieldKey>,
}

impl Default for BatchFilters {
    fn default() -> Self {
        Self {
            current_page: false,
            only_pending: true,
            field: None,
        }
    }
}

#[derive(Default)]
pub(super) struct BatchReview {
    pub open: bool,
    checked: BTreeMap<FieldLocation, BatchSnapshot>,
    edits: BTreeMap<FieldLocation, BatchDraft>,
    filters: BatchFilters,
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

    fn value(&self, row: &PendingField, snapshot: &BatchSnapshot) -> Option<BatchValue> {
        match self.edits.get(&row.location()) {
            Some(draft) if draft.original == *snapshot => Some(draft.value.clone()),
            Some(_) => None,
            None => Some(BatchValue::Text(snapshot.initial_text().to_owned())),
        }
    }

    fn set_value(&mut self, row: &PendingField, original: BatchSnapshot, value: BatchValue) {
        if matches!(&value, BatchValue::Text(text) if text == original.initial_text()) {
            self.edits.remove(&row.location());
        } else {
            self.edits
                .insert(row.location(), BatchDraft { original, value });
        }
    }

    fn can_check(&self, row: &PendingField, snapshot: &BatchSnapshot, value: &BatchValue) -> bool {
        value.ready()
            && (self.edits.contains_key(&row.location())
                || snapshot.manual.is_some()
                || snapshot
                    .field
                    .as_ref()
                    .is_none_or(|field| field.review != ReviewStatus::HumanConfirmed))
    }
}

impl Desktop {
    pub(super) fn pending_reviews(&self) -> Vec<PendingField> {
        self.review_rows(&BatchFilters::default())
    }

    fn review_rows(&self, filters: &BatchFilters) -> Vec<PendingField> {
        let mut rows = Vec::new();
        for (index, page) in self.pages.iter().enumerate() {
            if !page.included || (filters.current_page && self.selected != Some(page.id)) {
                continue;
            }
            for key in REQUIRED_FIELDS.into_iter().chain(OTHER_FIELDS) {
                if filters.field.is_some_and(|field| field != key) {
                    continue;
                }
                let field = page.invoice.field(key);
                let draft = self.has_review_draft(page, key)
                    || self.has_unconfirmed_export_draft(page.id, key);
                if filters.only_pending
                    && !pending_field(key, field, draft, filters.field.is_some())
                {
                    continue;
                }
                rows.push(PendingField {
                    page_id: page.id,
                    page_number: index + 1,
                    key,
                    state: field_state(field, draft),
                });
            }
        }
        rows
    }

    pub(super) fn page_has_pending_reviews(&self, page: &Page) -> bool {
        REQUIRED_FIELDS.into_iter().chain(OTHER_FIELDS).any(|key| {
            let draft =
                self.has_review_draft(page, key) || self.has_unconfirmed_export_draft(page.id, key);
            pending_field(key, page.invoice.field(key), draft, false)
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
        if draft.original != self.review_snapshot(page, key) {
            return None;
        }
        match &draft.value {
            BatchValue::Text(text) => Some(text),
            BatchValue::Mark(_) => None,
        }
    }

    fn review_snapshot(&self, page: &Page, key: FieldKey) -> BatchSnapshot {
        let field = page.invoice.field(key);
        let selected_box = self
            .region
            .filter(|(field, _)| Some(page.id) == self.selected && *field == key)
            .map(|(_, region)| region)
            .filter(|region| {
                !field
                    .and_then(|field| field.evidence)
                    .is_some_and(|evidence| {
                        evidence.stamp == page.invoice.source()
                            && contains_region(*region, evidence.region)
                    })
            });
        BatchSnapshot {
            source: page.invoice.source(),
            field: field.cloned(),
            manual: self.field_drafts.get(&(page.id, key)).cloned(),
            selected_box,
        }
    }

    fn has_review_draft(&self, page: &Page, key: FieldKey) -> bool {
        self.selected == Some(page.id)
            && self.region.is_some_and(|(field, region)| {
                field == key
                    && !page
                        .invoice
                        .field(key)
                        .and_then(|field| field.evidence)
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

        let modal = egui::Modal::new(egui::Id::new("batch-review")).show(context, |ui| {
            ui.set_width((context.content_rect().width() - 48.0).clamp(400.0, 842.0));
            self.batch_filters(ui);
            let rows = self.review_rows(&self.batch_review.filters);
            if rows.is_empty() {
                ui.label("目前篩選範圍沒有欄位。");
            }
            let mut action = BatchAction::KeepOpen;
            egui::ScrollArea::vertical()
                .id_salt("batch-review-entries")
                .auto_shrink([false, true])
                .max_height((context.content_rect().height() - 130.0).clamp(250.0, 720.0))
                .show_rows(ui, 49.0, rows.len(), |ui, range| {
                    for row in &rows[range] {
                        let snapshot =
                            self.review_snapshot(&self.pages[row.page_number - 1], row.key);
                        ui.push_id(row.location(), |ui| {
                            if self.batch_row(ui, row, snapshot) {
                                action = BatchAction::GoTo(row.page_id, row.key);
                            }
                        });
                    }
                });
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(!rows.is_empty(), egui::Button::new("勾選篩選結果"))
                    .on_hover_text("勾選篩選結果中所有可確認欄位，也包含尚未捲動到的項目")
                    .clicked()
                {
                    self.batch_review.checked.clear();
                    for row in &rows {
                        let snapshot =
                            self.review_snapshot(&self.pages[row.page_number - 1], row.key);
                        if self
                            .batch_review
                            .value(row, &snapshot)
                            .is_some_and(|value| {
                                self.batch_review.can_check(row, &snapshot, &value)
                            })
                        {
                            self.batch_review.checked.insert(row.location(), snapshot);
                        }
                    }
                }
                if ui
                    .add_enabled(
                        !self.batch_review.checked.is_empty(),
                        egui::Button::new("清除勾選"),
                    )
                    .clicked()
                {
                    self.batch_review.checked.clear();
                }
                let count = rows.iter().filter(|row| self.valid_check(row)).count();
                if ui
                    .add_enabled(
                        count > 0,
                        primary_button(&format!("確認已勾選的 {count} 欄")),
                    )
                    .clicked()
                {
                    action = BatchAction::Confirm;
                }
                if ui.button("票面與聯次設定").clicked() {
                    action = BatchAction::Settings;
                }
                if ui.button("關閉").clicked() {
                    action = BatchAction::Close;
                }
            });
            action
        });
        match modal.inner {
            BatchAction::GoTo(page, key) => self.go_to_review_field(context, page, key),
            BatchAction::Settings => {
                self.batch_review.open = false;
                if self.selected_index().is_none()
                    && let Some(page) = self.pages.iter().find(|page| page.included)
                {
                    self.select_page(context, page.id);
                }
                self.settings_to_focus = true;
                context.request_repaint();
            }
            BatchAction::Confirm => {
                let (confirmed, skipped) = self.confirm_batch_fields();
                self.notice = if skipped == 0 {
                    format!("已確認 {confirmed} 欄。")
                } else {
                    format!("已確認 {confirmed} 欄，另有 {skipped} 欄需要重新檢查。")
                };
                self.error = None;
            }
            BatchAction::Close => self.batch_review.open = false,
            BatchAction::KeepOpen if modal.should_close() => self.batch_review.open = false,
            BatchAction::KeepOpen => {}
        }
    }

    fn batch_filters(&mut self, ui: &mut egui::Ui) {
        let filters = &mut self.batch_review.filters;
        let previous = (filters.current_page, filters.only_pending, filters.field);
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new("批量覆核").strong());
            ui.selectable_value(&mut filters.current_page, false, "保留頁面");
            ui.selectable_value(&mut filters.current_page, true, "目前頁面");
            ui.checkbox(&mut filters.only_pending, "只顯示待確認");
            egui::ComboBox::from_id_salt("batch-review-field")
                .selected_text(filters.field.map_or("所有欄位", field_title))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut filters.field, None, "所有欄位");
                    for key in REQUIRED_FIELDS.into_iter().chain(OTHER_FIELDS) {
                        ui.selectable_value(&mut filters.field, Some(key), field_title(key));
                    }
                });
        });
        if previous != (filters.current_page, filters.only_pending, filters.field) {
            self.batch_review.checked.clear();
        }
    }

    fn batch_row(
        &mut self,
        ui: &mut egui::Ui,
        row: &PendingField,
        snapshot: BatchSnapshot,
    ) -> bool {
        let mut jump = false;
        egui::Frame::new()
            .fill(egui::Color32::WHITE)
            .inner_margin(egui::Margin::symmetric(6, 4))
            .corner_radius(5)
            .stroke(egui::Stroke::new(1.0, LINE))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    let label = ui
                        .allocate_ui_with_layout(
                            egui::vec2(137.0, super::EDIT_HEIGHT),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                ui.set_min_width(137.0);
                                ui.set_max_width(137.0);
                                let label = ui.label(
                                    egui::RichText::new(format!(
                                        "{}・{}",
                                        row.page_number,
                                        field_title(row.key)
                                    ))
                                    .strong(),
                                );
                                ui.label(
                                    egui::RichText::new(row.state.label())
                                        .size(12.0)
                                        .color(row.state.color()),
                                );
                                label.id
                            },
                        )
                        .inner;
                    jump = ui
                        .button("定位")
                        .on_hover_text("前往來源截圖和欄位")
                        .clicked();
                    let Some(mut value) = self.batch_review.value(row, &snapshot) else {
                        ui.label(egui::RichText::new("內容已變動，請檢查草稿。").color(PENDING));
                        if ui.button("捨棄草稿").clicked() {
                            self.batch_review.discard_field(row.page_id, row.key);
                        }
                        return;
                    };
                    let mut checked =
                        self.batch_review.checked.get(&row.location()) == Some(&snapshot);
                    if ui
                        .add_enabled(
                            checked || self.batch_review.can_check(row, &snapshot, &value),
                            egui::Button::selectable(checked, "勾選"),
                        )
                        .on_hover_text("將此欄列入批量確認")
                        .clicked()
                    {
                        checked = !checked;
                        if checked {
                            self.batch_review
                                .checked
                                .insert(row.location(), snapshot.clone());
                        } else {
                            self.batch_review.checked.remove(&row.location());
                        }
                    }
                    egui::ComboBox::from_id_salt("batch-action")
                        .width(76.0)
                        .selected_text(match &value {
                            BatchValue::Text(_) => "填寫文字",
                            BatchValue::Mark(status) => super::review_title(*status),
                        })
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(matches!(value, BatchValue::Text(_)), "填寫文字")
                                .clicked()
                                && !matches!(value, BatchValue::Text(_))
                            {
                                value = BatchValue::Text(snapshot.initial_text().to_owned());
                            }
                            for (status, label) in [
                                (ReviewStatus::ConfirmedBlank, "確認空白"),
                                (ReviewStatus::NotApplicable, "不適用"),
                                (ReviewStatus::Occluded, "有遮擋"),
                                (ReviewStatus::Unreadable, "待確認"),
                            ] {
                                ui.selectable_value(&mut value, BatchValue::Mark(status), label);
                            }
                        });
                    match &mut value {
                        BatchValue::Text(value) => {
                            field_input(ui, value, label, "輸入票面文字");
                        }
                        BatchValue::Mark(status) => {
                            ui.label(format!(
                                "勾選確認後標記為「{}」",
                                super::review_title(*status)
                            ));
                        }
                    }
                    if self.batch_review.value(row, &snapshot).as_ref() != Some(&value) {
                        self.batch_review.set_value(row, snapshot, value);
                        self.dirty = true;
                    }
                });
            });
        jump
    }

    fn valid_check(&self, row: &PendingField) -> bool {
        let Some(selected) = self.batch_review.checked.get(&row.location()) else {
            return false;
        };
        let current = self.review_snapshot(&self.pages[row.page_number - 1], row.key);
        selected == &current
            && self
                .batch_review
                .value(row, &current)
                .is_some_and(|value| self.batch_review.can_check(row, &current, &value))
    }

    fn confirm_batch_fields(&mut self) -> (usize, usize) {
        let checks = std::mem::take(&mut self.batch_review.checked);
        let total = checks.len();
        let mut confirmed = 0;
        for ((page_id, key), selected) in checks {
            let Some(index) = self.page_index(page_id) else {
                continue;
            };
            if !self.pages[index].included
                || self.review_snapshot(&self.pages[index], key) != selected
            {
                continue;
            }
            let value = match self.batch_review.edits.get(&(page_id, key)) {
                Some(draft) if draft.original == selected => draft.value.clone(),
                Some(_) => continue,
                None => BatchValue::Text(selected.initial_text().to_owned()),
            };
            let invoice = &mut self.pages[index].invoice;
            let applied = match value {
                BatchValue::Text(value) => invoice.confirm(key, value, selected.region()),
                BatchValue::Mark(status) => invoice.mark(key, status, selected.region()),
            };
            if applied {
                self.field_drafts.remove(&(page_id, key));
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

enum BatchAction {
    KeepOpen,
    GoTo(u64, FieldKey),
    Settings,
    Confirm,
    Close,
}

fn contains_region(outer: NormalizedBox, inner: NormalizedBox) -> bool {
    const TOLERANCE: f32 = 1.0e-4;
    outer.x <= inner.x + TOLERANCE
        && outer.y <= inner.y + TOLERANCE
        && outer.x + outer.width + TOLERANCE >= inner.x + inner.width
        && outer.y + outer.height + TOLERANCE >= inner.y + inner.height
}

fn pending_field(
    key: FieldKey,
    field: Option<&FieldValue>,
    draft: bool,
    selected_field: bool,
) -> bool {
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
        selected_field || REQUIRED_FIELDS.contains(&key)
    }
}

fn field_state(field: Option<&FieldValue>, draft: bool) -> PendingState {
    if draft {
        return PendingState::ManualDraft;
    }
    match field.map(|field| field.review) {
        Some(ReviewStatus::Candidate) => PendingState::Candidate,
        Some(ReviewStatus::StaleSource) => PendingState::ChangedSource,
        Some(ReviewStatus::Occluded) => PendingState::Occluded,
        Some(ReviewStatus::Conflicted) => PendingState::Conflicted,
        Some(ReviewStatus::HumanConfirmed) => PendingState::Confirmed,
        Some(ReviewStatus::ConfirmedBlank) => PendingState::ConfirmedBlank,
        Some(ReviewStatus::NotApplicable) => PendingState::NotApplicable,
        _ => PendingState::Missing,
    }
}

pub(super) fn show_pending(ui: &mut egui::Ui, rows: &[PendingField]) -> Option<FieldLocation> {
    let mut destination = None;
    egui::ScrollArea::vertical()
        .id_salt("pending-review-rows")
        .auto_shrink([false, true])
        .max_height((ui.ctx().content_rect().height() * 0.34 - 45.0).clamp(90.0, 350.0))
        .show_rows(ui, ui.spacing().interact_size.y, rows.len(), |ui, range| {
            for row in &rows[range] {
                ui.push_id(row.location(), |ui| {
                    ui.horizontal(|ui| {
                        let label = format!("第 {} 張　{}", row.page_number, field_title(row.key));
                        if ui.button(label).on_hover_text("前往截圖與欄位").clicked() {
                            destination = Some(row.location());
                        }
                        ui.label(egui::RichText::new(row.state.label()).color(row.state.color()));
                    });
                });
            }
        });
    destination
}

#[cfg(test)]
mod tests {
    use super::super::Source;
    use super::*;
    use crate::{
        model::{CopyRole, InvoiceKind, InvoicePage},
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

    fn mock_reading(page: &mut Page, key: FieldKey, text: &str) {
        let region = NormalizedBox::new(0.1, 0.2, 0.3, 0.1).unwrap();
        let stamp = page.invoice.source();
        assert!(page.invoice.apply_ocr(key, stamp, region, text.into()));
    }

    #[test]
    fn all_scope_includes_optional_fields_and_filtered_scope_has_missing_optionals() {
        let mut desktop = Desktop::new(&egui::Context::default());
        let mut page = mock_page(10, true);
        page.invoice
            .mark(FieldKey::IssuedDate, ReviewStatus::ConfirmedBlank, None);
        desktop.pages = vec![page, mock_page(20, false), mock_page(30, true)];
        desktop.selected = Some(10);

        assert_eq!(desktop.pending_reviews().len(), 7);
        let filters = BatchFilters {
            current_page: true,
            only_pending: false,
            field: None,
        };
        let all = desktop.review_rows(&filters);
        assert_eq!(all.len(), 13);
        assert!(
            all.iter()
                .all(|row| row.page_id == 10 && row.page_number == 1)
        );
        assert!(all.iter().any(
            |row| row.key == FieldKey::IssuedDate && row.state == PendingState::ConfirmedBlank
        ));
        let filters = BatchFilters {
            current_page: true,
            only_pending: true,
            field: Some(FieldKey::SellerTaxId),
        };
        let missing = desktop.review_rows(&filters);
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].state, PendingState::Missing);
    }

    #[test]
    fn a_manual_value_and_explicit_blank_are_committed_only_when_checked() {
        let mut desktop = Desktop::new(&egui::Context::default());
        desktop.pages.push(mock_page(10, true));
        let rows = desktop.pending_reviews();
        let text_row = rows
            .iter()
            .find(|row| row.key == FieldKey::ItemText)
            .unwrap();
        let blank_row = rows
            .iter()
            .find(|row| row.key == FieldKey::IssuedDate)
            .unwrap();
        let item = desktop.review_snapshot(&desktop.pages[0], text_row.key);
        let blank = desktop.review_snapshot(&desktop.pages[0], blank_row.key);
        desktop.batch_review.set_value(
            text_row,
            item.clone(),
            BatchValue::Text("合成票面品名".into()),
        );
        desktop.batch_review.set_value(
            blank_row,
            blank.clone(),
            BatchValue::Mark(ReviewStatus::ConfirmedBlank),
        );
        assert!(desktop.has_unconfirmed_export_drafts());
        assert_eq!(desktop.confirm_batch_fields(), (0, 0));
        desktop
            .batch_review
            .checked
            .insert(text_row.location(), item);
        assert_eq!(desktop.confirm_batch_fields(), (1, 0));
        assert_eq!(
            desktop.pages[0]
                .invoice
                .field(FieldKey::ItemText)
                .unwrap()
                .chosen_value
                .as_deref(),
            Some("合成票面品名")
        );
        assert!(
            desktop.pages[0]
                .invoice
                .field(FieldKey::IssuedDate)
                .is_none()
        );
        desktop
            .batch_review
            .checked
            .insert(blank_row.location(), blank);
        assert_eq!(desktop.confirm_batch_fields(), (1, 0));
        assert_eq!(
            desktop.pages[0]
                .invoice
                .field(FieldKey::IssuedDate)
                .unwrap()
                .review,
            ReviewStatus::ConfirmedBlank
        );
    }

    #[test]
    fn changed_source_or_review_result_does_not_commit_old_selection() {
        let mut desktop = Desktop::new(&egui::Context::default());
        let mut first = mock_page(10, true);
        mock_reading(&mut first, FieldKey::InvoiceNumber, "AB00001234");
        let mut last = mock_page(30, true);
        mock_reading(&mut last, FieldKey::TotalAmount, "100");
        desktop.pages = vec![first, last];
        for (index, key) in [(0, FieldKey::InvoiceNumber), (1, FieldKey::TotalAmount)] {
            let page = &desktop.pages[index];
            desktop
                .batch_review
                .checked
                .insert((page.id, key), desktop.review_snapshot(page, key));
        }
        mock_reading(&mut desktop.pages[0], FieldKey::InvoiceNumber, "AB00001235");
        desktop.pages[1].invoice.set_source(555);
        assert_eq!(desktop.confirm_batch_fields(), (0, 2));
        assert_eq!(
            desktop.pages[0]
                .invoice
                .field(FieldKey::InvoiceNumber)
                .unwrap()
                .review,
            ReviewStatus::Candidate
        );
        assert!(
            desktop.pages[1]
                .invoice
                .field(FieldKey::TotalAmount)
                .is_none()
        );
    }

    #[test]
    fn missing_and_stale_rows_remain_distinct_from_confirmed_and_drafts() {
        let mut desktop = Desktop::new(&egui::Context::default());
        let mut page = mock_page(10, true);
        page.invoice
            .confirm(FieldKey::InvoiceNumber, "AB00001234".into(), None);
        page.invoice.set_source(50);
        desktop.pages.push(page);
        desktop
            .field_drafts
            .insert((10, FieldKey::TotalAmount), "350".into());
        assert_eq!(
            desktop
                .pending_reviews()
                .into_iter()
                .map(|row| row.state)
                .collect::<Vec<_>>(),
            [
                PendingState::ChangedSource,
                PendingState::Missing,
                PendingState::Missing,
                PendingState::ManualDraft
            ]
        );
    }

    #[test]
    fn pending_location_preserves_drafts_when_selecting_another_mock_page() {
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
}

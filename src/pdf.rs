use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt::{self, Display};
use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use image::ImageReader;
use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, ObjectId, Stream, StringFormat, dictionary};
use ttf_parser::{Face, GlyphId};

const A4_WIDTH: f32 = 595.28;
const A4_HEIGHT: f32 = 841.89;
const MARGIN: f32 = 34.0;
const SUMMARY_FONT_SIZE: f32 = 11.0;
const SUMMARY_LINE_HEIGHT: f32 = 16.0;
const SUMMARY_CELL_PADDING: f32 = 5.0;
const MAX_IMAGE_BYTES: usize = 96 * 1024 * 1024;
const MAX_FONT_BYTES: u64 = 24 * 1024 * 1024;
const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;
const MAX_TEXT_BOXES: usize = 20_000;
const MAX_IMAGE_PAGES: usize = 2_000;
const MAX_SUMMARY_PAGES: usize = 200;

const COLUMN_HEADERS: [&str; 6] = ["發票號碼", "開立日期", "品名", "總額", "狀態", "影像頁碼"];
const COLUMN_WIDTHS: [f32; 6] = [91.0, 85.0, 136.0, 76.0, 69.0, 70.0];
const SUMMARY_TITLE: &str = "發票欄位一覽";
const PENDING: &str = "待確認";
const REVIEWED: &str = "已核對";

#[derive(Clone, Debug)]
pub struct InvoiceImagePage {
    pub image_path: PathBuf,
    pub invoice_number: Option<String>,
    pub issued_date: Option<String>,
    pub item: Option<String>,
    pub total: Option<String>,
    pub reviewed: bool,
    pub search_text: Vec<PositionedText>,
}

#[derive(Clone, Debug)]
pub struct PositionedText {
    pub text: String,
    /// Normalized [left, top, right, bottom] in the image being exported.
    pub source_box: [f32; 4],
}

#[derive(Debug)]
pub enum PdfError {
    Cancelled,
    NoPages,
    InvalidDestination,
    DestinationChanged,
    InvalidFont,
    MissingGlyph(char),
    InvalidSourceBox { page: usize },
    Limit(&'static str),
    Io(io::Error),
    Image { source: image::ImageError },
    Pdf(lopdf::Error),
    InvalidOutput,
}

impl Display for PdfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => write!(f, "已取消匯出 PDF"),
            Self::NoPages => write!(f, "請至少保留一張發票截圖"),
            Self::InvalidDestination => write!(f, "請選擇有效的 .pdf 檔案路徑"),
            Self::DestinationChanged => write!(f, "輸出位置的同名檔案已變更。請重新確認匯出位置。"),
            Self::InvalidFont => write!(f, "請選擇可嵌入的靜態 TrueType 字型（.ttf）"),
            Self::MissingGlyph(glyph) => write!(f, "PDF 字型缺少「{glyph}」"),
            Self::InvalidSourceBox { page } => {
                write!(f, "第 {page} 筆發票的搜尋文字框超出截圖範圍")
            }
            Self::Limit(reason) => write!(f, "{reason}"),
            Self::Io(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                write!(
                    f,
                    "匯出期間出現同名檔案，已保留該檔案。請重新選擇匯出位置或確認覆寫。"
                )
            }
            Self::Io(error) => write!(f, "讀寫 PDF 所需檔案失敗（{error}）"),
            Self::Image { source } => write!(f, "無法讀取發票截圖（{source}）"),
            Self::Pdf(error) => write!(f, "PDF 編碼失敗（{error}）"),
            Self::InvalidOutput => write!(f, "驗證 PDF 頁面失敗"),
        }
    }
}

impl Error for PdfError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Image { source, .. } => Some(source),
            Self::Pdf(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for PdfError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<lopdf::Error> for PdfError {
    fn from(error: lopdf::Error) -> Self {
        Self::Pdf(error)
    }
}

/// A destination inspected before asking the user to confirm an export.
pub struct ExportDestination {
    path: PathBuf,
    revision: Option<DestinationRevision>,
}

impl ExportDestination {
    pub fn inspect(path: PathBuf) -> Result<Self, PdfError> {
        let revision = DestinationRevision::read(&path)?;
        Ok(Self { path, revision })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn exists(&self) -> bool {
        self.revision.is_some()
    }

    pub fn export(
        &self,
        font_path: &Path,
        pages: &[InvoiceImagePage],
        cancel: &AtomicBool,
    ) -> Result<(), PdfError> {
        let replacement = match &self.revision {
            Some(revision) => Replacement::Overwrite(Some(revision)),
            None => Replacement::NoClobber,
        };
        export(&self.path, font_path, pages, cancel, replacement)
    }
}

#[derive(PartialEq, Eq)]
struct DestinationRevision {
    length: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
    #[cfg(unix)]
    file_id: (u64, u64),
}

impl DestinationRevision {
    fn read(path: &Path) -> Result<Option<Self>, PdfError> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;

        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        Ok(Some(Self {
            length: metadata.len(),
            modified: metadata.modified()?,
            created: metadata.created().ok(),
            #[cfg(unix)]
            file_id: (metadata.dev(), metadata.ino()),
        }))
    }
}

enum Replacement<'a> {
    NoClobber,
    Overwrite(Option<&'a DestinationRevision>),
}

/// Writes a snapshot to a sibling temporary file and verifies it before publishing.
pub fn export_pdf(
    destination: &Path,
    font_path: &Path,
    pages: &[InvoiceImagePage],
    cancel: &AtomicBool,
) -> Result<(), PdfError> {
    export_pdf_with_overwrite(destination, font_path, pages, cancel, true)
}

/// Commits a validated PDF without replacing a newly appeared destination
/// unless the caller has authorized replacement.
pub fn export_pdf_with_overwrite(
    destination: &Path,
    font_path: &Path,
    pages: &[InvoiceImagePage],
    cancel: &AtomicBool,
    allow_replace: bool,
) -> Result<(), PdfError> {
    let replacement = if allow_replace {
        Replacement::Overwrite(None)
    } else {
        Replacement::NoClobber
    };
    export(destination, font_path, pages, cancel, replacement)
}

fn export(
    destination: &Path,
    font_path: &Path,
    pages: &[InvoiceImagePage],
    cancel: &AtomicBool,
    replacement: Replacement<'_>,
) -> Result<(), PdfError> {
    check_cancel(cancel)?;
    if pages.is_empty() {
        return Err(PdfError::NoPages);
    }
    if pages.len() > MAX_IMAGE_PAGES {
        return Err(PdfError::Limit("發票筆數超出單份 PDF 的處理上限"));
    }
    if !destination
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
        || destination.is_dir()
    {
        return Err(PdfError::InvalidDestination);
    }
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    let temporary = tempfile::Builder::new()
        .prefix(".invoice-capture-")
        .suffix(".pdf.part")
        .tempfile_in(parent)?;
    let mut font_bytes = Vec::new();
    File::open(font_path)?
        .take(MAX_FONT_BYTES + 1)
        .read_to_end(&mut font_bytes)?;
    if font_bytes.len() as u64 > MAX_FONT_BYTES {
        return Err(PdfError::InvalidFont);
    }

    let font = PdfFont::load(&font_bytes, pages)?;
    let mut document = Document::with_version("1.7");
    let font_id = font.embed(&mut document, &font_bytes)?;
    let page_tree = document.new_object_id();
    let summary = layout_summary(&font, pages)?;
    let page_count = summary.len() + pages.len();
    let mut page_ids = Vec::with_capacity(page_count);
    for (index, rows) in summary.iter().enumerate() {
        check_cancel(cancel)?;
        let operations = summary_operations(&font, rows, index, summary.len());
        let page_id = add_page(
            &mut document,
            page_tree,
            font_id,
            [A4_WIDTH, A4_HEIGHT],
            None,
            operations,
        )?;
        page_ids.push(page_id.into());
    }

    let mut image_bytes = 0;
    for page in pages {
        check_cancel(cancel)?;
        let (dimensions, image) = make_image_stream(&page.image_path)?;
        image_bytes += image.content.len();
        if image_bytes > MAX_IMAGE_BYTES {
            return Err(PdfError::Limit("發票截圖超出單份 PDF 的影像記憶體上限"));
        }
        check_cancel(cancel)?;
        let paper = if dimensions.0 > dimensions.1 {
            [A4_HEIGHT, A4_WIDTH]
        } else {
            [A4_WIDTH, A4_HEIGHT]
        };
        let image_id = document.add_object(image);
        let operations = image_operations(&font, page, dimensions, paper);
        let page_id = add_page(
            &mut document,
            page_tree,
            font_id,
            paper,
            Some(image_id),
            operations,
        )?;
        page_ids.push(page_id.into());
    }

    document.set_object(
        page_tree,
        dictionary! {
            "Type" => "Pages",
            "Kids" => Object::Array(page_ids),
            "Count" => page_count as i64,
        },
    );
    let catalog = document.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => page_tree,
        "Lang" => Object::string_literal("zh-TW"),
    });
    document.trailer.set("Root", catalog);

    let writer = BufWriter::new(temporary.as_file());
    let mut writer = CancellableWriter { writer, cancel };
    let result = document.save_to(&mut writer).and_then(|_| writer.flush());
    check_cancel(cancel)?;
    result?;
    drop(writer);
    drop(document);
    temporary.as_file().sync_all()?;
    check_cancel(cancel)?;

    validate_output(temporary.path(), page_count)?;
    check_cancel(cancel)?;
    match replacement {
        Replacement::NoClobber => temporary.persist_noclobber(destination),
        Replacement::Overwrite(revision) => {
            // The comparison and replacement are separate filesystem operations.
            if let Some(expected) = revision
                && DestinationRevision::read(destination)?.as_ref() != Some(expected)
            {
                return Err(PdfError::DestinationChanged);
            }
            temporary.persist(destination)
        }
    }
    .map_err(|error| error.error)?;
    Ok(())
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), PdfError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(PdfError::Cancelled);
    }
    Ok(())
}

struct CancellableWriter<'a, W> {
    writer: W,
    cancel: &'a AtomicBool,
}

impl<W: Write> Write for CancellableWriter<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(io::Error::other("PDF export cancelled"));
        }
        // Bound a single write so large image streams remain interruptible.
        self.writer.write(&bytes[..bytes.len().min(64 * 1024)])
    }

    fn flush(&mut self) -> io::Result<()> {
        self.writer.flush()
    }
}

fn validate_output(path: &Path, page_count: usize) -> Result<(), PdfError> {
    let document = Document::load(path)?;
    let pages = document.get_pages();
    if pages.len() != page_count
        || pages
            .values()
            .any(|id| document.get_page_contents(*id).is_empty())
    {
        return Err(PdfError::InvalidOutput);
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct PdfGlyph {
    code: u16,
    glyph: GlyphId,
    width: u16,
}

struct PdfFont<'a> {
    face: Face<'a>,
    glyphs: BTreeMap<char, PdfGlyph>,
}

impl<'a> PdfFont<'a> {
    fn load(bytes: &'a [u8], pages: &[InvoiceImagePage]) -> Result<Self, PdfError> {
        let face = Face::parse(bytes, 0).map_err(|_| PdfError::InvalidFont)?;
        if face.tables().glyf.is_none()
            || face.is_variable()
            || ttf_parser::fonts_in_collection(bytes).is_some()
            || face.ascender() <= face.descender()
            || face
                .permissions()
                .is_some_and(|permission| matches!(permission, ttf_parser::Permissions::Restricted))
        {
            return Err(PdfError::InvalidFont);
        }

        let text_boxes = pages.iter().fold(0usize, |count, page| {
            count.saturating_add(page.search_text.len())
        });
        if text_boxes > MAX_TEXT_BOXES {
            return Err(PdfError::Limit("搜尋文字框數量超出單份 PDF 的處理上限"));
        }
        let mut characters: BTreeSet<char> = "0123456789 /".chars().collect();
        let mut text_bytes = 0usize;
        let mut add_text = |text: &str| -> Result<(), PdfError> {
            text_bytes = text_bytes.saturating_add(text.len());
            if text_bytes > MAX_TEXT_BYTES {
                return Err(PdfError::Limit("發票欄位文字超出單份 PDF 的處理上限"));
            }
            characters.extend(text.chars().map(text_character));
            Ok(())
        };
        for label in COLUMN_HEADERS
            .into_iter()
            .chain([SUMMARY_TITLE, PENDING, REVIEWED])
        {
            add_text(label)?;
        }
        for (index, page) in pages.iter().enumerate() {
            for summary_field in row_values(page) {
                add_text(summary_field)?;
            }
            for entry in &page.search_text {
                if !valid_box(entry.source_box) {
                    return Err(PdfError::InvalidSourceBox { page: index + 1 });
                }
                add_text(&entry.text)?;
            }
        }

        let mut glyphs = BTreeMap::new();
        for (index, character) in characters.into_iter().enumerate() {
            let code = u16::try_from(index + 1)
                .map_err(|_| PdfError::Limit("PDF 所需的字元種類超出上限"))?;
            let glyph = face
                .glyph_index(character)
                .ok_or(PdfError::MissingGlyph(character))?;
            let width = face.glyph_hor_advance(glyph).ok_or(PdfError::InvalidFont)?;
            glyphs.insert(character, PdfGlyph { code, glyph, width });
        }
        Ok(Self { face, glyphs })
    }

    fn embed(&self, document: &mut Document, font_bytes: &[u8]) -> Result<ObjectId, PdfError> {
        let name = self
            .face
            .names()
            .into_iter()
            .find_map(|name| {
                (name.name_id == ttf_parser::name_id::POST_SCRIPT_NAME)
                    .then(|| name.to_string())
                    .flatten()
            })
            .filter(|name| name.is_ascii())
            .ok_or(PdfError::InvalidFont)?;
        let mut font_program = Stream::new(
            dictionary! { "Length1" => font_bytes.len() as i64 },
            font_bytes.to_vec(),
        );
        font_program.compress()?;
        let program = document.add_object(font_program);
        let bounds = self.face.global_bounding_box();
        let descriptor = document.add_object(dictionary! {
            "Type" => "FontDescriptor",
            "FontName" => name.as_str(),
            "Flags" => 4,
            "FontBBox" => vec![
                self.units(bounds.x_min).into(),
                self.units(bounds.y_min).into(),
                self.units(bounds.x_max).into(),
                self.units(bounds.y_max).into(),
            ],
            "Ascent" => self.units(self.face.ascender()),
            "Descent" => self.units(self.face.descender()),
            "CapHeight" => self.units(self.face.capital_height().unwrap_or_else(|| self.face.ascender())),
            "ItalicAngle" => self.face.italic_angle(),
            "StemV" => 80,
            "FontFile2" => program,
        });

        let mut glyph_map = vec![0, 0]; // CID 0 is reserved for .notdef.
        let mut widths = Vec::with_capacity(self.glyphs.len());
        for glyph in self.glyphs.values() {
            glyph_map.extend(glyph.glyph.0.to_be_bytes());
            widths.push(Object::Real(
                glyph.width as f32 * 1_000.0 / f32::from(self.face.units_per_em()),
            ));
        }
        let mut mapping = Stream::new(dictionary! {}, glyph_map);
        mapping.compress()?;
        let cid_to_glyph = document.add_object(mapping);
        let cid_font = document.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "CIDFontType2",
            "BaseFont" => name.as_str(),
            "CIDSystemInfo" => dictionary! {
                "Registry" => Object::string_literal("Adobe"),
                "Ordering" => Object::string_literal("Identity"),
                "Supplement" => 0,
            },
            "FontDescriptor" => descriptor,
            "DW" => 1000,
            "W" => vec![Object::Integer(1), Object::Array(widths)],
            "CIDToGIDMap" => cid_to_glyph,
        });
        let unicode_map = document.add_object(Stream::new(dictionary! {}, self.unicode_map()));
        Ok(document.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type0",
            "BaseFont" => name.as_str(),
            "Encoding" => "Identity-H",
            "DescendantFonts" => vec![Object::Reference(cid_font)],
            "ToUnicode" => unicode_map,
        }))
    }

    fn units(&self, value: i16) -> f32 {
        f32::from(value) * 1_000.0 / f32::from(self.face.units_per_em())
    }

    fn unicode_map(&self) -> Vec<u8> {
        use std::fmt::Write as _;
        let mut cmap = String::from(
            "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
             /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
             /CMapName /InvoiceCapture-UCS def\n/CMapType 2 def\n\
             1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
        );
        let glyphs: Vec<_> = self.glyphs.iter().collect();
        for block in glyphs.chunks(100) {
            writeln!(cmap, "{} beginbfchar", block.len()).expect("writing to String cannot fail");
            for &(character, glyph) in block {
                write!(cmap, "<{:04X}> <", glyph.code).expect("writing to String cannot fail");
                for unit in character.encode_utf16(&mut [0; 2]) {
                    write!(cmap, "{unit:04X}").expect("writing to String cannot fail");
                }
                cmap.push_str(">\n");
            }
            cmap.push_str("endbfchar\n");
        }
        cmap.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
        cmap.into_bytes()
    }

    fn glyph_width(&self, character: char, size: f32) -> f32 {
        f32::from(self.glyphs[&text_character(character)].width) * size
            / f32::from(self.face.units_per_em())
    }

    fn text_width(&self, text: &str, size: f32) -> f32 {
        text.chars()
            .map(|character| self.glyph_width(character, size))
            .sum()
    }

    fn text_bytes(&self, text: &str) -> Vec<u8> {
        text.chars()
            .flat_map(|character| self.glyphs[&text_character(character)].code.to_be_bytes())
            .collect()
    }
}

fn text_character(character: char) -> char {
    if character.is_control() {
        ' '
    } else {
        character
    }
}

fn row_values(page: &InvoiceImagePage) -> [&str; 5] {
    [
        page.invoice_number
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or(PENDING),
        page.issued_date
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or(PENDING),
        page.item
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or(PENDING),
        page.total
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or(PENDING),
        if page.reviewed { REVIEWED } else { PENDING },
    ]
}

struct SummaryRow {
    columns: [Vec<String>; 5],
    image_index: usize,
    first_line: bool,
    height: f32,
}

fn wrap_column(font: &PdfFont<'_>, text: &str, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut used = 0.0;
    for character in text.chars() {
        let character_width = font.glyph_width(character, SUMMARY_FONT_SIZE);
        if character == '\n' || (used + character_width > width && !line.is_empty()) {
            lines.push(std::mem::take(&mut line));
            used = 0.0;
        }
        if character != '\n' {
            line.push(text_character(character));
            used += character_width;
        }
    }
    if !line.is_empty() || lines.is_empty() {
        lines.push(line);
    }
    lines
}

fn layout_summary(
    font: &PdfFont<'_>,
    invoices: &[InvoiceImagePage],
) -> Result<Vec<Vec<SummaryRow>>, PdfError> {
    let mut pages = vec![Vec::new()];
    let start_y = A4_HEIGHT - MARGIN - 70.0;
    let usable_height = start_y - MARGIN - 18.0;
    let mut remaining = usable_height;
    for (image_index, invoice) in invoices.iter().enumerate() {
        let mut columns: [_; 5] = std::array::from_fn(|index| {
            wrap_column(
                font,
                row_values(invoice)[index],
                COLUMN_WIDTHS[index] - 2.0 * SUMMARY_CELL_PADDING,
            )
            .into_iter()
        });
        let mut first_line = true;
        loop {
            let pending_lines = columns
                .iter()
                .map(ExactSizeIterator::len)
                .max()
                .unwrap_or(0);
            if pending_lines == 0 {
                break;
            }
            let max_lines =
                ((remaining - 2.0 * SUMMARY_CELL_PADDING) / SUMMARY_LINE_HEIGHT).max(0.0) as usize;
            if max_lines == 0 {
                if pages.len() >= MAX_SUMMARY_PAGES {
                    return Err(PdfError::Limit("發票欄位一覽超出單份 PDF 的頁數上限"));
                }
                pages.push(Vec::new());
                remaining = usable_height;
                continue;
            }
            let lines = pending_lines.min(max_lines);
            let height = lines as f32 * SUMMARY_LINE_HEIGHT + 2.0 * SUMMARY_CELL_PADDING;
            let columns =
                std::array::from_fn(|index| columns[index].by_ref().take(lines).collect());
            pages
                .last_mut()
                .expect("summary always starts with a page")
                .push(SummaryRow {
                    columns,
                    image_index,
                    height,
                    first_line,
                });
            remaining -= height;
            first_line = false;
        }
    }
    Ok(pages)
}

fn summary_operations(
    font: &PdfFont<'_>,
    rows: &[SummaryRow],
    index: usize,
    summary_pages: usize,
) -> Vec<Operation> {
    let mut operations = vec![Operation::new("g", vec![0.10.into()])];
    push_text(
        &mut operations,
        font,
        SUMMARY_TITLE,
        22.0,
        [MARGIN, A4_HEIGHT - MARGIN - 22.0],
        1.0,
        false,
    );
    let top = A4_HEIGHT - MARGIN - 44.0;
    let width: f32 = COLUMN_WIDTHS.iter().sum();
    operations.push(Operation::new("g", vec![0.91.into()]));
    operations.push(Operation::new(
        "re",
        vec![
            MARGIN.into(),
            (top - 26.0).into(),
            width.into(),
            26.0.into(),
        ],
    ));
    operations.push(Operation::new("f", vec![]));
    operations.push(Operation::new("g", vec![0.10.into()]));
    let mut x = MARGIN;
    for (title, column_width) in COLUMN_HEADERS.into_iter().zip(COLUMN_WIDTHS) {
        push_text(
            &mut operations,
            font,
            title,
            SUMMARY_FONT_SIZE,
            [x + SUMMARY_CELL_PADDING, top - 16.0],
            1.0,
            false,
        );
        x += column_width;
    }
    let mut y = top - 26.0;
    operations.push(Operation::new("G", vec![0.84.into()]));
    operations.push(Operation::new("w", vec![0.5.into()]));
    for row in rows {
        let mut x = MARGIN;
        for (column, column_width) in row.columns.iter().zip(COLUMN_WIDTHS) {
            for (line_index, line) in column.iter().enumerate() {
                push_text(
                    &mut operations,
                    font,
                    line,
                    SUMMARY_FONT_SIZE,
                    [
                        x + SUMMARY_CELL_PADDING,
                        y - 15.0 - line_index as f32 * SUMMARY_LINE_HEIGHT,
                    ],
                    1.0,
                    false,
                );
            }
            x += column_width;
        }
        if row.first_line {
            push_text(
                &mut operations,
                font,
                &(summary_pages + row.image_index + 1).to_string(),
                SUMMARY_FONT_SIZE,
                [x + SUMMARY_CELL_PADDING, y - 15.0],
                1.0,
                false,
            );
        }
        y -= row.height;
        operations.push(Operation::new("m", vec![MARGIN.into(), y.into()]));
        operations.push(Operation::new("l", vec![(MARGIN + width).into(), y.into()]));
        operations.push(Operation::new("S", vec![]));
    }
    push_text(
        &mut operations,
        font,
        &format!("{} / {}", index + 1, summary_pages),
        10.0,
        [MARGIN, MARGIN],
        1.0,
        false,
    );
    operations
}

fn valid_box(source_box: [f32; 4]) -> bool {
    let [left, top, right, bottom] = source_box;
    source_box
        .into_iter()
        .all(|value| (0.0..=1.0).contains(&value))
        && right - left >= f32::EPSILON
        && bottom - top >= f32::EPSILON
}

fn make_image_stream(path: &Path) -> Result<((u32, u32), Stream), PdfError> {
    let image_error = |source| PdfError::Image { source };
    let mut image_reader = ImageReader::open(path).map_err(|error| image_error(error.into()))?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8_192);
    limits.max_image_height = Some(8_192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    image_reader.limits(limits);
    let rgb = image_reader.decode().map_err(image_error)?.into_rgb8();
    let dimensions = rgb.dimensions();
    let mut image = Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => dimensions.0,
            "Height" => dimensions.1,
            "ColorSpace" => "DeviceRGB",
            "BitsPerComponent" => 8,
        },
        rgb.into_raw(),
    );
    image.compress()?;
    Ok((dimensions, image))
}

fn image_operations(
    font: &PdfFont<'_>,
    page: &InvoiceImagePage,
    dimensions: (u32, u32),
    paper: [f32; 2],
) -> Vec<Operation> {
    let [paper_width, paper_height] = paper;
    let (width, height) = (dimensions.0 as f32, dimensions.1 as f32);
    let scale = ((paper_width - 2.0 * MARGIN) / width).min((paper_height - 2.0 * MARGIN) / height);
    let (width, height) = (width * scale, height * scale);
    let (x, y) = ((paper_width - width) * 0.5, (paper_height - height) * 0.5);
    let mut operations = vec![
        Operation::new("q", vec![]),
        Operation::new(
            "cm",
            vec![
                width.into(),
                0.into(),
                0.into(),
                height.into(),
                x.into(),
                y.into(),
            ],
        ),
        Operation::new("Do", vec![Object::Name(b"Image".to_vec())]),
        Operation::new("Q", vec![]),
    ];
    let em = f32::from(font.face.units_per_em());
    let ascender = f32::from(font.face.ascender()) / em;
    let descender = f32::from(font.face.descender()) / em;
    for entry in &page.search_text {
        if entry.text.trim().is_empty() {
            continue;
        }
        let [left, top, right, bottom] = entry.source_box;
        let box_width = (right - left) * width;
        let box_height = (bottom - top) * height;
        let font_size = box_height / (ascender - descender);
        let text_width = font.text_width(&entry.text, font_size);
        if text_width > 0.0 {
            let baseline = y + (1.0 - bottom) * height - descender * font_size;
            push_text(
                &mut operations,
                font,
                &entry.text,
                font_size,
                [x + left * width, baseline],
                box_width / text_width,
                true,
            );
        }
    }
    operations
}

fn push_text(
    operations: &mut Vec<Operation>,
    font: &PdfFont<'_>,
    text: &str,
    size: f32,
    [x, y]: [f32; 2],
    horizontal_scale: f32,
    invisible: bool,
) {
    if text.is_empty() {
        return;
    }
    operations.extend([
        Operation::new("BT", vec![]),
        Operation::new("Tf", vec![Object::Name(b"F1".to_vec()), size.into()]),
        Operation::new("Tr", vec![if invisible { 3.into() } else { 0.into() }]),
        Operation::new(
            "Tm",
            vec![
                horizontal_scale.into(),
                0.into(),
                0.into(),
                1.into(),
                x.into(),
                y.into(),
            ],
        ),
        Operation::new(
            "Tj",
            vec![Object::String(
                font.text_bytes(text),
                StringFormat::Hexadecimal,
            )],
        ),
        Operation::new("ET", vec![]),
    ]);
}

fn add_page(
    document: &mut Document,
    page_tree: ObjectId,
    font_id: ObjectId,
    dimensions: [f32; 2],
    image_id: Option<ObjectId>,
    operations: Vec<Operation>,
) -> Result<ObjectId, PdfError> {
    let mut stream = Stream::new(dictionary! {}, Content { operations }.encode()?);
    stream.compress()?;
    let content_id = document.add_object(stream);
    let mut resources = dictionary! { "Font" => dictionary! { "F1" => font_id } };
    if let Some(image_id) = image_id {
        resources.set("XObject", dictionary! { "Image" => image_id });
    }
    Ok(document.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => page_tree,
        "MediaBox" => vec![Object::Integer(0), Object::Integer(0), dimensions[0].into(), dimensions[1].into()],
        "Resources" => resources,
        "Contents" => content_id,
    }))
}

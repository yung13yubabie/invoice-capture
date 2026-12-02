use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt::Write as _;
use std::fmt::{self, Display};
use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use image::ImageReader;
use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat, dictionary};
use ttf_parser::{Face, GlyphId};

use crate::model::FieldKey;

const A4_WIDTH: f32 = 595.28;
const A4_HEIGHT: f32 = 841.89;
const MARGIN: f32 = 34.0;
const MAX_IMAGE_BYTES: usize = 96 * 1024 * 1024;
const MAX_FONT_BYTES: u64 = 24 * 1024 * 1024;
const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;
const MAX_TEXT_BOXES: usize = 20_000;
pub(crate) const MAX_IMAGE_PAGES: usize = 2_000;
const TITLE: &str = "發票截圖";
const SUBJECT: &str = "發票截圖與已核對欄位";
const CREATOR: &str = "InvoiceCapture";
const XMP_NAMESPACE: &str = "urn:invoice-capture:pdf:metadata:1";

#[derive(Clone, Debug)]
pub struct InvoiceImagePage {
    pub image_path: PathBuf,
    /// Milliseconds into the source video, with no source file identifiers.
    pub source_timestamp_ms: u64,
    pub reviewed: bool,
    /// Only include fields confirmed against the current selected image.
    pub fields: Vec<ReviewedField>,
}

#[derive(Clone, Debug)]
pub struct ReviewedField {
    pub key: FieldKey,
    pub value: ReviewedFieldValue,
}

#[derive(Clone, Debug)]
pub enum ReviewedFieldValue {
    Confirmed {
        text: String,
        /// Normalized [left, top, right, bottom] in the image being exported.
        /// A value without a box is written to page metadata only.
        source_box: Option<[f32; 4]>,
    },
    ConfirmedBlank,
}

impl InvoiceImagePage {
    fn positioned_text(&self) -> impl Iterator<Item = (&str, [f32; 4])> {
        self.fields.iter().filter_map(|field| match &field.value {
            ReviewedFieldValue::Confirmed {
                text,
                source_box: Some(source_box),
            } => Some((text.as_str(), *source_box)),
            _ => None,
        })
    }
}

#[derive(Debug)]
pub enum PdfError {
    Cancelled,
    NoPages,
    InvalidDestination,
    DestinationChanged,
    InvalidFont,
    MissingGlyph(char),
    InvalidField { page: usize },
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
            Self::InvalidField { page } => write!(f, "第 {page} 張發票有無法匯出的欄位"),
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

    let characters = search_characters(pages, cancel)?;
    let temporary = tempfile::Builder::new()
        .prefix(".invoice-capture-")
        .suffix(".pdf.part")
        .tempfile_in(parent)?;
    let mut font_bytes = Vec::new();
    let font = if characters.is_empty() {
        None
    } else {
        File::open(font_path)?
            .take(MAX_FONT_BYTES + 1)
            .read_to_end(&mut font_bytes)?;
        if font_bytes.len() as u64 > MAX_FONT_BYTES {
            return Err(PdfError::InvalidFont);
        }
        Some(PdfFont::load(&font_bytes, characters)?)
    };

    let mut document = Document::with_version("1.7");
    let font_id = font
        .as_ref()
        .map(|font| font.embed(&mut document, &font_bytes))
        .transpose()?;
    let page_tree = document.new_object_id();
    let page_count = pages.len();
    let mut page_ids = Vec::with_capacity(page_count);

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
        let metadata_id = document.add_object(xmp_stream(&page_metadata(page)));
        let operations = image_operations(font.as_ref(), page, dimensions, paper);
        let page_font = if page.positioned_text().next().is_some() {
            font_id
        } else {
            None
        };
        let page_id = add_page(
            &mut document,
            page_tree,
            page_font,
            paper,
            image_id,
            metadata_id,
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
    let metadata_id = document.add_object(xmp_stream(&format!(
        "<ic:profile>invoice-image-pages</ic:profile><ic:pageCount>{page_count}</ic:pageCount><xmp:CreatorTool>{CREATOR}</xmp:CreatorTool><pdf:Producer>{CREATOR}</pdf:Producer>"
    )));
    let catalog = document.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => page_tree,
        "Lang" => Object::string_literal("zh-TW"),
        "Metadata" => metadata_id,
    });
    let info = document.add_object(dictionary! {
        "Title" => metadata_text(TITLE),
        "Subject" => metadata_text(SUBJECT),
        "Creator" => Object::string_literal(CREATOR),
        "Producer" => Object::string_literal(CREATOR),
    });
    document.trailer.set("Root", catalog);
    document.trailer.set("Info", info);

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

fn metadata_text(text: &str) -> Object {
    let utf16 = [0xfeff]
        .into_iter()
        .chain(text.encode_utf16())
        .flat_map(u16::to_be_bytes)
        .collect();
    Object::String(utf16, StringFormat::Hexadecimal)
}

fn xmp_stream(properties: &str) -> Stream {
    let packet = format!(
        concat!(
            "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n",
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n",
            "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n",
            "<rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" ",
            "xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\" ",
            "xmlns:ic=\"{namespace}\">\n",
            "<dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">{title}</rdf:li></rdf:Alt></dc:title>\n",
            "<dc:description><rdf:Alt><rdf:li xml:lang=\"x-default\">{subject}</rdf:li></rdf:Alt></dc:description>\n",
            "<ic:schemaVersion>1</ic:schemaVersion>\n{properties}\n",
            "</rdf:Description>\n</rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>",
        ),
        namespace = XMP_NAMESPACE,
        title = TITLE,
        subject = SUBJECT,
        properties = properties,
    );
    Stream::new(
        dictionary! { "Type" => "Metadata", "Subtype" => "XML" },
        packet.into_bytes(),
    )
}

fn page_metadata(page: &InvoiceImagePage) -> String {
    let timestamp = page.source_timestamp_ms;
    let review = if page.reviewed { "reviewed" } else { "pending" };
    let mut xml = format!(
        "<ic:sourceTimestampMs>{timestamp}</ic:sourceTimestampMs><ic:reviewStatus>{review}</ic:reviewStatus><ic:fields><rdf:Bag>"
    );
    for field in &page.fields {
        let key = metadata_field_key(field.key);
        write!(
            xml,
            "<rdf:li rdf:parseType=\"Resource\"><ic:key>{key}</ic:key>"
        )
        .expect("writing to String cannot fail");
        match &field.value {
            ReviewedFieldValue::Confirmed { text, source_box } => {
                xml.push_str("<ic:status>confirmed</ic:status><ic:value>");
                push_xml_text(&mut xml, text);
                xml.push_str("</ic:value>");
                if let Some(source_box) = source_box {
                    xml.push_str("<ic:sourceBox><rdf:Seq>");
                    for coordinate in source_box {
                        write!(xml, "<rdf:li>{coordinate}</rdf:li>")
                            .expect("writing to String cannot fail");
                    }
                    xml.push_str("</rdf:Seq></ic:sourceBox>");
                }
            }
            ReviewedFieldValue::ConfirmedBlank => {
                xml.push_str("<ic:status>confirmed_blank</ic:status>");
            }
        }
        xml.push_str("</rdf:li>");
    }
    xml.push_str("</rdf:Bag></ic:fields>");
    xml
}

fn metadata_field_key(key: FieldKey) -> &'static str {
    match key {
        FieldKey::InvoiceNumber => "invoice_number",
        FieldKey::Period => "period",
        FieldKey::IssuedDate => "issued_date",
        FieldKey::ItemText => "item_text",
        FieldKey::AccountingNote => "accounting_note",
        FieldKey::SalesAmount => "sales_amount",
        FieldKey::TaxAmount => "tax_amount",
        FieldKey::TotalAmount => "total_amount",
        FieldKey::BuyerName => "buyer_name",
        FieldKey::BuyerTaxId => "buyer_tax_id",
        FieldKey::SellerName => "seller_name",
        FieldKey::SellerTaxId => "seller_tax_id",
        FieldKey::TaxType => "tax_type",
    }
}

fn push_xml_text(output: &mut String, text: &str) {
    for character in text.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&apos;"),
            '\r' => output.push_str("&#13;"),
            _ => output.push(character),
        }
    }
}

fn valid_xml_character(character: char) -> bool {
    matches!(character, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
}

fn search_characters(
    pages: &[InvoiceImagePage],
    cancel: &AtomicBool,
) -> Result<BTreeSet<char>, PdfError> {
    let mut characters = BTreeSet::new();
    let mut text_bytes = 0usize;
    let mut text_boxes = 0;
    for (index, page) in pages.iter().enumerate() {
        check_cancel(cancel)?;
        let mut keys = BTreeSet::new();
        let page_number = index + 1;
        for field in &page.fields {
            if !keys.insert(field.key) {
                return Err(PdfError::InvalidField { page: page_number });
            }
            let ReviewedFieldValue::Confirmed { text, source_box } = &field.value else {
                continue;
            };
            text_bytes = text_bytes.saturating_add(text.len());
            if text_bytes > MAX_TEXT_BYTES {
                return Err(PdfError::Limit("發票欄位文字超出單份 PDF 的處理上限"));
            }
            if text.trim().is_empty() || !text.chars().all(valid_xml_character) {
                return Err(PdfError::InvalidField { page: page_number });
            }
            if let Some(source_box) = source_box {
                if !valid_box(*source_box) {
                    return Err(PdfError::InvalidSourceBox { page: page_number });
                }
                text_boxes += 1;
                if text_boxes > MAX_TEXT_BOXES {
                    return Err(PdfError::Limit("搜尋文字框數量超出單份 PDF 的處理上限"));
                }
                characters.extend(text.chars().map(text_character));
            }
        }
    }
    Ok(characters)
}

fn has_xmp(document: &Document, owner: &Dictionary) -> bool {
    owner
        .get(b"Metadata")
        .and_then(Object::as_reference)
        .and_then(|id| document.get_object(id))
        .and_then(Object::as_stream)
        .is_ok_and(|stream| {
            stream.dict.get(b"Type").and_then(Object::as_name).ok() == Some(b"Metadata")
                && stream.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"XML")
        })
}

fn validate_output(path: &Path, page_count: usize) -> Result<(), PdfError> {
    let document = Document::load(path)?;
    let pages = document.get_pages();
    if pages.len() != page_count
        || !has_xmp(&document, document.catalog()?)
        || pages.values().any(|id| {
            document.get_page_contents(*id).is_empty()
                || !document
                    .get_dictionary(*id)
                    .is_ok_and(|page| has_xmp(&document, page))
        })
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
    fn load(bytes: &'a [u8], characters: BTreeSet<char>) -> Result<Self, PdfError> {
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
    font: Option<&PdfFont<'_>>,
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
    let Some(font) = font else {
        return operations;
    };
    let em = f32::from(font.face.units_per_em());
    let ascender = f32::from(font.face.ascender()) / em;
    let descender = f32::from(font.face.descender()) / em;
    for (text, [left, top, right, bottom]) in page.positioned_text() {
        let box_width = (right - left) * width;
        let box_height = (bottom - top) * height;
        let font_size = box_height / (ascender - descender);
        let text_width = font.text_width(text, font_size);
        if text_width > 0.0 {
            let baseline = y + (1.0 - bottom) * height - descender * font_size;
            push_text(
                &mut operations,
                font,
                text,
                font_size,
                [x + left * width, baseline],
                box_width / text_width,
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
) {
    operations.extend([
        Operation::new("BT", vec![]),
        Operation::new("Tf", vec![Object::Name(b"F1".to_vec()), size.into()]),
        Operation::new("Tr", vec![3.into()]),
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
    font_id: Option<ObjectId>,
    dimensions: [f32; 2],
    image_id: ObjectId,
    metadata_id: ObjectId,
    operations: Vec<Operation>,
) -> Result<ObjectId, PdfError> {
    let mut stream = Stream::new(dictionary! {}, Content { operations }.encode()?);
    stream.compress()?;
    let content_id = document.add_object(stream);
    let mut resources = dictionary! { "XObject" => dictionary! { "Image" => image_id } };
    if let Some(font_id) = font_id {
        resources.set("Font", dictionary! { "F1" => font_id });
    }
    Ok(document.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => page_tree,
        "MediaBox" => vec![Object::Integer(0), Object::Integer(0), dimensions[0].into(), dimensions[1].into()],
        "Resources" => resources,
        "Contents" => content_id,
        "Metadata" => metadata_id,
    }))
}

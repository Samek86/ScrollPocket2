//! The rich body of a sticky note: the small document model and the
//! `XamlPackage` the first generation keeps in `body.xamlpackage`.
//!
//! The model is deliberately plain data, so it can be tested away from
//! Windows. `parse_xaml_package` reads the OPC zip WPF writes through
//! `TextRange.Save(..., DataFormats.XamlPackage)`; `write_xaml_package`
//! writes one WPF can load again.

use std::io::{self, Cursor, Read, Write};

use zip::ZipArchive;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
}

impl Run {
    pub fn new(text: impl Into<String>) -> Run {
        Run {
            text: text.into(),
            ..Run::default()
        }
    }

    fn same_format(&self, other: &Run) -> bool {
        self.bold == other.bold
            && self.italic == other.italic
            && self.underline == other.underline
            && self.strikethrough == other.strikethrough
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ListKind {
    #[default]
    None,
    Bullets,
    Numbering,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Paragraph {
    pub runs: Vec<Run>,
    pub align: Align,
    pub list: ListKind,
}

impl Paragraph {
    fn text(&self) -> String {
        self.runs.iter().map(|run| run.text.as_str()).collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    pub paragraphs: Vec<Paragraph>,
}

impl Default for Document {
    fn default() -> Document {
        Document {
            paragraphs: vec![Paragraph::default()],
        }
    }
}

impl Document {
    /// One paragraph per line. A trailing line break leaves a last empty
    /// paragraph, so `plain_text` gives the same text back.
    pub fn from_plain_text(text: &str) -> Document {
        let mut paragraphs = Vec::new();
        for line in split_lines(text) {
            paragraphs.push(Paragraph {
                runs: if line.is_empty() {
                    Vec::new()
                } else {
                    vec![Run::new(line)]
                },
                align: Align::Left,
                list: ListKind::None,
            });
        }
        if paragraphs.is_empty() {
            paragraphs.push(Paragraph::default());
        }
        Document { paragraphs }
    }

    /// Paragraphs joined with `\n`; list markers are not text.
    pub fn plain_text(&self) -> String {
        self.paragraphs
            .iter()
            .map(Paragraph::text)
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn normalized(&self) -> Document {
        let mut document = self.clone();
        document.normalize();
        document
    }

    /// Joins neighbours with the same formatting and drops empty runs.
    /// A document always keeps at least one paragraph.
    pub fn normalize(&mut self) {
        for paragraph in &mut self.paragraphs {
            let mut runs: Vec<Run> = Vec::with_capacity(paragraph.runs.len());
            for run in paragraph.runs.drain(..) {
                if run.text.is_empty() {
                    continue;
                }
                match runs.last_mut() {
                    Some(last) if last.same_format(&run) => last.text.push_str(&run.text),
                    _ => runs.push(run),
                }
            }
            paragraph.runs = runs;
        }
        if self.paragraphs.is_empty() {
            self.paragraphs.push(Paragraph::default());
        }
    }
}

fn split_lines(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\n' => {
                lines.push(&text[start..i]);
                i += 1;
                start = i;
            }
            b'\r' => {
                lines.push(&text[start..i]);
                i += 1;
                if i < bytes.len() && bytes[i] == b'\n' {
                    i += 1;
                }
                start = i;
            }
            _ => i += 1,
        }
    }
    lines.push(&text[start..]);
    lines
}

// --- XamlPackage -----------------------------------------------------------

const CONTENT_TYPES: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Default Extension=\"xaml\" ContentType=\"application/vnd.ms-wpf.xaml+xml\"/></Types>";
const RELS: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Type=\"http://schemas.microsoft.com/wpf/2005/10/document\" Target=\"Xaml/Document.xaml\" Id=\"R1\"/></Relationships>";

pub fn write_xaml_package(document: &Document) -> Vec<u8> {
    let document = document.normalized();
    let xaml = document_xaml(&document);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    write_entry(
        &mut zip,
        "[Content_Types].xml",
        CONTENT_TYPES.as_bytes(),
        options,
    );
    write_entry(&mut zip, "_rels/.rels", RELS.as_bytes(), options);
    write_entry(&mut zip, "Xaml/Document.xaml", xaml.as_bytes(), options);
    zip.finish()
        .expect("finishing a XamlPackage in memory")
        .into_inner()
}

fn write_entry(
    zip: &mut zip::ZipWriter<Cursor<Vec<u8>>>,
    name: &str,
    bytes: &[u8],
    options: zip::write::SimpleFileOptions,
) {
    zip.start_file(name, options)
        .expect("starting a XamlPackage entry");
    zip.write_all(bytes).expect("writing a XamlPackage entry");
}

pub fn parse_xaml_package(bytes: &[u8]) -> Option<Document> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).ok()?;
    let mut names = Vec::with_capacity(archive.len());
    for i in 0..archive.len() {
        let entry = archive.by_index(i).ok()?;
        names.push(entry.name().replace('\\', "/"));
    }

    if let Some(target) = relationship_target(&mut archive, &names) {
        if let Some(document) = read_document(&mut archive, &target) {
            return Some(document);
        }
    }

    for name in &names {
        if !name.to_ascii_lowercase().ends_with(".xaml") {
            continue;
        }
        let Some(bytes) = read_entry(&mut archive, name) else {
            continue;
        };
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        if text.contains("FlowDocument") {
            return parse_flow_document(&text);
        }
    }
    None
}

fn relationship_target<R: Read + io::Seek>(
    archive: &mut ZipArchive<R>,
    names: &[String],
) -> Option<String> {
    let rels_name = names
        .iter()
        .find(|name| name.eq_ignore_ascii_case("_rels/.rels"))?;
    let bytes = read_entry(archive, rels_name)?;
    let text = String::from_utf8(bytes).ok()?;
    let root = XmlParser::new(&text).parse_document()?;
    for node in &root.children {
        let XmlNode::Element(element) = node else {
            continue;
        };
        if !element.name.eq_ignore_ascii_case("Relationship") {
            continue;
        }
        let is_document = attribute(element, "Type").is_some_and(|kind| {
            kind.ends_with("/document") || kind.contains("wpf/2005/10/document")
        });
        if !is_document {
            continue;
        }
        let Some(target) = attribute(element, "Target") else {
            continue;
        };
        let target = target.strip_prefix('/').unwrap_or(&target);
        if names.iter().any(|name| name == target) {
            return Some(target.to_string());
        }
    }
    None
}

fn read_document<R: Read + io::Seek>(archive: &mut ZipArchive<R>, name: &str) -> Option<Document> {
    let bytes = read_entry(archive, name)?;
    let text = String::from_utf8(bytes).ok()?;
    parse_flow_document(&text)
}

fn read_entry<R: Read + io::Seek>(archive: &mut ZipArchive<R>, name: &str) -> Option<Vec<u8>> {
    let mut entry = archive.by_name(name).ok()?;
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

fn document_xaml(document: &Document) -> String {
    let mut xaml = String::from(
        "<FlowDocument PagePadding=\"5,0,5,0\" AllowDrop=\"True\" xmlns=\"http://schemas.microsoft.com/winfx/2006/xaml/presentation\">",
    );
    let mut index = 0;
    while index < document.paragraphs.len() {
        let paragraph = &document.paragraphs[index];
        if paragraph.list == ListKind::None {
            push_paragraph(&mut xaml, paragraph);
            index += 1;
            continue;
        }
        let kind = paragraph.list;
        xaml.push_str("<List MarkerStyle=\"");
        xaml.push_str(match kind {
            ListKind::Bullets => "Disc",
            ListKind::Numbering => "Decimal",
            ListKind::None => "None",
        });
        xaml.push_str("\">");
        while index < document.paragraphs.len() && document.paragraphs[index].list == kind {
            xaml.push_str("<ListItem>");
            push_paragraph(&mut xaml, &document.paragraphs[index]);
            xaml.push_str("</ListItem>");
            index += 1;
        }
        xaml.push_str("</List>");
    }
    xaml.push_str("</FlowDocument>");
    xaml
}

fn push_paragraph(xaml: &mut String, paragraph: &Paragraph) {
    xaml.push_str("<Paragraph TextAlignment=\"");
    xaml.push_str(match paragraph.align {
        Align::Left => "Left",
        Align::Center => "Center",
        Align::Right => "Right",
    });
    xaml.push_str("\">");
    for run in &paragraph.runs {
        push_run(xaml, run);
    }
    xaml.push_str("</Paragraph>");
}

fn push_run(xaml: &mut String, run: &Run) {
    let preserve = run.text.chars().next().is_some_and(char::is_whitespace)
        || run
            .text
            .chars()
            .next_back()
            .is_some_and(char::is_whitespace);
    let attributes = run_attributes(run, preserve);
    let line_attributes = run_attributes(run, false);
    let mut parts = run.text.split('\n').peekable();
    while let Some(part) = parts.next() {
        if !part.is_empty() {
            xaml.push_str("<Run");
            xaml.push_str(&attributes);
            xaml.push('>');
            xaml.push_str(&escape_xml(part));
            xaml.push_str("</Run>");
        }
        if parts.peek().is_some() {
            xaml.push_str("<LineBreak");
            xaml.push_str(&line_attributes);
            xaml.push_str("/>");
        }
    }
}

fn run_attributes(run: &Run, preserve: bool) -> String {
    let mut attributes = String::new();
    if run.bold {
        attributes.push_str(" FontWeight=\"Bold\"");
    }
    if run.italic {
        attributes.push_str(" FontStyle=\"Italic\"");
    }
    match (run.underline, run.strikethrough) {
        (true, true) => attributes.push_str(" TextDecorations=\"Underline, Strikethrough\""),
        (true, false) => attributes.push_str(" TextDecorations=\"Underline\""),
        (false, true) => attributes.push_str(" TextDecorations=\"Strikethrough\""),
        (false, false) => {}
    }
    if preserve {
        attributes.push_str(" xml:space=\"preserve\"");
    }
    attributes
}

fn escape_xml(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            '\r' => escaped.push_str("&#xD;"),
            _ => escaped.push(c),
        }
    }
    escaped
}

// --- The FlowDocument inside it -------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Format {
    bold: bool,
    italic: bool,
    underline: bool,
    strikethrough: bool,
}

impl Format {
    fn for_element(mut self, element: &XmlElement) -> Format {
        if element.name.eq_ignore_ascii_case("Bold") {
            self.bold = true;
        } else if element.name.eq_ignore_ascii_case("Italic") {
            self.italic = true;
        } else if element.name.eq_ignore_ascii_case("Underline") {
            self.underline = true;
        } else if element.name.eq_ignore_ascii_case("Strikethrough") {
            self.strikethrough = true;
        }
        self.apply_attributes(&element.attributes);
        self
    }

    fn apply_attributes(&mut self, attributes: &[(String, String)]) {
        for (name, value) in attributes {
            if name.eq_ignore_ascii_case("FontWeight") {
                if let Some(bold) = font_weight_is_bold(value) {
                    self.bold = bold;
                }
            } else if name.eq_ignore_ascii_case("FontStyle") {
                match value.trim().to_ascii_lowercase().as_str() {
                    "italic" | "oblique" => self.italic = true,
                    "normal" => self.italic = false,
                    _ => {}
                }
            } else if name.eq_ignore_ascii_case("TextDecorations") {
                let (underline, strikethrough) = decorations(value);
                self.underline = underline;
                self.strikethrough = strikethrough;
            }
        }
    }
}

fn font_weight_is_bold(value: &str) -> Option<bool> {
    let value = value.trim().to_ascii_lowercase();
    if let Ok(weight) = value.parse::<i32>() {
        return Some(weight >= 600);
    }
    match value.as_str() {
        "bold" | "demibold" | "semibold" | "extrabold" | "ultrabold" | "black" | "heavy"
        | "extrablack" | "ultrablack" => Some(true),
        "thin" | "extralight" | "ultralight" | "light" | "normal" | "regular" | "medium" => {
            Some(false)
        }
        _ => None,
    }
}

fn decorations(value: &str) -> (bool, bool) {
    let value = value.trim().to_ascii_lowercase();
    if value == "none" {
        return (false, false);
    }
    (value.contains("underline"), value.contains("strikethrough"))
}

fn list_kind(element: &XmlElement) -> ListKind {
    let Some(marker) = attribute(element, "MarkerStyle") else {
        // WPF's List uses disc markers unless told otherwise.
        return ListKind::Bullets;
    };
    let marker = marker.trim().to_ascii_lowercase();
    match marker.as_str() {
        "none" => ListKind::None,
        "disc" | "circle" | "square" | "box" => ListKind::Bullets,
        "decimal" | "lowerroman" | "upperroman" | "lowerlatin" | "upperlatin" => {
            ListKind::Numbering
        }
        _ if marker.contains("roman") || marker.contains("latin") || marker.contains("decimal") => {
            ListKind::Numbering
        }
        _ => ListKind::Bullets,
    }
}

fn parse_flow_document(xaml: &str) -> Option<Document> {
    let root = XmlParser::new(xaml).parse_document()?;
    let flow = find_element(&root, "FlowDocument")?;
    let mut paragraphs = Vec::new();
    parse_blocks(flow, Format::default(), ListKind::None, &mut paragraphs);
    let mut document = Document { paragraphs };
    document.normalize();
    Some(document)
}

fn find_element<'a>(element: &'a XmlElement, name: &str) -> Option<&'a XmlElement> {
    if element.name.eq_ignore_ascii_case(name) {
        return Some(element);
    }
    for child in &element.children {
        if let XmlNode::Element(child) = child {
            if let Some(found) = find_element(child, name) {
                return Some(found);
            }
        }
    }
    None
}

fn parse_blocks(
    parent: &XmlElement,
    format: Format,
    list: ListKind,
    paragraphs: &mut Vec<Paragraph>,
) {
    let mut inline: Vec<&XmlNode> = Vec::new();
    for child in &parent.children {
        match child {
            XmlNode::Text(text) => {
                // Indentation between blocks is not part of the note.
                if !text.trim().is_empty() {
                    inline.push(child);
                }
            }
            XmlNode::Element(element) => {
                let name = element.name.as_str();
                if name.eq_ignore_ascii_case("Paragraph") {
                    flush_inline(&mut inline, format, list, paragraphs);
                    paragraphs.push(parse_paragraph(element, format, list));
                } else if name.eq_ignore_ascii_case("List") {
                    flush_inline(&mut inline, format, list, paragraphs);
                    let list_format = format.for_element(element);
                    parse_blocks(element, list_format, list_kind(element), paragraphs);
                } else if name.eq_ignore_ascii_case("Section")
                    || name.eq_ignore_ascii_case("ListItem")
                {
                    flush_inline(&mut inline, format, list, paragraphs);
                    let child_format = format.for_element(element);
                    parse_blocks(element, child_format, list, paragraphs);
                } else if is_inline(name) {
                    inline.push(child);
                } else {
                    // Unknown elements are opened so their text survives.
                    flush_inline(&mut inline, format, list, paragraphs);
                    let child_format = format.for_element(element);
                    parse_blocks(element, child_format, list, paragraphs);
                }
            }
        }
    }
    flush_inline(&mut inline, format, list, paragraphs);
}

fn is_inline(name: &str) -> bool {
    [
        "Run",
        "Span",
        "Bold",
        "Italic",
        "Underline",
        "Strikethrough",
        "Hyperlink",
        "LineBreak",
    ]
    .iter()
    .any(|known| name.eq_ignore_ascii_case(known))
}

fn parse_paragraph(element: &XmlElement, format: Format, list: ListKind) -> Paragraph {
    let format = format.for_element(element);
    let mut align = Align::Left;
    if let Some(value) = attribute(element, "TextAlignment") {
        align = match value.trim().to_ascii_lowercase().as_str() {
            "center" => Align::Center,
            "right" => Align::Right,
            _ => Align::Left,
        };
    }
    let mut runs = Vec::new();
    parse_inlines(&element.children, format, &mut runs);
    Paragraph {
        runs: normalize_runs(runs),
        align,
        list,
    }
}

fn push_text(runs: &mut Vec<Run>, text: &str, format: Format) {
    if text.is_empty() {
        return;
    }
    let run = Run {
        text: text.to_string(),
        bold: format.bold,
        italic: format.italic,
        underline: format.underline,
        strikethrough: format.strikethrough,
    };
    match runs.last_mut() {
        Some(last) if last.same_format(&run) => last.text.push_str(&run.text),
        _ => runs.push(run),
    }
}

fn parse_inlines(children: &[XmlNode], format: Format, runs: &mut Vec<Run>) {
    for child in children {
        parse_inline_node(child, format, runs);
    }
}

fn parse_inline_node(node: &XmlNode, format: Format, runs: &mut Vec<Run>) {
    match node {
        XmlNode::Text(text) => push_text(runs, text, format),
        XmlNode::Element(element) => {
            let format = format.for_element(element);
            if element.name.eq_ignore_ascii_case("LineBreak") {
                push_text(runs, "\n", format);
                return;
            }
            if element.name.eq_ignore_ascii_case("Run") {
                if let Some(text) = attribute(element, "Text") {
                    push_text(runs, &text, format);
                }
            }
            parse_inlines(&element.children, format, runs);
        }
    }
}
fn flush_inline(
    inline: &mut Vec<&XmlNode>,
    format: Format,
    list: ListKind,
    paragraphs: &mut Vec<Paragraph>,
) {
    if inline.is_empty() {
        return;
    }
    let mut runs = Vec::new();
    for node in inline.drain(..) {
        parse_inline_node(node, format, &mut runs);
    }
    let runs = normalize_runs(runs);
    if !runs.is_empty() {
        paragraphs.push(Paragraph {
            runs,
            align: Align::Left,
            list,
        });
    }
}

fn normalize_runs(runs: Vec<Run>) -> Vec<Run> {
    let mut normalized: Vec<Run> = Vec::with_capacity(runs.len());
    for run in runs {
        if run.text.is_empty() {
            continue;
        }
        match normalized.last_mut() {
            Some(last) if last.same_format(&run) => last.text.push_str(&run.text),
            _ => normalized.push(run),
        }
    }
    normalized
}

fn attribute(element: &XmlElement, name: &str) -> Option<String> {
    element
        .attributes
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.clone())
}

// --- A small XML reader ---------------------------------------------------

#[derive(Debug)]
struct XmlElement {
    name: String,
    attributes: Vec<(String, String)>,
    children: Vec<XmlNode>,
}

#[derive(Debug)]
enum XmlNode {
    Element(XmlElement),
    Text(String),
}

struct XmlParser<'a> {
    source: &'a str,
    position: usize,
}

impl<'a> XmlParser<'a> {
    fn new(source: &'a str) -> XmlParser<'a> {
        XmlParser {
            source,
            position: 0,
        }
    }

    fn rest(&self) -> &'a str {
        &self.source[self.position..]
    }

    fn starts_with(&self, text: &str) -> bool {
        self.rest().starts_with(text)
    }

    fn parse_document(mut self) -> Option<XmlElement> {
        if self.starts_with("\u{feff}") {
            self.position += '\u{feff}'.len_utf8();
        }
        let mut root = None;
        while self.position < self.source.len() {
            if self.starts_with("<!--") {
                self.skip_until("-->")?;
            } else if self.starts_with("<?") {
                self.skip_until("?>")?;
            } else if self.starts_with("<!") {
                self.skip_declaration()?;
            } else if self.starts_with("</") {
                return None;
            } else if self.starts_with("<") {
                let element = self.parse_element()?;
                if root.is_none() {
                    root = Some(element);
                }
            } else {
                self.take_text();
            }
        }
        root
    }

    fn parse_element(&mut self) -> Option<XmlElement> {
        if !self.starts_with("<") {
            return None;
        }
        self.position += 1;
        let name = local_name(&self.parse_name()?).to_string();
        let mut attributes = Vec::new();
        loop {
            self.skip_whitespace();
            if self.starts_with("/>") {
                self.position += 2;
                return Some(XmlElement {
                    name,
                    attributes,
                    children: Vec::new(),
                });
            }
            if self.starts_with(">") {
                self.position += 1;
                break;
            }
            if self.position >= self.source.len() {
                return None;
            }
            let key = local_name(&self.parse_name()?).to_string();
            self.skip_whitespace();
            if !self.starts_with("=") {
                return None;
            }
            self.position += 1;
            self.skip_whitespace();
            let quote = self.rest().chars().next()?;
            if quote != '"' && quote != '\'' {
                return None;
            }
            self.position += quote.len_utf8();
            let value = self.take_attribute(quote)?;
            let value = normalize_attribute(&value);
            attributes.push((key, decode_entities(&value)));
        }

        let mut children = Vec::new();
        loop {
            if self.position >= self.source.len() {
                return None;
            }
            if self.starts_with("</") {
                self.position += 2;
                self.parse_name()?;
                self.skip_whitespace();
                if !self.starts_with(">") {
                    return None;
                }
                self.position += 1;
                break;
            }
            if self.starts_with("<!--") {
                self.skip_until("-->")?;
            } else if self.starts_with("<![CDATA[") {
                self.position += "<![CDATA[".len();
                let text = self.take_until("]]>")?;
                children.push(XmlNode::Text(text.to_string()));
            } else if self.starts_with("<?") {
                self.skip_until("?>")?;
            } else if self.starts_with("<!") {
                self.skip_declaration()?;
            } else if self.starts_with("<") {
                children.push(XmlNode::Element(self.parse_element()?));
            } else {
                let text = self.take_text();
                let text = normalize_text(text);
                children.push(XmlNode::Text(decode_entities(&text)));
            }
        }
        Some(XmlElement {
            name,
            attributes,
            children,
        })
    }

    fn parse_name(&mut self) -> Option<String> {
        let start = self.position;
        while let Some(c) = self.rest().chars().next() {
            if c.is_whitespace() || matches!(c, '=' | '/' | '>' | '<' | '?') {
                break;
            }
            self.position += c.len_utf8();
        }
        (self.position > start).then(|| self.source[start..self.position].to_string())
    }

    fn take_attribute(&mut self, quote: char) -> Option<String> {
        let mut value = String::new();
        while let Some(c) = self.rest().chars().next() {
            self.position += c.len_utf8();
            if c == quote {
                return Some(value);
            }
            value.push(c);
        }
        None
    }

    fn take_text(&mut self) -> &'a str {
        let end = self.rest().find('<').unwrap_or(self.rest().len());
        let text = &self.source[self.position..self.position + end];
        self.position += end;
        text
    }

    fn take_until(&mut self, marker: &str) -> Option<&'a str> {
        let index = self.rest().find(marker)?;
        let text = &self.source[self.position..self.position + index];
        self.position += index + marker.len();
        Some(text)
    }

    fn skip_until(&mut self, marker: &str) -> Option<()> {
        self.take_until(marker).map(|_| ())
    }

    fn skip_declaration(&mut self) -> Option<()> {
        let mut subset = 0usize;
        while let Some(c) = self.rest().chars().next() {
            self.position += c.len_utf8();
            match c {
                '[' => subset += 1,
                ']' => subset = subset.saturating_sub(1),
                '>' if subset == 0 => return Some(()),
                _ => {}
            }
        }
        None
    }

    fn skip_whitespace(&mut self) {
        while let Some(c) = self.rest().chars().next() {
            if !c.is_whitespace() {
                break;
            }
            self.position += c.len_utf8();
        }
    }
}

fn local_name(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn normalize_text(text: &str) -> String {
    if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text.to_string()
    }
}

fn normalize_attribute(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            if matches!(c, '\r' | '\n' | '\t') {
                ' '
            } else {
                c
            }
        })
        .collect()
}

fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut decoded = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(ampersand) = rest.find('&') {
        decoded.push_str(&rest[..ampersand]);
        let after = &rest[ampersand + 1..];
        let Some(semicolon) = after.find(';') else {
            decoded.push_str(&rest[ampersand..]);
            return decoded;
        };
        let entity = &after[..semicolon];
        match decode_entity(entity) {
            Some(c) => decoded.push(c),
            None => {
                decoded.push('&');
                decoded.push_str(entity);
                decoded.push(';');
            }
        }
        rest = &after[semicolon + 1..];
    }
    decoded.push_str(rest);
    decoded
}

fn decode_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            if let Some(hex) = entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
            {
                u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
            } else if let Some(decimal) = entity.strip_prefix('#') {
                decimal.parse::<u32>().ok().and_then(char::from_u32)
            } else {
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package_with(document_xaml: &str) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        write_entry(
            &mut zip,
            "[Content_Types].xml",
            CONTENT_TYPES.as_bytes(),
            options,
        );
        write_entry(
            &mut zip,
            "Xaml/Document.xaml",
            document_xaml.as_bytes(),
            options,
        );
        zip.finish().unwrap().into_inner()
    }

    fn run(text: &str, bold: bool, italic: bool, underline: bool, strikethrough: bool) -> Run {
        Run {
            text: text.to_string(),
            bold,
            italic,
            underline,
            strikethrough,
        }
    }

    #[test]
    fn plain_text_becomes_paragraphs_and_comes_back() {
        for text in [
            "",
            "one line",
            "two\nlines",
            "trailing\n",
            "\n",
            "two\n\nbreaks\n",
        ] {
            let document = Document::from_plain_text(text);
            assert_eq!(document.plain_text(), text, "plain text of {text:?}");
            let package = write_xaml_package(&document);
            assert_eq!(parse_xaml_package(&package).unwrap(), document.normalized());
        }
        assert_eq!(Document::from_plain_text("").paragraphs.len(), 1);
        assert!(Document::from_plain_text("").paragraphs[0].runs.is_empty());
    }

    #[test]
    fn a_formatted_document_round_trips_through_a_xaml_package() {
        let document = Document {
            paragraphs: vec![
                Paragraph {
                    runs: vec![
                        run("bold", true, false, false, false),
                        run(" and ", false, false, false, false),
                        run("italic", false, true, false, false),
                    ],
                    align: Align::Center,
                    list: ListKind::None,
                },
                Paragraph {
                    runs: vec![run("everything", true, true, true, true)],
                    align: Align::Right,
                    list: ListKind::None,
                },
                Paragraph {
                    runs: vec![run("first bullet", false, false, false, false)],
                    align: Align::Left,
                    list: ListKind::Bullets,
                },
                Paragraph {
                    runs: vec![run("second bullet", false, false, false, false)],
                    align: Align::Left,
                    list: ListKind::Bullets,
                },
                Paragraph {
                    runs: vec![run("first number", false, false, false, false)],
                    align: Align::Left,
                    list: ListKind::Numbering,
                },
                Paragraph {
                    runs: vec![run("second number", false, false, false, false)],
                    align: Align::Left,
                    list: ListKind::Numbering,
                },
                Paragraph {
                    runs: vec![run("line one\nline two", true, false, true, false)],
                    align: Align::Left,
                    list: ListKind::None,
                },
            ],
        };
        let package = write_xaml_package(&document);
        let parsed = parse_xaml_package(&package).unwrap();
        assert_eq!(parsed, document.normalized());
        assert_eq!(parsed.plain_text(), document.plain_text());
    }

    #[test]
    fn a_wpf_style_document_is_read_with_formatting_lists_and_entities() {
        let xaml = r#"<?xml version="1.0" encoding="utf-8"?>
<FlowDocument PagePadding="5,0,5,0" AllowDrop="True" xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation">
  <Section>
    <Paragraph TextAlignment="Center"><Span FontWeight="Bold">Bold <Italic>both</Italic></Span><Run TextDecorations="Underline, Strikethrough">u&amp;s &#x1F600;</Run></Paragraph>
    <List MarkerStyle="Decimal"><ListItem><Paragraph><Run>one</Run></Paragraph></ListItem><ListItem><Paragraph><Run>two</Run></Paragraph></ListItem></List>
    <List MarkerStyle="Square"><ListItem><Paragraph><Run>square</Run></Paragraph></ListItem></List>
    <List MarkerStyle="LowerRoman"><ListItem><Paragraph><Run>roman</Run></Paragraph></ListItem></List>
  </Section>
</FlowDocument>"#;
        let document = parse_xaml_package(&package_with(xaml)).unwrap();
        assert_eq!(
            document.paragraphs,
            vec![
                Paragraph {
                    runs: vec![
                        run("Bold ", true, false, false, false),
                        run("both", true, true, false, false),
                        run("u&s \u{1F600}", false, false, true, true),
                    ],
                    align: Align::Center,
                    list: ListKind::None,
                },
                Paragraph {
                    runs: vec![run("one", false, false, false, false)],
                    align: Align::Left,
                    list: ListKind::Numbering,
                },
                Paragraph {
                    runs: vec![run("two", false, false, false, false)],
                    align: Align::Left,
                    list: ListKind::Numbering,
                },
                Paragraph {
                    runs: vec![run("square", false, false, false, false)],
                    align: Align::Left,
                    list: ListKind::Bullets,
                },
                Paragraph {
                    runs: vec![run("roman", false, false, false, false)],
                    align: Align::Left,
                    list: ListKind::Numbering,
                },
            ]
        );
        assert_eq!(
            document.plain_text(),
            "Bold bothu&s \u{1F600}\none\ntwo\nsquare\nroman"
        );
    }

    #[test]
    fn xml_special_characters_survive_a_round_trip() {
        let document = Document {
            paragraphs: vec![Paragraph {
                runs: vec![run(
                    "<tag> & \"quoted\" 'apostrophe'",
                    false,
                    false,
                    false,
                    false,
                )],
                align: Align::Left,
                list: ListKind::None,
            }],
        };
        let parsed = parse_xaml_package(&write_xaml_package(&document)).unwrap();
        assert_eq!(parsed, document.normalized());
        assert_eq!(parsed.plain_text(), "<tag> & \"quoted\" 'apostrophe'");
    }
}

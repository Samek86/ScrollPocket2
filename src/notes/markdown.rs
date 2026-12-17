//! A small Markdown reader for the memo preview.
//!
//! It keeps the parts a memo needs (headings, lists, tasks, code, quotes and
//! inline emphasis/links) and leaves the drawing to DirectWrite. Nothing here
//! opens a web view or touches the network.

use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
#[cfg(windows)]
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_STYLE_ITALIC, DWRITE_FONT_WEIGHT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE,
};
#[cfg(windows)]
use windows::core::w;

#[cfg(windows)]
use crate::config::Rgba;
#[cfg(windows)]
use crate::layout::RectF;
#[cfg(windows)]
use crate::ui::painter::{Painter, TextStyle};

/// How a piece of inline text looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpanStyle {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
    pub link: bool,
}

/// A piece of inline text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub style: SpanStyle,
    pub link: Option<String>,
}

impl Span {
    fn plain(text: impl Into<String>) -> Span {
        Span {
            text: text.into(),
            style: SpanStyle::default(),
            link: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellAlign {
    None,
    Left,
    Center,
    Right,
}

impl CellAlign {
    fn from_pulldown(alignment: Alignment) -> CellAlign {
        match alignment {
            Alignment::None => CellAlign::None,
            Alignment::Left => CellAlign::Left,
            Alignment::Center => CellAlign::Center,
            Alignment::Right => CellAlign::Right,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListMarker {
    Bullet,
    Number(u64),
    /// A task list item; the bool is the checked state.
    Task(bool),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockKind {
    Heading {
        level: u8,
        spans: Vec<Span>,
    },
    Paragraph(Vec<Span>),
    Code {
        language: String,
        text: String,
    },
    ListItem {
        depth: usize,
        marker: ListMarker,
        spans: Vec<Span>,
    },
    Table {
        alignments: Vec<CellAlign>,
        header: Vec<Vec<Span>>,
        rows: Vec<Vec<Vec<Span>>>,
    },
    Rule,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub kind: BlockKind,
    /// How many block quotes this block is inside.
    pub quote_depth: usize,
}

impl Block {
    fn new(kind: BlockKind, quote_depth: usize) -> Block {
        Block { kind, quote_depth }
    }

    /// The block's words, without Markdown markers.
    pub fn text(&self) -> String {
        let spans = match &self.kind {
            BlockKind::Heading { spans, .. } | BlockKind::Paragraph(spans) => spans,
            BlockKind::ListItem { spans, .. } => spans,
            BlockKind::Code { text, .. } => return text.clone(),
            BlockKind::Table { header, rows, .. } => {
                let line = |cells: &[Vec<Span>]| {
                    cells
                        .iter()
                        .map(|cell| cell.iter().map(|s| s.text.as_str()).collect::<String>())
                        .collect::<Vec<_>>()
                        .join(" | ")
                };
                let mut out = String::new();
                if !header.is_empty() {
                    out.push_str(&line(header));
                }
                for row in rows {
                    if !out.is_empty() {
                        out.push('\n');
                    }
                    out.push_str(&line(row));
                }
                return out;
            }
            BlockKind::Rule => return String::new(),
        };
        spans.iter().map(|s| s.text.as_str()).collect()
    }
}

/// The preview's words as one plain text: each block's text, blocks
/// separated by a newline. Selection offsets are byte offsets into this.
pub fn plain_text(blocks: &[Block]) -> String {
    blocks
        .iter()
        .map(Block::text)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The word (or run of blanks) at byte offset `at`, as a byte range.
pub fn word_range(text: &str, at: usize) -> (usize, usize) {
    let at = at.min(text.len());
    let at = (0..=at)
        .rev()
        .find(|i| text.is_char_boundary(*i))
        .unwrap_or(0);
    let Some(c) = text[at..].chars().next() else {
        return (at, at);
    };
    let blank = c.is_whitespace();
    let start = text[..at]
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace() != blank)
        .map_or(0, |(i, c)| i + c.len_utf8());
    let end = text[at..]
        .find(|c: char| c.is_whitespace() != blank)
        .map_or(text.len(), |i| at + i);
    (start, end)
}

#[derive(Clone, Debug)]
struct ListState {
    next: Option<u64>,
}

#[derive(Clone, Debug)]
struct ItemState {
    depth: usize,
    marker: ListMarker,
    spans: Vec<Span>,
}

#[derive(Clone, Debug)]
struct TableState {
    alignments: Vec<CellAlign>,
    header: Vec<Vec<Span>>,
    rows: Vec<Vec<Vec<Span>>>,
    /// The cells of the row being read; the last one takes the inline text.
    cells: Vec<Vec<Span>>,
}

fn inline_target<'a>(
    global: &'a mut Vec<Span>,
    items: &'a mut [ItemState],
    heading: bool,
    table: &'a mut Option<TableState>,
) -> &'a mut Vec<Span> {
    if let Some(cell) = table.as_mut().and_then(|t| t.cells.last_mut()) {
        return cell;
    }
    if !heading && let Some(item) = items.last_mut() {
        &mut item.spans
    } else {
        global
    }
}

/// Reads CommonMark plus task lists and strikethrough into simple blocks.
pub fn parse(markdown: &str) -> Vec<Block> {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_TABLES);
    let parser = Parser::new_ext(markdown, options);
    let mut blocks = Vec::new();
    let mut spans: Vec<Span> = Vec::new();
    let mut styles = vec![SpanStyle::default()];
    let mut links: Vec<String> = Vec::new();
    let mut heading: Option<u8> = None;
    let mut code: Option<(String, String)> = None;
    let mut lists: Vec<ListState> = Vec::new();
    let mut items: Vec<ItemState> = Vec::new();
    let mut table: Option<TableState> = None;
    let mut quote_depth = 0usize;

    for event in parser {
        match event {
            Event::Start(tag) => match tag {
                Tag::Heading { level, .. } => {
                    heading = Some(match level {
                        HeadingLevel::H1 => 1,
                        HeadingLevel::H2 => 2,
                        HeadingLevel::H3 => 3,
                        HeadingLevel::H4 => 4,
                        HeadingLevel::H5 => 5,
                        HeadingLevel::H6 => 6,
                    });
                    spans.clear();
                }
                Tag::BlockQuote(_) => quote_depth += 1,
                Tag::CodeBlock(kind) => {
                    let language = match kind {
                        CodeBlockKind::Fenced(lang) => lang.to_string(),
                        CodeBlockKind::Indented => String::new(),
                    };
                    code = Some((language, String::new()));
                }
                Tag::List(start) => {
                    // A tight item's text is not wrapped in a paragraph: put
                    // it in the tree before its nested list starts.
                    if let Some(current) = items.last_mut()
                        && !current.spans.is_empty()
                    {
                        emit_item(&mut blocks, current, quote_depth);
                    }
                    lists.push(ListState { next: start });
                }
                Tag::Item => {
                    let depth = lists.len().saturating_sub(1);
                    let marker = match lists.last_mut().and_then(|l| l.next.as_mut()) {
                        Some(next) => {
                            let number = *next;
                            *next += 1;
                            ListMarker::Number(number)
                        }
                        None => ListMarker::Bullet,
                    };
                    items.push(ItemState {
                        depth,
                        marker,
                        spans: Vec::new(),
                    });
                }
                Tag::Table(alignments) => {
                    table = Some(TableState {
                        alignments: alignments
                            .into_iter()
                            .map(CellAlign::from_pulldown)
                            .collect(),
                        header: Vec::new(),
                        rows: Vec::new(),
                        cells: Vec::new(),
                    });
                }
                Tag::TableHead | Tag::TableRow => {
                    if let Some(table) = &mut table {
                        table.cells.clear();
                    }
                }
                Tag::TableCell => {
                    if let Some(table) = &mut table {
                        table.cells.push(Vec::new());
                    }
                }
                Tag::Emphasis => push_style(&mut styles, |s| s.italic = true),
                Tag::Strong => push_style(&mut styles, |s| s.bold = true),
                Tag::Strikethrough => push_style(&mut styles, |s| s.strike = true),
                Tag::Link { dest_url, .. } => {
                    push_style(&mut styles, |s| s.link = true);
                    links.push(dest_url.to_string());
                }
                Tag::Image { .. } => push_style(&mut styles, |s| s.link = true),
                _ => {}
            },
            Event::End(end) => match end {
                TagEnd::Heading(_) => {
                    let level = heading.take().unwrap_or(1);
                    push_block(
                        &mut blocks,
                        BlockKind::Heading {
                            level,
                            spans: std::mem::take(&mut spans),
                        },
                        quote_depth,
                    );
                }
                TagEnd::BlockQuote(_) => quote_depth = quote_depth.saturating_sub(1),
                TagEnd::CodeBlock => {
                    if let Some((language, text)) = code.take() {
                        push_block(&mut blocks, BlockKind::Code { language, text }, quote_depth);
                    }
                }
                TagEnd::Paragraph => {
                    if let Some(current) = items.last_mut() {
                        if !current.spans.is_empty() {
                            emit_item(&mut blocks, current, quote_depth);
                        }
                    } else {
                        let block_spans = std::mem::take(&mut spans);
                        push_block(&mut blocks, BlockKind::Paragraph(block_spans), quote_depth);
                    }
                }
                TagEnd::List(_) => {
                    lists.pop();
                }
                TagEnd::Item => {
                    if let Some(mut current) = items.pop() {
                        if !current.spans.is_empty() {
                            emit_item(&mut blocks, &mut current, quote_depth);
                        }
                    }
                }
                TagEnd::TableHead => {
                    if let Some(table) = &mut table {
                        table.header = std::mem::take(&mut table.cells);
                    }
                }
                TagEnd::TableRow => {
                    if let Some(table) = &mut table {
                        table.rows.push(std::mem::take(&mut table.cells));
                    }
                }
                TagEnd::Table => {
                    if let Some(mut current) = table.take() {
                        let columns = current
                            .alignments
                            .len()
                            .max(current.header.len())
                            .max(current.rows.iter().map(Vec::len).max().unwrap_or(0));
                        current.alignments.resize(columns, CellAlign::None);
                        fit_cells(&mut current.header, columns);
                        for row in &mut current.rows {
                            fit_cells(row, columns);
                        }
                        push_block(
                            &mut blocks,
                            BlockKind::Table {
                                alignments: current.alignments,
                                header: current.header,
                                rows: current.rows,
                            },
                            quote_depth,
                        );
                    }
                }
                TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => {
                    pop_style(&mut styles);
                }
                TagEnd::Link => {
                    pop_style(&mut styles);
                    links.pop();
                }
                TagEnd::Image => {
                    pop_style(&mut styles);
                }
                _ => {}
            },
            Event::Text(text) => {
                if let Some((_, code_text)) = &mut code {
                    code_text.push_str(&text);
                } else {
                    let target =
                        inline_target(&mut spans, &mut items, heading.is_some(), &mut table);
                    push_text(target, &text, *styles.last().unwrap(), &links);
                }
            }
            Event::Code(text) => {
                let mut style = *styles.last().unwrap();
                style.code = true;
                let target = inline_target(&mut spans, &mut items, heading.is_some(), &mut table);
                target.push(Span {
                    text: text.to_string(),
                    style,
                    link: links.last().cloned(),
                });
            }
            Event::InlineHtml(html) => {
                // Tags are not shown: <br> is a line break, everything else
                // disappears while its inner text stays as ordinary text.
                if is_br_tag(&html) {
                    inline_target(&mut spans, &mut items, heading.is_some(), &mut table)
                        .push(Span::plain("\n"));
                }
            }
            Event::Html(html) => {
                let text = block_html_text(&html);
                let text = text.trim();
                if !text.is_empty() {
                    push_block(
                        &mut blocks,
                        BlockKind::Paragraph(vec![Span {
                            text: text.to_string(),
                            style: *styles.last().unwrap(),
                            link: None,
                        }]),
                        quote_depth,
                    );
                }
            }
            Event::SoftBreak => {
                inline_target(&mut spans, &mut items, heading.is_some(), &mut table)
                    .push(Span::plain("\n"));
            }
            Event::HardBreak => {
                inline_target(&mut spans, &mut items, heading.is_some(), &mut table)
                    .push(Span::plain("\n"));
            }
            Event::Rule => push_block(&mut blocks, BlockKind::Rule, quote_depth),
            Event::TaskListMarker(checked) => {
                if let Some(current) = items.last_mut() {
                    current.marker = ListMarker::Task(checked);
                }
            }
            Event::FootnoteReference(name) => {
                let mut style = *styles.last().unwrap();
                style.link = true;
                inline_target(&mut spans, &mut items, heading.is_some(), &mut table).push(Span {
                    text: format!("[{name}]"),
                    style,
                    link: None,
                });
            }
            Event::InlineMath(text) | Event::DisplayMath(text) => {
                let mut style = *styles.last().unwrap();
                style.code = true;
                inline_target(&mut spans, &mut items, heading.is_some(), &mut table).push(Span {
                    text: text.to_string(),
                    style,
                    link: None,
                });
            }
        }
    }
    for current in &mut items {
        if !current.spans.is_empty() {
            emit_item(&mut blocks, current, quote_depth);
        }
    }
    if !spans.is_empty() {
        push_block(&mut blocks, BlockKind::Paragraph(spans), quote_depth);
    }
    blocks
}

fn fit_cells(cells: &mut Vec<Vec<Span>>, columns: usize) {
    cells.truncate(columns);
    while cells.len() < columns {
        cells.push(Vec::new());
    }
}

/// The tag name of one raw HTML tag, and whether it is a closing tag.
fn html_tag_name(html: &str) -> Option<(bool, &str)> {
    let inner = html.trim().strip_prefix('<')?.strip_suffix('>')?.trim();
    if inner.starts_with('!') || inner.starts_with('?') {
        return None;
    }
    let (closing, rest) = match inner.strip_prefix('/') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, inner),
    };
    let end = rest
        .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .unwrap_or(rest.len());
    if end == 0 {
        None
    } else {
        Some((closing, &rest[..end]))
    }
}

fn is_br_tag(html: &str) -> bool {
    matches!(html_tag_name(html), Some((false, name)) if name.eq_ignore_ascii_case("br"))
}

/// The words of an HTML block: `<br>` becomes a line break and every other tag
/// disappears.
fn block_html_text(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        match rest[start..].find('>') {
            Some(end) => {
                if is_br_tag(&rest[start..start + end + 1]) {
                    out.push('\n');
                }
                rest = &rest[start + end + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                return out;
            }
        }
    }
    out.push_str(rest);
    out
}

fn push_style(styles: &mut Vec<SpanStyle>, change: impl FnOnce(&mut SpanStyle)) {
    let mut next = *styles.last().unwrap_or(&SpanStyle::default());
    change(&mut next);
    styles.push(next);
}

fn pop_style(styles: &mut Vec<SpanStyle>) {
    if styles.len() > 1 {
        styles.pop();
    }
}

fn push_text(spans: &mut Vec<Span>, text: &str, style: SpanStyle, links: &[String]) {
    if text.is_empty() {
        return;
    }
    spans.push(Span {
        text: text.to_string(),
        style,
        link: links.last().cloned(),
    });
}

fn emit_item(blocks: &mut Vec<Block>, item: &mut ItemState, quote_depth: usize) {
    let spans = std::mem::take(&mut item.spans);
    push_block(
        blocks,
        BlockKind::ListItem {
            depth: item.depth,
            marker: item.marker,
            spans,
        },
        quote_depth,
    );
}

fn push_block(blocks: &mut Vec<Block>, kind: BlockKind, quote_depth: usize) {
    if let BlockKind::Paragraph(spans) = &kind {
        if spans.iter().all(|s| s.text.trim().is_empty()) {
            return;
        }
    }
    blocks.push(Block::new(kind, quote_depth));
}

/// A span ready for DirectWrite: text plus the range formatting to apply.
#[derive(Clone, Debug)]
#[cfg(windows)]
pub struct DrawSpan {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub mono: bool,
    pub underline: bool,
    pub strike: bool,
}

#[cfg(windows)]
fn draw_spans(spans: &[Span]) -> Vec<DrawSpan> {
    spans
        .iter()
        .map(|s| DrawSpan {
            text: s.text.clone(),
            bold: s.style.bold,
            italic: s.style.italic,
            mono: s.style.code,
            underline: s.style.link,
            strike: s.style.strike,
        })
        .collect()
}

/// Adds range formatting to a text layout: bold, italic, code, underlines and
/// strikethrough. The caller still picks the base font/colour.
#[cfg(windows)]
pub fn apply_ranges(
    layout: &windows::Win32::Graphics::DirectWrite::IDWriteTextLayout,
    spans: &[DrawSpan],
) {
    let mut at = 0u32;
    for span in spans {
        let len = span.text.encode_utf16().count() as u32;
        if len == 0 {
            continue;
        }
        let range = DWRITE_TEXT_RANGE {
            startPosition: at,
            length: len,
        };
        unsafe {
            if span.bold {
                let _ = layout.SetFontWeight(DWRITE_FONT_WEIGHT(700), range);
            }
            if span.italic {
                let _ = layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range);
            }
            if span.mono {
                let _ = layout.SetFontFamilyName(w!("Consolas"), range);
            }
            if span.underline {
                let _ = layout.SetUnderline(true, range);
            }
            if span.strike {
                let _ = layout.SetStrikethrough(true, range);
            }
        }
        at += len;
    }
}

/// Lays out `spans` wrapped at `width`.
#[cfg(windows)]
pub fn rich_lines(
    p: &Painter,
    spans: &[Span],
    width: f32,
    style: &TextStyle,
) -> Option<windows::Win32::Graphics::DirectWrite::IDWriteTextLayout> {
    let text: String = spans.iter().map(|s| s.text.as_str()).collect();
    let layout = p.lines(&text, width, style)?;
    apply_ranges(&layout, &draw_spans(spans));
    Some(layout)
}

#[cfg(windows)]
fn height_of(layout: &windows::Win32::Graphics::DirectWrite::IDWriteTextLayout) -> f32 {
    let mut metrics = DWRITE_TEXT_METRICS::default();
    match unsafe { layout.GetMetrics(&mut metrics) } {
        Ok(()) => metrics.height,
        Err(_) => 0.0,
    }
}

/// One drawn block of the preview, kept for mouse selection: where its
/// text layout sits (unscrolled) and which slice of `plain_text` it is.
/// The layout text may carry a prefix the plain text does not (a list
/// marker, a code language line); `prefix` is that many bytes.
#[cfg(windows)]
pub struct PreviewSegment {
    layout: windows::Win32::Graphics::DirectWrite::IDWriteTextLayout,
    text: String,
    x: f32,
    y: f32,
    h: f32,
    plain_start: usize,
    plain_end: usize,
    prefix: usize,
}

/// The plain-text byte offset nearest to a point in the preview.
/// `y` is unscrolled (the caller adds the scroll back).
#[cfg(windows)]
pub fn preview_hit(segments: &[PreviewSegment], x: f32, y: f32) -> Option<usize> {
    use windows::Win32::Graphics::DirectWrite::DWRITE_HIT_TEST_METRICS;
    use windows::core::BOOL;
    let segment = segments
        .iter()
        .min_by(|a, b| {
            let da = if y < a.y {
                a.y - y
            } else if y > a.y + a.h {
                y - (a.y + a.h)
            } else {
                0.0
            };
            let db = if y < b.y {
                b.y - y
            } else if y > b.y + b.h {
                y - (b.y + b.h)
            } else {
                0.0
            };
            da.total_cmp(&db)
        })?;
    let (mut after, mut inside, mut m) =
        (BOOL(0), BOOL(0), DWRITE_HIT_TEST_METRICS::default());
    unsafe {
        segment
            .layout
            .HitTestPoint(x - segment.x, y - segment.y, &mut after, &mut inside, &mut m)
            .ok()?;
    }
    let utf16 = m.textPosition + if after.as_bool() { m.length } else { 0 };
    let byte = crate::ui::edit::from_utf16(&segment.text, utf16);
    Some(
        (segment.plain_start + byte.saturating_sub(segment.prefix))
            .clamp(segment.plain_start, segment.plain_end),
    )
}

/// Draws `blocks` inside `area` with `scroll` pixels of the preview scrolled
/// away, and returns the whole height. The caller clips to `area` and clamps
/// the scroll. `selection` is a byte range into `plain_text(blocks)`;
/// drawn segments are collected into `segments` for mouse hit testing.
#[cfg(windows)]
pub fn draw(
    p: &mut Painter,
    area: RectF,
    blocks: &[Block],
    base_size: f32,
    scroll: f32,
    selection: Option<(usize, usize)>,
    segments: &mut Vec<PreviewSegment>,
) -> f32 {
    let theme = p.theme.clone();
    segments.clear();
    let mut plain_pos = 0usize;
    let mut y = area.y + 2.0;
    let left = area.x + 2.0;
    let width = (area.w - 4.0).max(20.0);
    for block in blocks {
        let plain_start = plain_pos;
        let plain_end = plain_start + block.text().len();
        plain_pos = plain_end + 1;
        let quote = block.quote_depth.min(4) as f32 * 12.0;
        let x = left + quote;
        let w = (width - quote).max(20.0);
        if let BlockKind::Table {
            alignments,
            header,
            rows,
        } = &block.kind
        {
            y += 6.0;
            y += draw_table(p, x, y, w, alignments, header, rows, base_size, scroll) + 8.0;
            continue;
        }
        if let BlockKind::Code { language, text } = &block.kind
            && language.trim().eq_ignore_ascii_case("mermaid")
            && let Some(diagram) = super::mermaid::parse(text)
        {
            y += 6.0;
            y += super::mermaid::draw(p, x, y, w, &diagram, base_size, scroll) + 8.0;
            continue;
        }
        let (spans, style, top, bottom, code_block, rule, marker) = match &block.kind {
            BlockKind::Heading { level, spans } => {
                let size = match level {
                    1 => base_size + 8.0,
                    2 => base_size + 5.0,
                    3 => base_size + 3.0,
                    4 => base_size + 1.5,
                    _ => base_size + 0.5,
                };
                (
                    spans.clone(),
                    TextStyle {
                        size,
                        weight: 700,
                        color: theme.text,
                        unscaled: true,
                    ..TextStyle::default()
                    },
                    10.0,
                    4.0,
                    false,
                    false,
                    None,
                )
            }
            BlockKind::Paragraph(spans) => (
                spans.clone(),
                TextStyle {
                    size: base_size,
                    color: theme.text,
                    unscaled: true,
                    ..TextStyle::default()
                },
                3.0,
                5.0,
                false,
                false,
                None,
            ),
            BlockKind::Code { language, text } => {
                let mut spans = vec![Span {
                    text: text.clone(),
                    style: SpanStyle {
                        code: true,
                        ..SpanStyle::default()
                    },
                    link: None,
                }];
                if !language.trim().is_empty() {
                    spans.insert(
                        0,
                        Span {
                            text: format!("{language}\n"),
                            style: SpanStyle {
                                code: true,
                                ..SpanStyle::default()
                            },
                            link: None,
                        },
                    );
                }
                (
                    spans,
                    TextStyle {
                        size: (base_size - 0.5).max(8.0),
                        color: theme.text,
                        mono: true,
                        unscaled: true,
                    ..TextStyle::default()
                    },
                    6.0,
                    8.0,
                    true,
                    false,
                    None,
                )
            }
            BlockKind::ListItem {
                depth,
                marker,
                spans,
            } => {
                let indent = *depth as f32 * 16.0;
                let marker_text = match marker {
                    ListMarker::Bullet => "• ".to_string(),
                    ListMarker::Number(n) => format!("{n}. "),
                    ListMarker::Task(false) => "☐ ".to_string(),
                    ListMarker::Task(true) => "☑ ".to_string(),
                };
                let mut all = Vec::with_capacity(spans.len() + 1);
                all.push(Span {
                    text: marker_text,
                    style: SpanStyle {
                        bold: true,
                        ..SpanStyle::default()
                    },
                    link: None,
                });
                all.extend(spans.iter().cloned());
                (
                    all,
                    TextStyle {
                        size: base_size,
                        color: theme.text,
                        unscaled: true,
                    ..TextStyle::default()
                    },
                    2.0,
                    3.0,
                    false,
                    false,
                    Some(indent),
                )
            }
            BlockKind::Table { .. } => continue,
            BlockKind::Rule => (
                Vec::new(),
                TextStyle {
                    size: base_size,
                    color: theme.subtext,
                    unscaled: true,
                    ..TextStyle::default()
                },
                7.0,
                9.0,
                false,
                true,
                None,
            ),
        };
        let indent = marker.unwrap_or(0.0);
        let block_x = x + indent;
        let block_w = (w - indent).max(20.0);
        y += top;
        if rule {
            let line = RectF {
                x: block_x,
                y: (y - scroll).round(),
                w: block_w,
                h: 1.0,
            };
            p.round_rect(
                line,
                0.5,
                Rgba(theme.subtext.0, theme.subtext.1, theme.subtext.2, 0x66),
            );
            y += 1.0 + bottom;
            continue;
        }
        let Some(layout) = rich_lines(
            p,
            &spans,
            block_w - if code_block { 16.0 } else { 0.0 },
            &style,
        ) else {
            continue;
        };
        let mut h = height_of(&layout);
        if h <= 0.0 {
            h = style.size * 1.35;
        }
        if block.quote_depth > 0 {
            for depth in 0..block.quote_depth.min(4) {
                let qx = left + depth as f32 * 12.0 + 3.0;
                p.round_rect(
                    RectF {
                        x: qx,
                        y: y - scroll - 1.0,
                        w: 2.0,
                        h: h + 2.0,
                    },
                    1.0,
                    Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0x88),
                );
            }
        }
        if code_block {
            p.round_rect(
                RectF {
                    x: block_x,
                    y: y - scroll,
                    w: block_w,
                    h: h + 8.0,
                },
                6.0,
                Rgba(theme.text.0, theme.text.1, theme.text.2, 0x10),
            );
        }
        let layout_text: String = spans.iter().map(|s| s.text.as_str()).collect();
        let prefix = layout_text.len().saturating_sub(plain_end - plain_start);
        let origin = if code_block {
            (block_x + 8.0, y + 4.0)
        } else {
            (block_x, y)
        };
        if let Some((sel_start, sel_end)) = selection {
            let from = sel_start.max(plain_start);
            let to = sel_end.min(plain_end);
            if from < to {
                use windows::Win32::Graphics::DirectWrite::DWRITE_HIT_TEST_METRICS;
                let start16 = crate::ui::edit::to_utf16(&layout_text, from - plain_start + prefix);
                let end16 = crate::ui::edit::to_utf16(&layout_text, to - plain_start + prefix);
                let mut found = vec![DWRITE_HIT_TEST_METRICS::default(); 64];
                let mut n = 0u32;
                let _ = unsafe {
                    layout.HitTestTextRange(
                        start16,
                        end16 - start16,
                        origin.0,
                        origin.1 - scroll,
                        Some(&mut found),
                        &mut n,
                    )
                };
                for m in found.iter().take((n as usize).min(64)) {
                    p.round_rect(
                        RectF {
                            x: m.left,
                            y: m.top,
                            w: m.width.max(3.0),
                            h: m.height,
                        },
                        2.0,
                        Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0x55),
                    );
                }
            }
        }
        segments.push(PreviewSegment {
            layout: layout.clone(),
            text: layout_text,
            x: origin.0,
            y: origin.1,
            h,
            plain_start,
            plain_end,
            prefix,
        });
        if code_block {
            p.draw_lines(&layout, block_x + 8.0, y + 4.0 - scroll, theme.text);
            y += h + 8.0;
        } else {
            p.draw_lines(&layout, block_x, y - scroll, style.color);
            y += h;
        }
        y += bottom;
    }
    (y - area.y - 2.0).max(0.0)
}

#[cfg(windows)]
fn cell_text(cell: &[Span]) -> String {
    cell.iter().map(|s| s.text.as_str()).collect()
}

#[cfg(windows)]
fn cell_width(p: &Painter, cell: &[Span], style: &TextStyle) -> f32 {
    let text = cell_text(cell);
    text.split('\n')
        .map(|line| p.text_width(line, style))
        .fold(0.0, f32::max)
}

#[cfg(windows)]
fn set_cell_alignment(
    layout: &windows::Win32::Graphics::DirectWrite::IDWriteTextLayout,
    align: CellAlign,
) {
    unsafe {
        match align {
            CellAlign::Center => {
                let _ = layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            }
            CellAlign::Right => {
                let _ = layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
            }
            CellAlign::None | CellAlign::Left => {}
        }
    }
}

/// Draws a table with column widths shared by every row. `y` is the unscrolled
/// top, like for the other blocks, and the returned height is unscrolled too.
#[cfg(windows)]
fn draw_table(
    p: &mut Painter,
    x: f32,
    y: f32,
    width: f32,
    alignments: &[CellAlign],
    header: &[Vec<Span>],
    rows: &[Vec<Vec<Span>>],
    base_size: f32,
    scroll: f32,
) -> f32 {
    let columns = alignments.len();
    if columns == 0 {
        return 0.0;
    }
    let theme = p.theme.clone();
    let body_style = TextStyle {
        size: base_size,
        color: theme.text,
        unscaled: true,
        ..TextStyle::default()
    };
    let head_style = TextStyle {
        weight: 700,
        ..body_style
    };
    let mut widths = vec![44.0f32; columns];
    for (column, width) in widths.iter_mut().enumerate() {
        let mut wanted = 44.0f32;
        if let Some(cell) = header.get(column) {
            wanted = wanted.max(cell_width(p, cell, &head_style));
        }
        for row in rows {
            if let Some(cell) = row.get(column) {
                wanted = wanted.max(cell_width(p, cell, &body_style));
            }
        }
        *width = wanted;
    }
    let available = width.max(1.0);
    let total: f32 = widths.iter().sum();
    if total > 0.0 {
        for width in &mut widths {
            *width *= available / total;
        }
    }
    for width in &mut widths {
        *width = width.max(44.0);
    }
    let sum: f32 = widths.iter().sum();
    if sum < available {
        let extra = (available - sum) / columns as f32;
        for width in &mut widths {
            *width += extra;
        }
    } else if sum > available {
        let reducible: f32 = widths.iter().map(|w| (*w - 44.0).max(0.0)).sum();
        if reducible > 0.0 {
            let excess = (sum - available).min(reducible);
            for width in &mut widths {
                let share = (*width - 44.0).max(0.0);
                *width -= excess * share / reducible;
            }
        }
    }
    let table_w: f32 = widths.iter().sum();
    let layout_width = |column: usize| (widths[column] - 12.0).max(1.0);

    let mut header_layouts = Vec::new();
    let mut header_h = 0.0f32;
    if !header.is_empty() {
        for column in 0..columns {
            let spans = header.get(column).map(Vec::as_slice).unwrap_or(&[]);
            let layout = rich_lines(p, spans, layout_width(column), &head_style);
            let mut h = layout.as_ref().map(height_of).unwrap_or(0.0);
            if h <= 0.0 {
                h = base_size * 1.35;
            }
            header_h = header_h.max(h);
            header_layouts.push(layout);
        }
        header_h += 8.0;
    }

    let mut row_layouts = Vec::with_capacity(rows.len());
    let mut row_heights = Vec::with_capacity(rows.len());
    for row in rows {
        let mut layouts = Vec::with_capacity(columns);
        let mut row_h = 0.0f32;
        for column in 0..columns {
            let spans = row.get(column).map(Vec::as_slice).unwrap_or(&[]);
            let layout = rich_lines(p, spans, layout_width(column), &body_style);
            let mut h = layout.as_ref().map(height_of).unwrap_or(0.0);
            if h <= 0.0 {
                h = base_size * 1.35;
            }
            row_h = row_h.max(h);
            layouts.push(layout);
        }
        row_layouts.push(layouts);
        row_heights.push(row_h + 8.0);
    }

    let top = y - scroll;
    let total_h = header_h + row_heights.iter().sum::<f32>();
    let border = Rgba(theme.subtext.0, theme.subtext.1, theme.subtext.2, 0x55);
    let mut row_y = top;
    if !header.is_empty() {
        p.round_rect(
            RectF {
                x,
                y: row_y,
                w: table_w,
                h: header_h,
            },
            3.0,
            Rgba(theme.text.0, theme.text.1, theme.text.2, 0x14),
        );
        row_y += header_h;
    }
    for (index, row_h) in row_heights.iter().enumerate() {
        if index % 2 == 0 {
            p.round_rect(
                RectF {
                    x,
                    y: row_y,
                    w: table_w,
                    h: *row_h,
                },
                0.0,
                Rgba(theme.text.0, theme.text.1, theme.text.2, 0x08),
            );
        }
        row_y += row_h;
    }

    let mut row_y = top;
    if !header.is_empty() {
        let mut cell_x = x;
        for (column, layout) in header_layouts.iter().enumerate() {
            if let Some(layout) = layout {
                set_cell_alignment(layout, alignments[column]);
                p.draw_lines(layout, cell_x + 6.0, row_y + 4.0, theme.text);
            }
            cell_x += widths[column];
        }
        row_y += header_h;
    }
    for (index, layouts) in row_layouts.iter().enumerate() {
        let mut cell_x = x;
        for (column, layout) in layouts.iter().enumerate() {
            if let Some(layout) = layout {
                set_cell_alignment(layout, alignments[column]);
                p.draw_lines(layout, cell_x + 6.0, row_y + 4.0, theme.text);
            }
            cell_x += widths[column];
        }
        row_y += row_heights[index];
    }

    p.round_rect_stroke(
        RectF {
            x,
            y: top,
            w: table_w,
            h: total_h,
        },
        4.0,
        1.0,
        border,
    );
    let mut line_x = x;
    for width in widths.iter().take(columns - 1) {
        line_x += width;
        p.round_rect(
            RectF {
                x: line_x - 0.5,
                y: top,
                w: 1.0,
                h: total_h,
            },
            0.5,
            border,
        );
    }
    let mut line_y = top;
    if !header.is_empty() {
        line_y += header_h;
        p.round_rect(
            RectF {
                x,
                y: line_y - 0.5,
                w: table_w,
                h: 1.0,
            },
            0.5,
            border,
        );
    }
    for (index, row_h) in row_heights.iter().enumerate() {
        line_y += row_h;
        if index + 1 < row_heights.len() {
            p.round_rect(
                RectF {
                    x,
                    y: line_y - 0.5,
                    w: table_w,
                    h: 1.0,
                },
                0.5,
                border,
            );
        }
    }
    total_h
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(block: &Block) -> String {
        block.text()
    }

    #[test]
    fn headings_paragraphs_and_rules_are_read() {
        let blocks = parse("# Title\n\nA *little* **memo**.\n\n---\n");
        assert!(matches!(
            blocks[0].kind,
            BlockKind::Heading { level: 1, .. }
        ));
        assert_eq!(text(&blocks[0]), "Title");
        assert_eq!(text(&blocks[1]), "A little memo.");
        let para = match &blocks[1].kind {
            BlockKind::Paragraph(spans) => spans,
            _ => panic!("paragraph"),
        };
        assert!(para.iter().any(|s| s.style.italic && s.text == "little"));
        assert!(para.iter().any(|s| s.style.bold && s.text == "memo"));
        assert!(matches!(blocks[2].kind, BlockKind::Rule));
    }

    #[test]
    fn lists_keep_their_order_and_task_marks() {
        let blocks = parse("- one\n- [ ] two\n- [x] three\n\n1. first\n2. second\n");
        let items: Vec<_> = blocks
            .iter()
            .filter_map(|b| match &b.kind {
                BlockKind::ListItem { marker, .. } => Some((*marker, b.text())),
                _ => None,
            })
            .collect();
        assert_eq!(items[0], (ListMarker::Bullet, "one".to_string()));
        assert_eq!(items[1], (ListMarker::Task(false), "two".to_string()));
        assert_eq!(items[2], (ListMarker::Task(true), "three".to_string()));
        assert_eq!(items[3], (ListMarker::Number(1), "first".to_string()));
        assert_eq!(items[4], (ListMarker::Number(2), "second".to_string()));
        assert!(blocks.iter().all(|b| text(b) != ""));
    }

    #[test]
    fn code_links_and_quotes_are_kept() {
        let blocks =
            parse("> A [link](https://example.com) and `code`.\n\n```rust\nlet x = 1;\n```\n");
        assert_eq!(blocks[0].quote_depth, 1);
        let spans = match &blocks[0].kind {
            BlockKind::Paragraph(spans) => spans,
            _ => panic!("quote paragraph"),
        };
        assert!(
            spans
                .iter()
                .any(|s| s.link.as_deref() == Some("https://example.com") && s.text == "link")
        );
        assert!(spans.iter().any(|s| s.style.code && s.text == "code"));
        assert!(
            matches!(&blocks[1].kind, BlockKind::Code { language, text } if language == "rust" && text.contains("let x = 1;"))
        );
    }

    #[test]
    fn nested_lists_indent_and_keep_their_markers() {
        let blocks = parse("- parent\n  - child\n");
        let depths: Vec<_> = blocks
            .iter()
            .filter_map(|b| match b.kind {
                BlockKind::ListItem { depth, .. } => Some(depth),
                _ => None,
            })
            .collect();
        assert_eq!(depths, [0, 1]);
    }
    #[test]
    fn tables_keep_alignment_header_and_inline_styles() {
        let blocks = parse("| Name | Value |\n| :--: | --: |\n| **A** | `x` |\n");
        assert_eq!(blocks.len(), 1);
        let (alignments, header, rows) = match &blocks[0].kind {
            BlockKind::Table {
                alignments,
                header,
                rows,
            } => (alignments, header, rows),
            _ => panic!("table"),
        };
        assert_eq!(alignments, &vec![CellAlign::Center, CellAlign::Right]);
        assert_eq!(header.len(), 2);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].len(), 2);
        assert!(rows[0][0].iter().any(|s| s.style.bold && s.text == "A"));
        assert!(rows[0][1].iter().any(|s| s.style.code && s.text == "x"));
        assert_eq!(blocks[0].text(), "Name | Value\nA | x");
    }

    #[test]
    fn single_newlines_and_br_are_line_breaks() {
        let blocks = parse("a\nb");
        assert_eq!(blocks.len(), 1);
        assert!(matches!(blocks[0].kind, BlockKind::Paragraph(_)));
        assert_eq!(blocks[0].text(), "a\nb");

        let blocks = parse("a<br/>b<br />c<BR class=\"x\">d");
        assert_eq!(blocks[0].text(), "a\nb\nc\nd");

        let blocks = parse("a<span>b</span>c");
        assert_eq!(blocks[0].text(), "abc");

        let blocks = parse("a  \nb");
        assert_eq!(blocks[0].text(), "a\nb");
    }

    #[test]
    fn plain_text_joins_blocks_and_word_range_finds_words() {
        let blocks = parse("# Title\n\n- one **two**\n- three\n\npara text");
        assert_eq!(plain_text(&blocks), "Title\none two\nthree\npara text");
        let text = plain_text(&blocks);
        assert_eq!(word_range(&text, 7), (6, 9));
        assert_eq!(&text[6..9], "one");
        assert_eq!(word_range(&text, 9), (9, 10));
        assert_eq!(word_range(&text, text.len()), (text.len(), text.len()));
    }

    #[test]
    fn html_blocks_keep_words_but_not_tags() {
        let blocks = parse("<div>hello<br>world</div>");
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].text(), "hello\nworld");

        let blocks = parse("<div> </div>");
        assert!(blocks.is_empty());
    }
}

//! A small Markdown reader for the memo preview.
//!
//! It keeps the parts a memo needs (headings, lists, tasks, code, quotes and
//! inline emphasis/links) and leaves the drawing to DirectWrite. Nothing here
//! opens a web view or touches the network.

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
#[cfg(windows)]
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_STYLE_ITALIC, DWRITE_FONT_WEIGHT, DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE,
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
            BlockKind::Rule => return String::new(),
        };
        spans.iter().map(|s| s.text.as_str()).collect()
    }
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

fn inline_target<'a>(
    global: &'a mut Vec<Span>,
    items: &'a mut [ItemState],
    heading: bool,
) -> &'a mut Vec<Span> {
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
    let parser = Parser::new_ext(markdown, options);
    let mut blocks = Vec::new();
    let mut spans: Vec<Span> = Vec::new();
    let mut styles = vec![SpanStyle::default()];
    let mut links: Vec<String> = Vec::new();
    let mut heading: Option<u8> = None;
    let mut code: Option<(String, String)> = None;
    let mut lists: Vec<ListState> = Vec::new();
    let mut items: Vec<ItemState> = Vec::new();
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
                    let target = inline_target(&mut spans, &mut items, heading.is_some());
                    push_text(target, &text, *styles.last().unwrap(), &links);
                }
            }
            Event::Code(text) => {
                let mut style = *styles.last().unwrap();
                style.code = true;
                let target = inline_target(&mut spans, &mut items, heading.is_some());
                target.push(Span {
                    text: text.to_string(),
                    style,
                    link: links.last().cloned(),
                });
            }
            Event::InlineHtml(html) | Event::Html(html) => {
                // Raw HTML is text here: no scripts, no browser, just words.
                let target = inline_target(&mut spans, &mut items, heading.is_some());
                push_text(target, &html, *styles.last().unwrap(), &links);
            }
            Event::SoftBreak => {
                inline_target(&mut spans, &mut items, heading.is_some()).push(Span::plain(" "));
            }
            Event::HardBreak => {
                inline_target(&mut spans, &mut items, heading.is_some()).push(Span::plain("\n"));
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
                inline_target(&mut spans, &mut items, heading.is_some()).push(Span {
                    text: format!("[{name}]"),
                    style,
                    link: None,
                });
            }
            Event::InlineMath(text) | Event::DisplayMath(text) => {
                let mut style = *styles.last().unwrap();
                style.code = true;
                inline_target(&mut spans, &mut items, heading.is_some()).push(Span {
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

/// Draws `blocks` inside `area` with `scroll` pixels of the preview scrolled
/// away, and returns the whole height. The caller clips to `area` and clamps
/// the scroll.
#[cfg(windows)]
pub fn draw(p: &mut Painter, area: RectF, blocks: &[Block], base_size: f32, scroll: f32) -> f32 {
    let theme = p.theme.clone();
    let mut y = area.y + 2.0;
    let left = area.x + 2.0;
    let width = (area.w - 4.0).max(20.0);
    for block in blocks {
        let quote = block.quote_depth.min(4) as f32 * 12.0;
        let x = left + quote;
        let w = (width - quote).max(20.0);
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
}

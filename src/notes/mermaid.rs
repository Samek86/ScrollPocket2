//! The small Mermaid reader used by the memo preview.
//!
//! It understands the flowchart and sequence diagrams a memo usually holds and
//! draws them with the same painter as the text. No web view, script engine or
//! network is involved; other diagram kinds stay code blocks.

use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Diagram {
    Flowchart(Flow),
    Sequence(Seq),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    TD,
    TB,
    LR,
    RL,
    BT,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Rect,
    Round,
    Diamond,
    Circle,
    Subroutine,
    Cylinder,
    Asymmetric,
    Parallelogram,
    ParallelogramAlt,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlowNode {
    pub id: String,
    pub label: String,
    pub shape: Shape,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineStyle {
    Solid,
    Dotted,
    Thick,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Head {
    None,
    Arrow,
    Circle,
    Cross,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlowEdge {
    pub from: usize,
    pub to: usize,
    pub label: Option<String>,
    pub line: LineStyle,
    pub start: Head,
    pub end: Head,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Flow {
    pub direction: Direction,
    pub nodes: Vec<FlowNode>,
    pub edges: Vec<FlowEdge>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageKind {
    SolidArrow,
    DottedArrow,
    SolidLine,
    DottedLine,
    SolidCross,
    DottedCross,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Participant {
    pub id: String,
    pub label: String,
    pub actor: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub from: usize,
    pub to: usize,
    pub text: String,
    pub kind: MessageKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seq {
    pub participants: Vec<Participant>,
    pub messages: Vec<Message>,
}

/// Reads a flowchart/graph or a sequence diagram. Anything else, or a diagram
/// that does not parse, is left to the caller as a code block.
pub fn parse(text: &str) -> Option<Diagram> {
    let first = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    let head = first.split([';', '\n']).next()?.trim();
    let mut words = head.split_whitespace();
    let kind = words.next()?.to_ascii_lowercase();
    if kind == "sequencediagram" {
        return parse_sequence(text).map(Diagram::Sequence);
    }
    if kind != "flowchart" && kind != "graph" {
        return None;
    }
    let direction = match words.next() {
        Some(word) => parse_direction(word)?,
        None => Direction::TD,
    };
    if words.next().is_some() {
        return None;
    }
    parse_flowchart(text, direction).map(Diagram::Flowchart)
}

fn parse_direction(word: &str) -> Option<Direction> {
    match word.to_ascii_uppercase().as_str() {
        "TD" => Some(Direction::TD),
        "TB" => Some(Direction::TB),
        "LR" => Some(Direction::LR),
        "RL" => Some(Direction::RL),
        "BT" => Some(Direction::BT),
        _ => None,
    }
}

fn split_statements(text: &str) -> impl Iterator<Item = &str> {
    text.split([';', '\n'])
}

fn skip_ws(text: &str, mut at: usize) -> usize {
    let bytes = text.as_bytes();
    while at < bytes.len() && matches!(bytes[at], b' ' | b'\t' | b'\r') {
        at += 1;
    }
    at
}

fn ignored_flow_line(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("%%")
        || t.starts_with("classDef")
        || t.starts_with("class ")
        || t.starts_with("style ")
        || t.starts_with("linkStyle")
        || t.starts_with("click")
        || t == "direction"
        || t.starts_with("direction ")
        || t == "subgraph"
        || t.starts_with("subgraph ")
        || t == "end"
        || t.starts_with("end ")
}

fn parse_flowchart(text: &str, direction: Direction) -> Option<Flow> {
    let mut statements = split_statements(text)
        .map(str::trim)
        .filter(|line| !line.is_empty());
    statements.next()?;
    let mut parser = FlowParser {
        nodes: Vec::new(),
        index: HashMap::new(),
        edges: Vec::new(),
    };
    for statement in statements {
        if ignored_flow_line(statement) {
            continue;
        }
        if !parser.statement(statement) {
            return None;
        }
    }
    if parser.nodes.is_empty() {
        return None;
    }
    Some(Flow {
        direction,
        nodes: parser.nodes,
        edges: parser.edges,
    })
}

struct FlowParser {
    nodes: Vec<FlowNode>,
    index: HashMap<String, usize>,
    edges: Vec<FlowEdge>,
}

impl FlowParser {
    fn node(&mut self, id: String, shape: Shape, label: Option<String>) -> usize {
        if let Some(&index) = self.index.get(&id) {
            if let Some(label) = label {
                self.nodes[index].label = label;
                self.nodes[index].shape = shape;
            }
            return index;
        }
        let label = label.unwrap_or_else(|| id.clone());
        let index = self.nodes.len();
        self.nodes.push(FlowNode { id, label, shape });
        self.index.insert(self.nodes[index].id.clone(), index);
        index
    }

    fn node_spec(&mut self, text: &str, start: usize) -> Option<(usize, usize)> {
        let at = skip_ws(text, start);
        let bytes = text.as_bytes();
        let mut end = at;
        while end < bytes.len() {
            let b = bytes[end];
            if b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b >= 0x80 {
                end += 1;
            } else {
                break;
            }
        }
        if end == at {
            return None;
        }
        let id = text[at..end].to_string();
        let shape_at = skip_ws(text, end);
        let (shape, label, next) = match parse_shape(text, shape_at) {
            Some((shape, label, next)) => (shape, Some(label), next),
            None => (Shape::Rect, None, end),
        };
        let index = self.node(id, shape, label);
        Some((index, next))
    }

    fn statement(&mut self, statement: &str) -> bool {
        let Some((first, mut at)) = self.node_spec(statement, 0) else {
            return false;
        };
        let mut from = first;
        loop {
            let next = skip_ws(statement, at);
            if next >= statement.len() {
                return true;
            }
            let Some((op, after_op)) = parse_edge_op(statement, next) else {
                return false;
            };
            let Some((to, after_node)) = self.node_spec(statement, after_op) else {
                return false;
            };
            self.edges.push(FlowEdge {
                from,
                to,
                label: op.label,
                line: op.line,
                start: op.start,
                end: op.end,
            });
            from = to;
            at = after_node;
        }
    }
}

fn parse_shape(text: &str, at: usize) -> Option<(Shape, String, usize)> {
    let rest = text.get(at..)?;
    let (shape, open, close) = if rest.starts_with("((") {
        (Shape::Circle, 2, "))")
    } else if rest.starts_with("[[") {
        (Shape::Subroutine, 2, "]]")
    } else if rest.starts_with("[(") {
        (Shape::Cylinder, 2, ")]")
    } else if rest.starts_with("[/") {
        (Shape::Parallelogram, 2, "/]")
    } else if rest.starts_with("[\\") {
        (Shape::ParallelogramAlt, 2, "\\]")
    } else if rest.starts_with('>') {
        (Shape::Asymmetric, 1, "]")
    } else if rest.starts_with('[') {
        (Shape::Rect, 1, "]")
    } else if rest.starts_with('(') {
        (Shape::Round, 1, ")")
    } else if rest.starts_with('{') {
        (Shape::Diamond, 1, "}")
    } else {
        return None;
    };
    let label_start = at + open;
    let close_at = find_close(text, label_start, close)?;
    let label = clean_label(&text[label_start..close_at]);
    Some((shape, label, close_at + close.len()))
}

fn find_close(text: &str, from: usize, close: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let close = close.as_bytes();
    let mut at = from;
    let mut quoted = false;
    while at < bytes.len() {
        let b = bytes[at];
        if b == b'\\' && quoted {
            at += 2;
            continue;
        }
        if b == b'"' {
            quoted = !quoted;
            at += 1;
            continue;
        }
        if !quoted && bytes[at..].starts_with(close) {
            return Some(at);
        }
        at += 1;
    }
    None
}

fn tag_is_br(tag: &str) -> bool {
    let Some(inner) = tag.strip_prefix('<').and_then(|t| t.strip_suffix('>')) else {
        return false;
    };
    let inner = inner.trim();
    if inner.starts_with('/') || inner.starts_with('!') || inner.starts_with('?') {
        return false;
    }
    let name_end = inner
        .find(|c: char| c.is_whitespace() || c == '/')
        .unwrap_or(inner.len());
    inner[..name_end].eq_ignore_ascii_case("br")
}

fn decode_entities(text: &str) -> String {
    const ENTITIES: &[(&str, &str)] = &[
        ("&quot;", "\""),
        ("&#34;", "\""),
        ("&amp;", "&"),
        ("&#38;", "&"),
        ("&lt;", "<"),
        ("&#60;", "<"),
        ("&gt;", ">"),
        ("&#62;", ">"),
        ("&apos;", "'"),
        ("&#39;", "'"),
        ("&nbsp;", " "),
    ];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let after = &rest[at..];
        let mut found = false;
        for (entity, replacement) in ENTITIES {
            if after.starts_with(entity) {
                out.push_str(replacement);
                rest = &after[entity.len()..];
                found = true;
                break;
            }
        }
        if !found {
            out.push('&');
            rest = &after[1..];
        }
    }
    out.push_str(rest);
    out
}

/// A label without its quotes and HTML: `<br>` is a line break, other tags are
/// dropped and the usual entities are restored.
fn clean_label(raw: &str) -> String {
    let trimmed = raw.trim();
    let unquoted = if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    };
    let mut out = String::new();
    let mut rest = unquoted;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        match rest[start..].find('>') {
            Some(end) => {
                if tag_is_br(&rest[start..start + end + 1]) {
                    out.push('\n');
                }
                rest = &rest[start + end + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                return decode_entities(&out);
            }
        }
    }
    out.push_str(rest);
    decode_entities(&out)
}

struct EdgeOp {
    line: LineStyle,
    start: Head,
    end: Head,
    label: Option<String>,
}

fn parse_edge_op(text: &str, at: usize) -> Option<(EdgeOp, usize)> {
    let rest = text.get(at..)?;
    let (mut op, len) = if rest.starts_with("<-->") {
        (
            EdgeOp {
                line: LineStyle::Solid,
                start: Head::Arrow,
                end: Head::Arrow,
                label: None,
            },
            4,
        )
    } else if rest.starts_with("-.->") {
        (
            EdgeOp {
                line: LineStyle::Dotted,
                start: Head::None,
                end: Head::Arrow,
                label: None,
            },
            4,
        )
    } else if rest.starts_with("-->") {
        (
            EdgeOp {
                line: LineStyle::Solid,
                start: Head::None,
                end: Head::Arrow,
                label: None,
            },
            3,
        )
    } else if rest.starts_with("---") {
        (
            EdgeOp {
                line: LineStyle::Solid,
                start: Head::None,
                end: Head::None,
                label: None,
            },
            3,
        )
    } else if rest.starts_with("==>") {
        (
            EdgeOp {
                line: LineStyle::Thick,
                start: Head::None,
                end: Head::Arrow,
                label: None,
            },
            3,
        )
    } else if rest.starts_with("===") {
        (
            EdgeOp {
                line: LineStyle::Thick,
                start: Head::None,
                end: Head::None,
                label: None,
            },
            3,
        )
    } else if rest.starts_with("--o") {
        (
            EdgeOp {
                line: LineStyle::Solid,
                start: Head::None,
                end: Head::Circle,
                label: None,
            },
            3,
        )
    } else if rest.starts_with("--x") {
        (
            EdgeOp {
                line: LineStyle::Solid,
                start: Head::None,
                end: Head::Cross,
                label: None,
            },
            3,
        )
    } else if rest.starts_with("-.") {
        let after = &rest[2..];
        let end = after.find(".->")?;
        (
            EdgeOp {
                line: LineStyle::Dotted,
                start: Head::None,
                end: Head::Arrow,
                label: Some(clean_label(&after[..end])),
            },
            2 + end + 3,
        )
    } else if rest.starts_with("--") {
        let after = &rest[2..];
        if let Some(end) = after.find("-->") {
            (
                EdgeOp {
                    line: LineStyle::Solid,
                    start: Head::None,
                    end: Head::Arrow,
                    label: Some(clean_label(&after[..end])),
                },
                2 + end + 3,
            )
        } else if let Some(end) = after.find("---") {
            (
                EdgeOp {
                    line: LineStyle::Solid,
                    start: Head::None,
                    end: Head::None,
                    label: Some(clean_label(&after[..end])),
                },
                2 + end + 3,
            )
        } else if let Some(end) = after.find("--o") {
            (
                EdgeOp {
                    line: LineStyle::Solid,
                    start: Head::None,
                    end: Head::Circle,
                    label: Some(clean_label(&after[..end])),
                },
                2 + end + 3,
            )
        } else if let Some(end) = after.find("--x") {
            (
                EdgeOp {
                    line: LineStyle::Solid,
                    start: Head::None,
                    end: Head::Cross,
                    label: Some(clean_label(&after[..end])),
                },
                2 + end + 3,
            )
        } else {
            return None;
        }
    } else if rest.starts_with("==") {
        let after = &rest[2..];
        if let Some(end) = after.find("==>") {
            (
                EdgeOp {
                    line: LineStyle::Thick,
                    start: Head::None,
                    end: Head::Arrow,
                    label: Some(clean_label(&after[..end])),
                },
                2 + end + 3,
            )
        } else if let Some(end) = after.find("===") {
            (
                EdgeOp {
                    line: LineStyle::Thick,
                    start: Head::None,
                    end: Head::None,
                    label: Some(clean_label(&after[..end])),
                },
                2 + end + 3,
            )
        } else {
            return None;
        }
    } else {
        return None;
    };
    let mut end = at + len;
    let after = text.get(end..)?;
    let trimmed = after.trim_start();
    if let Some(label) = trimmed.strip_prefix('|') {
        let start = end + (after.len() - trimmed.len());
        let close = label.find('|')?;
        op.label = Some(clean_label(&label[..close]));
        end = start + close + 2;
    }
    Some((op, end))
}

fn keyword_rest<'a>(line: &'a str, keyword: &str) -> Option<&'a str> {
    let prefix = line.get(..keyword.len())?;
    if !prefix.eq_ignore_ascii_case(keyword) {
        return None;
    }
    let rest = &line[keyword.len()..];
    if rest.is_empty() {
        return Some("");
    }
    if rest.chars().next().is_some_and(char::is_whitespace) {
        Some(rest.trim())
    } else {
        None
    }
}

impl Seq {
    fn participant(&mut self, id: &str, label: Option<String>, actor: bool) -> usize {
        if let Some(index) = self.participants.iter().position(|p| p.id == id) {
            if let Some(label) = label {
                self.participants[index].label = label;
            }
            if actor {
                self.participants[index].actor = true;
            }
            return index;
        }
        let index = self.participants.len();
        self.participants.push(Participant {
            id: id.to_string(),
            label: label.unwrap_or_else(|| id.to_string()),
            actor,
        });
        index
    }
}

fn add_participant(seq: &mut Seq, rest: &str, actor: bool) {
    let mut parts = rest.splitn(2, char::is_whitespace);
    let Some(id) = parts.next().filter(|id| !id.is_empty()) else {
        return;
    };
    let label = parts.next().map(str::trim).and_then(|rest| {
        let mut words = rest.splitn(2, char::is_whitespace);
        let keyword = words.next()?;
        if !keyword.eq_ignore_ascii_case("as") {
            return None;
        }
        words
            .next()
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .map(str::to_string)
    });
    seq.participant(id, label, actor);
}

fn parse_message(seq: &mut Seq, line: &str) -> bool {
    let Some(colon) = line.find(':') else {
        return false;
    };
    let left = &line[..colon];
    let text = clean_label(line[colon + 1..].trim());
    let (at, len, kind) = if let Some(at) = left.find("-->>") {
        (at, 4, MessageKind::DottedArrow)
    } else if let Some(at) = left.find("->>") {
        (at, 3, MessageKind::SolidArrow)
    } else if let Some(at) = left.find("-->") {
        (at, 3, MessageKind::DottedLine)
    } else if let Some(at) = left.find("--x") {
        (at, 3, MessageKind::DottedCross)
    } else if let Some(at) = left.find("->") {
        (at, 2, MessageKind::SolidLine)
    } else if let Some(at) = left.find("-x") {
        (at, 2, MessageKind::SolidCross)
    } else {
        return false;
    };
    let from = left[..at].trim();
    let to = left[at + len..].trim();
    if from.is_empty() || to.is_empty() {
        return false;
    }
    let from = seq.participant(from, None, false);
    let to = seq.participant(to, None, false);
    seq.messages.push(Message {
        from,
        to,
        text,
        kind,
    });
    true
}

fn parse_sequence(text: &str) -> Option<Seq> {
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let first = lines.next()?;
    if !first.eq_ignore_ascii_case("sequenceDiagram") {
        return None;
    }
    let mut seq = Seq {
        participants: Vec::new(),
        messages: Vec::new(),
    };
    for line in lines {
        if line.starts_with("%%") {
            continue;
        }
        if let Some(rest) = keyword_rest(line, "participant") {
            add_participant(&mut seq, rest, false);
            continue;
        }
        if let Some(rest) = keyword_rest(line, "actor") {
            add_participant(&mut seq, rest, true);
            continue;
        }
        if line
            .get(..10)
            .is_some_and(|word| word.eq_ignore_ascii_case("autonumber"))
        {
            continue;
        }
        // Notes, activation and loop/alt/opt blocks carry no message: they are
        // ignored here, while the messages inside them are still read.
        parse_message(&mut seq, line);
    }
    Some(seq)
}

#[cfg(windows)]
use windows::Foundation::Numerics::Vector2;

#[cfg(windows)]
use crate::config::{Rgba, Theme};
#[cfg(windows)]
use crate::layout::RectF;
#[cfg(windows)]
use crate::ui::painter::{Align, Painter, TextStyle};

#[cfg(windows)]
#[derive(Clone, Copy, Debug)]
struct NodeBox {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    text_w: f32,
    text_h: f32,
}

/// Draws `diagram` with its top at `y` before `scroll` is taken off, and
/// returns the height it needs. Same scroll convention as `markdown::draw`.
#[cfg(windows)]
pub fn draw(
    p: &mut Painter,
    x: f32,
    y: f32,
    width: f32,
    diagram: &Diagram,
    base_size: f32,
    scroll: f32,
) -> f32 {
    match diagram {
        Diagram::Flowchart(flow) => draw_flow(p, x, y, width, flow, base_size, scroll),
        Diagram::Sequence(seq) => draw_sequence(p, x, y, width, seq, base_size, scroll),
    }
}

#[cfg(windows)]
fn node_text_style(base_size: f32, theme: &Theme) -> TextStyle {
    TextStyle {
        size: base_size,
        color: theme.text,
        align: Align::Center,
        ellipsis: false,
        unscaled: true,
        ..TextStyle::default()
    }
}

#[cfg(windows)]
fn measure_flow(
    p: &Painter,
    flow: &Flow,
    label_cap: f32,
    base_size: f32,
    theme: &Theme,
) -> Vec<NodeBox> {
    let style = node_text_style(base_size, theme);
    flow.nodes
        .iter()
        .map(|node| {
            let (text_w, text_h) = p.wrapped_size(&node.label, label_cap, &style);
            NodeBox {
                x: 0.0,
                y: 0.0,
                w: (text_w + 20.0).max(64.0),
                h: (text_h + 14.0).max(30.0),
                text_w,
                text_h,
            }
        })
        .collect()
}

/// Longest distance from a node without incoming edges. Back edges of a cycle
/// are ignored; the rest still gets a stable rank.
#[cfg(windows)]
fn flow_ranks(flow: &Flow) -> Vec<Vec<usize>> {
    let count = flow.nodes.len();
    if count == 0 {
        return Vec::new();
    }
    let mut incoming = vec![Vec::new(); count];
    for edge in &flow.edges {
        if edge.from < count && edge.to < count {
            incoming[edge.to].push(edge.from);
        }
    }
    let mut state = vec![0u8; count];
    let mut rank = vec![0usize; count];
    struct Frame {
        node: usize,
        next: usize,
        best: usize,
    }
    for start in 0..count {
        if state[start] != 0 {
            continue;
        }
        state[start] = 1;
        let mut stack = vec![Frame {
            node: start,
            next: 0,
            best: 0,
        }];
        while !stack.is_empty() {
            let frame = stack.last_mut().unwrap();
            if frame.next < incoming[frame.node].len() {
                let from = incoming[frame.node][frame.next];
                frame.next += 1;
                match state[from] {
                    1 => {}
                    2 => {
                        let candidate = rank[from] + 1;
                        let frame = stack.last_mut().unwrap();
                        frame.best = frame.best.max(candidate);
                    }
                    _ => {
                        state[from] = 1;
                        stack.push(Frame {
                            node: from,
                            next: 0,
                            best: 0,
                        });
                    }
                }
                continue;
            }
            let done = stack.pop().unwrap();
            state[done.node] = 2;
            rank[done.node] = done.best;
            if let Some(parent) = stack.last_mut() {
                parent.best = parent.best.max(done.best + 1);
            }
        }
    }
    let highest = rank.iter().copied().max().unwrap_or(0);
    let mut groups = vec![Vec::new(); highest + 1];
    for (node, rank) in rank.into_iter().enumerate() {
        groups[rank].push(node);
    }
    groups
}

#[cfg(windows)]
fn flow_needed(flow: &Flow, groups: &[Vec<usize>], boxes: &[NodeBox]) -> f32 {
    match flow.direction {
        Direction::TD | Direction::TB | Direction::BT => groups
            .iter()
            .map(|group| {
                group.iter().map(|&i| boxes[i].w).sum::<f32>()
                    + 18.0 * group.len().saturating_sub(1) as f32
            })
            .fold(0.0, f32::max),
        Direction::LR | Direction::RL => {
            let mut total = 0.0;
            for (index, group) in groups.iter().enumerate() {
                total += group.iter().map(|&i| boxes[i].w).fold(0.0, f32::max);
                if index + 1 < groups.len() {
                    total += 34.0;
                }
            }
            total
        }
    }
}

#[cfg(windows)]
fn layout_vertical(groups: &[Vec<usize>], boxes: &mut [NodeBox], width: f32) -> f32 {
    let mut y = 0.0;
    for (index, group) in groups.iter().enumerate() {
        let rank_h = group.iter().map(|&i| boxes[i].h).fold(0.0, f32::max);
        let row_w = group.iter().map(|&i| boxes[i].w).sum::<f32>()
            + 18.0 * group.len().saturating_sub(1) as f32;
        let mut x = (width - row_w) / 2.0;
        for &node in group {
            boxes[node].x = x;
            boxes[node].y = y;
            x += boxes[node].w + 18.0;
        }
        y += rank_h;
        if index + 1 < groups.len() {
            y += 34.0;
        }
    }
    y
}

#[cfg(windows)]
fn layout_horizontal(
    groups: &[Vec<usize>],
    boxes: &mut [NodeBox],
    width: f32,
    reverse: bool,
) -> f32 {
    let mut column_widths = Vec::with_capacity(groups.len());
    let mut total_h: f32 = 0.0;
    for group in groups {
        column_widths.push(group.iter().map(|&i| boxes[i].w).fold(0.0, f32::max));
        let column_h = group.iter().map(|&i| boxes[i].h).sum::<f32>()
            + 18.0 * group.len().saturating_sub(1) as f32;
        total_h = total_h.max(column_h);
    }
    let total_w = column_widths.iter().sum::<f32>() + 34.0 * groups.len().saturating_sub(1) as f32;
    let start_x = if total_w < width {
        (width - total_w) / 2.0
    } else {
        0.0
    };
    let mut x = start_x;
    for (index, group) in groups.iter().enumerate() {
        let column_h = group.iter().map(|&i| boxes[i].h).sum::<f32>()
            + 18.0 * group.len().saturating_sub(1) as f32;
        let mut y = (total_h - column_h) / 2.0;
        for &node in group {
            boxes[node].x = x;
            boxes[node].y = y;
            y += boxes[node].h + 18.0;
        }
        x += column_widths[index];
        if index + 1 < groups.len() {
            x += 34.0;
        }
    }
    if reverse {
        for node in boxes.iter_mut() {
            node.x = start_x + total_w - (node.x - start_x) - node.w;
        }
    }
    total_h
}

#[cfg(windows)]
fn layout_flow(
    p: &Painter,
    flow: &Flow,
    width: f32,
    base_size: f32,
    theme: &Theme,
) -> (Vec<NodeBox>, f32) {
    if flow.nodes.is_empty() {
        return (Vec::new(), 0.0);
    }
    let groups: Vec<Vec<usize>> = flow_ranks(flow)
        .into_iter()
        .filter(|group| !group.is_empty())
        .collect();
    let mut label_cap = (width - 16.0).min(240.0).max(1.0);
    let mut boxes = measure_flow(p, flow, label_cap, base_size, theme);
    for _ in 0..6 {
        let needed = flow_needed(flow, &groups, &boxes);
        if needed <= width || label_cap <= 24.0 {
            break;
        }
        let next = (label_cap * (width / needed.max(1.0)).max(0.2)).max(24.0);
        if (label_cap - next).abs() < 0.5 {
            break;
        }
        label_cap = next;
        boxes = measure_flow(p, flow, label_cap, base_size, theme);
    }
    let total_h = match flow.direction {
        Direction::TD | Direction::TB => layout_vertical(&groups, &mut boxes, width),
        Direction::BT => {
            let total = layout_vertical(&groups, &mut boxes, width);
            for node in &mut boxes {
                node.y = total - node.y - node.h;
            }
            total
        }
        Direction::LR => layout_horizontal(&groups, &mut boxes, width, false),
        Direction::RL => layout_horizontal(&groups, &mut boxes, width, true),
    };
    (boxes, total_h)
}

#[cfg(windows)]
fn edge_ends(
    direction: Direction,
    from: &NodeBox,
    to: &NodeBox,
    same_rank: bool,
) -> (Vector2, Vector2) {
    if same_rank {
        return match direction {
            Direction::LR | Direction::RL => (
                Vector2 {
                    x: from.x + from.w / 2.0,
                    y: from.y + from.h,
                },
                Vector2 {
                    x: to.x + to.w / 2.0,
                    y: to.y,
                },
            ),
            _ => (
                Vector2 {
                    x: from.x + from.w,
                    y: from.y + from.h / 2.0,
                },
                Vector2 {
                    x: to.x,
                    y: to.y + to.h / 2.0,
                },
            ),
        };
    }
    match direction {
        Direction::TD | Direction::TB => (
            Vector2 {
                x: from.x + from.w / 2.0,
                y: from.y + from.h,
            },
            Vector2 {
                x: to.x + to.w / 2.0,
                y: to.y,
            },
        ),
        Direction::BT => (
            Vector2 {
                x: from.x + from.w / 2.0,
                y: from.y,
            },
            Vector2 {
                x: to.x + to.w / 2.0,
                y: to.y + to.h,
            },
        ),
        Direction::LR => (
            Vector2 {
                x: from.x + from.w,
                y: from.y + from.h / 2.0,
            },
            Vector2 {
                x: to.x,
                y: to.y + to.h / 2.0,
            },
        ),
        Direction::RL => (
            Vector2 {
                x: from.x,
                y: from.y + from.h / 2.0,
            },
            Vector2 {
                x: to.x + to.w,
                y: to.y + to.h / 2.0,
            },
        ),
    }
}

#[cfg(windows)]
fn edge_points(
    direction: Direction,
    from: &NodeBox,
    to: &NodeBox,
    self_edge: bool,
) -> Vec<Vector2> {
    if self_edge {
        let start = Vector2 {
            x: from.x + from.w,
            y: from.y + from.h * 0.35,
        };
        let end = Vector2 {
            x: from.x + from.w,
            y: from.y + from.h * 0.65,
        };
        return vec![
            start,
            Vector2 {
                x: from.x + from.w + 24.0,
                y: start.y,
            },
            Vector2 {
                x: from.x + from.w + 24.0,
                y: end.y,
            },
            end,
        ];
    }
    let same_rank = match direction {
        Direction::TD | Direction::TB | Direction::BT => (from.y - to.y).abs() < 0.5,
        Direction::LR | Direction::RL => (from.x - to.x).abs() < 0.5,
    };
    let (start, end) = edge_ends(direction, from, to, same_rank);
    match direction {
        Direction::TD | Direction::TB | Direction::BT => {
            let middle = (start.y + end.y) / 2.0;
            vec![
                start,
                Vector2 {
                    x: start.x,
                    y: middle,
                },
                Vector2 {
                    x: end.x,
                    y: middle,
                },
                end,
            ]
        }
        Direction::LR | Direction::RL => {
            let middle = (start.x + end.x) / 2.0;
            vec![
                start,
                Vector2 {
                    x: middle,
                    y: start.y,
                },
                Vector2 {
                    x: middle,
                    y: end.y,
                },
                end,
            ]
        }
    }
}

#[cfg(windows)]
fn stroke_dashed(p: &mut Painter, points: &[Vector2], width: f32, color: Rgba) {
    for segment in points.windows(2) {
        let dx = segment[1].x - segment[0].x;
        let dy = segment[1].y - segment[0].y;
        let length = (dx * dx + dy * dy).sqrt();
        if length <= 0.01 {
            continue;
        }
        let ux = dx / length;
        let uy = dy / length;
        let mut at = 0.0;
        while at < length {
            let end = (at + 5.0).min(length);
            p.stroke(
                &[
                    Vector2 {
                        x: segment[0].x + ux * at,
                        y: segment[0].y + uy * at,
                    },
                    Vector2 {
                        x: segment[0].x + ux * end,
                        y: segment[0].y + uy * end,
                    },
                ],
                width,
                color,
            );
            at = end + 4.0;
        }
    }
}

#[cfg(windows)]
fn draw_head(p: &mut Painter, head: Head, tip: Vector2, from: Vector2, color: Rgba) {
    if head == Head::None {
        return;
    }
    let dx = tip.x - from.x;
    let dy = tip.y - from.y;
    let length = (dx * dx + dy * dy).sqrt();
    if length < 0.01 {
        return;
    }
    match head {
        Head::None => {}
        Head::Arrow => {
            let ux = dx / length;
            let uy = dy / length;
            let size = 7.0;
            let base_x = tip.x - ux * size;
            let base_y = tip.y - uy * size;
            let side_x = -uy * size * 0.55;
            let side_y = ux * size * 0.55;
            p.fill_polygon(
                &[
                    tip,
                    Vector2 {
                        x: base_x + side_x,
                        y: base_y + side_y,
                    },
                    Vector2 {
                        x: base_x - side_x,
                        y: base_y - side_y,
                    },
                ],
                color,
            );
        }
        Head::Circle => p.circle(tip.x, tip.y, 3.5, color),
        Head::Cross => {
            p.stroke(
                &[
                    Vector2 {
                        x: tip.x - 3.5,
                        y: tip.y - 3.5,
                    },
                    Vector2 {
                        x: tip.x + 3.5,
                        y: tip.y + 3.5,
                    },
                ],
                1.4,
                color,
            );
            p.stroke(
                &[
                    Vector2 {
                        x: tip.x - 3.5,
                        y: tip.y + 3.5,
                    },
                    Vector2 {
                        x: tip.x + 3.5,
                        y: tip.y - 3.5,
                    },
                ],
                1.4,
                color,
            );
        }
    }
}

#[cfg(windows)]
fn first_distinct(points: &[Vector2], from_start: bool) -> Vector2 {
    if from_start {
        let first = points[0];
        points
            .iter()
            .skip(1)
            .find(|point| (point.x - first.x).abs() > 0.1 || (point.y - first.y).abs() > 0.1)
            .copied()
            .unwrap_or(first)
    } else {
        let last = *points.last().unwrap();
        points
            .iter()
            .rev()
            .skip(1)
            .find(|point| (point.x - last.x).abs() > 0.1 || (point.y - last.y).abs() > 0.1)
            .copied()
            .unwrap_or(last)
    }
}

#[cfg(windows)]
fn polyline_midpoint(points: &[Vector2]) -> Vector2 {
    let mut total = 0.0;
    for segment in points.windows(2) {
        total +=
            ((segment[1].x - segment[0].x).powi(2) + (segment[1].y - segment[0].y).powi(2)).sqrt();
    }
    let mut left = total / 2.0;
    for segment in points.windows(2) {
        let dx = segment[1].x - segment[0].x;
        let dy = segment[1].y - segment[0].y;
        let length = (dx * dx + dy * dy).sqrt();
        if left <= length && length > 0.0 {
            return Vector2 {
                x: segment[0].x + dx * (left / length),
                y: segment[0].y + dy * (left / length),
            };
        }
        left -= length;
    }
    *points.last().unwrap()
}

#[cfg(windows)]
fn draw_flow_node(
    p: &mut Painter,
    bounds: &NodeBox,
    node: &FlowNode,
    base_size: f32,
    theme: &Theme,
) {
    let fill = Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0x1A);
    let stroke = Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0xAA);
    let rect = RectF {
        x: bounds.x,
        y: bounds.y,
        w: bounds.w,
        h: bounds.h,
    };
    let polygon = |points: &[Vector2]| {
        let mut closed = points.to_vec();
        closed.push(points[0]);
        closed
    };
    match node.shape {
        Shape::Rect => {
            p.round_rect(rect, 5.0, fill);
            p.round_rect_stroke(rect, 5.0, 1.2, stroke);
        }
        Shape::Round => {
            let radius = (bounds.h * 0.35).min(16.0);
            p.round_rect(rect, radius, fill);
            p.round_rect_stroke(rect, radius, 1.2, stroke);
        }
        Shape::Circle => {
            let radius = bounds.h / 2.0;
            p.round_rect(rect, radius, fill);
            p.round_rect_stroke(rect, radius, 1.2, stroke);
        }
        Shape::Diamond => {
            let points = [
                Vector2 {
                    x: bounds.x + bounds.w / 2.0,
                    y: bounds.y,
                },
                Vector2 {
                    x: bounds.x + bounds.w,
                    y: bounds.y + bounds.h / 2.0,
                },
                Vector2 {
                    x: bounds.x + bounds.w / 2.0,
                    y: bounds.y + bounds.h,
                },
                Vector2 {
                    x: bounds.x,
                    y: bounds.y + bounds.h / 2.0,
                },
            ];
            p.fill_polygon(&points, fill);
            p.stroke(&polygon(&points), 1.2, stroke);
        }
        Shape::Subroutine => {
            p.round_rect(rect, 4.0, fill);
            p.round_rect_stroke(rect, 4.0, 1.2, stroke);
            for inset in [6.0, (bounds.w - 6.0).max(6.0)] {
                p.stroke(
                    &[
                        Vector2 {
                            x: bounds.x + inset,
                            y: bounds.y + 2.0,
                        },
                        Vector2 {
                            x: bounds.x + inset,
                            y: bounds.y + bounds.h - 2.0,
                        },
                    ],
                    1.0,
                    stroke,
                );
            }
        }
        Shape::Cylinder => {
            p.round_rect(rect, 7.0, fill);
            p.round_rect_stroke(rect, 7.0, 1.2, stroke);
            for inset in [5.0, (bounds.h - 5.0).max(5.0)] {
                p.stroke(
                    &[
                        Vector2 {
                            x: bounds.x + 3.0,
                            y: bounds.y + inset,
                        },
                        Vector2 {
                            x: bounds.x + bounds.w - 3.0,
                            y: bounds.y + inset,
                        },
                    ],
                    1.0,
                    stroke,
                );
            }
        }
        Shape::Asymmetric => {
            let points = [
                Vector2 {
                    x: bounds.x,
                    y: bounds.y,
                },
                Vector2 {
                    x: bounds.x + bounds.w - 10.0,
                    y: bounds.y,
                },
                Vector2 {
                    x: bounds.x + bounds.w,
                    y: bounds.y + bounds.h / 2.0,
                },
                Vector2 {
                    x: bounds.x + bounds.w - 10.0,
                    y: bounds.y + bounds.h,
                },
                Vector2 {
                    x: bounds.x,
                    y: bounds.y + bounds.h,
                },
            ];
            p.fill_polygon(&points, fill);
            p.stroke(&polygon(&points), 1.2, stroke);
        }
        Shape::Parallelogram => {
            let points = [
                Vector2 {
                    x: bounds.x + 10.0,
                    y: bounds.y,
                },
                Vector2 {
                    x: bounds.x + bounds.w,
                    y: bounds.y,
                },
                Vector2 {
                    x: bounds.x + bounds.w - 10.0,
                    y: bounds.y + bounds.h,
                },
                Vector2 {
                    x: bounds.x,
                    y: bounds.y + bounds.h,
                },
            ];
            p.fill_polygon(&points, fill);
            p.stroke(&polygon(&points), 1.2, stroke);
        }
        Shape::ParallelogramAlt => {
            let points = [
                Vector2 {
                    x: bounds.x,
                    y: bounds.y,
                },
                Vector2 {
                    x: bounds.x + bounds.w - 10.0,
                    y: bounds.y,
                },
                Vector2 {
                    x: bounds.x + bounds.w,
                    y: bounds.y + bounds.h,
                },
                Vector2 {
                    x: bounds.x + 10.0,
                    y: bounds.y + bounds.h,
                },
            ];
            p.fill_polygon(&points, fill);
            p.stroke(&polygon(&points), 1.2, stroke);
        }
    }
    if !node.label.is_empty() {
        let style = node_text_style(base_size, theme);
        p.text(
            &node.label,
            RectF {
                x: bounds.x + (bounds.w - bounds.text_w) / 2.0,
                y: bounds.y + (bounds.h - bounds.text_h) / 2.0,
                w: bounds.text_w.max(1.0),
                h: bounds.text_h.max(1.0),
            },
            &style,
        );
    }
}

#[cfg(windows)]
fn draw_edge_label(p: &mut Painter, text: &str, at: Vector2, base_size: f32, theme: &Theme) {
    let style = TextStyle {
        size: (base_size - 1.5).max(9.0),
        color: theme.text,
        align: Align::Center,
        ellipsis: false,
        unscaled: true,
        ..TextStyle::default()
    };
    let (text_w, text_h) = p.wrapped_size(text, 160.0, &style);
    let rect = RectF {
        x: at.x - (text_w + 8.0) / 2.0,
        y: at.y - (text_h + 4.0) / 2.0,
        w: text_w + 8.0,
        h: text_h + 4.0,
    };
    p.round_rect(
        rect,
        3.0,
        Rgba(theme.text.0, theme.text.1, theme.text.2, 0x10),
    );
    p.text(
        text,
        RectF {
            x: rect.x + 4.0,
            y: rect.y + 2.0,
            w: text_w.max(1.0),
            h: text_h.max(1.0),
        },
        &style,
    );
}

#[cfg(windows)]
fn draw_flow(
    p: &mut Painter,
    x: f32,
    y: f32,
    width: f32,
    flow: &Flow,
    base_size: f32,
    scroll: f32,
) -> f32 {
    let theme = p.theme.clone();
    let (boxes, total_h) = layout_flow(p, flow, width, base_size, &theme);
    if boxes.is_empty() {
        return 0.0;
    }
    let top = y - scroll;
    let edge_color = Rgba(theme.subtext.0, theme.subtext.1, theme.subtext.2, 0xCC);
    for edge in &flow.edges {
        let (Some(from), Some(to)) = (boxes.get(edge.from), boxes.get(edge.to)) else {
            continue;
        };
        let points = edge_points(flow.direction, from, to, edge.from == edge.to);
        let width = match edge.line {
            LineStyle::Thick => 2.6,
            _ => 1.4,
        };
        if edge.line == LineStyle::Dotted {
            stroke_dashed(p, &points, width, edge_color);
        } else {
            p.stroke(&points, width, edge_color);
        }
        if edge.start != Head::None {
            let from = first_distinct(&points, true);
            draw_head(p, edge.start, points[0], from, edge_color);
        }
        if edge.end != Head::None {
            let from = first_distinct(&points, false);
            draw_head(p, edge.end, *points.last().unwrap(), from, edge_color);
        }
    }
    for (index, node) in flow.nodes.iter().enumerate() {
        let mut bounds = boxes[index];
        bounds.x += x;
        bounds.y += top;
        draw_flow_node(p, &bounds, node, base_size, &theme);
    }
    for edge in &flow.edges {
        let Some(label) = edge.label.as_deref().filter(|label| !label.is_empty()) else {
            continue;
        };
        let (Some(from), Some(to)) = (boxes.get(edge.from), boxes.get(edge.to)) else {
            continue;
        };
        let points = edge_points(flow.direction, from, to, edge.from == edge.to);
        let mut middle = polyline_midpoint(&points);
        middle.x += x;
        middle.y += top;
        draw_edge_label(p, label, middle, base_size, &theme);
    }
    total_h
}

#[cfg(windows)]
fn draw_sequence(
    p: &mut Painter,
    x: f32,
    y: f32,
    width: f32,
    seq: &Seq,
    base_size: f32,
    scroll: f32,
) -> f32 {
    if seq.participants.is_empty() {
        return 0.0;
    }
    let theme = p.theme.clone();
    let count = seq.participants.len();
    let column_w = (width / count as f32).max(30.0);
    let centers: Vec<f32> = (0..count)
        .map(|index| x + column_w * (index as f32 + 0.5))
        .collect();
    let header_style = node_text_style(base_size, &theme);
    let mut header_h: f32 = 30.0;
    for participant in &seq.participants {
        let box_w = (column_w - 8.0).max(28.0);
        let text_w = (box_w - 12.0).max(1.0);
        let (_, text_h) = p.wrapped_size(&participant.label, text_w, &header_style);
        header_h = header_h.max(text_h + 14.0);
    }
    let message_style = TextStyle {
        size: (base_size - 0.5).max(9.0),
        color: theme.text,
        align: Align::Center,
        ellipsis: false,
        unscaled: true,
        ..TextStyle::default()
    };
    let mut rows = Vec::with_capacity(seq.messages.len());
    for message in &seq.messages {
        let from_x = centers.get(message.from).copied().unwrap_or(x);
        let to_x = centers.get(message.to).copied().unwrap_or(x);
        let self_message = message.from == message.to;
        let wrap_w = if self_message {
            (column_w * 1.2).clamp(60.0, 180.0)
        } else {
            (to_x - from_x).abs().clamp(60.0, 240.0)
        };
        let (_, text_h) = p.wrapped_size(&message.text, wrap_w, &message_style);
        let label_h = text_h.max(message_style.size * 1.25);
        rows.push((
            label_h + 10.0 + if self_message { 8.0 } else { 0.0 },
            label_h,
            wrap_w,
        ));
    }
    let total_h = header_h + 8.0 + rows.iter().map(|row| row.0).sum::<f32>() + 4.0;
    let top = y - scroll;
    let line_color = Rgba(theme.subtext.0, theme.subtext.1, theme.subtext.2, 0xCC);
    let lifeline_color = Rgba(theme.subtext.0, theme.subtext.1, theme.subtext.2, 0x66);
    for center in &centers {
        stroke_dashed(
            p,
            &[
                Vector2 {
                    x: *center,
                    y: top + header_h,
                },
                Vector2 {
                    x: *center,
                    y: top + total_h,
                },
            ],
            1.0,
            lifeline_color,
        );
    }
    let fill = Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0x1A);
    let stroke = Rgba(theme.accent.0, theme.accent.1, theme.accent.2, 0xAA);
    for (index, participant) in seq.participants.iter().enumerate() {
        let box_w = (column_w - 8.0).max(28.0);
        let rect = RectF {
            x: centers[index] - box_w / 2.0,
            y: top,
            w: box_w,
            h: header_h,
        };
        p.round_rect(rect, 5.0, fill);
        p.round_rect_stroke(rect, 5.0, 1.2, stroke);
        let text_w = (box_w - 12.0).max(1.0);
        let (_, text_h) = p.wrapped_size(&participant.label, text_w, &header_style);
        p.text(
            &participant.label,
            RectF {
                x: rect.x + 6.0,
                y: rect.y + (header_h - text_h) / 2.0,
                w: text_w,
                h: text_h.max(1.0),
            },
            &header_style,
        );
    }
    let mut message_y = top + header_h + 8.0;
    for (message, (row_h, label_h, wrap_w)) in seq.messages.iter().zip(rows.iter().copied()) {
        let from_x = centers.get(message.from).copied().unwrap_or(x);
        let to_x = centers.get(message.to).copied().unwrap_or(x);
        let self_message = message.from == message.to;
        let arrow_y = message_y + label_h + 5.0;
        let label_center = if self_message {
            from_x + 18.0
        } else {
            (from_x + to_x) / 2.0
        };
        p.text(
            &message.text,
            RectF {
                x: label_center - wrap_w / 2.0,
                y: message_y,
                w: wrap_w,
                h: label_h,
            },
            &message_style,
        );
        let dashed = matches!(
            message.kind,
            MessageKind::DottedArrow | MessageKind::DottedLine | MessageKind::DottedCross
        );
        let head = match message.kind {
            MessageKind::SolidArrow | MessageKind::DottedArrow => Head::Arrow,
            MessageKind::SolidCross | MessageKind::DottedCross => Head::Cross,
            MessageKind::SolidLine | MessageKind::DottedLine => Head::None,
        };
        if self_message {
            let points = [
                Vector2 {
                    x: from_x,
                    y: arrow_y,
                },
                Vector2 {
                    x: from_x + 30.0,
                    y: arrow_y,
                },
                Vector2 {
                    x: from_x + 30.0,
                    y: arrow_y + 8.0,
                },
                Vector2 {
                    x: from_x,
                    y: arrow_y + 8.0,
                },
            ];
            if dashed {
                stroke_dashed(p, &points, 1.4, line_color);
            } else {
                p.stroke(&points, 1.4, line_color);
            }
            draw_head(p, head, points[3], points[2], line_color);
        } else {
            let points = [
                Vector2 {
                    x: from_x,
                    y: arrow_y,
                },
                Vector2 {
                    x: to_x,
                    y: arrow_y,
                },
            ];
            if dashed {
                stroke_dashed(p, &points, 1.4, line_color);
            } else {
                p.stroke(&points, 1.4, line_color);
            }
            draw_head(p, head, points[1], points[0], line_color);
        }
        message_y += row_h;
    }
    total_h
}
#[cfg(test)]
mod tests {
    use super::*;

    fn flow(text: &str) -> Flow {
        match parse(text) {
            Some(Diagram::Flowchart(flow)) => flow,
            _ => panic!("flowchart"),
        }
    }

    fn sequence(text: &str) -> Seq {
        match parse(text) {
            Some(Diagram::Sequence(seq)) => seq,
            _ => panic!("sequence"),
        }
    }

    #[test]
    fn flowchart_reads_the_handover_example() {
        let flow = flow(
            "flowchart TD
    Input[既存引継ぎ資料<br/>PDF / Excel / PPT / テキスト / 画像]
    Pre[\"ライブラリによるテキスト抽出<br/>(PDF / Excel / PPT / テキスト / AI-OCR)\"]
    A[\"① 個人情報・機微情報・主観表現マスキング機能\"]
    Input --> Pre --> A",
        );
        assert_eq!(flow.direction, Direction::TD);
        assert_eq!(flow.nodes.len(), 3);
        assert_eq!(flow.edges.len(), 2);
        assert_eq!(flow.nodes[0].id, "Input");
        assert_eq!(
            flow.nodes[0].label,
            "既存引継ぎ資料\nPDF / Excel / PPT / テキスト / 画像"
        );
        assert_eq!(
            flow.nodes[1].label,
            "ライブラリによるテキスト抽出\n(PDF / Excel / PPT / テキスト / AI-OCR)"
        );
        assert_eq!(
            flow.nodes[2].label,
            "① 個人情報・機微情報・主観表現マスキング機能"
        );
        assert_eq!((flow.edges[0].from, flow.edges[0].to), (0, 1));
        assert_eq!((flow.edges[1].from, flow.edges[1].to), (1, 2));
        assert_eq!(flow.edges[0].end, Head::Arrow);
    }

    #[test]
    fn flowchart_reads_shapes_labels_and_edge_styles() {
        let flow = flow(
            "flowchart LR
 A{Decision?}
 B(Round)
 C((Circle))
 D[[Sub]]
 E[(Cylinder)]
 F>Flag]
 G[/Lean/]
 H[\\Back\\]
 A -->|yes| B
 A -- no --> C
 A ---|plain| D
 A -.-> E
 A ==> F
 A --o G
 A --x H
 A <--> B",
        );
        assert_eq!(flow.nodes.len(), 8);
        let shapes: Vec<_> = flow.nodes.iter().map(|node| node.shape).collect();
        assert_eq!(
            shapes,
            vec![
                Shape::Diamond,
                Shape::Round,
                Shape::Circle,
                Shape::Subroutine,
                Shape::Cylinder,
                Shape::Asymmetric,
                Shape::Parallelogram,
                Shape::ParallelogramAlt,
            ]
        );
        let labels: Vec<_> = flow
            .edges
            .iter()
            .map(|edge| edge.label.as_deref())
            .collect();
        assert_eq!(
            labels,
            vec![
                Some("yes"),
                Some("no"),
                Some("plain"),
                None,
                None,
                None,
                None,
                None,
            ]
        );
        assert_eq!(flow.edges[1].line, LineStyle::Solid);
        assert_eq!(flow.edges[3].line, LineStyle::Dotted);
        assert_eq!(flow.edges[4].line, LineStyle::Thick);
        assert_eq!(flow.edges[5].end, Head::Circle);
        assert_eq!(flow.edges[6].end, Head::Cross);
        assert_eq!(flow.edges[7].start, Head::Arrow);
        assert_eq!(flow.edges[7].end, Head::Arrow);
    }

    #[test]
    fn flowchart_ignores_subgraph_wrappers_and_directives() {
        let flow = flow(
            "graph
 subgraph group1
 A-->B
 end
 classDef warn fill:#f00
 class A warn
 %% a comment
 style B fill:#fff",
        );
        assert_eq!(flow.direction, Direction::TD);
        assert_eq!(flow.nodes.len(), 2);
        assert_eq!(flow.edges.len(), 1);
    }

    #[test]
    fn sequence_reads_participants_messages_and_ignores_controls() {
        let seq = sequence(
            "sequenceDiagram
 participant A as Alice
 actor B as Bob
 A->>B: Hello
 B-->>A: Hi
 A->B: line
 A-->B: dotted
 A-x B: cross
 A--x B: dotted cross
 Note over A: memo
 autonumber
 loop retry
 A->>B: again
 end",
        );
        assert_eq!(seq.participants.len(), 2);
        assert_eq!(seq.participants[0].label, "Alice");
        assert_eq!(seq.participants[1].label, "Bob");
        assert!(!seq.participants[0].actor);
        assert!(seq.participants[1].actor);
        assert_eq!(seq.messages.len(), 7);
        assert_eq!(seq.messages[0].kind, MessageKind::SolidArrow);
        assert_eq!((seq.messages[0].from, seq.messages[0].to), (0, 1));
        assert_eq!(seq.messages[1].kind, MessageKind::DottedArrow);
        assert_eq!((seq.messages[1].from, seq.messages[1].to), (1, 0));
        assert_eq!(seq.messages[2].kind, MessageKind::SolidLine);
        assert_eq!(seq.messages[3].kind, MessageKind::DottedLine);
        assert_eq!(seq.messages[4].kind, MessageKind::SolidCross);
        assert_eq!(seq.messages[5].kind, MessageKind::DottedCross);
        assert_eq!(seq.messages[6].text, "again");
    }

    #[test]
    fn other_diagram_kinds_are_left_to_the_code_block() {
        assert!(parse("gantt\n title A\n").is_none());
        assert!(parse("classDiagram\n A <|-- B\n").is_none());
        assert!(parse("pie\n \"A\" : 1\n").is_none());
        assert!(parse("just some text").is_none());
    }
}

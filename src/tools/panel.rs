//! The Tools tab: files into other formats.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::convert::{self, Kind, Outcome, To};
use super::documents::{self, Engine};
use super::{News, choose, libre};
use crate::config::Rgba;
use crate::controls::system;
use crate::events::AppEvent;
use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId};
use crate::popups::PopupKind;
use crate::shelf::show_in_folder;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{
    Align, Painter, TextStyle, draw_icon_label_button, draw_label_button,
    label_button_width_for,
};
use crate::ui::tooltip::{IconTips, MeasuredTooltip, measure_label};

const GAP: f32 = 8.0;
const PAD: f32 = 14.0;
const RADIUS: f32 = 16.0;
const HEAD: f32 = 20.0;
const BUTTON_H: f32 = 32.0;
const CHIP_H: f32 = 28.0;
const CHIP_PAD: f32 = 13.0;
const TILE_ALPHA: u8 = 0x12;
const BUTTON_ALPHA: u8 = 0x1C;

const GLYPH_FOLDER: char = '\u{E838}';
const GLYPH_FILES: char = '\u{E896}';
const GLYPH_CLOSE: char = '\u{E711}';
const GLYPH_DONE: char = '\u{E73E}';
pub const GLYPH_TROUBLE: char = '\u{E783}';

#[derive(Clone, Debug, PartialEq)]
pub enum ToolAction {
    /// Pick files to convert.
    Choose,
    Convert(To),
    Cancel,
    /// Show what was made in its folder.
    Show,
    /// Put the files away.
    Clear,
    /// Where to get LibreOffice.
    GetLibre,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ToolTip {
    ClearFiles,
}

fn tool_tip_key(tip: ToolTip) -> &'static str {
    match tip {
        ToolTip::ClearFiles => key::TIP_CLEAR_FILES,
    }
}

/// Where the converter is.
#[derive(Default)]
enum Work {
    #[default]
    Empty,
    Ready { kind: Kind, files: Vec<String> },
    Running { job: u64, to: To, part: f32, kind: Kind, files: Vec<String>, stop: Arc<AtomicBool> },
    /// At least one file was made.
    Done(Outcome),
}

#[derive(Default)]
pub struct ToolsPanel {
    work: Work,
    /// What can convert the files there are, if they need one.
    engine: Option<Engine>,
    /// Why the last try didn't work.
    trouble: Option<String>,
    jobs: u64,
    popups: Vec<PopupKind>,
    tips: IconTips<ToolTip>,
}

fn faint(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}

fn file_name(path: &str) -> String {
    Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// "holiday.png", or "4 pictures".
fn called(kind: Kind, files: &[String]) -> String {
    match (files, kind) {
        ([one], _) => file_name(one),
        (many, kind) => i18n::fill(
            match kind {
                Kind::Picture => key::TOOL_COUNT_PICTURES,
                Kind::Sound => key::TOOL_COUNT_SOUNDS,
                Kind::Video => key::TOOL_COUNT_VIDEOS,
                Kind::Document => key::TOOL_COUNT_DOCUMENTS,
                Kind::Pdf => key::TOOL_COUNT_PDFS,
                Kind::Sheet => key::TOOL_COUNT_SHEETS,
                Kind::Slides => key::TOOL_COUNT_SLIDES,
            },
            &[("n", &many.len().to_string())],
        ),
    }
}

/// "Saved as holiday.jpg", or "4 files saved".
fn made_text(made: &[String]) -> String {
    match made {
        [one] => i18n::fill(key::TOOL_SAVED_AS, &[("name", &file_name(one))]),
        many => i18n::fill(key::TOOL_SAVED_COUNT, &[("n", &many.len().to_string())]),
    }
}

/// What to say below it: which weren't converted, if any.
fn rest_text(o: &Outcome) -> String {
    match o.failed.as_slice() {
        [] if o.stopped => i18n::text(key::TOOL_REST_STOPPED).into(),
        [] => i18n::text(key::TOOL_REST_NEXT).into(),
        [one] => i18n::fill(key::TOOL_NOT_CONVERTED_ONE, &[("name", &file_name(one))]),
        many => i18n::fill(
            key::TOOL_NOT_CONVERTED_MORE,
            &[("name", &file_name(&many[0])), ("n", &(many.len() - 1).to_string())],
        ),
    }
}

impl ToolsPanel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes new files in, unless it is busy.
    fn take_files(&mut self, files: &[String]) {
        if matches!(self.work, Work::Running { .. }) {
            self.trouble = Some(i18n::text(key::TOOL_WAIT).into());
            return;
        }
        match convert::together(files) {
            Some((kind, files)) => {
                self.engine = documents::engine(kind);
                self.work = Work::Ready { kind, files };
                self.trouble = None;
            }
            None => self.trouble = Some(i18n::text(key::TOOL_KIND_UNSUPPORTED).into()),
        }
    }

    fn start(&mut self, to: To, ctx: &Ctx) {
        let (kind, files) = match std::mem::take(&mut self.work) {
            Work::Ready { kind, files } => (kind, files),
            other => {
                self.work = other;
                return;
            }
        };
        self.jobs += 1;
        self.trouble = None;
        let stop = convert::start(self.jobs, files.clone(), kind, to, ctx.tx.clone());
        self.work = Work::Running { job: self.jobs, to, part: 0.0, kind, files, stop };
    }

    fn on_progress(&mut self, of: u64, now: f32) -> bool {
        match &mut self.work {
            Work::Running { job, part, .. } if *job == of => {
                *part = now;
                true
            }
            _ => false,
        }
    }

    fn on_converted(&mut self, of: u64, o: &Outcome) -> bool {
        if !matches!(&self.work, Work::Running { job, .. } if *job == of) {
            return false;
        }
        let Work::Running { kind, files, .. } = std::mem::take(&mut self.work) else { return false };
        let note = |glyph, title: &str, detail| PopupKind::Note { glyph, title: title.into(), detail };
        self.trouble = None;
        if !o.made.is_empty() {
            let title = i18n::text(if o.failed.is_empty() { key::TOOL_CONVERTED } else { key::TOOL_NOT_ALL });
            if o.failed.is_empty() {
                self.popups.push(note(GLYPH_DONE, title, made_text(&o.made)));
            } else {
                // Partly failed: easy to miss in the notch, and the
                // user may already have closed the pocket.
                self.popups.push(PopupKind::ToolFailure {
                    title: title.into(),
                    detail: rest_text(o),
                });
            }
            self.work = Work::Done(o.clone());
            return true;
        }
        // Another format may still work. Stopped by hand: no words.
        self.work = Work::Ready { kind, files };
        if !o.stopped {
            self.popups.push(PopupKind::ToolFailure {
                title: i18n::text(key::TOOL_NOT_CONVERTED).into(),
                detail: o.why.clone(),
            });
            self.trouble = Some(o.why.clone());
        }
        true
    }


    fn draw_convert(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let ToolsPanel { work, engine, trouble, tips, .. } = self;
        let theme = p.theme.clone();
        head(p, r, i18n::text(key::TOOL_CONVERT_FILES));
        let all = r.inset(PAD);
        let inner = RectF { y: all.y + HEAD + 8.0, h: all.h - HEAD - 8.0, ..all };
        let name = TextStyle { size: 13.0, weight: 600, color: theme.text, ..TextStyle::default() };
        let soft = TextStyle { size: 12.0, color: theme.subtext, ..TextStyle::default() };
        let line = |n: f32| RectF { y: inner.y + n, h: 18.0, ..inner };
        let foot = RectF { y: inner.y + inner.h - BUTTON_H, h: BUTTON_H, ..inner };
        let trouble = trouble.as_deref();
        match &*work {
            Work::Empty => {
                p.icon(GLYPH_FILES, RectF { h: 30.0, ..inner }, 20.0, theme.subtext);
                let mid = TextStyle { align: Align::Center, ..soft };
                p.text(trouble.unwrap_or_else(|| i18n::text(key::TOOL_DROP)), line(34.0), &mid);
                let w = label_button_width_for(p, i18n::text(key::TOOL_CHOOSE_FILES), &button_style(), 10.0, false);
                button(p, RectF { x: foot.x + (foot.w - w) / 2.0, w, ..foot }, None, i18n::text(key::TOOL_CHOOSE_FILES), ToolAction::Choose, hits);
            }
            Work::Ready { kind, files } => {
                corner(p, r, GLYPH_CLOSE, 11.0, ToolAction::Clear, hits, tips);
                p.text(&called(*kind, files), line(0.0), &name);
                let missing = kind.is_document() && engine.is_none();
                let hint = i18n::text(match kind {
                    Kind::Pdf if missing => key::TOOL_HINT_PDF_OFFICE,
                    _ if missing => key::TOOL_HINT_OFFICE,
                    Kind::Picture if files.len() > 1 => key::TOOL_HINT_PICTURES_PDF,
                    _ => key::TOOL_HINT_MAKE,
                });
                p.text(trouble.unwrap_or(hint), line(20.0), &soft);
                let (mut x, mut y) = (inner.x, inner.y + 46.0);
                let offers = convert::offers(*kind, files, *engine).into_iter().map(|to| (to.label(), ToolAction::Convert(to)));
                for (label, action) in offers.chain(missing.then_some((i18n::text(key::TOOL_GET_LIBRE), ToolAction::GetLibre))) {
                    let w = label_button_width_for(p, label, &name, CHIP_PAD, false);
                    if x + w > inner.x + inner.w {
                        (x, y) = (inner.x, y + CHIP_H + 6.0);
                    }
                    button(p, RectF { x, y, w, h: CHIP_H }, None, label, action, hits);
                    x += w + 6.0;
                }
            }
            Work::Running { to, part, kind, files, .. } => {
                p.text(&called(*kind, files), line(0.0), &name);
                let how_far = i18n::fill(key::TOOL_TO_PROGRESS, &[("format", to.label()), ("n", &((part * 100.0) as u32).to_string())]);
                p.text(trouble.unwrap_or(&how_far), line(20.0), &soft);
                p.progress(RectF { y: inner.y + 44.0, h: 6.0, ..inner }, *part, theme.accent);
                let w = label_button_width_for(p, i18n::text(key::MEMO_CANCEL), &button_style(), 10.0, false);
                button(p, RectF { w, ..foot }, None, i18n::text(key::MEMO_CANCEL), ToolAction::Cancel, hits);
            }
            Work::Done(o) => {
                corner(p, r, GLYPH_CLOSE, 11.0, ToolAction::Clear, hits, tips);
                p.text(&made_text(&o.made), line(0.0), &name);
                p.text(trouble.unwrap_or(&rest_text(o)), line(20.0), &soft);
                let w = (foot.w - GAP) / 2.0;
                button(p, RectF { w, ..foot }, Some(GLYPH_FOLDER), i18n::text(key::TOOL_SHOW_IT), ToolAction::Show, hits);
                button(p, RectF { x: foot.x + w + GAP, w, ..foot }, None, i18n::text(key::TOOL_MORE_FILES), ToolAction::Choose, hits);
            }
        }
    }
}

/// A picture in the middle of `r`, whole.
pub fn fitted(px: (u32, u32), r: RectF) -> RectF {
    let (w, h) = (px.0.max(1) as f32, px.1.max(1) as f32);
    let k = (r.w / w).min(r.h / h);
    RectF { x: r.x + (r.w - w * k) / 2.0, y: r.y + (r.h - h * k) / 2.0, w: w * k, h: h * k }
}

fn head(p: &mut Painter, r: RectF, title: &str) {
    let theme = p.theme.clone();
    p.round_rect(r, RADIUS, faint(theme.text, TILE_ALPHA));
    let st = TextStyle { size: 12.5, weight: 600, color: theme.text, ..TextStyle::default() };
    let inner = r.inset(PAD);
    p.text(title, RectF { w: inner.w - 26.0, h: HEAD, ..inner }, &st);
}

/// A small button in a tile's top right corner.
fn corner(
    p: &mut Painter,
    r: RectF,
    glyph: char,
    size: f32,
    a: ToolAction,
    hits: &mut Vec<HitRegion>,
    tips: &mut IconTips<ToolTip>,
) {
    let b = RectF { x: r.x + r.w - PAD - 22.0, y: r.y + PAD - 3.0, w: 26.0, h: 26.0 };
    let color = p.theme.subtext;
    p.icon(glyph, b, size, color);
    hits.push(HitRegion { rect: b, action: Action::Tool(a), drag: false });
    tips.push(b, ToolTip::ClearFiles);
}

fn button_style() -> TextStyle {
    TextStyle {
        size: 12.5,
        weight: 600,
        align: Align::Center,
        ..TextStyle::default()
    }
}

fn button(p: &mut Painter, r: RectF, glyph: Option<char>, label: &str, a: ToolAction, hits: &mut Vec<HitRegion>) {
    let theme = p.theme.clone();
    p.round_rect(r, r.h / 2.0, faint(theme.text, BUTTON_ALPHA));
    let st = TextStyle {
        color: theme.text,
        ..button_style()
    };
    match glyph {
        Some(g) => draw_icon_label_button(p, r, g, label, &st, 14.0, theme.text),
        None => draw_label_button(p, r, label, &st),
    }
    hits.push(HitRegion { rect: r, action: Action::Tool(a), drag: false });
}

impl Panel for ToolsPanel {
    fn id(&self) -> PanelId {
        PanelId::Tools
    }

    fn on_open(&mut self, _ctx: &mut Ctx) {
        // An Office may have come since.
        if let Work::Ready { kind, .. } = &self.work {
            self.engine = documents::engine(*kind);
        }
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.trouble = None;
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.tips.clear();
        self.draw_convert(p, area, hits);
    }

    fn on_hover(&mut self, x: f32, y: f32, _ctx: &mut Ctx) -> bool {
        self.tips.hover(x, y)
    }

    fn hover_tooltip(&self, p: &Painter, max_w: f32) -> Option<MeasuredTooltip> {
        measure_label(p, i18n::text(tool_tip_key(self.tips.current()?)), max_w)
    }

    fn on_leave(&mut self) -> bool {
        self.tips.leave()
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Tool(a) = a else { return false };
        match a {
            ToolAction::Choose => choose::choose(ctx.tx.clone()),
            ToolAction::Convert(to) => self.start(*to, ctx),
            ToolAction::Cancel => {
                if let Work::Running { stop, .. } = &self.work {
                    stop.store(true, Ordering::Relaxed);
                }
            }
            ToolAction::Show => {
                if let Work::Done(o) = &self.work {
                    if let Some(f) = o.made.first() {
                        show_in_folder(f);
                    }
                }
            }
            ToolAction::GetLibre => system::open(libre::SITE),
            ToolAction::Clear => {
                self.work = Work::Empty;
                self.trouble = None;
            }
        }
        true
    }

    fn on_event(&mut self, e: &AppEvent, _ctx: &mut Ctx) -> bool {
        let AppEvent::Tool(news) = e else { return false };
        match news {
            News::DragIn => false,
            News::Files(files) => {
                self.take_files(files);
                true
            }
            News::Progress { job, part } => self.on_progress(*job, *part),
            News::Converted { job, outcome } => self.on_converted(*job, outcome),
        }
    }

    fn take_popups(&mut self) -> Vec<PopupKind> {
        std::mem::take(&mut self.popups)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    fn running() -> ToolsPanel {
        let work = Work::Running { job: 4, to: To::Mp3, part: 0.0, kind: Kind::Sound, files: s(&["D:\\a.wav"]), stop: Arc::default() };
        ToolsPanel { work, ..ToolsPanel::new() }
    }

    #[test]
    fn files_are_taken_in_only_when_they_can_be_converted() {
        let mut t = ToolsPanel::new();
        t.take_files(&s(&["D:\\a.zip"]));
        assert!(matches!(t.work, Work::Empty) && t.trouble.is_some());
        t.take_files(&s(&["D:\\a.png", "D:\\b.png"]));
        assert!(matches!(&t.work, Work::Ready { kind: Kind::Picture, files } if files.len() == 2) && t.trouble.is_none());
        // A running job isn't lost to a new drop.
        let mut t = running();
        t.take_files(&s(&["D:\\b.png"]));
        assert!(matches!(t.work, Work::Running { .. }));
    }

    #[test]
    fn a_finished_job_shows_its_file_and_an_old_one_changes_nothing() {
        let mut t = running();
        assert!(!t.on_progress(3, 0.9) && t.on_progress(4, 0.5));
        assert!(!t.on_converted(3, &Outcome { made: s(&["D:\\x.mp3"]), ..Default::default() }));
        assert!(t.on_converted(4, &Outcome { made: s(&["D:\\a.mp3"]), ..Default::default() }));
        assert!(matches!(&t.work, Work::Done(o) if made_text(&o.made) == i18n::fill(key::TOOL_SAVED_AS, &[("name", "a.mp3")])));
        assert_eq!(t.popups.len(), 1);
    }

    #[test]
    fn after_a_failure_the_files_are_still_there() {
        let mut t = running();
        t.on_converted(4, &Outcome { failed: s(&["D:\\a.wav"]), why: "no support".into(), ..Default::default() });
        assert!(matches!(t.work, Work::Ready { .. }) && t.trouble.as_deref() == Some("no support"));
        assert!(matches!(t.popups.as_slice(), [PopupKind::ToolFailure { .. }]));
        // Stopped by hand: nothing to say.
        let mut t = running();
        t.on_converted(4, &Outcome { stopped: true, ..Default::default() });
        assert!(matches!(t.work, Work::Ready { .. }) && t.trouble.is_none() && t.popups.is_empty());
    }

    #[test]
    fn several_files_are_counted() {
        assert_eq!(called(Kind::Picture, &s(&["D:\\a.png"])), "a.png");
        assert_eq!(called(Kind::Video, &s(&["a.mp4", "b.mp4"])), i18n::fill(key::TOOL_COUNT_VIDEOS, &[("n", "2")]));
        assert_eq!(made_text(&s(&["a", "b", "c"])), i18n::fill(key::TOOL_SAVED_COUNT, &[("n", "3")]));
        let o = |failed: &[&str], stopped| rest_text(&Outcome { made: s(&["a"]), failed: s(failed), stopped, ..Default::default() });
        assert_eq!(o(&["D:\\x.png", "D:\\y.png"], false), i18n::fill(key::TOOL_NOT_CONVERTED_MORE, &[("name", "x.png"), ("n", "1")]));
        assert_eq!(o(&[], true), i18n::text(key::TOOL_REST_STOPPED));
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_tools() {
        let mut t = ToolsPanel { engine: Some(Engine::Office), ..ToolsPanel::new() };
        t.work = Work::Ready { kind: Kind::Document, files: s(&["D:\\Trip\\Holiday plan.docx"]) };
        use crate::ui::painter::shot;
        shot::tab(PanelId::Tools, |p, area, hits| {
            t.draw(p, area, hits);
        });
    }

    #[test]
    fn every_tools_icon_tip_has_a_translation() {
        let key = tool_tip_key(ToolTip::ClearFiles);
        assert!(!key.is_empty());
        for language in [i18n::Language::Ja, i18n::Language::En, i18n::Language::Ko] {
            let text = i18n::text_in(language, key);
            assert!(!text.is_empty(), "{language:?} {key}");
            assert_ne!(text, key, "{language:?} {key}");
        }
    }
}

//! The train tab: JR西日本 (近畿) and 阪急, with a refresh button, an
//! automatic interval, and the last update. A proxy sign-in page is shown
//! as a banner over the last good data.

use std::collections::HashMap;

use super::{Category, TrainReport, TrainTrouble, source_url};
use crate::config::{Rgba, TrainSource};
use crate::events::AppEvent;
use crate::i18n::{self, key};
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId};
use crate::settings::edit::{save_key, toml_string};
use crate::timer::now_ms;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{
    Align, Painter, TextStyle, draw_label_button, label_button_width_for,
};

const TOP_H: f32 = 30.0;
const GAP: f32 = 8.0;
const ROW_H: f32 = 22.0;
const BANNER_H: f32 = 28.0;
const GLYPH_REFRESH: char = '\u{E72C}';
const GLYPH_OPEN: char = '\u{E8A7}';

#[derive(Clone, Debug, PartialEq)]
pub enum TrainAction {
    Source(TrainSource),
    Refresh,
    OpenOfficial,
    OpenAuth,
}

pub struct TrainPanel {
    source: TrainSource,
    refresh_minutes: u32,
    show_normal: bool,
    line_filter: Vec<String>,
    reports: HashMap<TrainSource, TrainReport>,
    troubles: HashMap<TrainSource, TrainTrouble>,
    pending: usize,
    last_ask: u64,
    open: bool,
    retry_at: Option<u64>,
    /// The first-generation file only fills in the tab once.
    legacy_checked: bool,
    scroll: f32,
    max_scroll: f32,
}

impl Default for TrainPanel {
    fn default() -> Self {
        let cache = super::load_cache();
        let mut reports = HashMap::new();
        if let Some(r) = cache.jr {
            reports.insert(TrainSource::Jr, r);
        }
        if let Some(r) = cache.hankyu {
            reports.insert(TrainSource::Hankyu, r);
        }
        TrainPanel {
            source: TrainSource::Jr,
            refresh_minutes: 10,
            show_normal: true,
            line_filter: Vec::new(),
            reports,
            troubles: HashMap::new(),
            pending: 0,
            last_ask: 0,
            open: false,
            retry_at: None,
            legacy_checked: false,
            scroll: 0.0,
            max_scroll: 0.0,
        }
    }
}

impl TrainPanel {
    pub fn new() -> Self {
        Self::default()
    }

    fn report(&self) -> Option<&TrainReport> {
        self.reports.get(&self.source)
    }

    fn follow(&mut self, ctx: &Ctx) {
        let mut cfg = ctx.cfg.train.clone();
        if !self.legacy_checked {
            self.legacy_checked = true;
            cfg = super::effective_config(&cfg);
        }
        self.source = cfg.source;
        self.refresh_minutes = cfg.refresh_minutes;
        self.show_normal = cfg.show_normal;
        self.line_filter = cfg.lines;
    }

    fn ask(&mut self, ctx: &Ctx) {
        if self.pending > 0 {
            return;
        }
        self.pending = 2;
        self.last_ask = now_ms();
        super::fetch_all(ctx.tx.clone());
    }

    fn open_url(url: &str) {
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        use windows::core::{HSTRING, w};
        unsafe {
            ShellExecuteW(None, w!("open"), &HSTRING::from(url), None, None, SW_SHOWNORMAL);
        }
    }

    fn style(size: f32, weight: u16, color: Rgba) -> TextStyle {
        TextStyle { size, weight, color, ..TextStyle::default() }
    }

    fn faint(c: Rgba, a: u8) -> Rgba {
        Rgba(c.0, c.1, c.2, a)
    }

    fn category_color(category: Category, theme: &crate::config::Theme) -> Rgba {
        match category {
            Category::Normal => theme.subtext,
            Category::Delay => Rgba(0xFF, 0xC0, 0x5A, 0xFF),
            Category::Suspended => Rgba(0xFF, 0x70, 0x70, 0xFF),
            Category::Notice => theme.accent,
        }
    }

    fn source_words(source: TrainSource) -> &'static str {
        match source {
            TrainSource::Jr => i18n::text(key::TRAIN_JR),
            TrainSource::Hankyu => i18n::text(key::TRAIN_HANKYU),
        }
    }

    fn category_words(category: Category) -> &'static str {
        match category {
            Category::Normal => i18n::text(key::TRAIN_NORMAL),
            Category::Delay => i18n::text(key::TRAIN_DELAY),
            Category::Suspended => i18n::text(key::TRAIN_SUSPENDED),
            Category::Notice => i18n::text(key::TRAIN_NOTICE),
        }
    }

    fn draw_top(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let title_style = Self::style(13.0, 600, theme.text);
        let title_w = p.text_width(i18n::text(key::TRAIN_TITLE), &title_style);
        p.text(
            i18n::text(key::TRAIN_TITLE),
            RectF { w: title_w, ..r },
            &title_style,
        );
        let mut x = r.x + title_w + 12.0;
        for (source, label) in [
            (TrainSource::Jr, key::TRAIN_JR),
            (TrainSource::Hankyu, key::TRAIN_HANKYU),
        ] {
            let selected = self.source == source;
            let style = TextStyle {
                size: 10.5,
                weight: 600,
                color: if selected { theme.accent } else { theme.subtext },
                align: Align::Center,
                ..TextStyle::default()
            };
            let label = i18n::text(label);
            let w = label_button_width_for(p, label, &style, 8.0, false);
            let button = RectF { x, w, y: r.y + 2.0, h: r.h - 4.0 };
            p.round_rect(button, button.h / 2.0, Self::faint(if selected { theme.accent } else { theme.text }, if selected { 0x38 } else { 0x10 }));
            draw_label_button(p, button, label, &style);
            hits.push(HitRegion { rect: button, action: Action::Train(TrainAction::Source(source)), drag: false });
            x += w + 4.0;
        }
        let mut right = r.x + r.w;
        for (glyph, action) in [(GLYPH_REFRESH, TrainAction::Refresh), (GLYPH_OPEN, TrainAction::OpenOfficial)] {
            right -= 26.0;
            let button = RectF { x: right, y: r.y + 2.0, w: 26.0, h: r.h - 4.0 };
            p.round_rect(button, button.h / 2.0, Self::faint(theme.text, 0x10));
            p.icon(glyph, button, 11.0, theme.subtext);
            hits.push(HitRegion { rect: button, action: Action::Train(action), drag: false });
            right -= 4.0;
        }
    }

    fn draw_auth_banner(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        p.round_rect(r, 8.0, Self::faint(theme.accent, 0x30));
        let text = if self.retry_at.is_some() {
            i18n::text(key::AUTH_RETRYING)
        } else {
            i18n::text(key::AUTH_REQUIRED)
        };
        p.text(
            text,
            RectF { x: r.x + 10.0, w: (r.w - 128.0).max(0.0), ..r },
            &TextStyle { size: 11.0, weight: 600, color: theme.text, ellipsis: true, ..TextStyle::default() },
        );
        let label = i18n::text(key::AUTH_OPEN_SITE);
        let style = TextStyle { size: 10.5, weight: 600, color: theme.text, align: Align::Center, ..TextStyle::default() };
        let w = label_button_width_for(p, label, &style, 8.0, false);
        let button = RectF { x: r.x + r.w - 8.0 - w, y: r.y + 3.0, w, h: (r.h - 6.0).max(0.0) };
        p.round_rect(button, button.h / 2.0, Self::faint(theme.accent, 0x50));
        draw_label_button(p, button, label, &style);
        hits.push(HitRegion {
            rect: button,
            action: Action::Train(TrainAction::OpenAuth),
            drag: false,
        });
    }

    fn visible_lines(&self, report: &TrainReport) -> Vec<super::LineStatus> {
        let mut lines: Vec<_> = report
            .lines
            .iter()
            .filter(|line| {
                (self.line_filter.is_empty() || self.line_filter.iter().any(|f| f == &line.line))
                    && (self.show_normal || !line.normal)
            })
            .cloned()
            .collect();
        lines.sort_by_key(|l| (l.normal, l.sort));
        lines
    }

    fn draw_lines(&mut self, p: &mut Painter, r: RectF, report: &TrainReport) {
        let theme = p.theme.clone();
        let lines = self.visible_lines(report);
        if lines.is_empty() {
            let text = if report.lines.iter().all(|l| l.normal) {
                i18n::text(key::TRAIN_NORMAL)
            } else {
                i18n::text(key::TRAIN_NO_DATA)
            };
            p.text(text, r, &TextStyle { align: Align::Center, ..Self::style(12.0, 400, theme.subtext) });
            self.max_scroll = 0.0;
            return;
        }
        let columns = if report.source == TrainSource::Jr && r.w >= 470.0 { 2 } else { 1 };
        let rows = lines.len().div_ceil(columns);
        let content_h = rows as f32 * ROW_H;
        self.max_scroll = (content_h - r.h).max(0.0);
        self.scroll = self.scroll.clamp(0.0, self.max_scroll);
        let col_w = r.w / columns as f32;
        p.push_clip(r);
        for (i, line) in lines.iter().enumerate() {
            let col = i / rows;
            let row = i % rows;
            let y = r.y + row as f32 * ROW_H - self.scroll;
            if y + ROW_H < r.y || y > r.y + r.h {
                continue;
            }
            let rect = RectF { x: r.x + col as f32 * col_w, y, w: col_w, h: ROW_H };
            if !line.normal {
                p.round_rect(
                    RectF { x: rect.x + 1.0, w: (rect.w - 2.0).max(0.0), ..rect },
                    4.0,
                    Self::faint(Self::category_color(line.category, &theme), 0x18),
                );
            }
            let color = Self::category_color(line.category, &theme);
            p.text(
                &line.line,
                RectF { x: rect.x + 6.0, w: (rect.w * 0.56 - 8.0).max(0.0), h: rect.h, y: rect.y },
                &TextStyle {
                    size: 11.0,
                    weight: if line.normal { 400 } else { 600 },
                    color: if line.normal { theme.text } else { color },
                    ellipsis: true,
                    ..TextStyle::default()
                },
            );
            let status = if line.normal {
                Self::category_words(Category::Normal).to_string()
            } else if line.status.trim().is_empty() {
                Self::category_words(line.category).to_string()
            } else {
                line.status.clone()
            };
            p.text(
                &status,
                RectF {
                    x: rect.x + rect.w * 0.56,
                    w: (rect.w * 0.44 - 6.0).max(0.0),
                    h: rect.h,
                    y: rect.y,
                },
                &TextStyle {
                    size: 10.5,
                    weight: 400,
                    color,
                    ellipsis: true,
                    align: Align::Right,
                    ..TextStyle::default()
                },
            );
        }
        p.pop_clip();
        if self.max_scroll > 0.0 {
            let track = RectF { x: r.x + r.w - 3.0, w: 3.0, ..r };
            p.round_rect(track, 1.5, Self::faint(theme.text, 0x10));
            let thumb_h = (r.h * r.h / content_h).max(20.0);
            let thumb_y = r.y + (r.h - thumb_h) * (self.scroll / self.max_scroll);
            p.round_rect(RectF { y: thumb_y, h: thumb_h, ..track }, 1.5, Self::faint(theme.text, 0x40));
        }
    }

    fn draw_report(&mut self, p: &mut Painter, r: RectF, report: &TrainReport) {
        let theme = p.theme.clone();
        let mut updated = format!(
            "{} · {} {}",
            Self::source_words(report.source),
            i18n::text(key::TRAIN_UPDATED),
            report.updated
        );
        if !report.page_updated.is_empty() {
            updated.push_str(&format!(" ({})", report.page_updated));
        }
        if report.cached {
            updated.push_str(&format!(" · {}", i18n::text(key::TRAIN_CACHED)));
        }
        p.text(&updated, RectF { h: 16.0, ..r }, &Self::style(10.5, 400, theme.subtext));
        let body = RectF { y: r.y + 20.0, h: (r.h - 20.0).max(0.0), ..r };
        self.draw_lines(p, body, report);
    }

    fn draw_status(&self, p: &mut Painter, r: RectF) {
        let theme = p.theme.clone();
        let text = if self.pending > 0 {
            i18n::text(key::TRAIN_LOADING)
        } else {
            match self.troubles.get(&self.source) {
                Some(TrainTrouble::AuthRequired) => i18n::text(key::AUTH_REQUIRED),
                Some(TrainTrouble::Offline) => i18n::text(key::TRAIN_OFFLINE),
                None => i18n::text(key::TRAIN_NO_DATA),
            }
        };
        p.text(
            text,
            r,
            &TextStyle { align: Align::Center, ..Self::style(12.0, 400, theme.subtext) },
        );
    }
}

impl Panel for TrainPanel {
    fn id(&self) -> PanelId {
        PanelId::Train
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        self.open = true;
        self.follow(ctx);
        let interval = u64::from(self.refresh_minutes) * 60_000;
        if self.last_ask == 0 || interval == 0 || now_ms().saturating_sub(self.last_ask) >= interval {
            self.ask(ctx);
        }
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.open = false;
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.max_scroll = 0.0;
        let top = RectF { h: TOP_H, ..area };
        self.draw_top(p, top, hits);
        let mut body = RectF {
            y: area.y + TOP_H + GAP,
            h: (area.h - TOP_H - GAP).max(0.0),
            ..area
        };
        let report = self.report().cloned();
        let needs_auth = report.as_ref().is_some_and(|r| r.auth_required)
            || (report.is_none() && self.troubles.get(&self.source) == Some(&TrainTrouble::AuthRequired));
        if needs_auth {
            self.draw_auth_banner(p, RectF { h: BANNER_H, ..body }, hits);
            body.y += BANNER_H + 6.0;
            body.h = (body.h - BANNER_H - 6.0).max(0.0);
        }
        match report {
            Some(report) => self.draw_report(p, body, &report),
            None => self.draw_status(p, body),
        }
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Train(a) = a else {
            return false;
        };
        match *a {
            TrainAction::Source(source) => {
                self.source = source;
                self.scroll = 0.0;
                if let Err(e) = save_key("train", "source", &toml_string(source.name())) {
                    crate::log::debug(&e);
                }
                if !self.reports.contains_key(&source) {
                    self.ask(ctx);
                }
            }
            TrainAction::Refresh => self.ask(ctx),
            TrainAction::OpenOfficial => Self::open_url(source_url(self.source)),
            TrainAction::OpenAuth => {
                let url = self
                    .report()
                    .map(|r| r.auth_url.clone())
                    .filter(|u| !u.is_empty())
                    .unwrap_or_else(|| source_url(self.source).to_string());
                Self::open_url(&url);
                self.retry_at = Some(now_ms() + 5_000);
            }
        }
        true
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        match e {
            AppEvent::Train { source, answer } => {
                self.pending = self.pending.saturating_sub(1);
                match answer {
                    Ok(report) => {
                        self.reports.insert(*source, report.clone());
                        self.troubles.remove(source);
                    }
                    Err(trouble) => {
                        self.troubles.insert(*source, *trouble);
                    }
                }
                self.source == *source
            }
            AppEvent::TimerTick => {
                if !self.open {
                    return false;
                }
                if let Some(at) = self.retry_at {
                    if now_ms() >= at {
                        self.retry_at = None;
                        self.ask(ctx);
                        return true;
                    }
                }
                let interval = u64::from(self.refresh_minutes) * 60_000;
                if interval > 0 && now_ms().saturating_sub(self.last_ask) >= interval {
                    self.ask(ctx);
                    return true;
                }
                false
            }
            AppEvent::ConfigChanged => {
                self.follow(ctx);
                true
            }
            _ => false,
        }
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        if self.max_scroll <= 0.0 {
            return false;
        }
        self.scroll = (self.scroll - delta as f32 / 120.0 * ROW_H * 2.0).clamp(0.0, self.max_scroll);
        true
    }

    fn background_tick_ms(&self) -> Option<u32> {
        if !self.open {
            return None;
        }
        if self.retry_at.is_some() {
            return Some(1_000);
        }
        (self.refresh_minutes > 0).then_some(5_000)
    }

}

// The rest of the Panel trait's input hooks keep their defaults.

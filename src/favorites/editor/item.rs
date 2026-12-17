//! The first generation's item editor, laid out inside the island.
//!
//! The measurements follow `FavoriteLinkItemWindow.xaml`: a 30 DIP title,
//! an 80 DIP label column, and rows of 30/40/160/40/35/35/*/35. Pure
//! functions work out the geometry so it can be tested without a window.

use super::*;
use crate::favorites::panel::{error_color, faint, readable_color};

use crate::favorites::panel::{FavAction, FavTip};
use crate::ui::tooltip::IconTips;

const IDEAL_W: f32 = 810.0;
const IDEAL_H: f32 = 575.0;
const TITLE_H: f32 = 30.0;
const BODY_MARGIN: f32 = 9.0;
const ITEM_LABEL_W: f32 = 80.0;
const KIND_ROW_H: f32 = 30.0;
const NAME_ROW_H: f32 = 40.0;
const COLOR_ROW_H: f32 = 32.0;
const PATH_ROW_H: f32 = 160.0;
const ICON_ROW_H: f32 = 40.0;
const DOUBLE_ROW_H: f32 = 35.0;
const ARGS_ROW_H: f32 = 35.0;
const FOOTER_ROW_H: f32 = 35.0;
const MIN_MEMO_H: f32 = 48.0;
const RDP_SCREENS: [RdpScreen; 5] = [
    RdpScreen::Auto,
    RdpScreen::Hd1080,
    RdpScreen::Qhd1440,
    RdpScreen::Custom,
    RdpScreen::Multi,
];

#[derive(Clone, Copy, Debug, PartialEq)]
struct ItemRows {
    kind: RectF,
    name: RectF,
    color: Option<RectF>,
    path: Option<RectF>,
    icon: Option<RectF>,
    double: Option<RectF>,
    args: Option<RectF>,
    memo: RectF,
    footer: RectF,
}

/// The largest 810:575 rectangle that fits in `area`, centred.
fn item_modal_rect(area: RectF) -> RectF {
    let available_w = (area.w - 8.0).max(0.0);
    let available_h = (area.h - 8.0).max(0.0);
    if available_w <= 0.0 || available_h <= 0.0 {
        return RectF { x: area.x, y: area.y, w: available_w, h: available_h };
    }
    let scale = (available_w / IDEAL_W).min(available_h / IDEAL_H);
    let w = IDEAL_W * scale;
    let h = IDEAL_H * scale;
    RectF {
        x: area.x + (area.w - w) / 2.0,
        y: area.y + (area.h - h) / 2.0,
        w,
        h,
    }
}

fn item_label_w(body_w: f32) -> f32 {
    ITEM_LABEL_W.min(body_w * 0.4)
}

fn row_content(row: RectF, label_w: f32) -> RectF {
    RectF {
        x: row.x + label_w,
        w: (row.w - label_w).max(0.0),
        ..row
    }
}

/// Rows in drawing and focus order. The memo takes everything left over, so
/// the footer stays on the 810x575 window's bottom edge.
fn item_rows(body: RectF, kind: Kind, color_open: bool) -> ItemRows {
    let mut y = body.y;
    let mut take = |h: f32| {
        let row = RectF { y, h, ..body };
        y += h;
        row
    };
    let kind_row = take(KIND_ROW_H);
    let name = take(NAME_ROW_H);
    let color = color_open.then(|| take(COLOR_ROW_H));
    let path = (kind != Kind::Null).then(|| take(PATH_ROW_H));
    let icon = (kind != Kind::Null).then(|| take(ICON_ROW_H));
    let has_double = matches!(kind, Kind::Dir | Kind::File | Kind::Command);
    let double = has_double.then(|| take(DOUBLE_ROW_H));
    let args = has_double.then(|| take(ARGS_ROW_H));
    drop(take);
    let fixed = y - body.y;
    let memo_h = (body.h - fixed - FOOTER_ROW_H).max(MIN_MEMO_H);
    let memo = RectF { y, h: memo_h, ..body };
    let footer = RectF { y: y + memo_h, h: FOOTER_ROW_H, ..body };
    ItemRows {
        kind: kind_row,
        name,
        color,
        path,
        icon,
        double,
        args,
        memo,
        footer,
    }
}

fn offset_rows(rows: &mut ItemRows, dy: f32) {
    let shift = |r: &mut RectF| r.y += dy;
    shift(&mut rows.kind);
    shift(&mut rows.name);
    if let Some(r) = &mut rows.color {
        shift(r);
    }
    if let Some(r) = &mut rows.path {
        shift(r);
    }
    if let Some(r) = &mut rows.icon {
        shift(r);
    }
    if let Some(r) = &mut rows.double {
        shift(r);
    }
    if let Some(r) = &mut rows.args {
        shift(r);
    }
    shift(&mut rows.memo);
    shift(&mut rows.footer);
}

/// One line of six radio buttons. The first generation's widths are kept
/// while there is room; a narrow island scales them down together.
fn kind_radio_rects(content: RectF) -> [(Kind, RectF); 6] {
    const PREFERRED: [f32; 6] = [100.0, 100.0, 100.0, 80.0, 70.0, 70.0];
    const GAP: f32 = 4.0;
    let preferred: f32 = PREFERRED.iter().sum();
    let gaps = GAP * 5.0;
    let scale = ((content.w - gaps) / preferred).clamp(0.0, 1.0);
    let mut x = content.x;
    std::array::from_fn(|i| {
        let w = PREFERRED[i] * scale;
        let rect = RectF { x, w, ..content };
        x += w + GAP;
        (Kind::ALL[i], rect)
    })
}

fn kind_radio_label(kind: Kind) -> &'static str {
    match kind {
        Kind::Url => "URL",
        Kind::RemoteDesktop => "RDP",
        _ => kind_label(kind),
    }
}

/// `None` hides the row; `Some` is the list, disabled for Dir and Command.
fn double_options(kind: Kind, is_excel: bool) -> Option<&'static [DoubleClickKind]> {
    match kind {
        Kind::File if is_excel => Some(&[
            DoubleClickKind::Open,
            DoubleClickKind::ReadOnlyOpen,
            DoubleClickKind::CopyOpen,
        ]),
        Kind::File | Kind::Dir | Kind::Command => Some(&[DoubleClickKind::Open]),
        Kind::Url | Kind::RemoteDesktop | Kind::Null => None,
    }
}

fn rdp_screen_label(screen: RdpScreen) -> &'static str {
    match screen {
        RdpScreen::Auto => i18n::text(key::FAV_ICON_AUTO),
        RdpScreen::Hd1080 => "1920 x 1080",
        RdpScreen::Qhd1440 => "2560 x 1440",
        RdpScreen::Custom => i18n::text(key::FAV_RDP_CUSTOM),
        RdpScreen::Multi => i18n::text(key::FAV_RDP_MULTIMON),
    }
}

fn kind_glyph(kind: Kind) -> char {
    match kind {
        Kind::Dir => '\u{E8B7}',
        Kind::File => '\u{E7C3}',
        Kind::Command => '\u{E756}',
        Kind::Url => '\u{E774}',
        Kind::RemoteDesktop => '\u{E7F4}',
        Kind::Null => '\u{E8A5}',
    }
}

fn cell_field(cell: RectF) -> RectF {
    RectF {
        x: cell.x + 5.0,
        y: cell.y + 2.0,
        w: (cell.w - 10.0).max(0.0),
        h: (cell.h - 4.0).max(0.0),
    }
}

fn combo_in_cell(cell: RectF) -> RectF {
    RectF {
        x: cell.x + 5.0,
        y: cell.y + 3.0,
        w: (cell.w - 10.0).max(0.0),
        h: (cell.h - 6.0).max(0.0),
    }
}

/// A popup under its combo, flipped above when the bottom is too close.
fn combo_list_rect(anchor: RectF, count: usize, bounds: RectF) -> RectF {
    let w = anchor.w.max(190.0).min(bounds.w);
    let h = count as f32 * 26.0;
    let below = anchor.y + anchor.h;
    let y = if below + h <= bounds.y + bounds.h {
        below
    } else {
        (anchor.y - h).max(bounds.y)
    };
    let x = anchor.x.min(bounds.x + bounds.w - w).max(bounds.x);
    RectF { x, y, w, h }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct RdpCustom {
    width_label: RectF,
    width: RectF,
    height_label: RectF,
    height: RectF,
}

impl RdpCustom {
    fn new(rect: RectF) -> RdpCustom {
        let scale = (rect.w / 320.0).min(1.0);
        let label = 70.0 * scale;
        let field = 90.0 * scale;
        let at = |n: f32| rect.x + n * scale;
        RdpCustom {
            width_label: RectF { w: label, ..rect },
            width: RectF { x: at(70.0), w: field, ..rect },
            height_label: RectF { x: at(160.0), w: label, ..rect },
            height: RectF { x: at(230.0), w: field, ..rect },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct RdpGrid {
    server_label: RectF,
    server: RectF,
    user_label: RectF,
    user: RectF,
    password_label: RectF,
    password: RectF,
    screen_label: RectF,
    screen: RectF,
    wait_label: RectF,
    wait: RectF,
    note: RectF,
    custom: Option<RdpCustom>,
}

impl RdpGrid {
    fn new(rect: RectF, custom: bool) -> RdpGrid {
        let row_h = rect.h / 5.0;
        let label = 90.0f32.min(rect.w * 0.3);
        let rest = (rect.w - label).max(0.0);
        let second_label = 90.0f32.min(rest * 0.4);
        let fields = (rest - second_label).max(0.0);
        let user_w = fields * 0.5;
        let password_w = fields - user_w;
        let x0 = rect.x;
        let x1 = x0 + label;
        let x2 = x1 + user_w;
        let x3 = x2 + second_label;
        let row = |n: usize| RectF { y: rect.y + row_h * n as f32, h: row_h, ..rect };
        let server_row = row(0);
        let user_row = row(1);
        let screen_row = row(2);
        let custom_rect = RectF { x: x1, w: rest, ..row(4) };
        RdpGrid {
            server_label: RectF { w: label, ..server_row },
            server: RectF { x: x1, w: rest, ..server_row },
            user_label: RectF { w: label, ..user_row },
            user: RectF { x: x1, w: user_w, ..user_row },
            password_label: RectF { x: x2, w: second_label, ..user_row },
            password: RectF { x: x3, w: password_w, ..user_row },
            screen_label: RectF { w: label, ..screen_row },
            screen: RectF { x: x1, w: user_w, ..screen_row },
            wait_label: RectF { x: x2, w: second_label, ..screen_row },
            wait: RectF { x: x3, w: password_w, ..screen_row },
            note: RectF { x: x1, w: rest, ..row(3) },
            custom: custom.then(|| RdpCustom::new(custom_rect)),
        }
    }
}

pub(super) fn draw(
    editor: &mut Editor,
    p: &mut Painter,
    area: RectF,
    hits: &mut Vec<HitRegion>,
    tips: &mut IconTips<FavTip>,
) {
    editor.draw_item_modal(p, area, hits, tips);
}

impl Editor {
    fn draw_item_modal(
        &mut self,
        p: &mut Painter,
        area: RectF,
        hits: &mut Vec<HitRegion>,
        tips: &mut IconTips<FavTip>,
    ) {
        let theme = p.theme.clone();
        hits.push(HitRegion {
            rect: area,
            action: Action::Fav(FavAction::EditorBlock),
            drag: false,
        });
        p.round_rect(area, 0.0, Rgba(0, 0, 0, 0x99));

        let r = item_modal_rect(area);
        p.round_rect(r, 8.0, Rgba(theme.tint.0, theme.tint.1, theme.tint.2, 0xFF));
        p.round_rect(r, 8.0, faint(theme.text, 0x10));
        let title_bar = RectF { h: TITLE_H, ..r };
        p.round_rect(title_bar, 8.0, faint(theme.text, 0x10));
        p.round_rect(
            RectF { x: r.x + 10.0, y: r.y + 8.5, w: 13.0, h: 13.0 },
            6.5,
            Rgba(0xC1, 0xC1, 0xC1, 0xFF),
        );
        let title = match &self.subject {
            Subject::NewItem { .. } => i18n::text(key::FAV_LINK_NEW),
            _ => i18n::text(key::FAV_LINK_EDIT),
        };
        p.text(
            title,
            RectF { x: r.x + 28.0, y: r.y + 3.0, w: r.w - 58.0, h: TITLE_H - 6.0 },
            &TextStyle { size: 14.0, color: theme.text, ..TextStyle::default() },
        );
        self.item_button(
            p,
            r,
            hits,
            RectF { x: r.x + r.w - TITLE_H, y: r.y, w: TITLE_H, h: TITLE_H },
            "×",
            false,
            true,
            FavAction::EditorCancel,
        );

        let body = RectF {
            x: r.x + BODY_MARGIN,
            y: r.y + TITLE_H + BODY_MARGIN,
            w: (r.w - 2.0 * BODY_MARGIN).max(0.0),
            h: (r.h - TITLE_H - 2.0 * BODY_MARGIN).max(0.0),
        };
        let mut rows = item_rows(body, self.kind, self.color_open);
        self.content_h = (rows.footer.y + rows.footer.h - body.y).max(0.0);
        self.scroll = self.scroll.clamp(0.0, (self.content_h - body.h).max(0.0));
        offset_rows(&mut rows, -self.scroll);
        let label_w = item_label_w(body.w);

        p.push_clip(body);
        self.item_label(p, i18n::text(key::FAV_KIND), rows.kind, label_w);
        self.draw_kind_row(p, body, hits, rows.kind, label_w);
        self.draw_name_row(p, body, hits, rows.name, label_w);
        if let Some(row) = rows.color {
            self.draw_color_row(p, body, hits, row, label_w, tips);
        }
        let mut double_anchor = None;
        let mut screen_anchor = None;
        if let Some(row) = rows.path {
            if self.kind == Kind::RemoteDesktop {
                screen_anchor = Some(self.draw_rdp_row(p, body, hits, row, label_w));
            } else {
                self.draw_path_row(p, body, hits, row, label_w);
            }
        }
        if let Some(row) = rows.icon {
            self.draw_icon_row(p, body, hits, row, label_w);
        }
        if let Some(row) = rows.double {
            double_anchor = self.draw_double_row(p, body, hits, row, label_w);
        }
        if let Some(row) = rows.args {
            self.draw_args_row(p, body, hits, row, label_w);
        }
        self.draw_memo_row(p, body, hits, rows.memo, label_w);
        self.draw_item_footer(p, body, hits, rows.footer);
        if let Some(anchor) = double_anchor {
            self.draw_double_choices(p, body, hits, anchor);
        }
        if let Some(anchor) = screen_anchor {
            self.draw_rdp_screen_choices(p, body, hits, anchor);
        }
        p.pop_clip();
    }

    fn item_label(&self, p: &mut Painter, label: &str, row: RectF, label_w: f32) {
        p.text(
            label,
            RectF { w: (label_w - 10.0).max(0.0), ..row },
            &TextStyle {
                size: 11.0,
                color: p.theme.subtext,
                align: Align::Right,
                ..TextStyle::default()
            },
        );
    }

    fn draw_kind_row(
        &mut self,
        p: &mut Painter,
        clip_to: RectF,
        hits: &mut Vec<HitRegion>,
        row: RectF,
        label_w: f32,
    ) {
        let content = row_content(row, label_w);
        for (kind, rect) in kind_radio_rects(content) {
            self.radio(
                p,
                clip_to,
                hits,
                rect,
                kind_radio_label(kind),
                self.kind == kind,
                true,
                FavAction::EditorKind(kind),
            );
        }
    }

    fn draw_name_row(
        &mut self,
        p: &mut Painter,
        clip_to: RectF,
        hits: &mut Vec<HitRegion>,
        row: RectF,
        label_w: f32,
    ) {
        self.item_label(p, i18n::text(key::FAV_NAME), row, label_w);
        let content = row_content(row, label_w);
        let color = RectF {
            x: content.x + (content.w - 50.0).max(0.0),
            y: row.y + 5.0,
            w: 50.0f32.min(content.w),
            h: 30.0,
        };
        let name = RectF {
            x: content.x,
            y: row.y + 6.0,
            w: (color.x - content.x - 6.0).max(0.0),
            h: 28.0,
        };
        let theme = p.theme.clone();
        let ink = self
            .parse_color()
            .ok()
            .flatten()
            .map(|color| readable_color(color, &theme));
        if let Some(slot) = self.slots.iter_mut().find(|slot| slot.id == FieldId::Name) {
            slot.field.set_ink(ink);
        }
        self.item_field(p, clip_to, hits, FieldId::Name, name, false, true);
        self.item_button(
            p,
            clip_to,
            hits,
            color,
            i18n::text(key::FAV_COLOR),
            self.color_open,
            true,
            FavAction::EditorToggleColor,
        );
    }

    fn draw_color_row(
        &mut self,
        p: &mut Painter,
        clip_to: RectF,
        hits: &mut Vec<HitRegion>,
        row: RectF,
        label_w: f32,
        tips: &mut IconTips<FavTip>,
    ) {
        self.item_label(p, i18n::text(key::FAV_COLOR), row, label_w);
        let content = row_content(row, label_w);
        let text = RectF { x: content.x, y: row.y + 4.0, w: 112.0f32.min(content.w), h: 24.0 };
        self.item_field(p, clip_to, hits, FieldId::Color, text, false, true);

        let default_label = i18n::text(key::FAV_DEFAULT_COLOR);
        let default_style = TextStyle { size: 10.5, ..TextStyle::default() };
        let default_w = label_button_width_for(p, default_label, &default_style, 8.0, false);
        let mut x = text.x + text.w + 8.0;
        let remaining = (content.x + content.w - x - default_w - 8.0).max(0.0);
        let swatch = (remaining / PALETTE.len() as f32 - 4.0).clamp(6.0, 18.0);
        let current = self.parse_color().ok().flatten();
        let light = p.theme.is_light();
        let outline = Rgba(p.theme.text.0, p.theme.text.1, p.theme.text.2, 0x50);
        for color in PALETTE {
            let rect = RectF { x, y: row.y + 7.0, w: swatch, h: swatch };
            p.round_rect(rect, 4.0, color);
            if light || current == Some(color) {
                p.round_rect_stroke(rect, 4.0, 1.0, outline);
            }
            if let Some(seen) = clip(rect, clip_to) {
                hits.push(HitRegion {
                    rect: seen,
                    action: Action::Fav(FavAction::EditorColor(Some(color))),
                    drag: false,
                });
                tips.push(seen, FavTip::Color);
            }
            x += swatch + 4.0;
        }
        let default = RectF { x: x + 4.0, y: row.y + 6.0, w: default_w, h: 20.0 };
        self.item_button(
            p,
            clip_to,
            hits,
            default,
            default_label,
            self.text(FieldId::Color).trim().is_empty(),
            true,
            FavAction::EditorColor(None),
        );
    }

    fn draw_path_row(
        &mut self,
        p: &mut Painter,
        clip_to: RectF,
        hits: &mut Vec<HitRegion>,
        row: RectF,
        label_w: f32,
    ) {
        self.item_label(p, field_label(FieldId::Path, self.kind), row, label_w);
        let content = row_content(row, label_w);
        let browse = matches!(self.kind, Kind::Dir | Kind::File);
        let button_w = if browse { 50.0 } else { 0.0 };
        let path = RectF {
            x: content.x,
            y: row.y + 5.0,
            w: (content.w - button_w - if browse { 6.0 } else { 0.0 }).max(0.0),
            h: (row.h - 10.0).max(0.0),
        };
        self.item_field(p, clip_to, hits, FieldId::Path, path, true, true);
        if browse {
            self.item_button(
                p,
                clip_to,
                hits,
                RectF {
                    x: content.x + content.w - button_w,
                    y: row.y + 5.0,
                    w: button_w,
                    h: 30.0,
                },
                i18n::text(key::FAV_BROWSE_SHORT),
                false,
                true,
                FavAction::EditorBrowsePath,
            );
        }
    }

    fn draw_icon_row(
        &mut self,
        p: &mut Painter,
        clip_to: RectF,
        hits: &mut Vec<HitRegion>,
        row: RectF,
        label_w: f32,
    ) {
        self.item_label(p, i18n::text(key::FAV_ICON), row, label_w);
        let content = row_content(row, label_w);
        let preview = RectF { x: content.x + 5.0, y: row.y + 5.0, w: 30.0, h: 30.0 };
        let theme = p.theme.clone();
        p.round_rect(preview, 5.0, faint(theme.text, 0x18));
        let glyph = if !self.icon_auto && !self.text(FieldId::Icon).trim().is_empty() {
            '\u{E8A5}'
        } else {
            kind_glyph(self.kind)
        };
        p.icon(glyph, preview, 18.0, theme.text);

        let auto = RectF { x: preview.x + preview.w + 12.0, y: row.y, w: 76.0, h: row.h };
        let specify = RectF { x: auto.x + auto.w, y: row.y, w: 70.0, h: row.h };
        self.radio(
            p,
            clip_to,
            hits,
            auto,
            i18n::text(key::FAV_ICON_AUTO),
            self.icon_auto,
            true,
            FavAction::EditorIconAuto(true),
        );
        self.radio(
            p,
            clip_to,
            hits,
            specify,
            i18n::text(key::FAV_ICON_SPECIFY),
            !self.icon_auto,
            true,
            FavAction::EditorIconAuto(false),
        );

        let browse_w = 50.0f32.min(content.w);
        let browse = RectF {
            x: content.x + (content.w - browse_w).max(0.0),
            y: row.y + 7.0,
            w: browse_w,
            h: 26.0,
        };
        let path = RectF {
            x: specify.x + specify.w + 6.0,
            y: row.y + 7.0,
            w: (browse.x - specify.x - specify.w - 12.0).max(0.0),
            h: 26.0,
        };
        self.item_field(p, clip_to, hits, FieldId::Icon, path, false, !self.icon_auto);
        self.item_button(
            p,
            clip_to,
            hits,
            browse,
            i18n::text(key::FAV_BROWSE_SHORT),
            false,
            !self.icon_auto,
            FavAction::EditorBrowseIcon,
        );
    }

    fn draw_double_row(
        &mut self,
        p: &mut Painter,
        clip_to: RectF,
        hits: &mut Vec<HitRegion>,
        row: RectF,
        label_w: f32,
    ) -> Option<RectF> {
        self.item_label(p, i18n::text(key::FAV_DOUBLE_CLICK), row, label_w);
        let content = row_content(row, label_w);
        let anchor = RectF {
            x: content.x + 5.0,
            y: row.y + 5.0,
            w: 130.0f32.min((content.w - 10.0).max(0.0)),
            h: 25.0,
        };
        let enabled = self.kind == Kind::File;
        let current = if enabled { self.double } else { DoubleClickKind::Open };
        self.combo(
            p,
            clip_to,
            hits,
            anchor,
            double_label(current),
            enabled,
            self.double_open,
            FavAction::EditorDoubleOpen,
        );
        if self.kind == Kind::File {
            self.item_button(
                p,
                clip_to,
                hits,
                RectF { x: anchor.x + anchor.w + 10.0, y: row.y + 7.0, w: 90.0, h: 21.0 },
                i18n::text(key::FAV_IS_EXCEL),
                self.is_excel,
                true,
                FavAction::EditorToggleExcel,
            );
        }
        Some(anchor)
    }

    fn draw_args_row(
        &mut self,
        p: &mut Painter,
        clip_to: RectF,
        hits: &mut Vec<HitRegion>,
        row: RectF,
        label_w: f32,
    ) {
        self.item_label(p, i18n::text(key::FAV_ARGS), row, label_w);
        let content = row_content(row, label_w);
        let field = RectF { x: content.x, y: row.y + 3.0, w: content.w, h: 28.0 };
        self.item_field(
            p,
            clip_to,
            hits,
            FieldId::Args,
            field,
            false,
            self.kind != Kind::Dir,
        );
    }

    fn draw_memo_row(
        &mut self,
        p: &mut Painter,
        clip_to: RectF,
        hits: &mut Vec<HitRegion>,
        row: RectF,
        label_w: f32,
    ) {
        self.item_label(p, i18n::text(key::FAV_MEMO), row, label_w);
        let content = row_content(row, label_w);
        let memo = RectF {
            x: content.x,
            y: row.y + 5.0,
            w: content.w,
            h: (row.h - 10.0).max(0.0),
        };
        self.item_field(p, clip_to, hits, FieldId::Memo, memo, true, true);
    }

    fn draw_rdp_row(
        &mut self,
        p: &mut Painter,
        clip_to: RectF,
        hits: &mut Vec<HitRegion>,
        row: RectF,
        label_w: f32,
    ) -> RectF {
        let content = row_content(row, label_w);
        let grid = RdpGrid::new(content, self.screen == RdpScreen::Custom);
        let label_style = TextStyle { size: 10.5, color: p.theme.subtext, ..TextStyle::default() };
        let label = |p: &mut Painter, rect: RectF, text: &str| {
            p.text(
                text,
                RectF { w: (rect.w - 10.0).max(0.0), ..rect },
                &TextStyle { align: Align::Right, ..label_style },
            );
        };
        label(p, grid.server_label, i18n::text(key::FAV_RDP_SERVER));
        label(p, grid.user_label, i18n::text(key::FAV_RDP_USER));
        label(p, grid.password_label, i18n::text(key::FAV_RDP_PASSWORD));
        label(p, grid.screen_label, i18n::text(key::FAV_RDP_SCREEN));
        label(p, grid.wait_label, i18n::text(key::FAV_RDP_CREDENTIAL));
        self.item_field(p, clip_to, hits, FieldId::Server, cell_field(grid.server), false, true);
        self.item_field(p, clip_to, hits, FieldId::User, cell_field(grid.user), false, true);
        self.item_field(
            p,
            clip_to,
            hits,
            FieldId::Password,
            cell_field(grid.password),
            false,
            true,
        );
        self.item_field(p, clip_to, hits, FieldId::Wait, cell_field(grid.wait), false, true);
        p.text(
            i18n::text(key::FAV_PASSWORD_NOTE),
            grid.note,
            &TextStyle { size: 10.0, color: p.theme.subtext, ..TextStyle::default() },
        );
        let screen = combo_in_cell(grid.screen);
        self.combo(
            p,
            clip_to,
            hits,
            screen,
            rdp_screen_label(self.screen),
            true,
            self.rdp_screen_open,
            FavAction::EditorRdpScreenOpen,
        );
        if let Some(custom) = grid.custom {
            label(p, custom.width_label, i18n::text(key::FAV_RDP_WIDTH));
            label(p, custom.height_label, i18n::text(key::FAV_RDP_HEIGHT));
            self.item_field(
                p,
                clip_to,
                hits,
                FieldId::Width,
                cell_field(custom.width),
                false,
                true,
            );
            self.item_field(
                p,
                clip_to,
                hits,
                FieldId::Height,
                cell_field(custom.height),
                false,
                true,
            );
        }
        screen
    }

    fn draw_item_footer(
        &mut self,
        p: &mut Painter,
        clip_to: RectF,
        hits: &mut Vec<HitRegion>,
        row: RectF,
    ) {
        let theme = p.theme.clone();
        if !self.error.is_empty() {
            p.text(
                &self.error,
                RectF { x: row.x, y: row.y - 18.0, w: row.w, h: 16.0 },
                &TextStyle {
                    size: 10.5,
                    color: error_color(&theme),
                    align: Align::Center,
                    ..TextStyle::default()
                },
            );
        }
        let cancel_label = i18n::text(key::FAV_CANCEL);
        let save_label = if matches!(&self.subject, Subject::NewItem { .. }) {
            i18n::text(key::FAV_ADD)
        } else {
            i18n::text(key::FAV_CHANGE)
        };
        let cancel = RectF {
            x: row.x + (row.w - 170.0) / 2.0,
            y: row.y + 5.0,
            w: 80.0,
            h: 25.0,
        };
        let save = RectF { x: cancel.x + 90.0, ..cancel };
        self.item_button(
            p,
            clip_to,
            hits,
            cancel,
            cancel_label,
            false,
            true,
            FavAction::EditorCancel,
        );
        self.item_button(
            p,
            clip_to,
            hits,
            save,
            save_label,
            true,
            true,
            FavAction::EditorSave,
        );
    }

    fn draw_double_choices(
        &mut self,
        p: &mut Painter,
        clip_to: RectF,
        hits: &mut Vec<HitRegion>,
        anchor: RectF,
    ) {
        if !self.double_open || self.kind != Kind::File {
            return;
        }
        let Some(options) = double_options(self.kind, self.is_excel) else {
            return;
        };
        let list = combo_list_rect(anchor, options.len(), clip_to);
        let theme = p.theme.clone();
        p.round_rect(list, 4.0, Rgba(theme.tint.0, theme.tint.1, theme.tint.2, 0xFF));
        p.round_rect_stroke(list, 4.0, 1.0, faint(theme.text, 0x40));
        for (i, option) in options.iter().copied().enumerate() {
            let rect = RectF { y: list.y + i as f32 * 26.0, h: 26.0, ..list };
            if self.double == option {
                p.round_rect(rect, 3.0, faint(theme.accent, 0x44));
            }
            p.text(
                double_label(option),
                RectF { x: rect.x + 8.0, w: rect.w - 16.0, ..rect },
                &TextStyle { size: 10.5, color: theme.text, ..TextStyle::default() },
            );
            if let Some(seen) = clip(rect, clip_to) {
                let action = FavAction::EditorDouble(option);
                hits.push(HitRegion {
                    rect: seen,
                    action: Action::Fav(action.clone()),
                    drag: false,
                });
                self.controls.push((seen, action));
            }
        }
    }

    fn draw_rdp_screen_choices(
        &mut self,
        p: &mut Painter,
        clip_to: RectF,
        hits: &mut Vec<HitRegion>,
        anchor: RectF,
    ) {
        if !self.rdp_screen_open || self.kind != Kind::RemoteDesktop {
            return;
        }
        let list = combo_list_rect(anchor, RDP_SCREENS.len(), clip_to);
        let theme = p.theme.clone();
        p.round_rect(list, 4.0, Rgba(theme.tint.0, theme.tint.1, theme.tint.2, 0xFF));
        p.round_rect_stroke(list, 4.0, 1.0, faint(theme.text, 0x40));
        for (i, screen) in RDP_SCREENS.iter().copied().enumerate() {
            let rect = RectF { y: list.y + i as f32 * 26.0, h: 26.0, ..list };
            if self.screen == screen {
                p.round_rect(rect, 3.0, faint(theme.accent, 0x44));
            }
            p.text(
                rdp_screen_label(screen),
                RectF { x: rect.x + 8.0, w: rect.w - 16.0, ..rect },
                &TextStyle { size: 10.5, color: theme.text, ..TextStyle::default() },
            );
            if let Some(seen) = clip(rect, clip_to) {
                let action = FavAction::EditorRdpScreen(screen);
                hits.push(HitRegion {
                    rect: seen,
                    action: Action::Fav(action.clone()),
                    drag: false,
                });
                self.controls.push((seen, action));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn item_field(
        &mut self,
        p: &mut Painter,
        clip_to: RectF,
        hits: &mut Vec<HitRegion>,
        id: FieldId,
        rect: RectF,
        top_aligned: bool,
        enabled: bool,
    ) {
        let theme = p.theme.clone();
        p.round_rect(rect, 6.0, faint(theme.text, if enabled { 0x16 } else { 0x0b }));
        let inner = RectF {
            x: rect.x + 7.0,
            y: rect.y + 4.0,
            w: (rect.w - 14.0).max(0.0),
            h: (rect.h - 8.0).max(0.0),
        };
        if let Some(slot) = self.slots.iter_mut().find(|slot| slot.id == id) {
            slot.field.set_top_aligned(top_aligned);
            if slot.secret {
                slot.field.draw_secret(p, inner, "", 11.5);
            } else {
                slot.field.draw(p, inner, "", 11.5);
            }
        }
        if enabled {
            if let Some(seen) = clip(rect, clip_to) {
                self.field_rects.push((id, seen));
                hits.push(HitRegion {
                    rect: seen,
                    action: Action::Fav(FavAction::EditorFocus(id)),
                    drag: false,
                });
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn radio(
        &mut self,
        p: &mut Painter,
        clip_to: RectF,
        hits: &mut Vec<HitRegion>,
        rect: RectF,
        label: &str,
        selected: bool,
        enabled: bool,
        action: FavAction,
    ) {
        let theme = p.theme.clone();
        if selected {
            p.round_rect(rect, 4.0, faint(theme.accent, 0x28));
        }
        let circle = RectF {
            x: rect.x + 2.0,
            y: rect.y + (rect.h - 12.0) / 2.0,
            w: 12.0,
            h: 12.0,
        };
        p.round_rect(
            circle,
            6.0,
            if selected { theme.accent } else { faint(theme.text, 0x30) },
        );
        if selected {
            p.round_rect(
                RectF { x: circle.x + 3.0, y: circle.y + 3.0, w: 6.0, h: 6.0 },
                3.0,
                Rgba(theme.tint.0, theme.tint.1, theme.tint.2, 0xFF),
            );
        }
        p.text(
            label,
            RectF {
                x: rect.x + 20.0,
                w: (rect.w - 22.0).max(0.0),
                ..rect
            },
            &TextStyle {
                size: 10.5,
                weight: if selected { 600 } else { 400 },
                color: if enabled { theme.text } else { theme.subtext },
                ..TextStyle::default()
            },
        );
        if enabled {
            if let Some(seen) = clip(rect, clip_to) {
                hits.push(HitRegion {
                    rect: seen,
                    action: Action::Fav(action.clone()),
                    drag: false,
                });
                self.controls.push((seen, action));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn combo(
        &mut self,
        p: &mut Painter,
        clip_to: RectF,
        hits: &mut Vec<HitRegion>,
        rect: RectF,
        label: &str,
        enabled: bool,
        open: bool,
        action: FavAction,
    ) {
        let theme = p.theme.clone();
        p.round_rect(
            rect,
            4.0,
            if open { faint(theme.accent, 0x30) } else { faint(theme.text, 0x16) },
        );
        p.text(
            label,
            RectF { x: rect.x + 8.0, w: (rect.w - 26.0).max(0.0), ..rect },
            &TextStyle {
                size: 10.5,
                color: if enabled { theme.text } else { theme.subtext },
                ..TextStyle::default()
            },
        );
        p.text(
            if open { "▲" } else { "▼" },
            RectF { x: rect.x + rect.w - 18.0, w: 14.0, ..rect },
            &TextStyle {
                size: 8.0,
                color: if enabled { theme.text } else { theme.subtext },
                align: Align::Center,
                ..TextStyle::default()
            },
        );
        if enabled {
            if let Some(seen) = clip(rect, clip_to) {
                hits.push(HitRegion {
                    rect: seen,
                    action: Action::Fav(action.clone()),
                    drag: false,
                });
                self.controls.push((seen, action));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn item_button(
        &mut self,
        p: &mut Painter,
        clip_to: RectF,
        hits: &mut Vec<HitRegion>,
        rect: RectF,
        label: &str,
        on: bool,
        enabled: bool,
        action: FavAction,
    ) {
        let theme = p.theme.clone();
        if rect.y + rect.h >= clip_to.y && rect.y <= clip_to.y + clip_to.h {
            p.round_rect(
                rect,
                6.0,
                if on { faint(theme.accent, 0x44) } else { faint(theme.text, 0x18) },
            );
            draw_label_button(
                p,
                rect,
                label,
                &TextStyle {
                    size: 10.5,
                    weight: if on { 600 } else { 400 },
                    color: if enabled { theme.text } else { theme.subtext },
                    align: Align::Center,
                    ..TextStyle::default()
                },
            );
            if enabled {
                if let Some(seen) = clip(rect, clip_to) {
                    hits.push(HitRegion {
                        rect: seen,
                        action: Action::Fav(action.clone()),
                        drag: false,
                    });
                    self.controls.push((seen, action));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn the_modal_keeps_the_first_generations_aspect_ratio_and_is_centred() {
        let area = RectF { x: 10.0, y: 20.0, w: 1000.0, h: 700.0 };
        let r = item_modal_rect(area);
        assert!(close(r.w / r.h, IDEAL_W / IDEAL_H));
        assert!(r.w <= area.w - 8.0 && r.h <= area.h - 8.0);
        assert!(close(r.x + r.w / 2.0, area.x + area.w / 2.0));
        assert!(close(r.y + r.h / 2.0, area.y + area.h / 2.0));
    }

    #[test]
    fn file_rows_match_the_original_measurements_and_leave_the_rest_to_memo() {
        let body = RectF { x: 0.0, y: 0.0, w: 792.0, h: 527.0 };
        let rows = item_rows(body, Kind::File, false);
        assert_eq!(rows.kind.h, 30.0);
        assert_eq!(rows.name.h, 40.0);
        assert_eq!(rows.path.unwrap().h, 160.0);
        assert_eq!(rows.icon.unwrap().h, 40.0);
        assert_eq!(rows.double.unwrap().h, 35.0);
        assert_eq!(rows.args.unwrap().h, 35.0);
        assert!(close(rows.memo.h, 152.0));
        assert!(close(rows.footer.y + rows.footer.h, body.y + body.h));
        assert!(close(rows.memo.y + rows.memo.h, rows.footer.y));
    }

    #[test]
    fn the_palette_row_takes_space_from_memo_not_from_the_footer() {
        let body = RectF { x: 0.0, y: 0.0, w: 792.0, h: 527.0 };
        let closed = item_rows(body, Kind::File, false);
        let open = item_rows(body, Kind::File, true);
        assert_eq!(open.color.unwrap().h, COLOR_ROW_H);
        assert!(close(closed.memo.h - open.memo.h, COLOR_ROW_H));
        assert_eq!(closed.footer, open.footer);
    }

    #[test]
    fn hidden_rows_are_not_drawn_and_give_their_space_to_memo() {
        let body = RectF { x: 0.0, y: 0.0, w: 792.0, h: 527.0 };
        let url = item_rows(body, Kind::Url, false);
        assert!(url.double.is_none() && url.args.is_none());
        assert!(url.path.is_some() && url.icon.is_some());
        let rdp = item_rows(body, Kind::RemoteDesktop, false);
        assert!(rdp.double.is_none() && rdp.args.is_none());
        let null = item_rows(body, Kind::Null, false);
        assert!(null.path.is_none() && null.icon.is_none());
        assert!(null.memo.h > url.memo.h);
    }

    #[test]
    fn all_six_kind_radios_fit_on_one_line_without_overlap() {
        let content = RectF { x: 80.0, y: 0.0, w: 712.0, h: 30.0 };
        let radios = kind_radio_rects(content);
        assert_eq!(radios.len(), 6);
        assert_eq!(radios[0].0, Kind::Dir);
        assert_eq!(radios[5].0, Kind::Null);
        for pair in radios.windows(2) {
            assert_eq!(pair[0].1.y, pair[1].1.y);
            assert_eq!(pair[0].1.h, pair[1].1.h);
            assert!(pair[0].1.x + pair[0].1.w <= pair[1].1.x);
        }
        assert!(radios[0].1.w > radios[3].1.w);
        assert!(radios[3].1.w > radios[4].1.w);
        assert!(radios[5].1.x + radios[5].1.w <= content.x + content.w);
    }

    #[test]
    fn narrow_kind_radios_shrink_instead_of_wrapping() {
        let radios = kind_radio_rects(RectF { x: 0.0, y: 0.0, w: 300.0, h: 30.0 });
        assert!(radios.iter().all(|(_, r)| r.w > 0.0));
        assert!(radios[5].1.x + radios[5].1.w <= 300.01);
    }

    #[test]
    fn double_click_choices_follow_the_original_excel_rule() {
        assert_eq!(double_options(Kind::Url, false), None);
        assert_eq!(double_options(Kind::RemoteDesktop, false), None);
        assert_eq!(double_options(Kind::Null, false), None);
        assert_eq!(double_options(Kind::Dir, false), Some(&[DoubleClickKind::Open][..]));
        assert_eq!(
            double_options(Kind::Command, false),
            Some(&[DoubleClickKind::Open][..])
        );
        assert_eq!(double_options(Kind::File, false), Some(&[DoubleClickKind::Open][..]));
        assert_eq!(
            double_options(Kind::File, true),
            Some(
                &[
                    DoubleClickKind::Open,
                    DoubleClickKind::ReadOnlyOpen,
                    DoubleClickKind::CopyOpen,
                ][..]
            )
        );
    }

    #[test]
    fn rdp_screen_choice_maps_to_the_existing_size_model() {
        let rdp = Rdp::default();
        assert_eq!(RdpScreen::from_rdp(&rdp), RdpScreen::Auto);
        let multi = Rdp { multimon: true, ..Rdp::default() };
        assert_eq!(RdpScreen::from_rdp(&multi), RdpScreen::Multi);
        let hd = Rdp { width: 1920, height: 1080, ..Rdp::default() };
        assert_eq!(RdpScreen::from_rdp(&hd), RdpScreen::Hd1080);
        let qhd = Rdp { width: 2560, height: 1440, ..Rdp::default() };
        assert_eq!(RdpScreen::from_rdp(&qhd), RdpScreen::Qhd1440);
        let custom = Rdp { width: 1024, height: 768, ..Rdp::default() };
        assert_eq!(RdpScreen::from_rdp(&custom), RdpScreen::Custom);
        assert_eq!(RdpScreen::Hd1080.size(), Some((1920, 1080)));
        assert_eq!(RdpScreen::Qhd1440.size(), Some((2560, 1440)));
        assert_eq!(RdpScreen::Custom.size(), None);
    }

    #[test]
    fn rdp_grid_has_full_width_server_and_two_credential_columns() {
        let grid = RdpGrid::new(RectF { x: 0.0, y: 0.0, w: 700.0, h: 160.0 }, false);
        assert_eq!(grid.server.y, 0.0);
        assert_eq!(grid.server.w, grid.user.w + grid.password_label.w + grid.password.w);
        assert_eq!(grid.user.y, grid.password.y);
        assert!(grid.user.x < grid.password.x);
        assert_eq!(grid.custom, None);
        let custom = RdpGrid::new(RectF { x: 0.0, y: 0.0, w: 700.0, h: 160.0 }, true);
        assert!(custom.custom.is_some());
        assert_eq!(custom.custom.unwrap().width.y, 128.0);
    }

    #[test]
    fn tab_order_follows_the_new_rows_and_skips_hidden_fields() {
        use FieldId::*;
        let mut order = Vec::new();
        let mut current = Name;
        for _ in 0..5 {
            current = next_item_field(current, Kind::File, RdpScreen::Auto, true, true).unwrap();
            order.push(current);
        }
        assert_eq!(order, [Color, Path, Args, Memo, Name]);

        let mut order = Vec::new();
        let mut current = Name;
        for _ in 0..4 {
            current = next_item_field(current, Kind::Url, RdpScreen::Auto, true, false).unwrap();
            order.push(current);
        }
        assert_eq!(order, [Path, Memo, Name, Path]);

        assert!(item_field_focusable(Width, Kind::RemoteDesktop, RdpScreen::Custom, true, false));
        assert!(!item_field_focusable(Width, Kind::RemoteDesktop, RdpScreen::Auto, true, false));
        assert!(!item_field_focusable(Args, Kind::Dir, RdpScreen::Auto, true, false));
        assert!(!item_field_focusable(Icon, Kind::File, RdpScreen::Auto, true, false));
        assert!(item_field_focusable(Icon, Kind::File, RdpScreen::Auto, false, false));
    }

    #[test]
    fn a_combo_opens_inside_the_body_and_flips_above_at_the_bottom() {
        let bounds = RectF { x: 0.0, y: 0.0, w: 400.0, h: 300.0 };
        let below = combo_list_rect(RectF { x: 10.0, y: 40.0, w: 130.0, h: 25.0 }, 3, bounds);
        assert_eq!(below.y, 65.0);
        assert_eq!(below.w, 190.0);
        let above = combo_list_rect(RectF { x: 10.0, y: 280.0, w: 130.0, h: 25.0 }, 3, bounds);
        assert!(above.y < 280.0);
        assert!(above.y >= bounds.y);
    }

    #[test]
    fn auto_icon_clears_the_path_and_color_button_toggles_the_palette() {
        let mut editor = Editor::add_item("folder", Kind::File);
        editor.set_icon("shell.dll,3");
        assert!(!editor.icon_auto);
        editor.handle(&crate::favorites::panel::FavAction::EditorIconAuto(true), HWND::default());
        assert!(editor.icon_auto);
        assert!(editor.text(FieldId::Icon).is_empty());
        editor.handle(&crate::favorites::panel::FavAction::EditorIconAuto(false), HWND::default());
        assert!(!editor.icon_auto);
        assert_eq!(editor.text(FieldId::Icon), "shell.dll,3");
        assert!(!editor.color_open);
        editor.handle(&crate::favorites::panel::FavAction::EditorToggleColor, HWND::default());
        assert!(editor.color_open);
        editor.handle(&crate::favorites::panel::FavAction::EditorToggleColor, HWND::default());
        assert!(!editor.color_open);
    }

    #[test]
    fn a_custom_rdp_screen_commits_its_width_and_height() {
        let mut editor = Editor::add_item("folder", Kind::RemoteDesktop);
        editor.set_text(FieldId::Name, "Desk".into());
        editor.set_text(FieldId::Server, "host".into());
        editor.handle(
            &crate::favorites::panel::FavAction::EditorRdpScreen(RdpScreen::Custom),
            HWND::default(),
        );
        editor.set_text(FieldId::Width, "1024".into());
        editor.set_text(FieldId::Height, "768".into());
        let EditValue::Item(item) = editor.commit().expect("custom RDP size is valid") else {
            panic!("an item was expected");
        };
        assert_eq!((item.rdp.width, item.rdp.height, item.rdp.multimon), (1024, 768, false));
        assert_eq!(item.full_path, "host");
    }
}
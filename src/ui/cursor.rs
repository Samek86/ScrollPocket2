//! Mouse cursor shapes, shared by the island and its extra windows.
//!
//! The shape says what a press would do: a hand over buttons, an I-beam over
//! text, and the arrow over everything else. Resizing keeps its own cursors.

use windows::Win32::UI::WindowsAndMessaging::{
    IDC_ARROW, IDC_HAND, IDC_IBEAM, IDC_SIZENS, IDC_SIZENWSE, LoadCursorW, SetCursor,
};
use windows::core::PCWSTR;

use super::hit::Action;
use crate::calendar::editor::EditorAction;
use crate::calendar::panel::CalAction;
use crate::clipboard::panel::ClipAction;
use crate::controls::panel::CtlAction;
use crate::favorites::panel::FavAction;
use crate::notes::panel::NoteAction;
use crate::sticky::panel::StickyAction;
use crate::taskmgr::panel::TaskAction;
use crate::texttemplate::panel::TextTemplateAction;
use crate::timer::panel::TimerAction;
use crate::todo::panel::TodoAction;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorKind {
    Arrow,
    Hand,
    Text,
    ResizeNwSe,
    ResizeNs,
}

impl CursorKind {
    fn id(self) -> PCWSTR {
        match self {
            CursorKind::Arrow => IDC_ARROW,
            CursorKind::Hand => IDC_HAND,
            CursorKind::Text => IDC_IBEAM,
            CursorKind::ResizeNwSe => IDC_SIZENWSE,
            CursorKind::ResizeNs => IDC_SIZENS,
        }
    }

    /// Makes this the mouse cursor now. `WM_SETCURSOR` handlers answer 1
    /// after this so Windows does not put the class cursor back.
    pub fn apply(self) {
        unsafe {
            if let Ok(cursor) = LoadCursorW(None, self.id()) {
                SetCursor(Some(cursor));
            }
        }
    }
}

/// The cursor for a clickable region. Text fields take an I-beam, regions
/// that only stop a click take the arrow, and everything else is a button.
pub fn for_action(action: &Action) -> CursorKind {
    use CursorKind::*;
    match action {
        Action::Task(TaskAction::Search) => Text,
        Action::Clip(ClipAction::FocusSearch | ClipAction::EditFocus) => Text,
        Action::Clip(ClipAction::Block) => Arrow,
        Action::Cal(CalAction::Editor(EditorAction::Block | EditorAction::CloseCombo)) => Arrow,
        Action::Cal(CalAction::Editor(
            EditorAction::FocusTitle
            | EditorAction::FocusDate
            | EditorAction::FocusStart
            | EditorAction::FocusEnd
            | EditorAction::FocusCustomTime
            | EditorAction::FocusMemo,
        )) => Text,
        Action::Note(
            NoteAction::FocusSearch | NoteAction::FocusEditor | NoteAction::FocusPrompt,
        ) => Text,
        Action::Note(NoteAction::Block) => Arrow,
        Action::Sticky(StickyAction::FocusTitle | StickyAction::FocusBody) => Text,
        Action::TextTemplate(
            TextTemplateAction::FocusSearch
            | TextTemplateAction::FocusName
            | TextTemplateAction::FocusTags
            | TextTemplateAction::Focus(_),
        ) => Text,
        Action::Todo(TodoAction::Write) => Text,
        Action::Timer(TimerAction::FocusAlarmTime | TimerAction::FocusAlarmLabel) => Text,
        Action::Fav(FavAction::FocusSearch | FavAction::EditorFocus(_)) => Text,
        Action::Fav(FavAction::EditorBlock | FavAction::LaunchBlock) => Arrow,
        Action::Update(crate::ui::hit::UpdateAction::Block) => Arrow,
        Action::Ctl(CtlAction::Slider(_) | CtlAction::Slide(..)) => Hand,
        _ => Hand,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_fields_take_the_ibeam() {
        let text = [
            Action::Task(TaskAction::Search),
            Action::Clip(ClipAction::FocusSearch),
            Action::Clip(ClipAction::EditFocus),
            Action::Cal(CalAction::Editor(EditorAction::FocusTitle)),
            Action::Cal(CalAction::Editor(EditorAction::FocusDate)),
            Action::Cal(CalAction::Editor(EditorAction::FocusStart)),
            Action::Cal(CalAction::Editor(EditorAction::FocusEnd)),
            Action::Cal(CalAction::Editor(EditorAction::FocusCustomTime)),
            Action::Cal(CalAction::Editor(EditorAction::FocusMemo)),
            Action::Note(NoteAction::FocusSearch),
            Action::Note(NoteAction::FocusEditor),
            Action::Note(NoteAction::FocusPrompt),
            Action::Sticky(StickyAction::FocusTitle),
            Action::Sticky(StickyAction::FocusBody),
            Action::TextTemplate(TextTemplateAction::FocusSearch),
            Action::TextTemplate(TextTemplateAction::FocusName),
            Action::TextTemplate(TextTemplateAction::FocusTags),
            Action::TextTemplate(TextTemplateAction::Focus(
                crate::texttemplate::panel::Slot::Body,
            )),
            Action::Todo(TodoAction::Write),
            Action::Timer(TimerAction::FocusAlarmTime),
            Action::Timer(TimerAction::FocusAlarmLabel),
            Action::Fav(FavAction::FocusSearch),
            Action::Fav(FavAction::EditorFocus(
                crate::favorites::editor::FieldId::Name,
            )),
        ];
        for action in &text {
            assert_eq!(for_action(action), CursorKind::Text, "{action:?}");
        }
    }

    #[test]
    fn click_blockers_take_the_arrow() {
        let blocks = [
            Action::Clip(ClipAction::Block),
            Action::Note(NoteAction::Block),
            Action::Fav(FavAction::EditorBlock),
            Action::Fav(FavAction::LaunchBlock),
            Action::Cal(CalAction::Editor(EditorAction::Block)),
            Action::Cal(CalAction::Editor(EditorAction::CloseCombo)),
        ];
        for action in &blocks {
            assert_eq!(for_action(action), CursorKind::Arrow, "{action:?}");
        }
    }

    #[test]
    fn buttons_tabs_and_sliders_take_the_hand() {
        let hands = [
            Action::SelectTab(crate::panels::PanelId::Clock),
            Action::OpenSettings,
            Action::ScrollTabs(1),
            Action::Ctl(CtlAction::Slider(crate::controls::panel::Slider::Volume)),
            Action::Ctl(CtlAction::Slide(
                crate::controls::panel::Slider::Volume,
                0.5,
                false,
            )),
            Action::Clock(crate::clock::panel::ClockAction::ToggleDate),
            Action::Weather(crate::weather::panel::WeatherAction::Refresh),
            Action::Fav(FavAction::EditorSave),
            Action::Cal(CalAction::Editor(EditorAction::Save)),
        ];
        for action in &hands {
            assert_eq!(for_action(action), CursorKind::Hand, "{action:?}");
        }
    }
}

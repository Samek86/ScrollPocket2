//! 予定の出どころ。このパソコン、チーム、購読カレンダー（読み取り専用）。
//! 購読カレンダーは新しい予定の保存先にならない。

use crate::i18n::{self, key, Language};

/// 書き込める保存先。購読（Google など）はここには入らない。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventHome {
    ThisPc,
    Team,
}

/// チームのカレンダーを使えるときの選択肢。購読カレンダーは含まない。
pub fn homes_for(team_writable: bool) -> Vec<EventHome> {
    let mut homes = vec![EventHome::ThisPc];
    if team_writable {
        homes.push(EventHome::Team);
    }
    homes
}

/// 前回の保存先を、今も選べるときだけ使う。無ければこのパソコン。
pub fn choose_home(saved: Option<EventHome>, offered: &[EventHome]) -> EventHome {
    if let Some(saved) = saved
        && offered.contains(&saved)
    {
        return saved;
    }
    offered.first().copied().unwrap_or(EventHome::ThisPc)
}

pub fn home_label(home: EventHome) -> &'static str {
    i18n::text(match home {
        EventHome::ThisPc => key::CALENDAR_SOURCE_THIS_PC,
        EventHome::Team => key::CALENDAR_SOURCE_TEAM,
    })
}

/// 一覧とツールチップの「出どころ · 残り」。
pub fn detail_line(source: &str, rest: &str) -> String {
    if rest.is_empty() {
        source.to_string()
    } else {
        format!("{source} · {rest}")
    }
}

/// ツールチップの一行。出どころを先頭に置き、幅が足りないときも切れないようにする。
pub fn tip_line(source: &str, when: &str, title: &str) -> String {
    match (when.is_empty(), title.is_empty()) {
        (true, true) => source.to_string(),
        (true, false) => format!("{source} · {title}"),
        (false, true) => format!("{source} · {when}"),
        (false, false) => format!("{source} · {when}  {title}"),
    }
}

/// 購読予定を編集しようとしたときの案内。Google のときは Google カレンダーで
/// 直すよう書く。
pub fn readonly_notice(name: &str, google: bool) -> String {
    let key = if google {
        key::CALENDAR_FEED_READONLY_GOOGLE
    } else {
        key::CALENDAR_FEED_READONLY
    };
    i18n::fill(key, &[("name", name)])
}

pub fn parse_home(text: &str) -> Option<EventHome> {
    match text.trim() {
        "this_pc" => Some(EventHome::ThisPc),
        "team" => Some(EventHome::Team),
        _ => None,
    }
}

pub fn home_text(home: EventHome) -> &'static str {
    match home {
        EventHome::ThisPc => "this_pc",
        EventHome::Team => "team",
    }
}

fn home_file() -> std::path::PathBuf {
    crate::config::data_dir()
        .join("Config")
        .join("calendar-home.txt")
}

/// 前回の保存先。ファイルが無い・壊れているときは `None`（このパソコン）。
pub fn load_saved_home() -> Option<EventHome> {
    let text = std::fs::read_to_string(home_file()).ok()?;
    parse_home(&text)
}

pub fn store_saved_home(home: EventHome) {
    let path = home_file();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, home_text(home));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{self, text_in};

    #[test]
    fn writable_homes_are_this_pc_and_maybe_the_team() {
        assert_eq!(homes_for(false), vec![EventHome::ThisPc]);
        assert_eq!(
            homes_for(true),
            vec![EventHome::ThisPc, EventHome::Team]
        );
    }

    #[test]
    fn the_last_choice_is_kept_only_while_it_can_still_be_written() {
        let both = homes_for(true);
        let local = homes_for(false);
        assert_eq!(choose_home(Some(EventHome::Team), &both), EventHome::Team);
        assert_eq!(choose_home(Some(EventHome::ThisPc), &both), EventHome::ThisPc);
        assert_eq!(
            choose_home(Some(EventHome::Team), &local),
            EventHome::ThisPc,
            "a team choice is not offered when the team calendar cannot be written"
        );
        assert_eq!(choose_home(None, &both), EventHome::ThisPc);
        assert_eq!(choose_home(Some(EventHome::Team), &[]), EventHome::ThisPc);
    }

    #[test]
    fn the_saved_choice_round_trips_and_ignores_anything_else() {
        assert_eq!(parse_home(home_text(EventHome::ThisPc)), Some(EventHome::ThisPc));
        assert_eq!(parse_home(home_text(EventHome::Team)), Some(EventHome::Team));
        assert_eq!(parse_home("  team \n"), Some(EventHome::Team));
        assert_eq!(parse_home("google"), None);
        assert_eq!(parse_home("feed"), None);
        assert_eq!(parse_home(""), None);
    }

    #[test]
    fn this_pc_and_the_team_are_named_in_each_language() {
        assert_eq!(text_in(Language::Ja, key::CALENDAR_SOURCE_THIS_PC), "このパソコン");
        assert_eq!(text_in(Language::En, key::CALENDAR_SOURCE_THIS_PC), "This PC");
        assert_eq!(text_in(Language::Ko, key::CALENDAR_SOURCE_THIS_PC), "이 컴퓨터");
        assert_eq!(text_in(Language::Ja, key::CALENDAR_SOURCE_TEAM), "チーム");
        assert_eq!(text_in(Language::En, key::CALENDAR_SOURCE_TEAM), "Team");
        assert_eq!(text_in(Language::Ko, key::CALENDAR_SOURCE_TEAM), "팀");
        for language in [Language::Ja, Language::En, Language::Ko] {
            let save_to = text_in(language, key::CALENDAR_SAVE_TO);
            assert_ne!(save_to, key::CALENDAR_SAVE_TO);
            assert!(!save_to.is_empty());
        }
    }

    #[test]
    fn lines_lead_with_the_source_so_a_narrow_row_keeps_it() {
        assert_eq!(
            detail_line("이 컴퓨터", "10:00 · 업무 · 알림 없음"),
            "이 컴퓨터 · 10:00 · 업무 · 알림 없음"
        );
        assert_eq!(detail_line("가족용", "19:00"), "가족용 · 19:00");
        assert_eq!(detail_line("팀", ""), "팀");
        assert_eq!(
            tip_line("This PC", "10:00", "Dentist"),
            "This PC · 10:00  Dentist"
        );
        assert_eq!(tip_line("가족용", "終日", "夕食"), "가족용 · 終日  夕食");
        assert_eq!(tip_line("Team", "", "Stand-up"), "Team · Stand-up");
        assert!(tip_line("이 컴퓨터", "10:00", "Dentist").starts_with("이 컴퓨터"));
    }

    #[test]
    fn a_followed_event_is_read_only_and_google_says_where_to_edit() {
        for language in [Language::Ja, Language::En, Language::Ko] {
            let google = i18n::fill_in(
                language,
                key::CALENDAR_FEED_READONLY_GOOGLE,
                &[("name", "가족용")],
            );
            let other = i18n::fill_in(language, key::CALENDAR_FEED_READONLY, &[("name", "Outlook")]);
            assert!(google.contains("가족용"), "{language:?} {google}");
            assert!(other.contains("Outlook"), "{language:?} {other}");
            assert!(
                google.contains("Google"),
                "{language:?} should name Google Calendar: {google}"
            );
            assert!(
                !other.contains("Google"),
                "{language:?} other calendars are not Google: {other}"
            );
            let readonly = match language {
                Language::Ja => "読み取り専用",
                Language::En => "read-only",
                Language::Ko => "읽기 전용",
            };
            assert!(google.contains(readonly), "{google}");
            assert!(other.contains(readonly), "{other}");
        }
        let google = readonly_notice("가족용", true);
        let other = readonly_notice("Outlook", false);
        assert!(google.contains("가족용") && google.contains("読み取り専用"));
        assert!(other.contains("Outlook") && !other.contains("Google"));
    }
}

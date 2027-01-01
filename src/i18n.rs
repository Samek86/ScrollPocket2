//! 表示言語と、UI 文字列の置き場所。
//!
//! 文字列はキーごとに日本語・英語・韓国語を並べる。設定の `language` が
//! `ja` / `en` / `ko` 以外なら日本語を使う。

use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Deserializer};

/// UI の表示言語。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u8)]
pub enum Language {
    /// 日本語（既定）。
    #[default]
    Ja = 0,
    En = 1,
    Ko = 2,
}

impl Language {
    /// 設定に書く値。
    pub const fn code(self) -> &'static str {
        match self {
            Language::Ja => "ja",
            Language::En => "en",
            Language::Ko => "ko",
        }
    }

    /// 設定値から言語を決める。未知の値は日本語へフォールバックする。
    pub fn from_code(code: &str) -> Language {
        match code {
            "ja" => Language::Ja,
            "en" => Language::En,
            "ko" => Language::Ko,
            _ => Language::Ja,
        }
    }

    fn from_raw(raw: u8) -> Language {
        match raw {
            1 => Language::En,
            2 => Language::Ko,
            _ => Language::Ja,
        }
    }
}

impl<'de> Deserialize<'de> for Language {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let code = String::deserialize(d)?;
        Ok(Language::from_code(&code))
    }
}

/// 24h or 12h clock display. Unset in the config means the language
/// default: Japanese 24h, English and Korean 12h. An explicit choice
/// is kept across language changes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ClockFormat {
    H24,
    H12,
}

impl ClockFormat {
    pub const fn code(self) -> &'static str {
        match self {
            ClockFormat::H24 => "24h",
            ClockFormat::H12 => "12h",
        }
    }

    pub fn from_code(code: &str) -> Option<ClockFormat> {
        match code {
            "24h" => Some(ClockFormat::H24),
            "12h" => Some(ClockFormat::H12),
            _ => None,
        }
    }

    pub fn default_for(language: Language) -> ClockFormat {
        match language {
            Language::Ja => ClockFormat::H24,
            Language::En | Language::Ko => ClockFormat::H12,
        }
    }
}

impl<'de> Deserialize<'de> for ClockFormat {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let code = String::deserialize(d)?;
        ClockFormat::from_code(&code)
            .ok_or_else(|| serde::de::Error::custom("clock_format must be \"24h\" or \"12h\""))
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(Language::Ja as u8);
/// 0 = unset (language default), 1 = 24h, 2 = 12h.
static CLOCK_FORMAT: AtomicU8 = AtomicU8::new(0);

pub fn set_clock_format(format: Option<ClockFormat>) {
    CLOCK_FORMAT.store(
        match format {
            None => 0,
            Some(ClockFormat::H24) => 1,
            Some(ClockFormat::H12) => 2,
        },
        Ordering::Relaxed,
    );
}

/// The clock format in effect: the explicit choice, else the
/// current language's default.
pub fn clock_format() -> ClockFormat {
    match CLOCK_FORMAT.load(Ordering::Relaxed) {
        1 => ClockFormat::H24,
        2 => ClockFormat::H12,
        _ => ClockFormat::default_for(language()),
    }
}

/// 現在の表示言語を変える。設定の再読み込み時に呼ぶ。
pub fn set_language(language: Language) {
    CURRENT.store(language as u8, Ordering::Relaxed);
}

/// 現在の表示言語。
pub fn language() -> Language {
    Language::from_raw(CURRENT.load(Ordering::Relaxed))
}

/// 現在の言語で `key` の文字列を引く。
pub fn text(key: &str) -> &str {
    text_in(language(), key)
}

/// `key` の文字列の `{name}` のような差し込みを埋める。動的な文は
/// 言語ごとに語順が違うので、部品を連結せずテンプレートで持つ。
pub fn fill(key: &str, parts: &[(&str, &str)]) -> String {
    fill_in(language(), key, parts)
}

/// `fill` in a chosen language (the Settings window's own).
pub fn fill_in(language: Language, key: &str, parts: &[(&str, &str)]) -> String {
    let mut out = text_in(language, key).to_string();
    for (name, value) in parts {
        out = out.replace(&format!("{{{name}}}"), value);
    }
    out
}

/// `language` で `key` の文字列を引く。未知のキーはキー自身を返す。
pub fn text_in(language: Language, key: &str) -> &str {
    let (ja, en, ko) = match key {
        key::SETTINGS_TITLE => ("設定", "Settings", "설정"),
        key::SETTINGS_OPEN => ("設定を開く", "Open settings", "설정 열기"),
        key::TABS_SCROLL_LEFT => (
            "タブを左へスクロール",
            "Scroll tabs left",
            "탭을 왼쪽으로 스크롤",
        ),
        key::TABS_SCROLL_RIGHT => (
            "タブを右へスクロール",
            "Scroll tabs right",
            "탭을 오른쪽으로 스크롤",
        ),
        key::LANGUAGE_LABEL => ("言語", "Language", "언어"),
        key::TEXT_SIZE_LABEL => ("文字サイズ", "Text size", "글자 크기"),
        key::TEXT_SIZE_DESC => (
            "アプリ全体の文字の大きさ",
            "Text size across the whole app",
            "앱 전체 글자 크기",
        ),
        key::TEXT_SIZE_SMALL => ("小さい", "Small", "작게"),
        key::TEXT_SIZE_NORMAL => ("普通", "Normal", "보통"),
        key::TEXT_SIZE_LARGE => ("大きい", "Large", "크게"),
        key::LANGUAGE_DESC => (
            "設定画面とメニューの表示言語",
            "Language used in Settings and menus",
            "설정 화면과 메뉴에 사용할 언어",
        ),
        key::LANGUAGE_JA => ("日本語", "日本語", "日本語"),
        key::LANGUAGE_EN => ("English", "English", "English"),
        key::LANGUAGE_KO => ("한국어", "한국어", "한국어"),

        key::PAGE_GENERAL => ("一般", "General", "일반"),
        key::PAGE_APPEARANCE => ("外観", "Appearance", "모양"),
        key::PAGE_BEHAVIOUR => ("動作", "Behaviour", "동작"),
        key::PAGE_SHORTCUTS => ("ショートカット", "Shortcuts", "단축키"),
        key::PAGE_POPUPS => ("ポップアップ", "Popups", "팝업"),
        key::PAGE_TABS => ("タブ", "Tabs", "탭"),
        key::PAGE_TEAM => ("チーム", "Team", "팀"),

        key::TEAM_MODE => ("チームモード", "Team mode", "팀 모드"),
        key::DESC_TEAM_MODE => (
            "ファイルサーバーのチームデータを使います。オフのときはチームの表示もアクセスもありません",
            "Uses team data on a file server. Off hides team UI and makes no team file access",
            "파일 서버의 팀 데이터를 사용합니다. 끄면 팀 UI와 팀 파일 접근이 없습니다",
        ),
        key::TEAM_ROOT => ("チームルート", "Team root folder", "팀 루트 폴더"),
        key::DESC_TEAM_ROOT => (
            "Team.yaml と Packs フォルダーを含む共有フォルダー",
            "The shared folder that contains Team.yaml and the Packs folder",
            "Team.yaml과 Packs 폴더가 있는 공유 폴더",
        ),
        key::TEAM_ROOT_HINT => (
            "\\\\server\\share\\team",
            "\\\\server\\share\\team",
            "\\\\server\\share\\team",
        ),
        key::TEAM_BROWSE => ("参照…", "Browse…", "찾아보기…"),
        key::TEAM_APPLY => ("保存", "Apply", "적용"),
        key::TEAM_STATUS => ("接続状態", "Connection", "연결 상태"),
        key::TEAM_STATUS_DISABLED => ("オフ", "Off", "꺼짐"),
        key::TEAM_STATUS_NOT_SET => (
            "フォルダーが未設定です",
            "No folder selected",
            "폴더가 설정되지 않았습니다",
        ),
        key::TEAM_STATUS_CHECKING => ("確認しています…", "Checking…", "확인하는 중…"),
        key::TEAM_STATUS_REACHABLE => ("接続できます", "Reachable", "연결할 수 있습니다"),
        key::TEAM_STATUS_UNREACHABLE => (
            "フォルダーに接続できません",
            "Folder not reachable",
            "폴더에 연결할 수 없습니다",
        ),
        key::PERSONAL => ("個人", "Personal", "개인"),
        key::TEAM_SCOPE => ("チーム", "Team", "팀"),
        key::TEAM_WORK_FOLDER => (
            "チームの Work フォルダー",
            "Team work folder",
            "팀 작업 폴더",
        ),
        key::TEAM_EXTERNAL_UPDATE => (
            "外部更新あり",
            "External update",
            "외부 업데이트 있음",
        ),
        key::TEAM_EXTERNAL_UPDATE_EDITING => (
            "外部更新あり・編集中のため自動更新を保留しました",
            "External update · auto-refresh held while editing",
            "외부 업데이트 있음 · 편집 중이라 자동 새로고침을 보류했습니다",
        ),
        key::TEAM_CONFLICT => (
            "他のユーザーが更新したため保存できませんでした。再読み込みしてください",
            "Another user updated this; reload before saving",
            "다른 사용자가 업데이트하여 저장하지 못했습니다. 다시 불러오세요",
        ),
        key::TEAM_LOCKED_BY => (
            "{name} が編集中です",
            "{name} is editing this",
            "{name} 님이 편집 중입니다",
        ),
        key::TEAM_LOCKED => (
            "他ユーザーが編集中です",
            "Another user is editing this",
            "다른 사용자가 편집 중입니다",
        ),
        key::TEAM_SAVE_FAILED => (
            "チーム共有ファイルへ保存できませんでした。変更は保持しています",
            "Could not save to the shared team file; your changes are kept",
            "팀 공유 파일에 저장하지 못했습니다. 변경 내용은 유지됩니다",
        ),
        key::TEAM_DRAFT_SAVED => (
            "競合下書きを退避しました: {path}",
            "Conflict draft saved: {path}",
            "충돌 초안을 저장했습니다: {path}",
        ),
        key::TEAM_READ_ONLY => (
            "読み取り専用です",
            "Read-only",
            "읽기 전용입니다",
        ),
        key::TEAM_RELOAD => ("再読み込み", "Reload", "다시 불러오기"),
        key::TEAM_RELOAD_DISCARD => (
            "共有ファイルの最新版を読み込みますか？未保存の変更は破棄されます。",
            "Reload the latest shared copy? Unsaved changes will be discarded.",
            "공유 파일의 최신본을 불러올까요? 저장되지 않은 변경은 버려집니다.",
        ),
        key::PAGE_DATA_ABOUT => ("データとアプリ情報", "Data & about", "데이터 및 정보"),

        key::TAB_CALENDAR => ("カレンダー", "Calendar", "캘린더"),
        key::TAB_NOTES => ("メモ", "Memo", "메모"),
        key::TAB_STICKY => ("付箋", "Sticky notes", "메모지"),
        key::STICKY_NEW => ("新規", "New", "새로 만들기"),
        key::STICKY_PIN => ("貼る", "Pin", "고정"),
        key::STICKY_UNPIN => ("外す", "Unpin", "고정 해제"),
        key::STICKY_HIDE => ("隠す", "Hide", "숨기기"),
        key::STICKY_DELETE => ("削除", "Delete", "삭제"),
        key::STICKY_RESTORE => ("復元", "Restore", "복원"),
        key::STICKY_PURGE => ("完全削除", "Delete forever", "영구 삭제"),
        key::STICKY_ALL => ("すべて", "All", "전체"),
        key::STICKY_TRASH => ("ゴミ箱", "Trash", "휴지통"),
        key::STICKY_EMPTY => ("付箋がありません", "No sticky notes", "메모지가 없습니다"),
        key::STICKY_TRASH_EMPTY => ("ゴミ箱は空です", "Trash is empty", "휴지통이 비었습니다"),
        key::STICKY_SELECT_PROMPT => (
            "付箋を選ぶか、新しく作成してください",
            "Select a note or make a new one",
            "메모지를 선택하거나 새로 만드세요",
        ),
        key::STICKY_TITLE_HINT => ("タイトル", "Title", "제목"),
        key::STICKY_BODY_HINT => ("ここに書く", "Write here", "여기에 입력하세요"),
        key::STICKY_UNTITLED => ("(無題)", "(untitled)", "(제목 없음)"),
        key::STICKY_VISIBLE => ("表示中", "On desktop", "바탕 화면에 표시 중"),
        key::STICKY_HIDDEN => ("非表示", "Hidden", "숨김"),
        key::STICKY_MENU_NEW => ("新規付箋", "New sticky note", "새 메모지"),
        key::STICKY_MENU_RENAME => ("タイトル変更", "Rename", "제목 변경"),
        key::STICKY_MENU_COLLAPSE => ("折りたたみ", "Collapse", "접기"),
        key::STICKY_MENU_EXPAND => ("展開", "Expand", "펼치기"),
        key::STICKY_MENU_COLOR => ("色", "Color", "색"),
        key::STICKY_MENU_TOPMOST => ("最前面に固定", "Keep on top", "항상 위에 고정"),
        key::STICKY_MENU_KEEP_VISIBLE => (
            "メインウィンドウ格納時も表示を残す",
            "Keep visible when the main window is tucked away",
            "메인 창을 접어도 표시 유지",
        ),
        key::STICKY_MENU_REMINDER => ("リマインダー", "Reminder", "리마인더"),
        key::STICKY_REMINDER_OFF => ("なし", "Off", "없음"),
        key::STICKY_REMINDER_10M => ("10分後", "In 10 minutes", "10분 뒤"),
        key::STICKY_REMINDER_1H => ("1時間後", "In 1 hour", "1시간 뒤"),
        key::STICKY_REMINDER_TOMORROW => ("明日 9:00", "Tomorrow 09:00", "내일 09:00"),
        key::STICKY_REMINDER_DAILY => ("毎日 9:00", "Every day 09:00", "매일 09:00"),
        key::STICKY_REMINDER_WEEKLY => ("毎週 9:00", "Every week 09:00", "매주 09:00"),
        key::STICKY_MENU_FORMAT => ("書式", "Format", "서식"),
        key::STICKY_MENU_BOLD => ("太字", "Bold", "굵게"),
        key::STICKY_MENU_ITALIC => ("斜体", "Italic", "기울임꼴"),
        key::STICKY_MENU_UNDERLINE => ("下線", "Underline", "밑줄"),
        key::STICKY_MENU_BULLETS => ("箇条書き", "Bulleted list", "글머리 기호"),
        key::STICKY_MENU_UNDO => ("元に戻す", "Undo", "실행 취소"),
        key::STICKY_MENU_CUT => ("切り取り", "Cut", "잘라내기"),
        key::STICKY_MENU_COPY => ("コピー", "Copy", "복사"),
        key::STICKY_MENU_PASTE => ("貼り付け", "Paste", "붙여넣기"),
        key::STICKY_MENU_PASTE_PLAIN => (
            "書式なしで貼り付け",
            "Paste as plain text",
            "서식 없이 붙여넣기",
        ),
        key::STICKY_MENU_DELETE_SELECTION => ("削除", "Delete", "삭제"),
        key::STICKY_MENU_SELECT_ALL => ("すべて選択", "Select all", "모두 선택"),
        key::STICKY_MENU_CLEAR_FORMAT => ("書式をクリア", "Clear formatting", "서식 지우기"),
        key::STICKY_FORMAT_SIZE => ("サイズ", "Size", "크기"),
        key::STICKY_FORMAT_STYLE => ("スタイル", "Style", "스타일"),
        key::STICKY_FORMAT_PARAGRAPH => ("段落", "Paragraph", "단락"),
        key::STICKY_FORMAT_INSERT => ("挿入", "Insert", "삽입"),
        key::STICKY_DELETE_CONFIRM => (
            "この付箋を削除しますか？",
            "Delete this sticky note?",
            "이 메모지를 삭제할까요?",
        ),
        key::STICKY_COLOR_YELLOW => ("黄色", "Yellow", "노란색"),
        key::STICKY_COLOR_BLUE => ("青", "Blue", "파란색"),
        key::STICKY_COLOR_GREEN => ("緑", "Green", "초록색"),
        key::STICKY_COLOR_PINK => ("ピンク", "Pink", "분홍색"),
        key::STICKY_COLOR_PURPLE => ("紫", "Purple", "보라색"),
        key::STICKY_COLOR_WHITE => ("白", "White", "흰색"),
        key::MEMO_SEARCH => ("検索…", "Search…", "검색…"),
        key::MEMO_SEARCHING => ("検索中…", "Searching…", "검색 중…"),
        key::MEMO_SEARCH_RESULTS => ("検索結果", "Search results", "검색 결과"),
        key::MEMO_NEW_MEMO => ("メモを追加", "New memo", "메모 추가"),
        key::MEMO_NEW_GROUP => ("グループを追加", "New group", "그룹 추가"),
        key::MEMO_NEW_SUBGROUP => ("サブグループを追加", "New subgroup", "하위 그룹 추가"),
        key::MEMO_RENAME => ("名前変更", "Rename", "이름 바꾸기"),
        key::MEMO_DELETE => ("削除", "Delete", "삭제"),
        key::MEMO_DELETE_GROUP => ("グループを削除", "Delete group", "그룹 삭제"),
        key::MEMO_DELETE_TO_TRASH => ("ゴミ箱へ移動", "Move to .trash", ".trash로 이동"),
        key::MEMO_OPEN => ("開く", "Open", "열기"),
        key::MEMO_DUPLICATE => ("複製", "Duplicate", "복제"),
        key::MEMO_MOVE_TO_GROUP => ("グループへ移動", "Move to group", "그룹으로 이동"),
        key::MEMO_ROOT_GROUP => (
            "MemoVault（直下）",
            "MemoVault (top level)",
            "MemoVault (최상위)",
        ),
        key::MEMO_EMPTY => (
            "まだメモがありません",
            "No memos yet",
            "아직 메모가 없습니다",
        ),
        key::MEMO_NO_MATCH => (
            "一致するメモがありません",
            "No matching memos",
            "일치하는 메모가 없습니다",
        ),
        key::MEMO_SELECT_PROMPT => (
            "メモを選ぶか、新しく作成してください",
            "Select a memo or make a new one",
            "메모를 선택하거나 새로 만드세요",
        ),
        key::MEMO_PREVIEW => ("プレビュー", "Preview", "미리 보기"),
        key::MEMO_EDIT => ("編集", "Edit", "편집"),
        key::MEMO_SAVED => ("保存しました", "Saved", "저장됨"),
        key::MEMO_UNSAVED => ("未保存", "Unsaved", "저장되지 않음"),
        key::MEMO_SAVE_FAILED => (
            "保存できませんでした",
            "Couldn't save",
            "저장하지 못했습니다",
        ),
        key::MEMO_NAME => ("名前", "Name", "이름"),
        key::MEMO_GROUP_NAME => ("グループ名", "Group name", "그룹 이름"),
        key::MEMO_NEW_MEMO_TITLE => ("新しいメモ", "New memo", "새 메모"),
        key::MEMO_NEW_GROUP_TITLE => ("新しいグループ", "New group", "새 그룹"),
        key::MEMO_RENAME_MEMO => ("メモの名前変更", "Rename memo", "메모 이름 바꾸기"),
        key::MEMO_RENAME_GROUP => ("グループの名前変更", "Rename group", "그룹 이름 바꾸기"),
        key::MEMO_OK => ("OK", "OK", "확인"),
        key::MEMO_CANCEL => ("キャンセル", "Cancel", "취소"),
        key::MEMO_FONT_SMALLER => ("文字を小さく", "Smaller text", "글자 작게"),
        key::MEMO_FONT_LARGER => ("文字を大きく", "Larger text", "글자 크게"),
        key::MEMO_DEFAULT_NAME => ("新しいメモ", "New Memo", "새 메모"),
        key::MEMO_DEFAULT_GROUP => ("新しいグループ", "New Group", "새 그룹"),
        key::MEMO_UNTITLED => ("(無題)", "(untitled)", "(제목 없음)"),
        key::MEMO_SHOW_IN_EXPLORER => (
            "エクスプローラーで開く",
            "Show in Explorer",
            "파일 탐색기에서 열기",
        ),
        key::MEMO_SEND_TODO => ("Todo へ送る", "Send to Todo", "Todo로 보내기"),
        key::MEMO_SEND_CALENDAR => ("カレンダーへ送る", "Send to Calendar", "캘린더로 보내기"),
        key::MEMO_SENT_TODO => (
            "Todo に追加しました",
            "Added to Todo",
            "Todo에 추가했습니다",
        ),
        key::MEMO_SENT_CALENDAR => (
            "今日の予定に追加しました",
            "Added to today's events",
            "오늘 일정에 추가했습니다",
        ),
        key::MEMO_SEND_FAILED => (
            "メモを送れませんでした",
            "Could not send the memo",
            "메모를 보내지 못했습니다",
        ),
        key::MEMO_TRANSFER_FROM => ("Memo から作成", "From memo", "메모에서 작성"),
        key::MEMO_READ_ONLY => ("読み取り専用", "Read-only", "읽기 전용"),
        key::MEMO_DISCONNECTED => ("未接続", "Not connected", "연결 안 됨"),
        key::MEMO_LOCKED => (
            "他ユーザーが編集中です",
            "Another user is editing this memo",
            "다른 사용자가 이 메모를 편집 중입니다",
        ),
        key::MEMO_CONFLICT_SAVED => (
            "外部更新を検出したため、編集中の内容を競合ファイルへ保存しました",
            "The memo changed elsewhere; your text was saved as a conflict file",
            "다른 곳에서 메모가 변경되어 편집 내용을 충돌 파일로 저장했습니다",
        ),
        key::MEMO_TARGET_MISSING => (
            "保存先のメモが見つかりません",
            "The memo to save is missing",
            "저장할 메모를 찾을 수 없습니다",
        ),
        key::MEMO_MOVE_LEFT => ("左へ移動", "Move left", "왼쪽으로 이동"),
        key::MEMO_MOVE_RIGHT => ("右へ移動", "Move right", "오른쪽으로 이동"),
        key::MEMO_SHARED => ("共有", "Shared", "공유"),
        key::MEMO_WORK_FOLDER_OPEN => ("フォルダーを開く", "Open folder", "폴더 열기"),
        key::MEMO_WORK_FOLDER_ADD => (
            "Work フォルダーを追加",
            "Add a work folder",
            "작업 폴더 추가",
        ),
        key::MEMO_WORK_FOLDER_ADD_LOCAL => (
            "ローカルフォルダーを追加…",
            "Add a local folder…",
            "로컬 폴더 추가…",
        ),
        key::MEMO_WORK_FOLDER_ADD_SHARED => (
            "共有（サーバー）フォルダーを追加…",
            "Add a shared (server) folder…",
            "공유(서버) 폴더 추가…",
        ),
        key::MEMO_WORK_FOLDER_REMOVE => (
            "一覧から削除…",
            "Remove from list…",
            "목록에서 삭제…",
        ),
        key::MEMO_WORK_FOLDER_REMOVE_CONFIRM => (
            "この Work フォルダーを一覧から削除します。フォルダーとメモ自体は削除されません。",
            "Remove this work folder from the list? The folder and its memos are not deleted.",
            "이 작업 폴더를 목록에서 삭제할까요? 폴더와 메모 자체는 삭제되지 않습니다.",
        ),
        key::MEMO_WORK_FOLDER_PRIMARY_KEEP => (
            "標準の Work フォルダーは削除できません",
            "The standard work folder cannot be removed",
            "기본 작업 폴더는 삭제할 수 없습니다",
        ),
        key::MEMO_WORK_FOLDER_TEAM_KEEP => (
            "チームの Work フォルダーはチーム設定で管理されます",
            "The team work folder follows your team settings",
            "팀 작업 폴더는 팀 설정에서 관리됩니다",
        ),
        key::MEMO_WORK_FOLDER_DUPLICATE => (
            "すでに登録されている Work フォルダーです",
            "That work folder is already registered",
            "이미 등록된 작업 폴더입니다",
        ),
        key::MEMO_WORK_FOLDER_MISSING => (
            "フォルダーが見つかりません",
            "That folder was not found",
            "폴더를 찾을 수 없습니다",
        ),
        key::MEMO_WORK_FOLDER_UNREADABLE => (
            "フォルダーを読み取れません",
            "That folder cannot be read",
            "폴더를 읽을 수 없습니다",
        ),
        key::MEMO_WORK_FOLDER_NETWORK_AS_LOCAL => (
            "ネットワークフォルダーは共有として追加してください",
            "Add a network folder as shared",
            "네트워크 폴더는 공유로 추가하세요",
        ),
        key::MEMO_WORK_FOLDER_LOCAL_AS_SHARED => (
            "共有にはネットワークフォルダーを指定してください",
            "Choose a network folder for shared",
            "공유에는 네트워크 폴더를 지정하세요",
        ),
        key::MEMO_WORK_FOLDER_ADDED => (
            "Work フォルダーを追加しました",
            "Work folder added",
            "작업 폴더를 추가했습니다",
        ),
        key::MEMO_WORK_FOLDER_REMOVED => (
            "一覧から削除しました",
            "Removed from the list",
            "목록에서 삭제했습니다",
        ),
        key::TAB_TEXT_TEMPLATE => ("テンプレート", "Templates", "템플릿"),
        key::TAB_CAPTURE => ("キャプチャ", "Capture", "캡처"),
        key::TEXT_TEMPLATE_SEARCH => (
            "名前・タグ・本文を検索",
            "Search name, tags or body",
            "이름·태그·본문 검색",
        ),
        key::TEXT_TEMPLATE_NEW => ("新規", "New", "새로 만들기"),
        key::TEXT_TEMPLATE_NEW_MAIL => ("新規メール", "New mail", "새 메일"),
        key::TEXT_TEMPLATE_DEFAULT_NAME => ("新しい定型文", "New template", "새 템플릿"),
        key::TEXT_TEMPLATE_DEFAULT_MAIL => ("新しいメール", "New mail", "새 메일"),
        key::TEXT_TEMPLATE_NAME_HINT => ("テンプレート名", "Template name", "템플릿 이름"),
        key::TEXT_TEMPLATE_TAGS_HINT => (
            "タグ（カンマ区切り）",
            "Tags (comma separated)",
            "태그(쉼표로 구분)",
        ),
        key::TEXT_TEMPLATE_KIND_GENERAL => ("汎用", "General", "일반"),
        key::TEXT_TEMPLATE_KIND_MAIL => ("メール", "Mail", "메일"),
        key::TEXT_TEMPLATE_BODY => ("本文", "Body", "본문"),
        key::TEXT_TEMPLATE_TO => ("宛先", "To", "받는 사람"),
        key::TEXT_TEMPLATE_CC => ("CC", "CC", "참조"),
        key::TEXT_TEMPLATE_BCC => ("BCC", "BCC", "숨은 참조"),
        key::TEXT_TEMPLATE_SUBJECT => ("件名", "Subject", "제목"),
        key::TEXT_TEMPLATE_COPY => ("コピー", "Copy", "복사"),
        key::TEXT_TEMPLATE_COPY_FULL => ("全文コピー", "Copy all", "전체 복사"),
        key::TEXT_TEMPLATE_INSERT => ("挿入", "Insert", "삽입"),
        key::TEXT_TEMPLATE_DELETE => ("削除", "Delete", "삭제"),
        key::TEXT_TEMPLATE_DELETE_SURE => (
            "もう一度で削除",
            "Press again to delete",
            "한 번 더 누르면 삭제",
        ),
        key::TEXT_TEMPLATE_EMPTY => (
            "テンプレートがありません",
            "No templates yet",
            "템플릿이 없습니다",
        ),
        key::TEXT_TEMPLATE_NO_MATCH => (
            "一致するテンプレートがありません",
            "No matching templates",
            "일치하는 템플릿이 없습니다",
        ),
        key::TEXT_TEMPLATE_UNTITLED => ("(無題)", "(untitled)", "(제목 없음)"),
        key::TEXT_TEMPLATE_UPDATED => ("更新", "Updated", "업데이트"),
        key::TEXT_TEMPLATE_COPIED => ("コピーしました", "Copied", "복사했습니다"),
        key::TEXT_TEMPLATE_COPY_FAILED => (
            "コピーできませんでした",
            "Couldn't copy",
            "복사하지 못했습니다",
        ),
        key::TEXT_TEMPLATE_INSERTED => ("挿入しました", "Inserted", "삽입했습니다"),
        key::TEXT_TEMPLATE_UNRESOLVED => ("未展開タグ", "Unresolved tags", "해결되지 않은 태그"),
        key::TEXT_TEMPLATE_CATEGORY_ALL => ("すべて", "All", "전체"),
        key::CAPTURE_REGION => ("範囲", "Region", "범위"),
        key::CAPTURE_WINDOW => ("ウィンドウ", "Window", "창"),
        key::CAPTURE_FULLSCREEN => ("全画面", "Fullscreen", "전체 화면"),
        key::CAPTURE_IMAGE_FILE => ("画像ファイル", "Image file", "이미지 파일"),
        key::CAPTURE_CLIPBOARD_IMAGE => ("貼付画像", "Clipboard image", "클립보드 이미지"),
        key::CAPTURE_OPEN_PATH => ("パスを開く", "Open path", "경로 열기"),
        key::CAPTURE_BRING_ALL => ("前面へ", "Bring all", "모두 앞으로"),
        key::CAPTURE_COMPARE => ("比較", "Compare", "비교"),
        key::CAPTURE_REFRESH => ("更新", "Refresh", "새로 고침"),
        key::CAPTURE_FILTER_ALL => ("すべて", "All", "전체"),
        key::CAPTURE_FILTER_ACTIVE => ("表示中", "Pinned", "표시 중"),
        key::CAPTURE_FILTER_ARCHIVED => ("アーカイブ", "Archived", "보관됨"),
        key::CAPTURE_ONLY_CLIPBOARD => (
            "キャプチャ後はクリップボードのみ",
            "Copy only, no history",
            "캡처 후 클립보드만",
        ),
        key::CAPTURE_PATH_QUICK_MENU => (
            "Ctrl+ドラッグでパスメニュー",
            "Ctrl+drag path menu",
            "Ctrl+드래그 경로 메뉴",
        ),
        key::CAPTURE_EMPTY => (
            "キャプチャ履歴がありません",
            "No captures yet",
            "캡처 기록이 없습니다",
        ),
        key::CAPTURE_NO_MATCH => (
            "一致するキャプチャがありません",
            "No matching captures",
            "일치하는 캡처가 없습니다",
        ),
        key::CAPTURE_PIN => ("貼る", "Pin", "고정"),
        key::CAPTURE_SHOW => ("表示", "Show", "표시"),
        key::CAPTURE_ORIGINAL_SIZE => ("元のサイズに戻す", "Original size", "원래 크기"),
        key::CAPTURE_TOPMOST => ("常に手前", "Always on top", "항상 위"),
        key::CAPTURE_OPACITY => ("透明度を切替", "Toggle opacity", "투명도 전환"),
        key::CAPTURE_INK => ("ペン", "Pen", "펜"),
        key::CAPTURE_COPY_PATH => ("パスをコピー", "Copy path", "경로 복사"),
        key::CAPTURE_ARCHIVE => ("格納", "Archive", "보관"),
        key::CAPTURE_COPY => ("コピー", "Copy", "복사"),
        key::CAPTURE_DELETE => ("削除", "Delete", "삭제"),
        key::CAPTURE_DELETE_SURE => (
            "もう一度で削除",
            "Press again to delete",
            "한 번 더 누르면 삭제",
        ),
        key::CAPTURE_COPIED => ("コピーしました", "Copied", "복사했습니다"),
        key::CAPTURE_COPY_FAILED => (
            "コピーできませんでした",
            "Couldn't copy",
            "복사하지 못했습니다",
        ),
        key::CAPTURE_SAVED => (
            "Capture フォルダーに保存しました",
            "Saved to the Capture folder",
            "Capture 폴더에 저장했습니다",
        ),
        key::CAPTURE_ACTIVE => ("表示中", "Pinned", "표시 중"),
        key::CAPTURE_ARCHIVED => ("アーカイブ", "Archived", "보관됨"),
        key::CAPTURE_UNTITLED => ("キャプチャ", "Capture", "캡처"),
        key::CAPTURE_OPEN_FOLDER => ("フォルダーを開く", "Open folder", "폴더 열기"),
        key::CAPTURE_COMPARE_NEED_TWO => (
            "比較する画像を2枚以上表示してください",
            "Pin at least two captures to compare",
            "비교할 캡처를 두 개 이상 고정하세요",
        ),
        key::CAPTURE_FAILED => (
            "キャプチャできませんでした",
            "Couldn't capture",
            "캡처하지 못했습니다",
        ),
        key::CAPTURE_NO_IMAGE => (
            "クリップボードに画像がありません",
            "No image on the clipboard",
            "클립보드에 이미지가 없습니다",
        ),
        key::CAPTURE_PATH_OPENED => ("パスを開きました", "Opened the path", "경로를 열었습니다"),
        key::CAPTURE_PATH_FAILED => (
            "パスを開けませんでした",
            "Couldn't open the path",
            "경로를 열지 못했습니다",
        ),
        key::CAPTURE_ONLY_CLIPBOARD_HINT => (
            "履歴に残さずクリップボードへコピーします",
            "Copies without adding to history",
            "기록에 남기지 않고 클립보드에 복사합니다",
        ),
        key::CAPTURE_REGION_HINT => (
            "ドラッグして範囲を選択 / Esc でキャンセル",
            "Drag to select a region / Esc to cancel",
            "드래그하여 범위 선택 / Esc로 취소",
        ),
        key::CAPTURE_WINDOW_HINT => (
            "キャプチャするウィンドウをクリック / Esc でキャンセル",
            "Click a window to capture / Esc to cancel",
            "캡처할 창을 클릭 / Esc로 취소",
        ),
        key::TAB_WEATHER => ("天気", "Weather", "날씨"),
        key::WEATHER_TITLE => ("天気", "Weather", "날씨"),
        key::WEATHER_ADD_PLACE => ("場所を追加", "Add place", "장소 추가"),
        key::WEATHER_EDIT_PLACE => ("場所を編集", "Edit place", "장소 편집"),
        key::WEATHER_PLACE_HINT => (
            "都市名、Yahoo!天気のURLまたは地域コード",
            "Town, Yahoo! Weather URL or area code",
            "도시 이름, Yahoo! 날씨 URL 또는 지역 코드",
        ),
        key::WEATHER_TYPE_PLACE => (
            "都市名を入力すると天気を表示します",
            "Add a town to see its weather",
            "도시를 추가하면 날씨를 표시합니다",
        ),
        key::WEATHER_LOOKING => ("調べています…", "Looking outside…", "날씨를 확인하는 중…"),
        key::WEATHER_NO_PLACE => (
            "その名前の場所はありません",
            "No place by that name",
            "해당 이름의 장소가 없습니다",
        ),
        key::WEATHER_OFFLINE => (
            "天気サービスが応答しません",
            "The weather service didn't answer",
            "날씨 서비스가 응답하지 않습니다",
        ),
        key::WEATHER_FEELS => ("体感", "feels like", "체감"),
        key::WEATHER_TODAY => ("今日", "Today", "오늘"),
        key::WEATHER_NOW => ("現在", "Now", "현재"),
        key::WEATHER_RAIN_SHORT => ("降水", "Rain", "강수"),
        key::WEATHER_HUMIDITY => ("湿度", "Humidity", "습도"),
        key::WEATHER_WIND => ("風", "Wind", "바람"),
        key::WEATHER_HOURLY => ("時間別", "Hourly", "시간별"),
        key::WEATHER_UPDATED => ("更新", "Updated", "업데이트"),
        key::WEATHER_INTERVAL => ("時間別の間隔", "Hourly interval", "시간별 간격"),
        key::DESC_WEATHER_INTERVAL => (
            "1時間または3時間ごとに表示します",
            "Show one hour or three hours apart",
            "1시간 또는 3시간 간격으로 표시합니다",
        ),
        key::WEATHER_INTERVAL_1H => ("1時間", "1 hour", "1시간"),
        key::WEATHER_INTERVAL_3H => ("3時間", "3 hours", "3시간"),
        key::WEATHER_CLEAR => ("快晴", "Clear", "맑음"),
        key::WEATHER_MOSTLY_CLEAR => ("晴れ", "Mostly clear", "대체로 맑음"),
        key::WEATHER_PARTLY_CLOUDY => ("晴れ時々曇り", "Partly cloudy", "구름 조금"),
        key::WEATHER_CLOUDY => ("曇り", "Cloudy", "흐림"),
        key::WEATHER_FOG => ("霧", "Fog", "안개"),
        key::WEATHER_DRIZZLE => ("霧雨", "Drizzle", "이슬비"),
        key::WEATHER_RAIN => ("雨", "Rain", "비"),
        key::WEATHER_HEAVY_RAIN => ("大雨", "Heavy rain", "폭우"),
        key::WEATHER_SHOWERS => ("にわか雨", "Showers", "소나기"),
        key::WEATHER_SNOW => ("雪", "Snow", "눈"),
        key::WEATHER_THUNDERSTORM => ("雷雨", "Thunderstorm", "뇌우"),
        key::WEATHER_SOURCE => ("天気情報源", "Weather source", "날씨 정보원"),
        key::DESC_WEATHER_SOURCE => (
            "Yahoo!天気を既定にします。失敗したときは Open-Meteo を使います",
            "Yahoo! Weather is the default; Open-Meteo is used when it fails",
            "Yahoo! 날씨를 기본으로 하고 실패하면 Open-Meteo를 사용합니다",
        ),
        key::DESC_WEATHER_PLACES => (
            "オンで天気タブを表示します。場所の追加・編集・削除はタブ内の ＋ でできます",
            "When on, the Weather tab is shown. Add, edit or remove places with + in the tab",
            "켜면 날씨 탭을 표시합니다. 장소 추가·편집·삭제는 탭 안의 +로 할 수 있습니다",
        ),
        key::WEATHER_SOURCE_YAHOO => ("Yahoo!天気", "Yahoo! Weather", "Yahoo! 날씨"),
        key::WEATHER_SOURCE_OPENMETEO => ("Open-Meteo", "Open-Meteo", "Open-Meteo"),
        key::WEATHER_SOURCE_JMA => ("気象庁", "Japan Meteorological Agency", "일본 기상청"),
        key::WEATHER_CACHED => ("保存した予報", "Saved forecast", "저장된 예보"),
        key::WEATHER_SEARCHING => (
            "場所を検索しています…",
            "Searching places…",
            "장소를 검색하는 중…",
        ),
        key::WEATHER_USE_TYPED => (
            "入力した名前をそのまま使う",
            "Use the typed name",
            "입력한 이름 그대로 사용",
        ),
        key::TAB_TRAIN => ("電車情報", "Train info", "열차 정보"),
        key::TRAIN_TITLE => ("電車情報", "Train info", "열차 정보"),
        key::TRAIN_JR => ("JR西日本・近畿", "JR West · Kinki", "JR 서일본 · 긴키"),
        key::TRAIN_HANKYU => ("阪急", "Hankyu", "한큐"),
        key::TRAIN_REFRESH => ("更新", "Refresh", "새로 고침"),
        key::TRAIN_OPEN_PAGE => ("公式ページを開く", "Open official page", "공식 페이지 열기"),
        key::TRAIN_UPDATED => ("更新", "Updated", "업데이트"),
        key::TRAIN_ADD_LINES => ("路線を追加", "Add lines", "노선 추가"),
        key::TRAIN_MANAGE_LINES => ("路線を選ぶ", "Choose lines", "노선 선택"),
        key::TRAIN_DONE => ("完了", "Done", "완료"),
        key::TRAIN_NO_LINES => (
            "表示する路線が選ばれていません",
            "No lines chosen yet",
            "선택한 노선이 없습니다",
        ),
        key::TRAIN_NO_LINES_HINT => (
            "「路線を追加」から、JR西日本と阪急の路線を好きな順に並べられます",
            "Add JR West and Hankyu lines, then put them in your order",
            "「노선 추가」에서 JR 서일본과 한큐 노선을 원하는 순서로 추가할 수 있습니다",
        ),
        key::TRAIN_JR_SHORT => ("JR", "JR", "JR"),
        key::TRAIN_HANKYU_SHORT => ("阪急", "Hankyu", "한큐"),
        key::TRAIN_ORDER_HINT => (
            "上に表示した順に並びます。矢印で順番を変えられます",
            "Shown in this order; use the arrows to reorder",
            "위에 표시된 순서로 나타납니다. 화살표로 순서를 바꿀 수 있습니다",
        ),
        key::DESC_TRAIN_LINES => (
            "オンで電車タブを表示します。JR西日本と阪急の路線と表示順はタブ内で選べます",
            "When on, the Train tab is shown. Choose JR West and Hankyu lines and their order in the tab",
            "켜면 열차 탭을 표시합니다. JR 서일본과 한큐 노선과 표시 순서는 탭 안에서 고를 수 있습니다",
        ),
        key::TRAIN_NO_DATA => (
            "運行情報はまだありません",
            "No service information yet",
            "아직 운행 정보가 없습니다",
        ),
        key::TRAIN_LOADING => (
            "運行情報を取得しています…",
            "Fetching service information…",
            "운행 정보를 가져오는 중…",
        ),
        key::TRAIN_CACHED => ("保存した情報", "Saved information", "저장된 정보"),
        key::TRAIN_OFFLINE => (
            "運行情報を取得できませんでした",
            "Couldn't fetch service information",
            "운행 정보를 가져오지 못했습니다",
        ),
        key::TRAIN_NORMAL => ("平常運転", "Normal service", "정상 운행"),
        key::TRAIN_DELAY => ("遅延", "Delays", "지연"),
        key::TRAIN_SUSPENDED => ("運転見合わせ・運休", "Suspended", "운행 중지"),
        key::TRAIN_NOTICE => ("お知らせ", "Notice", "안내"),
        key::TRAIN_SHOW_NORMAL => ("平常の路線も表示", "Show normal lines", "정상 노선도 표시"),
        key::DESC_TRAIN_SHOW_NORMAL => (
            "路線の追加一覧で、平常運転の路線も表示します",
            "Show lines with normal service in the line picker too",
            "노선 추가 목록에서 정상 운행 노선도 표시합니다",
        ),
        key::TRAIN_SHOW_OFFICIAL_IMAGE => (
            "JR西日本の公式路線図を表示",
            "Show JR West's official route map",
            "JR 서일본 공식 노선도 표시",
        ),
        key::DESC_TRAIN_SHOW_OFFICIAL_IMAGE => (
            "JR西日本の路線を選んでいる時、運行情報の下に公式の路線図を表示します。クリックで公式ページを開きます",
            "While a JR West line is shown, puts its official route map below the service information. Click it to open the official page.",
            "JR 서일본 노선을 볼 때 운행 정보 아래에 공식 노선도를 표시합니다. 클릭하면 공식 페이지가 열립니다.",
        ),
        key::TRAIN_REFRESH_INTERVAL => (
            "電車情報の自動更新",
            "Train auto-refresh",
            "열차 정보 자동 새로 고침",
        ),
        key::DESC_TRAIN_REFRESH_INTERVAL => (
            "開いている間、選んだ間隔で運行情報を更新します",
            "Refreshes service information while open at this interval",
            "열려 있는 동안 선택한 간격으로 운행 정보를 갱신합니다",
        ),
        key::TRAIN_REFRESH_5 => ("5分", "5 minutes", "5분"),
        key::TRAIN_REFRESH_10 => ("10分", "10 minutes", "10분"),
        key::TRAIN_REFRESH_30 => ("30分", "30 minutes", "30분"),
        key::TRAIN_ALERT_ABNORMAL => (
            "運行異常を画面中央で知らせる",
            "Alert me to service trouble in the centre of the screen",
            "운행 이상을 화면 중앙에 알리기",
        ),
        key::DESC_TRAIN_ALERT_ABNORMAL => (
            "オンで選んだ路線が平常運転でなくなったときに知らせます。オフでは知らせません",
            "When on, tells you when a chosen line stops running normally. Off tells you nothing",
            "켜면 선택한 노선이 정상 운행이 아니게 될 때 알려줍니다. 끄면 알리지 않습니다",
        ),
        key::TRAIN_ALERT_REPEAT => (
            "同じ異常の再通知",
            "Repeat the same trouble",
            "같은 이상 재알림",
        ),
        key::DESC_TRAIN_ALERT_REPEAT => (
            "同じ路線の異常は、この間隔より短くは知らせません。悪化したときはすぐ知らせます",
            "Trouble on the same line is not told again sooner than this. Worse trouble is told at once",
            "같은 노선의 이상은 이 간격보다 짧게 다시 알리지 않습니다. 악화되면 바로 알립니다",
        ),
        key::TRAIN_ALERT_REPEAT_NEVER => ("知らせない", "Never", "알리지 않음"),
        key::TRAIN_ALERT_REPEAT_1 => ("1時間ごと", "Every hour", "1시간마다"),
        key::TRAIN_ALERT_REPEAT_3 => ("3時間ごと", "Every 3 hours", "3시간마다"),
        key::TRAIN_ALERT_REPEAT_6 => ("6時間ごと", "Every 6 hours", "6시간마다"),
        key::TRAIN_ALERT_REPEAT_12 => ("12時間ごと", "Every 12 hours", "12시간마다"),
        key::TRAIN_ALERT_REPEAT_24 => ("24時間ごと", "Every 24 hours", "24시간마다"),
        key::AUTH_REQUIRED => (
            "認証が必要です。サイトを開いてサインインしてください",
            "Authentication required. Open the site to sign in.",
            "인증이 필요합니다. 사이트를 열어 로그인하세요.",
        ),
        key::AUTH_OPEN_SITE => ("サイトを開く", "Open site", "사이트 열기"),
        key::AUTH_RETRYING => (
            "サインイン後に再取得します…",
            "Will retry after sign-in…",
            "로그인 후 다시 시도합니다…",
        ),
        key::TAB_TOOLS => ("ツール", "Tools", "도구"),
        key::TAB_SHELF => ("ファイルシェルフ", "File shelf", "파일 선반"),
        key::SHELF_DROP_TITLE => (
            "ファイルをここにドロップ",
            "Drop files here",
            "여기에 파일을 놓으세요",
        ),
        key::SHELF_DROP_DETAIL => (
            "別のフォルダーやアプリへドラッグして使えます",
            "Then drag them into another folder or app",
            "다른 폴더나 앱으로 끌어다 사용할 수 있습니다",
        ),
        key::SHELF_KEEP_TITLE => ("シェルフに置く", "Keep on the shelf", "선반에 보관"),
        key::SHELF_KEEP_DETAIL => (
            "あとでどこへでもドラッグできます",
            "To drag out again anywhere",
            "나중에 아무 곳으로나 끌어다 놓을 수 있습니다",
        ),
        key::SHELF_CONVERT_TITLE => ("変換", "Convert", "변환"),
        key::SHELF_CONVERT_DETAIL => (
            "別の形式へ変換します",
            "Into another format",
            "다른 형식으로 변환합니다",
        ),
        key::SHELF_CLEAR_ALL => ("すべてクリア", "Clear all", "모두 지우기"),
        key::SHELF_DRAG_ALL => ("すべてドラッグ", "Drag all", "모두 끌기"),
        key::SHELF_DRAG_SELECTED => ("選択項目をドラッグ", "Drag selected", "선택 항목 끌기"),
        key::SHELF_COPY => ("コピー", "Copy", "복사"),
        key::SHELF_MOVE => ("移動", "Move", "이동"),
        key::SHELF_OPEN_SELECTED => ("選択項目を開く", "Open selected", "선택 항목 열기"),
        key::SHELF_COPY_SELECTED => ("ファイルをコピー", "Copy files", "파일 복사"),
        key::SHELF_REMOVE_SELECTED => ("選択項目を削除", "Remove selected", "선택 항목 제거"),
        key::SHELF_REMOVE_MISSING => ("見つからない項目を削除", "Remove missing", "없는 항목 제거"),
        key::SHELF_OPEN => ("開く", "Open", "열기"),
        key::SHELF_OPEN_FOLDER => (
            "フォルダーを開く",
            "Open containing folder",
            "파일 위치 열기",
        ),
        key::SHELF_COPY_FILE => ("ファイルをコピー", "Copy file", "파일 복사"),
        key::SHELF_COPY_PATH => ("パスをコピー", "Copy path", "경로 복사"),
        key::SHELF_REMOVE => ("シェルフから削除", "Remove from shelf", "선반에서 제거"),
        key::SHELF_NOT_THERE => ("見つかりません", "Not there now", "지금은 없음"),
        key::SHELF_HOLD_TO_DRAG => (
            "押したままドラッグしてください",
            "Hold it down and drag",
            "누른 채로 끌어다 놓으세요",
        ),
        key::SHELF_MENU_HINT => (
            "右クリックで操作メニュー",
            "Right-click a file for actions",
            "파일을 마우스 오른쪽 단추로 클릭하면 작업 메뉴",
        ),
        key::SHELF_FULL => (
            "シェルフがいっぱいです",
            "The shelf is full",
            "선반이 가득 찼습니다",
        ),
        key::SHELF_NOTHING_TO_DRAG => (
            "ドラッグできる項目がありません",
            "No files to drag",
            "끌어올 파일이 없습니다",
        ),
        key::SHELF_NOTHING_TO_ADD => (
            "追加できる項目がありません",
            "Nothing to add",
            "추가할 항목이 없습니다",
        ),
        key::SHELF_COPY_FAILED => (
            "コピーできませんでした",
            "Couldn't copy",
            "복사하지 못했습니다",
        ),
        key::SHELF_OPEN_FAILED => ("開けませんでした", "Couldn't open", "열지 못했습니다"),
        key::SHELF_PATHS_COPIED => ("パスをコピーしました", "Path copied", "경로를 복사했습니다"),
        key::TAB_TASKMGR => ("タスクマネージャー", "Task Manager", "작업관리자"),
        key::TAB_CLIPBOARD => ("クリップボード", "Clipboard", "클립보드"),
        key::TAB_CONTROLS => ("クイック設定", "Quick Controls", "빠른 설정"),
        key::TAB_TODO => ("Todo", "Todo", "할 일"),
        key::TAB_TIMER => ("タイマー", "Timer", "타이머"),
        key::TAB_CLOCK => ("アナログ時計", "Analog clock", "아날로그 시계"),
        key::CLOCK_DESKTOP_OPEN => ("デスクトップに表示", "Show on desktop", "바탕 화면에 표시"),
        key::CLOCK_DESKTOP_CLOSE => (
            "デスクトップ時計を閉じる",
            "Close desktop clock",
            "바탕 화면 시계 닫기",
        ),
        key::CLOCK_SECOND => ("秒針", "Seconds", "초침"),
        key::CLOCK_SMOOTH => ("滑らか", "Smooth", "부드럽게"),
        key::CLOCK_NUMBERS => ("数字", "Numbers", "숫자"),
        key::CLOCK_DATE => ("日付", "Date", "날짜"),
        key::CLOCK_DESKTOP_THEME => ("デスクトップのテーマ", "Desktop theme", "바탕 화면 테마"),
        key::CLOCK_DARK => ("ダーク", "Dark", "다크"),
        key::CLOCK_LIGHT => ("ライト", "Light", "라이트"),
        key::CLOCK_OPACITY => ("透明度", "Opacity", "투명도"),
        key::TAB_FAVORITES => ("お気に入り", "Favorites", "즐겨찾기"),

        key::FAVORITES_SEARCH => ("お気に入りを検索…", "Search favorites…", "즐겨찾기 검색…"),
        key::FAVORITES_EMPTY => (
            "お気に入りがありません",
            "No favorites yet",
            "즐겨찾기가 없습니다",
        ),
        key::FAVORITES_NO_ITEMS => ("項目がありません", "No items", "항목이 없습니다"),
        key::FAVORITES_NO_MATCH => (
            "一致する項目がありません",
            "No matching items",
            "일치하는 항목이 없습니다",
        ),
        key::FAVORITES_UNTITLED => ("(無題)", "(untitled)", "(제목 없음)"),
        key::FAV_TAB_SETTINGS => ("タブの設定", "Tab settings", "탭 설정"),
        key::FAV_NEW_ITEM => ("項目を追加", "Add item", "항목 추가"),
        key::FAV_LINK_NEW => ("リンク追加", "Add link", "링크 추가"),
        key::FAV_LINK_EDIT => ("リンク編集", "Edit link", "링크 편집"),
        key::FAV_EDIT_ITEM => ("項目を編集", "Edit item", "항목 편집"),
        key::FAV_EDIT_FOLDER => ("フォルダーを編集", "Edit folder", "폴더 편집"),
        key::FAV_NEW_FOLDER => ("新しいフォルダー", "New folder", "새 폴더"),
        key::FAV_FOLDERS => ("フォルダー", "Folders", "폴더"),
        key::FAV_FOLDER => ("フォルダー", "Folder", "폴더"),
        key::FAV_MISSING => ("存在しません", "Does not exist", "존재하지 않음"),
        key::FAV_ITEMS => ("項目", "Items", "항목"),
        key::FAV_SEARCH_RESULTS => ("検索結果", "Search results", "검색 결과"),
        key::FAV_KIND => ("区分", "Kind", "종류"),
        key::FAV_NAME => ("表示名", "Name", "이름"),
        key::FAV_PATH => ("パス", "Path", "경로"),
        key::FAV_ICON => ("アイコン", "Icon", "아이콘"),
        key::FAV_ARGS => ("引数", "Arguments", "인수"),
        key::FAV_MEMO => ("メモ", "Memo", "메모"),
        key::FAV_COLOR => ("色", "Color", "색"),
        key::FAV_IS_EXCEL => ("Excel ファイル", "Excel file", "Excel 파일"),
        key::FAV_DOUBLE_CLICK => ("ダブルクリック", "Double-click", "더블 클릭"),
        key::FAV_RDP_SERVER => ("接続先", "Server", "서버"),
        key::FAV_RDP_USER => ("ユーザー", "User", "사용자"),
        key::FAV_RDP_PASSWORD => ("パスワード", "Password", "암호"),
        key::FAV_RDP_WIDTH => ("幅", "Width", "너비"),
        key::FAV_RDP_HEIGHT => ("高さ", "Height", "높이"),
        key::FAV_RDP_MULTIMON => ("マルチモニター", "All monitors", "다중 모니터"),
        key::FAV_RDP_WAIT => (
            "資格情報削除（秒）",
            "Credential delete (s)",
            "자격 증명 삭제(초)",
        ),
        key::FAV_BROWSE => ("参照…", "Browse…", "찾아보기…"),
        key::FAV_BROWSE_SHORT => ("参照", "Browse", "찾아보기"),
        key::FAV_ICON_AUTO => ("自動", "Auto", "자동"),
        key::FAV_ICON_SPECIFY => ("指定", "Specify", "지정"),
        key::FAV_RDP_SCREEN => ("画面", "Screen", "화면"),
        key::FAV_RDP_CUSTOM => ("任意指定", "Custom", "사용자 지정"),
        key::FAV_RDP_CREDENTIAL => (
            "資格情報削除",
            "Delete credential",
            "자격 증명 삭제",
        ),
        key::FAV_SAVE => ("保存", "Save", "저장"),
        key::FAV_CANCEL => ("キャンセル", "Cancel", "취소"),
        key::FAV_DEFAULT_COLOR => ("既定", "Default", "기본"),
        key::FAV_TAB_NAME => ("タブ名", "Tab name", "탭 이름"),
        key::FAV_PASSWORD_NOTE => (
            "パスワードはこのPCのユーザー用に暗号化して保存されます。チーム共有ファイルには保存されません。",
            "The password is encrypted for this PC's user. It is not stored in the shared team file.",
            "암호는 이 PC 사용자용으로 암호화해 저장됩니다. 팀 공유 파일에는 저장되지 않습니다.",
        ),
        key::FAV_EDIT_MODE => ("編集モード", "Edit mode", "편집 모드"),
        key::FAV_EDIT_LOCKED_STATUS => (
            "編集ロック中・項目は使用できます",
            "Edit locked · items can still be used",
            "편집 잠금 중 · 항목 사용 가능",
        ),
        key::FAV_EDITING_STATUS => (
            "編集中・保存すると再びロックされます",
            "Editing · saving locks it again",
            "편집 중 · 저장하면 다시 잠김",
        ),
        key::FAV_UNSAVED_STATUS => (
            "未保存の変更があります",
            "Unsaved changes",
            "미저장 변경 있음",
        ),
        key::FAV_EDIT_REQUIRED => (
            "変更するには「編集モード」を押してください。",
            "Press Edit mode to make changes.",
            "변경하려면 편집 모드를 눌러주세요.",
        ),
        key::FAV_TAB_SETTINGS_NOTE => (
            "タブ名の変更は編集モードで保存すると確定し、再びロックされます。",
            "Saving in edit mode applies the tab name and locks editing again.",
            "편집 모드에서 저장하면 탭 이름이 확정되고 다시 잠깁니다.",
        ),
        key::FAV_DROP_EDIT_CONFIRM => (
            "追加するには編集モードが必要です。編集モードに入りますか？",
            "Adding requires edit mode. Enter edit mode?",
            "추가하려면 편집 모드가 필요합니다. 편집 모드로 들어갈까요?",
        ),
        key::FAV_KIND_DIR => ("フォルダー", "Folder", "폴더"),
        key::FAV_KIND_FILE => ("ファイル", "File", "파일"),
        key::FAV_KIND_COMMAND => ("コマンド", "Command", "명령"),
        key::FAV_KIND_URL => ("URL", "URL", "URL"),
        key::FAV_KIND_RDP => ("RDP", "Remote desktop", "원격 데스크톱"),
        key::FAV_KIND_NULL => ("なし", "None", "없음"),
        key::FAV_DOUBLE_OPEN => ("開く", "Open", "열기"),
        key::FAV_DOUBLE_NULL => ("何もしない", "Do nothing", "아무 작업 안 함"),
        key::FAV_READ_ONLY => ("読み取り専用で開く", "Open read-only", "읽기 전용으로 열기"),
        key::FAV_COPY_OPEN => ("コピーして開く", "Copy and open", "복사해서 열기"),
        key::FAV_NO_FOLDERS => ("フォルダーがありません", "No folders", "폴더가 없습니다"),
        key::FAV_ADD_TAB => ("タブを追加", "Add tab", "탭 추가"),
        key::FAV_RENAME_TAB => ("タブ名を変更", "Rename tab", "탭 이름 바꾸기"),
        key::FAV_DELETE_TAB => ("タブを削除", "Delete tab", "탭 삭제"),
        key::FAV_MOVE_LEFT => ("左へ移動", "Move left", "왼쪽으로 이동"),
        key::FAV_MOVE_RIGHT => ("右へ移動", "Move right", "오른쪽으로 이동"),
        key::FAV_ADD_FOLDER => ("フォルダーを追加", "Add folder", "폴더 추가"),
        key::FAV_ADD_CHILD_FOLDER => ("サブフォルダーを追加", "Add subfolder", "하위 폴더 추가"),
        key::FAV_RENAME_FOLDER => ("フォルダー名を変更", "Rename folder", "폴더 이름 바꾸기"),
        key::FAV_DELETE_FOLDER => ("フォルダーを削除", "Delete folder", "폴더 삭제"),
        key::FAV_MOVE_UP => ("上へ移動", "Move up", "위로 이동"),
        key::FAV_MOVE_DOWN => ("下へ移動", "Move down", "아래로 이동"),
        key::FAV_ADD => ("追加", "Add", "추가"),
        key::FAV_CHANGE => ("変更", "Change", "변경"),
        key::FAV_EDIT => ("編集", "Edit", "편집"),
        key::FAV_DUPLICATE => ("複製", "Duplicate", "복제"),
        key::FAV_DELETE => ("削除", "Delete", "삭제"),
        key::FAV_OPEN => ("開く", "Open", "열기"),
        key::FAV_OPEN_FOLDER => (
            "フォルダーを開く",
            "Open containing folder",
            "파일 위치 열기",
        ),
        key::FAV_COPY_PATH => ("フルパスをコピー", "Copy full path", "전체 경로 복사"),
        key::FAV_COPY_FOLDER_PATH => (
            "フォルダーのパスをコピー",
            "Copy folder path",
            "폴더 경로 복사",
        ),
        key::FAV_MOVE_TO => ("フォルダーへ移動", "Move to folder", "폴더로 이동"),
        key::FAV_PROPERTIES => ("属性", "Properties", "속성"),
        key::FAV_CONFIRM_DELETE_TAB => (
            "このタブを削除します。先にバックアップを作ります。",
            "Delete this tab? A backup is made first.",
            "이 탭을 삭제할까요? 먼저 백업이 만들어집니다.",
        ),
        key::FAV_CONFIRM_DELETE_FOLDER => (
            "このフォルダーと中の項目をすべて削除します。",
            "Delete this folder and everything in it?",
            "이 폴더와 안의 항목을 모두 삭제할까요?",
        ),
        key::FAV_CONFIRM_DELETE_ITEM => (
            "この項目を削除します。",
            "Delete this item?",
            "이 항목을 삭제할까요?",
        ),
        key::FAV_ERROR_NAME => (
            "表示名を入力してください。",
            "Enter a name.",
            "이름을 입력하세요.",
        ),
        key::FAV_ERROR_PATH => (
            "パスを入力してください。",
            "Enter a path.",
            "경로를 입력하세요.",
        ),
        key::FAV_ERROR_URL => (
            "http または https の URL を入力してください。",
            "Enter an http or https URL.",
            "http 또는 https URL을 입력하세요.",
        ),
        key::FAV_REJECT_SCHEME => (
            "http と https 以外のアドレスは開けません。",
            "Only http and https addresses can be opened.",
            "http와 https 주소만 열 수 있습니다.",
        ),
        key::FAV_REJECT_CONTROL => (
            "パスまたは引数に制御文字が含まれているため開けません。",
            "The path or arguments contain a control character, so this item cannot be opened.",
            "경로나 인수에 제어 문자가 있어 열 수 없습니다.",
        ),
        key::FAV_EXCEL_READONLY_FAILED => (
            "Excel を読み取り専用で開けませんでした。",
            "Excel could not be opened read-only.",
            "Excel을 읽기 전용으로 열지 못했습니다.",
        ),
        key::FAV_ERROR_RDP => (
            "接続先を入力してください。",
            "Enter the remote desktop server.",
            "서버를 입력하세요.",
        ),
        key::FAV_ERROR_COLOR => (
            "色は #RRGGBB または #RRGGBBAA で入力してください。",
            "Color must be #RRGGBB or #RRGGBBAA.",
            "색은 #RRGGBB 또는 #RRGGBBAA로 입력하세요.",
        ),
        key::FAV_ERROR_NUMBER => (
            "1 以上の数値を入力してください。",
            "Enter a positive number.",
            "1 이상의 숫자를 입력하세요.",
        ),
        key::FAV_ERROR_SAVE => (
            "保存できませんでした",
            "Couldn't save favorites",
            "저장하지 못했습니다",
        ),
        key::FAV_NEW_TAB => ("新しいタブ", "New tab", "새 탭"),
        key::FAV_TEAM_LAUNCH_TITLE => (
            "チーム項目を実行しますか？",
            "Run this team item?",
            "팀 항목을 실행할까요?",
        ),
        key::FAV_TEAM_LAUNCH_BODY => (
            "共有フォルダーの項目です。対象と引数が正しいか確認してください。",
            "This item comes from the shared team folder. Check the target and arguments before running it.",
            "공유 폴더의 항목입니다. 실행하기 전에 대상과 인수가 올바른지 확인하세요.",
        ),
        key::FAV_TEAM_LAUNCH_TARGET => ("対象", "Target", "대상"),
        key::FAV_TEAM_LAUNCH_ARGS => ("引数", "Arguments", "인수"),
        key::FAV_TEAM_LAUNCH_NO_ARGS => ("（なし）", "(none)", "(없음)"),
        key::FAV_TEAM_LAUNCH_RUN => ("実行", "Run", "실행"),

        key::TIMER_COUNTDOWN => ("カウントダウン", "Countdown", "카운트다운"),
        key::TIMER_START => ("開始", "Start", "시작"),
        key::TIMER_PAUSE => ("一時停止", "Pause", "일시 정지"),
        key::TIMER_RESUME => ("再開", "Resume", "재개"),
        key::TIMER_RESET => ("リセット", "Reset", "재설정"),
        key::TIMER_POMODORO => ("ポモドーロ", "Pomodoro", "뽀모도로"),
        key::TIMER_WORK => ("作業", "Work", "작업"),
        key::TIMER_SHORT_BREAK => ("短い休憩", "Short break", "짧은 휴식"),
        key::TIMER_LONG_BREAK => ("長い休憩", "Long break", "긴 휴식"),
        key::TIMER_ROUND => ("ラウンド", "Round", "라운드"),
        key::TIMER_HOUR_UNIT => ("時間", "h", "시간"),
        key::TIMER_MINUTE_UNIT => ("分", "m", "분"),
        key::TIMER_ALARM => ("アラーム", "Alarm", "알람"),
        key::TIMER_ALARM_TIME_HINT => ("HH:MM", "HH:MM", "HH:MM"),
        key::TIMER_ALARM_LABEL_HINT => ("ラベル（任意）", "Label (optional)", "레이블(선택)"),
        key::TIMER_ALARM_NEXT => ("次回", "Next", "다음"),
        key::TIMER_ALARM_ON => ("オン", "On", "켜짐"),
        key::TIMER_ALARM_OFF => ("オフ", "Off", "꺼짐"),
        key::TIMER_ALARM_ENABLE => ("アラームを有効にする", "Enable alarm", "알람 켜기"),
        key::TIMER_ALARM_DISABLE => ("アラームを無効にする", "Disable alarm", "알람 끄기"),
        key::TIMER_ALARM_INVALID => (
            "時刻は H:mm または HH:mm で入力してください",
            "Enter the time as H:mm or HH:mm",
            "시각을 H:mm 또는 HH:mm로 입력하세요",
        ),
        key::TIMER_SAVE => ("保存", "Save", "저장"),
        key::TIMER_ALARM_NOTIFY => ("アラーム", "Alarm", "알람"),
        key::CLIP_SAVED_AT => ("保存日時", "Saved", "저장 시각"),

        key::TODO_DONE_SHORT => ("完了", "Done", "완료"),
        key::TODO_ADD_HINT => ("タスクを追加…", "Add a task…", "할 일 추가…"),
        key::TODO_RENAME_HINT => ("タスク名を変更…", "Rename task…", "할 일 이름 변경…"),
        key::TODO_ADD_GROUP_HINT => ("グループ名を入力…", "New group name…", "그룹 이름 입력…"),
        key::TODO_RENAME_GROUP_HINT => ("グループ名を変更…", "Rename group…", "그룹 이름 변경…"),
        key::TODO_EMPTY => ("タスクはありません", "No tasks", "할 일이 없습니다"),
        key::TODO_PRIORITY_HIGH => ("優先度: 高", "Priority: high", "우선순위: 높음"),
        key::TODO_PRIORITY_LOW => ("優先度: 低", "Priority: low", "우선순위: 낮음"),
        key::TODO_DUE => ("期限", "Due", "기한"),
        key::TODO_OVERDUE => ("期限切れ", "Overdue", "기한 지남"),
        key::START_WITH_WINDOWS => (
            "Windows と同時に起動",
            "Start with Windows",
            "Windows 시작 시 실행",
        ),
        key::DESC_START_WITH_WINDOWS => (
            "サインイン時に ScrollPocket2 を開く",
            "Open ScrollPocket2 when you sign in",
            "로그인할 때 ScrollPocket2 열기",
        ),
        key::SCREEN => ("画面", "Screen", "화면"),
        key::DESC_SCREEN => (
            "アイランドを表示するモニター",
            "Which monitor shows the island",
            "아일랜드를 표시할 모니터",
        ),
        key::OPT_FOLLOW_MOUSE => ("マウスに従う", "Follow mouse", "마우스 따라가기"),
        key::OPT_MAIN_SCREEN => ("メイン画面", "Main screen", "주 화면"),
        key::HIDE_IN_FULLSCREEN => (
            "全画面表示中は隠す",
            "Hide in fullscreen",
            "전체 화면에서 숨기기",
        ),
        key::DESC_HIDE_IN_FULLSCREEN => (
            "オンにすると、ゲームや動画の全画面表示中はアイランドを隠します",
            "When on, the island stays hidden while a game or video is fullscreen",
            "켜면 게임이나 동영상이 전체 화면일 때 아일랜드를 숨깁니다",
        ),
        key::DESC_POPUP_TOGGLE => (
            "オンで変化したときにアイランドへポップアップ表示します。オフでは表示しません",
            "When on, changes pop up on the island. Off shows nothing",
            "켜면 바뀔 때 아일랜드에 팝업으로 표시합니다. 끄면 표시하지 않습니다",
        ),
        key::CENTER_ALERTS => (
            "アラームを画面中央に表示",
            "Show alarms in the centre of the screen",
            "알람을 화면 중앙에 표시",
        ),
        key::DESC_CENTER_ALERTS => (
            "オンでカレンダー・Todo・タイマー・付箋・電車・変換失敗のアラームを画面中央の最前面ウィンドウで知らせます。オフではアイランドだけに表示します",
            "When on, calendar, Todo, timer, sticky, train and conversion-failure alarms appear in a topmost window in the centre of the screen. Off shows them only on the island",
            "켜면 캘린더·Todo·타이머·메모지·열차·변환 실패 알람을 화면 중앙의 최상위 창으로 알려줍니다. 끄면 아일랜드에만 표시합니다",
        ),
        key::ALERT_CALENDAR => ("カレンダーのリマインダー", "Calendar reminder", "캘린더 알림"),
        key::ALERT_TODO => ("Todo の期限", "Todo due", "Todo 기한"),
        key::ALERT_TIMER => ("タイマー", "Timer", "타이머"),
        key::ALERT_STICKY => ("付箋のリマインダー", "Sticky reminder", "메모지 리마인더"),
        key::ALERT_TRAIN => ("電車の運行情報", "Train service", "열차 운행 정보"),
        key::ALERT_TOOLS => ("ファイル変換", "File conversion", "파일 변환"),
        key::ALERT_DISMISS => ("確認", "Dismiss", "확인"),
        key::ALERT_OPEN => ("タブを開く", "Open tab", "탭 열기"),
        key::ALERT_SNOOZE => ("{minutes}分後にもう一度", "Snooze {minutes} min", "{minutes}분 뒤 다시 알림"),
        key::ALERT_WAITING => ("ほか {count} 件", "{count} more waiting", "외 {count}건 대기 중"),
        key::TIMER_DONE => ("時間になりました", "Time's up", "시간이 됐습니다"),
        key::TIMER_DONE_DETAIL => ("{minutes}分のタイマー", "Your {minutes} minute timer", "{minutes}분 타이머"),
        key::DESC_TAB_TOGGLE => (
            "オンでこのタブを表示し、オフで隠します",
            "When on, this tab is shown; off hides it",
            "켜면 이 탭을 표시하고, 끄면 숨깁니다",
        ),
        key::SHOW_PILL => (
            "上端のピルを表示",
            "Show the top-edge pill",
            "상단 알약 표시",
        ),
        key::DESC_SHOW_PILL => (
            "オンで閉じたピルを表示します。オフは形状「なし」と同じで、上端ホイールと Ctrl+Alt+S で開けます",
            "When on, the closed pill is shown. Off is the same as shape None; open with the top-edge wheel or Ctrl+Alt+S",
            "켜면 닫힌 알약을 표시합니다. 끄면 모양 '없음'과 같으며 상단 휠과 Ctrl+Alt+S로 열 수 있습니다",
        ),
        key::OVER_MAXIMISED => (
            "最大化・全画面の上では",
            "Over maximised and fullscreen windows",
            "최대화·전체화면 창 위에서",
        ),
        key::DESC_OVER_MAXIMISED => (
            "「細いライン」は最大化・全画面のときに細いラインに縮め、「常時表示」はそのまま表示します",
            "Thin line shrinks it over maximised and fullscreen windows; Always show leaves it as it is",
            "'얇은 선'은 최대화·전체화면에서 얇은 선으로 줄이고, '상시 표시'는 그대로 표시합니다",
        ),
        key::OPT_THIN_LINE => ("細いライン", "Thin line", "얇은 선"),
        key::OPT_KEEP_PILL => ("常時表示", "Always show", "상시 표시"),
        key::CLOCK_FORMAT => (
            "時刻表示",
            "Clock format",
            "시간 표시",
        ),
        key::DESC_CLOCK_FORMAT => (
            "ピルや時計の時刻を24時間制か12時間制で表示します。未設定なら日本語は24時間制、英語・韓国語は12時間制です",
            "Shows pill and clock times in 24-hour or 12-hour form. Unset, Japanese defaults to 24-hour and English/Korean to 12-hour",
            "알약과 시계 시간을 24시간제 또는 12시간제로 표시합니다. 미설정 시 일본어는 24시간제, 영어·한국어는 12시간제가 기본입니다",
        ),
        key::OPT_24H => ("24時間制", "24-hour", "24시간제"),
        key::OPT_12H => ("12時間制", "12-hour", "12시간제"),
        key::WHEN_NOTHING_PLAYING => (
            "何も再生していないとき",
            "When nothing is playing",
            "재생 중인 항목이 없을 때",
        ),
        key::DESC_WHEN_NOTHING_PLAYING => (
            "閉じたアイランドの表示内容",
            "What the closed island shows",
            "닫힌 아일랜드에 표시할 내용",
        ),
        key::OPT_CLOCK => ("時計", "Clock", "시계"),
        key::OPT_EMPTY_PILL => ("空のピル", "Empty pill", "빈 알약"),

        key::THEME => ("テーマ", "Theme", "테마"),
        key::DESC_THEME => ("アイランドの配色", "Colours of the island", "아일랜드 색상"),
        key::SHAPE => ("形状", "Shape", "모양"),
        key::DESC_SHAPE => (
            "吊り下げは上端へ接続、フローティングは浮かせて表示、なしは閉じた表示を消します",
            "Hanging joins the top edge, floating hovers below it, none hides the closed island",
            "매달림은 상단에 붙이고, 떠 있음은 띄우고, 없음은 닫힌 표시를 숨깁니다",
        ),
        key::OPT_HANGING => ("吊り下げ", "Hanging", "매달림"),
        key::OPT_FLOATING => ("フローティング", "Floating", "떠 있음"),
        key::OPT_NONE => ("なし", "None", "없음"),
        key::CLOSED_WIDTH => ("閉じたときの幅", "Closed width", "닫힌 너비"),
        key::CLOSED_HEIGHT => ("閉じたときの高さ", "Closed height", "닫힌 높이"),
        key::OPEN_WIDTH => ("開いたときの幅", "Open width", "열린 너비"),
        key::OPEN_HEIGHT => ("開いたときの高さ", "Open height", "열린 높이"),
        key::CLOSED_CORNERS => ("閉じたときの角丸", "Closed corners", "닫힌 모서리"),
        key::OPEN_CORNERS => ("開いたときの角丸", "Open corners", "열린 모서리"),
        key::GAP_FROM_TOP => ("上端からの間隔", "Gap from top", "상단에서 간격"),
        key::DESC_GAP_FROM_TOP => (
            "フローティング／なしの形状のみ",
            "Floating and none shapes only",
            "떠 있음/없음 모양에서만",
        ),
        key::POSITION => ("アイランドの位置", "Island position", "아일랜드 위치"),
        key::DESC_POSITION => (
            "閉じたピルを上端に沿ってドラッグできます。形状「なし」ではこのスライダーで開く位置を決めます",
            "Drag the closed pill along the top edge. With shape None, this slider sets where the island opens",
            "닫힌 알약을 상단을 따라 끌어 옮깁니다. 모양 '없음'에서는 이 슬라이더로 열 위치를 정합니다",
        ),
        key::RESET_POSITION => ("位置をリセット", "Reset position", "위치 재설정"),
        key::DESC_RESET_POSITION => (
            "ピルと開いたアイランドをモニターの中央へ戻します",
            "Put the pill and the opened island back in the middle of the monitor",
            "알약과 열린 아일랜드를 모니터 가운데로 되돌립니다",
        ),
        key::RESET_POSITION_BUTTON => ("中央へ", "Centre", "가운데로"),

        key::OPEN_ON_HOVER => ("ホバーで開く", "Open on hover", "가리켜서 열기"),
        key::DESC_OPEN_ON_HOVER => (
            "オンでポインターを合わせると開きます。オフのときは上端ホイール・クリック・Ctrl+Alt+S で開きます",
            "When on, resting the pointer on it opens it. When off, open with the top-edge wheel, a click, or Ctrl+Alt+S",
            "켜면 포인터를 올렸을 때 열립니다. 꺼져 있으면 상단 휠, 클릭 또는 Ctrl+Alt+S로 엽니다",
        ),
        key::OPEN_AFTER_HOVERING => ("ホバー後に開く", "Open after hovering", "가리킨 후 열기"),
        key::DESC_OPEN_AFTER_HOVERING => (
            "ポインターを静止させてから開くまでの時間",
            "How long the pointer rests before it opens",
            "포인터가 머문 후 열릴 때까지의 시간",
        ),
        key::CLOSE_AFTER_LEAVING => ("離れた後に閉じる", "Close after leaving", "벗어난 후 닫기"),
        key::POPUP_TIME => ("ポップアップ時間", "Popup time", "팝업 시간"),
        key::DESC_POPUP_TIME => (
            "音量や Caps Lock などのポップアップを表示する時間",
            "How long volume, caps lock… popups stay",
            "음량, Caps Lock 등의 팝업이 표시되는 시간",
        ),

        key::AUDIO_TITLE => ("サウンドの詳細", "Audio details", "오디오 상세"),
        key::AUDIO_PLAYBACK_DEVICES => ("再生デバイス", "Playback devices", "재생 장치"),
        key::AUDIO_RECORDING_DEVICES => ("録音デバイス", "Recording devices", "녹음 장치"),
        key::AUDIO_ROLE_CONSOLE => ("コンソール", "Console", "콘솔"),
        key::AUDIO_ROLE_MULTIMEDIA => ("マルチメディア", "Multimedia", "멀티미디어"),
        key::AUDIO_ROLE_COMMUNICATIONS => ("通信", "Communications", "통신"),
        key::AUDIO_ROLE_CONSOLE_SHORT => ("標準", "Std", "표준"),
        key::AUDIO_ROLE_MULTIMEDIA_SHORT => ("メディア", "Media", "미디어"),
        key::AUDIO_ROLE_COMMUNICATIONS_SHORT => ("通信", "Comm", "통신"),
        key::AUDIO_STATE_ACTIVE => ("有効", "Active", "활성"),
        key::AUDIO_STATE_DISABLED => ("無効", "Disabled", "사용 안 함"),
        key::AUDIO_STATE_UNPLUGGED => ("未接続", "Not plugged in", "연결 안 됨"),
        key::AUDIO_STATE_NOT_PRESENT => ("見つかりません", "Not present", "없음"),
        key::AUDIO_STATE_UNKNOWN => ("不明", "Unknown", "알 수 없음"),
        key::AUDIO_MUTED => ("ミュート", "Muted", "음소거"),
        key::AUDIO_NONE => ("なし", "None", "없음"),
        key::AUDIO_NO_DEVICES => (
            "デバイスが見つかりません",
            "No devices found",
            "장치를 찾을 수 없습니다",
        ),
        key::AUDIO_APP_AUDIO => ("アプリごとのサウンド", "App audio", "앱 오디오"),
        key::AUDIO_NO_SESSIONS => (
            "音声を使用中のアプリはありません",
            "No apps are using audio",
            "오디오를 사용하는 앱이 없습니다",
        ),
        key::AUDIO_ASSIGN => ("割り当て", "Assign", "할당"),
        key::AUDIO_CHANGE => ("変更", "Change", "변경"),
        key::AUDIO_RESET => ("リセット", "Reset", "재설정"),
        key::AUDIO_SYSTEM_SOUNDS => ("システム サウンド", "System sounds", "시스템 소리"),
        key::AUDIO_UNKNOWN_APP => ("不明なアプリ", "Unknown app", "알 수 없는 앱"),
        key::AUDIO_APP_ASSIGN_UNSUPPORTED => (
            "この Windows ではアプリごとのデバイス割り当てを利用できません",
            "Per-app device assignment isn't available on this Windows build",
            "이 Windows에서는 앱별 장치 할당을 사용할 수 없습니다",
        ),
        key::AUDIO_SESSION_DEFAULT => ("既定のデバイス", "Default device", "기본 장치"),
        key::AUDIO_SESSION_PLAYING => ("使用中", "Active", "사용 중"),
        key::AUDIO_SESSION_INACTIVE => ("待機中", "Inactive", "비활성"),
        key::AUDIO_CHOOSE_DEVICE => ("デバイスを選択", "Choose a device", "장치 선택"),
        key::AUDIO_USE_DEFAULT => (
            "既定のデバイスに戻す",
            "Use the default device",
            "기본 장치 사용",
        ),
        key::AUDIO_MIC_PRIVACY => (
            "マイクのプライバシー",
            "Microphone privacy",
            "마이크 개인 정보 보호",
        ),
        key::AUDIO_MIC_ALLOWED => (
            "マイクへのアクセスは許可されています",
            "Microphone access is allowed",
            "마이크 액세스가 허용되어 있습니다",
        ),
        key::AUDIO_MIC_BLOCKED => (
            "Windows の設定でマイクがブロックされています",
            "Windows settings are blocking the microphone",
            "Windows 설정에서 마이크를 차단하고 있습니다",
        ),
        key::AUDIO_MIC_UNKNOWN => (
            "マイクのプライバシー状態を取得できません",
            "Microphone privacy status isn't available",
            "마이크 개인 정보 보호 상태를 가져올 수 없습니다",
        ),
        key::AUDIO_MIC_NO_APPS => (
            "マイクを使ったアプリはありません",
            "No app has used the microphone",
            "마이크를 사용한 앱이 없습니다",
        ),
        key::AUDIO_MIC_LEVEL => ("入力レベル", "Input level", "입력 레벨"),
        key::AUDIO_MIC_LEVEL_UNAVAILABLE => (
            "入力レベルを取得できません",
            "Input level isn't available",
            "입력 레벨을 가져올 수 없습니다",
        ),
        key::AUDIO_MIC_TEST => ("マイクをテスト", "Test microphone", "마이크 테스트"),
        key::AUDIO_TESTING => ("テスト中…", "Testing…", "테스트 중…"),
        key::AUDIO_TEST_OK => (
            "マイクは動作しています",
            "The microphone works",
            "마이크가 작동합니다",
        ),
        key::AUDIO_TEST_NO_SIGNAL => (
            "音が検出されませんでした。マイクと入力レベルを確認してください",
            "No sound was detected. Check the microphone and its input level",
            "소리가 감지되지 않았습니다. 마이크와 입력 레벨을 확인하세요",
        ),
        key::AUDIO_TEST_FAILED => (
            "テストできませんでした",
            "The test couldn't run",
            "테스트를 실행할 수 없습니다",
        ),
        key::AUDIO_SPEAKER_TEST => ("テストトーンを再生", "Play test tone", "테스트 신호음 재생"),
        key::AUDIO_TEST_TONE_PLAYED => (
            "テストトーンを再生しました",
            "Test tone played",
            "테스트 신호음을 재생했습니다",
        ),
        key::AUDIO_OPEN_MIC_SETTINGS => (
            "Windows のマイク設定を開く",
            "Open Windows microphone settings",
            "Windows 마이크 설정 열기",
        ),
        key::AUDIO_DIAGNOSTICS => ("診断", "Diagnostics", "진단"),
        key::AUDIO_DEFAULTS => (
            "ロール別の既定デバイス",
            "Default devices by role",
            "역할별 기본 장치",
        ),
        key::AUDIO_NO_WARNINGS => (
            "問題は見つかりませんでした",
            "No problems found",
            "문제가 없습니다",
        ),
        key::AUDIO_WARN_NO_DEFAULT => (
            "既定デバイスがありません",
            "No default device",
            "기본 장치가 없습니다",
        ),
        key::AUDIO_WARN_COMM_DEFAULT => (
            "通信用の既定デバイスが他のロールと異なります",
            "Communications default differs from other roles",
            "통신 기본 장치가 다른 역할과 다릅니다",
        ),
        key::AUDIO_WARN_COMM_DEVICE => ("通信用の既定", "communications default", "통신 기본 장치"),
        key::AUDIO_WARN_MUTED => (
            "デバイスがミュートです",
            "A device is muted",
            "장치가 음소거되어 있습니다",
        ),
        key::AUDIO_WARN_DISABLED => (
            "デバイスが無効または未接続です",
            "A device is disabled or unplugged",
            "장치가 사용 안 함 또는 연결 해제 상태입니다",
        ),
        key::AUDIO_MORE_SETTINGS => (
            "サウンドの設定をもっと見る",
            "More sound settings",
            "추가 소리 설정",
        ),
        key::AUDIO_REFRESH => ("更新", "Refresh", "새로 고침"),
        key::AUDIO_NOT_AVAILABLE => (
            "Windows のオーディオを利用できません",
            "Windows audio isn't available",
            "Windows 오디오를 사용할 수 없습니다",
        ),
        key::AUDIO_DEFAULT_TAG => ("既定", "Default", "기본"),
        key::AUDIO_APP_ACCESS_ALLOWED => ("許可", "Allowed", "허용됨"),
        key::AUDIO_APP_ACCESS_DENIED => ("拒否", "Denied", "거부됨"),
        key::AUDIO_PRIVACY_MORE => ("ほかのアプリ", "More apps", "다른 앱"),

        key::AUDIO_FLOW_RENDER => ("再生", "Playback", "재생"),
        key::AUDIO_FLOW_CAPTURE => ("録音", "Recording", "녹음"),
        key::AUDIO_SPEAKER => ("スピーカー", "Speaker", "스피커"),
        key::AUDIO_NOT_SUPPORTED => (
            "この Windows では変更できません",
            "Windows wouldn't change this setting",
            "Windows에서 이 설정을 변경할 수 없습니다",
        ),
        key::AUDIO_ERR_NO_MIC => (
            "マイクが見つかりません",
            "No microphone found",
            "마이크를 찾을 수 없습니다",
        ),
        key::AUDIO_ERR_NO_SPEAKERS => (
            "スピーカーが見つかりません",
            "No speakers found",
            "스피커를 찾을 수 없습니다",
        ),
        key::AUDIO_ERR_MUTED => (
            "スピーカーがミュートです",
            "Speakers are muted",
            "스피커가 음소거되어 있습니다",
        ),
        key::AUDIO_ERR_FORMAT => (
            "このデバイスの形式には対応していません",
            "This device's format isn't supported",
            "이 장치의 형식을 지원하지 않습니다",
        ),
        key::AUDIO_UNKNOWN_DEVICE => ("不明なデバイス", "Unknown device", "알 수 없는 장치"),
        key::VOLUME => ("音量", "Volume", "볼륨"),
        key::MICROPHONE_MUTE => ("マイクのミュート", "Microphone mute", "마이크 음소거"),
        key::CAPS_LOCK => ("Caps Lock", "Caps Lock", "Caps Lock"),
        key::BRIGHTNESS => ("明るさ", "Brightness", "밝기"),
        key::BLUETOOTH_DEVICES => ("Bluetooth デバイス", "Bluetooth devices", "Bluetooth 기기"),

        key::PREVIEW_FILES => (
            "Space でファイルをプレビュー",
            "Preview files with Space",
            "스페이스바로 파일 미리 보기",
        ),
        key::DESC_PREVIEW_FILES => (
            "Explorer とデスクトップで使えます。矢印キーで移動、Space または Esc で閉じます",
            "In Explorer and on the desktop; arrow keys go on, Space or Esc closes",
            "탐색기와 바탕 화면에서 사용합니다. 화살표 키로 이동, Space 또는 Esc로 닫기",
        ),
        key::TEMPERATURE => ("気温", "Temperature", "온도"),
        key::DESC_TEMPERATURE => (
            "天気タブの気温に使います",
            "For the weather in the Weather tab",
            "날씨 탭의 기온에 사용합니다",
        ),
        key::OPT_AUTO => ("自動", "Auto", "자동"),
        key::TASK_MANAGER_ROWS => (
            "タスクマネージャーの行数",
            "Task Manager rows",
            "작업 관리자 행 수",
        ),
        key::DESC_TASK_MANAGER_ROWS => (
            "タスクマネージャータブに表示するアプリ数",
            "Apps listed in the Task Manager tab",
            "작업 관리자 탭에 표시할 앱 수",
        ),
        key::TASK_MANAGER_ORDER => (
            "タスクマネージャーの並び順",
            "Task Manager order",
            "작업 관리자 정렬",
        ),
        key::OPT_CPU => ("CPU", "CPU", "CPU"),
        key::OPT_MEMORY => ("メモリ", "Memory", "메모리"),
        key::TASK_SEARCH => ("検索…", "Search…", "검색…"),
        key::TASK_APPS => ("アプリ", "Apps", "앱"),
        key::TASK_PROCESSES => ("プロセス", "Processes", "프로세스"),
        key::TASK_STARTUP => ("スタートアップ", "Startup", "시작 프로그램"),
        key::TASK_NAME => ("名前", "Name", "이름"),
        key::TASK_ADMIN => ("管理者", "admin", "관리자"),
        key::TASK_ON => ("オン", "On", "켜짐"),
        key::TASK_OFF => ("オフ", "Off", "꺼짐"),
        key::TASK_SOURCE_USER => ("ユーザー", "User", "사용자"),
        key::TASK_SOURCE_ALL_USERS => ("全ユーザー", "All users", "모든 사용자"),
        key::TASK_SOURCE_FOLDER => ("スタートアップフォルダー", "Startup folder", "시작 폴더"),
        key::TASK_NO_STARTUP => (
            "スタートアップアプリはありません",
            "No startup apps",
            "시작 프로그램이 없습니다",
        ),
        key::TASK_NO_MATCH => (
            "一致する項目はありません",
            "No matching items",
            "일치하는 항목이 없습니다",
        ),

        key::YOUR_CALENDARS => ("カレンダー", "Your calendars", "내 캘린더"),
        key::DESC_YOUR_CALENDARS => (
            "Google カレンダー、Outlook、Todoist のシークレットリンク",
            "Google Calendar, Outlook or Todoist, by their secret link",
            "Google 캘린더, Outlook 또는 Todoist의 비밀 링크",
        ),
        key::NOTE_BEFORE_EVENTS => ("イベント前に通知", "A note before events", "일정 전 알림"),
        key::DESC_NOTE_BEFORE_EVENTS => (
            "開始 10 分前にアイランドへ表示します",
            "On the island, 10 minutes before each one starts",
            "각 일정이 시작되기 10분 전에 아일랜드에 표시합니다",
        ),
        key::HOLIDAYS_JAPAN => ("日本の祝日", "Japanese holidays", "일본 공휴일"),
        key::DESC_HOLIDAYS_JAPAN => (
            "オンで日本の祝日を表示します。起動時に内閣府のデータで更新し、日付を赤くします",
            "When on, Japanese holidays are shown, updated from the Cabinet Office at startup; holiday dates are red",
            "켜면 일본 공휴일을 표시합니다. 시작할 때 내각부 자료로 갱신하고 공휴일 날짜를 빨간색으로 표시합니다",
        ),
        key::HOLIDAYS_KOREA => ("韓国の祝日", "Korean holidays", "한국 공휴일"),
        key::DESC_HOLIDAYS_KOREA => (
            "オンで祝日を表示します。起動時に Nager.Date から更新し、日付を赤くします",
            "When on, holidays are shown, updated from Nager.Date at startup; holiday dates are red",
            "켜면 공휴일을 표시합니다. 시작할 때 Nager.Date에서 갱신하고 공휴일 날짜를 빨간색으로 표시합니다",
        ),
        key::HOLIDAYS_USA => ("アメリカの祝日", "US holidays", "미국 공휴일"),
        key::DESC_HOLIDAYS_USA => (
            "オンで祝日を表示します。起動時に Nager.Date から更新し、日付を赤くします",
            "When on, holidays are shown, updated from Nager.Date at startup; holiday dates are red",
            "켜면 공휴일을 표시합니다. 시작할 때 Nager.Date에서 갱신하고 공휴일 날짜를 빨간색으로 표시합니다",
        ),
        key::CALENDAR_ADD_EVENT => ("予定を追加", "Add event", "일정 추가"),
        key::CALENDAR_EDIT_EVENT => ("予定を編集", "Edit event", "일정 편집"),
        key::CALENDAR_TITLE => ("タイトル", "Title", "제목"),
        key::CALENDAR_DATE => ("日付", "Date", "날짜"),
        key::CALENDAR_ALL_DAY => ("終日", "All day", "종일"),
        key::CALENDAR_START => ("開始", "Start", "시작"),
        key::CALENDAR_END => ("終了", "End", "종료"),
        key::CALENDAR_CATEGORY => ("カテゴリ", "Category", "카테고리"),
        key::CALENDAR_REMINDER => ("通知", "Reminder", "알림"),
        key::CALENDAR_MEMO => ("メモ", "Memo", "메모"),
        key::CALENDAR_SAVE => ("保存", "Save", "저장"),
        key::CALENDAR_CANCEL => ("キャンセル", "Cancel", "취소"),
        key::CALENDAR_DELETE => ("削除", "Delete", "삭제"),
        key::CALENDAR_TODAY => ("今日", "Today", "오늘"),
        key::CALENDAR_TOMORROW => ("明日", "Tomorrow", "내일"),
        key::CALENDAR_NO_EVENTS => ("予定はありません", "No events", "일정이 없습니다"),
        key::CALENDAR_HOLIDAY => ("祝日", "Holiday", "공휴일"),
        key::CALENDAR_WEEK_START => ("週の始まり", "Week start", "주 시작"),
        key::CALENDAR_WEEK_STARTS_SUNDAY => ("日曜日始まり", "Starts Sunday", "일요일부터"),
        key::CALENDAR_WEEK_STARTS_MONDAY => ("月曜日始まり", "Starts Monday", "월요일부터"),
        key::CALENDAR_UNTITLED => ("(無題)", "(untitled)", "(제목 없음)"),
        key::CALENDAR_REMINDER_NONE => ("通知なし", "No reminder", "알림 없음"),
        key::CALENDAR_REMINDER_AT_START => ("開始時", "At start", "시작 시"),
        key::CALENDAR_REMINDER_BEFORE_5 => ("5 分前", "5 minutes before", "5분 전"),
        key::CALENDAR_REMINDER_BEFORE_15 => ("15 分前", "15 minutes before", "15분 전"),
        key::CALENDAR_REMINDER_BEFORE_30 => ("30 分前", "30 minutes before", "30분 전"),
        key::CALENDAR_REMINDER_ALL_DAY_MORNING => {
            ("当日の 9:00", "On the day at 09:00", "당일 09:00")
        }
        key::CALENDAR_REMINDER_ALL_DAY_NOON => {
            ("当日の 12:00", "On the day at 12:00", "당일 12:00")
        }
        key::CALENDAR_REMINDER_DAY_BEFORE => {
            ("前日の 18:00", "The day before at 18:00", "전날 18:00")
        }
        key::CALENDAR_REMINDER_CUSTOM => ("時刻を指定", "At a chosen time", "시간 지정"),
        key::CALENDAR_REMINDER_TIME => ("通知時刻", "Reminder time", "알림 시간"),
        key::CALENDAR_CATEGORY_PERSONAL => ("個人", "Personal", "개인"),
        key::CALENDAR_CATEGORY_WORK => ("仕事", "Work", "업무"),
        key::CALENDAR_CATEGORY_IMPORTANT => ("重要", "Important", "중요"),
        key::CALENDAR_TITLE_REQUIRED => (
            "イベントのタイトルを入力してください。",
            "Enter a title for the event.",
            "일정의 제목을 입력하세요.",
        ),
        key::CALENDAR_BAD_DATE => (
            "日付は YYYY-MM-DD 形式で入力してください。",
            "Enter the date as YYYY-MM-DD.",
            "날짜는 YYYY-MM-DD 형식으로 입력하세요.",
        ),
        key::CALENDAR_TIME_INVALID => (
            "時刻は HH:mm 形式で入力してください。",
            "Times must be HH:mm.",
            "시간은 HH:mm 형식이어야 합니다.",
        ),
        key::CALENDAR_END_BEFORE_START => (
            "終了時刻は開始時刻より前にできません。",
            "The end must not be before the start.",
            "종료는 시작보다 빠를 수 없습니다.",
        ),
        key::CALENDAR_DELETE_SURE => (
            "この予定を削除しますか？",
            "Delete this event?",
            "이 일정을 삭제할까요?",
        ),
        key::CALENDAR_MORE => ("その他", "more", "더 보기"),
        key::CALENDAR_NOTHING_ON_DAY => (
            "この日の予定はありません",
            "Nothing on this day",
            "이 날은 일정이 없습니다",
        ),
        key::CALENDAR_NEXT => ("次へ", "Next", "다음"),
        key::CALENDAR_EVENTS => ("イベント", "Events", "일정"),
        key::CALENDAR_SOURCE_THIS_PC => ("このパソコン", "This PC", "이 컴퓨터"),
        key::CALENDAR_SOURCE_TEAM => ("チーム", "Team", "팀"),
        key::CALENDAR_SAVE_TO => ("保存先", "Save to", "저장 위치"),
        key::CALENDAR_FEED_READONLY_GOOGLE => (
            "「{name}」の予定は読み取り専用です。変更は Google カレンダーで行ってください。",
            "“{name}” is read-only. Edit it in Google Calendar.",
            "“{name}” 일정은 읽기 전용입니다. Google 캘린더에서 편집하세요.",
        ),
        key::CALENDAR_SYNC_INTERVAL => ("同期の間隔", "Sync interval", "동기 간격"),
        key::DESC_CALENDAR_SYNC_INTERVAL => (
            "購読カレンダーを読み直す間隔です。短くしすぎないよう 5 分から 24 時間まで選べます。変えるとすぐ読み直します",
            "How often followed calendars are fetched again, from 5 minutes to 24 hours so they are not fetched too often. Changing it fetches at once",
            "구독 캘린더를 다시 읽는 간격입니다. 너무 자주 읽지 않도록 5분부터 24시간까지 고를 수 있습니다. 바꾸면 바로 다시 읽습니다",
        ),
        key::CALENDAR_SYNC_5 => ("5 分", "5 minutes", "5분"),
        key::CALENDAR_SYNC_15 => ("15 分", "15 minutes", "15분"),
        key::CALENDAR_SYNC_30 => ("30 分", "30 minutes", "30분"),
        key::CALENDAR_SYNC_60 => ("1 時間", "1 hour", "1시간"),
        key::CALENDAR_SYNC_180 => ("3 時間", "3 hours", "3시간"),
        key::CALENDAR_SYNC_360 => ("6 時間", "6 hours", "6시간"),
        key::CALENDAR_SYNC_720 => ("12 時間", "12 hours", "12시간"),
        key::CALENDAR_SYNC_1440 => ("24 時間", "24 hours", "24시간"),
        key::CALENDAR_FEED_READONLY => (
            "「{name}」の予定は読み取り専用です。変更は元のカレンダーで行ってください。",
            "“{name}” is read-only. Edit it in the calendar it came from.",
            "“{name}” 일정은 읽기 전용입니다. 가져온 캘린더에서 편집하세요.",
        ),

        key::CLIPBOARD_HISTORY => ("クリップボード履歴", "Clipboard history", "클립보드 기록"),
        key::DESC_CLIPBOARD_HISTORY => (
            "オンでコピーした内容を履歴に保存します。オフでは保存しません",
            "When on, what you copy is kept in history. Off keeps nothing",
            "켜면 복사한 내용을 기록에 보관합니다. 끄면 보관하지 않습니다",
        ),
        key::PASTE_ON_CLICK => ("クリックで貼り付け", "Paste on click", "클릭하여 붙여넣기"),
        key::DESC_PASTE_ON_CLICK => (
            "クリックした項目を、入力していた場所へ貼り付けます",
            "Clicking an item also pastes it where you were typing",
            "항목을 클릭하면 입력 중이던 위치에 붙여넣습니다",
        ),
        key::ITEMS_TO_KEEP => ("保存する項目数", "Items to keep", "보관할 항목 수"),
        key::DESC_ITEMS_TO_KEEP => (
            "ピン留めした項目は常に保存されます",
            "Pinned items are always kept",
            "고정한 항목은 항상 보관됩니다",
        ),
        key::CLIP_PIN => ("ピン留め", "Pin", "고정"),
        key::CLIP_UNPIN => ("解除", "Unpin", "해제"),
        key::CLIP_CLEAR_UNPINNED => ("ピン以外を消去", "Clear unpinned?", "고정만 남기기"),
        key::CLIP_SEARCH => ("検索", "Search", "검색"),
        key::CLIP_PAUSED => ("一時停止中", "Paused", "일시 중지됨"),
        key::CLIP_IMAGE => ("画像", "Image", "이미지"),
        key::CLIP_EDIT => ("編集", "Edit", "편집"),
        key::CLIP_PASTE => ("貼り付け", "Paste", "붙여넣기"),
        key::CLIP_PASTE_PLAIN => (
            "プレーンテキストとして貼り付け",
            "Paste as plain text",
            "일반 텍스트로 붙여넣기",
        ),
        key::CLIP_EDIT_TITLE => (
            "クリップボードの項目を編集",
            "Edit clipboard item",
            "클립보드 항목 편집",
        ),
        key::CLIP_EDIT_HINT => (
            "Ctrl+Enter で保存、Esc でキャンセル",
            "Ctrl+Enter saves, Esc cancels",
            "Ctrl+Enter로 저장, Esc로 취소",
        ),
        key::CLIP_NO_TEXT => (
            "テキストとして貼り付けられません",
            "There is no text to paste",
            "붙여넣을 텍스트가 없습니다",
        ),

        key::APP_VERSION => ("バージョン", "Version", "버전"),
        key::DESC_APP_VERSION => (
            "ScrollPocket2 の現在のバージョン",
            "The current ScrollPocket2 version",
            "현재 ScrollPocket2 버전",
        ),
        key::UPDATE_CHECK_ON_STARTUP => (
            "起動時に更新を確認",
            "Check for updates at startup",
            "시작할 때 업데이트 확인",
        ),
        key::DESC_UPDATE_CHECK_ON_STARTUP => (
            "オンにすると起動時と、起動中は定期的に GitHub で新しいバージョンを確認します。オフにすると自動では確認しません",
            "On checks GitHub for a newer version at startup and periodically while running. Off never checks automatically",
            "켜면 시작할 때와 실행 중 주기적으로 GitHub에서 새 버전을 확인합니다. 끄면 자동으로 확인하지 않습니다",
        ),
        key::UPDATE_CHECK_NOW => ("更新を確認", "Check for updates", "업데이트 확인"),
        key::DESC_UPDATE_CHECK_NOW => (
            "GitHub の最新正式版を確認します。新しいバージョンがあるときだけ知らせます",
            "Checks the latest stable release on GitHub and only reports a newer version",
            "GitHub의 최신 정식 버전을 확인하고 새 버전이 있을 때만 알립니다",
        ),
        key::BRIDGE_ENABLED => (
            "外部アプリ連携（ローカルAPI）",
            "App bridge (local API)",
            "외부 앱 연동 (로컬 API)",
        ),
        key::DESC_BRIDGE_ENABLED => (
            "オンにすると、このPC内だけ（127.0.0.1）で予定・Todo・天気を読み取れるようになります。オフにすると連携は止まります",
            "On lets other apps on this PC only (127.0.0.1) read your schedule, todos and weather. Off stops the bridge",
            "켜면 이 PC 안에서만(127.0.0.1) 일정·Todo·날씨를 읽을 수 있게 됩니다. 끄면 연동이 멈춥니다",
        ),
        key::BRIDGE_SCHEDULE => ("予定を共有", "Share schedule", "일정 공유"),
        key::DESC_BRIDGE_SCHEDULE => (
            "オンにすると連携アプリが今後の予定を読めます。オフにすると読めません",
            "On lets bridge apps read upcoming events. Off hides them",
            "켜면 연동 앱이 앞으로의 일정을 읽을 수 있습니다. 끄면 읽을 수 없습니다",
        ),
        key::BRIDGE_TODO => ("Todoを共有", "Share todos", "Todo 공유"),
        key::DESC_BRIDGE_TODO => (
            "オンにすると連携アプリがTodoを読めます。オフにすると読めません",
            "On lets bridge apps read your todos. Off hides them",
            "켜면 연동 앱이 Todo를 읽을 수 있습니다. 끄면 읽을 수 없습니다",
        ),
        key::BRIDGE_WEATHER => ("天気を共有", "Share weather", "날씨 공유"),
        key::DESC_BRIDGE_WEATHER => (
            "オンにすると連携アプリが現在の天気を読めます。オフにすると読めません",
            "On lets bridge apps read the current weather. Off hides it",
            "켜면 연동 앱이 현재 날씨를 읽을 수 있습니다. 끄면 읽을 수 없습니다",
        ),
        key::BRIDGE_TOKEN => ("連携トークン", "Bridge token", "연동 토큰"),
        key::DESC_BRIDGE_TOKEN => (
            "連携アプリに貼り付けてください。再発行すると古いトークンは使えなくなります",
            "Paste this into the bridge app. Regenerating invalidates the old token",
            "연동 앱에 붙여넣으세요. 재발급하면 옛 토큰은 사용할 수 없게 됩니다",
        ),
        key::BRIDGE_COPY => ("コピー", "Copy", "복사"),
        key::BRIDGE_COPIED => ("コピーしました", "Copied", "복사했습니다"),
        key::BRIDGE_REGENERATE => ("再発行", "Regenerate", "재발급"),
        key::UPDATE_CHECKING => ("確認しています…", "Checking…", "확인하는 중…"),
        key::UPDATE_UP_TO_DATE => (
            "最新バージョンです（v{version}）",
            "You are up to date (v{version})",
            "최신 버전입니다 (v{version})",
        ),
        key::UPDATE_CHECK_FAILED => (
            "更新を確認できませんでした。ネットワークやプロキシを確認してください",
            "Could not check for updates. Check the network or proxy",
            "업데이트를 확인하지 못했습니다. 네트워크나 프록시를 확인하세요",
        ),
        key::UPDATE_AVAILABLE_TITLE => (
            "新しいバージョン v{version} があります",
            "Version v{version} is available",
            "새 버전 v{version}이 있습니다",
        ),
        key::UPDATE_AVAILABLE_BODY => (
            "現在は v{current} です。更新するとアプリを再起動します。データと設定はそのまま使えます",
            "You have v{current}. Updating restarts the app; your data and settings stay as they are",
            "현재 버전은 v{current}입니다. 업데이트하면 앱이 재시작되고 데이터와 설정은 그대로 유지됩니다",
        ),
        key::UPDATE_NOW => ("更新する", "Update", "업데이트"),
        key::UPDATE_LATER => ("後で", "Later", "나중에"),
        key::UPDATE_SKIP_VERSION => (
            "このバージョンをスキップ",
            "Skip this version",
            "이 버전 건너뛰기",
        ),
        key::UPDATE_RELEASE_NOTES => ("リリースノート", "Release notes", "릴리스 노트"),
        key::UPDATE_DOWNLOADING => (
            "v{version} をダウンロードしています…",
            "Downloading v{version}…",
            "v{version} 다운로드 중…",
        ),
        key::UPDATE_FAILED => (
            "更新できませんでした: {reason}",
            "Update failed: {reason}",
            "업데이트하지 못했습니다: {reason}",
        ),
        key::UPDATE_SKIPPED => (
            "v{version} の通知をスキップしました",
            "Skipped notifications for v{version}",
            "v{version} 알림을 건너뛰었습니다",
        ),
        key::UPDATE_NOT_WRITABLE => (
            "インストール先フォルダーに書き込めないため更新できません",
            "Cannot update because the install folder is not writable",
            "설치 폴더에 쓸 수 없어 업데이트할 수 없습니다",
        ),
        key::DATA_FOLDER => ("データフォルダー", "Data folder", "데이터 폴더"),
        key::DESC_DATA_FOLDER => (
            "設定とクリップボード履歴の保存場所",
            "Settings and clipboard history live here",
            "설정과 클립보드 기록이 저장되는 위치",
        ),
        key::IMPORT_BACKUP => (
            "初代バックアップを取り込む",
            "Import a ScrollPocket 1 backup",
            "ScrollPocket 1 백업 가져오기",
        ),
        key::DESC_IMPORT_BACKUP => (
            "バックアップの zip・フォルダー、または %APPDATA%\\ScrollPocket を引き継ぎます。取り込み前のデータは Backups に退避します",
            "Imports a backup .zip, a folder, or %APPDATA%\\ScrollPocket. Current data is saved under Backups first",
            "백업 zip, 폴더 또는 %APPDATA%\\ScrollPocket을 가져옵니다. 가져오기 전에 현재 데이터를 Backups에 보관합니다",
        ),
        key::IMPORT_BACKUP_BUTTON => (
            "フォルダーを選んで取り込む",
            "Choose a folder…",
            "폴더를 선택해 가져오기",
        ),
        key::IMPORT_BACKUP_ZIP_BUTTON => (
            "zip を選んで取り込む",
            "Choose a .zip…",
            "zip 파일을 선택해 가져오기",
        ),
        key::IMPORT_BACKUP_RUNNING => (
            "バックアップを取り込んでいます…",
            "Importing the backup…",
            "백업을 가져오는 중…",
        ),
        key::IMPORT_BACKUP_HINT => (
            "zip は manifest.txt が必要です。フォルダーは manifest.txt がなくても初代の実データとして扱います",
            "A .zip needs manifest.txt; a folder without it is treated as ScrollPocket 1's live data",
            "zip에는 manifest.txt가 필요합니다. 폴더에 없으면 초대 ScrollPocket의 실제 데이터로 취급합니다",
        ),
        key::FIRST_GEN_IMPORT_TITLE => (
            "初代 ScrollPocket のデータが見つかりました",
            "ScrollPocket 1 data found",
            "ScrollPocket 1 데이터를 찾았습니다",
        ),
        key::FIRST_GEN_IMPORT_MESSAGE => (
            "%APPDATA%\\ScrollPocket に初代 ScrollPocket のデータがあります。\nScrollPocket2 に取り込みますか？\n\n取り込むと、現在のデータは Backups に退避されます。",
            "ScrollPocket 1 data was found in %APPDATA%\\ScrollPocket.\nImport it into ScrollPocket2?\n\nYour current data is saved under Backups first.",
            "%APPDATA%\\ScrollPocket에서 ScrollPocket 1 데이터를 찾았습니다.\nScrollPocket2로 가져올까요?\n\n가져오기 전에 현재 데이터를 Backups에 보관합니다.",
        ),

        key::SHORTCUT_HINT => (
            "クリックしてキーを登録（Esc で取消、Delete で Off）。重複した組み合わせは相手を Off にします",
            "Click to assign a key (Esc cancels, Delete turns off). A duplicate turns the other shortcut off",
            "클릭해서 키를 등록하세요 (Esc 취소, Delete 끄기). 중복된 조합은 다른 쪽을 끕니다",
        ),
        key::SHORTCUT_PRESS_KEYS => (
            "キーを押してください",
            "Press a key combination",
            "키를 눌러 주세요",
        ),
        key::SHORTCUT_OFF => ("Off", "Off", "끔"),
        key::SHORTCUT_RESET => ("既定に戻す", "Reset", "기본값으로"),
        key::SHORTCUT_CONFLICT => (
            "重複したショートカットを Off にしました",
            "Duplicate shortcut turned off",
            "중복된 단축키를 껐습니다",
        ),
        key::SHORTCUT_NEED_MODIFIER => (
            "Ctrl・Alt・Win のいずれかと組み合わせてください",
            "Use Ctrl, Alt or Win together with the key",
            "Ctrl, Alt, Win 중 하나와 함께 눌러 주세요",
        ),
        key::SHORTCUT_TOGGLE_ISLAND => ("ポケットの開閉", "Toggle pocket", "포켓 열기/닫기"),
        key::SHORTCUT_TOGGLE_ISLAND_DESC => (
            "ピルの表示に関係なく、ポケットを開きます。開いているときは閉じます",
            "Opens the pocket from any app, or closes it",
            "어느 앱에서나 포켓을 열거나 닫습니다",
        ),
        key::SHORTCUT_STICKY_CREATE => ("付箋を新規作成", "New sticky note", "새 메모지"),
        key::SHORTCUT_STICKY_CREATE_DESC => (
            "新しい付箋をデスクトップに開きます",
            "Creates a sticky note on the desktop",
            "바탕 화면에 새 메모지를 엽니다",
        ),
        key::SHORTCUT_STICKY_HIDE => (
            "アクティブな付箋を隠す",
            "Hide active sticky note",
            "활성 메모지 숨기기",
        ),
        key::SHORTCUT_STICKY_HIDE_DESC => (
            "手前で使っている付箋を隠します",
            "Hides the sticky note you are using",
            "사용 중인 메모지를 숨깁니다",
        ),
        key::SHORTCUT_STICKY_DELETE => (
            "アクティブな付箋を削除",
            "Delete active sticky note",
            "활성 메모지 삭제",
        ),
        key::SHORTCUT_STICKY_DELETE_DESC => (
            "手前で使っている付箋をゴミ箱へ移します",
            "Moves the sticky note you are using to the trash",
            "사용 중인 메모지를 휴지통으로 옮깁니다",
        ),
        key::SHORTCUT_STICKY_SHOW_ALL => (
            "隠した付箋をすべて表示",
            "Show all hidden sticky notes",
            "숨긴 메모지 모두 표시",
        ),
        key::SHORTCUT_STICKY_SHOW_ALL_DESC => (
            "隠していた付箋をまとめてデスクトップに表示します",
            "Shows every hidden sticky note on the desktop",
            "숨긴 메모지를 모두 바탕 화면에 표시합니다",
        ),
        key::SHORTCUT_STICKY_HIDE_ALL => (
            "付箋をすべて隠す",
            "Hide all sticky notes",
            "메모지 모두 숨기기",
        ),
        key::SHORTCUT_STICKY_HIDE_ALL_DESC => (
            "デスクトップに出ている付箋をまとめて隠します",
            "Hides every sticky note on the desktop",
            "바탕 화면의 메모지를 모두 숨깁니다",
        ),
        key::SHORTCUT_CAPTURE_REGION => ("範囲キャプチャ", "Region capture", "범위 캡처"),
        key::SHORTCUT_CAPTURE_REGION_DESC => (
            "画面の範囲を選んで、キャプチャをデスクトップに表示します",
            "Select a region and show it as a capture",
            "화면 범위를 선택해 캡처로 표시합니다",
        ),
        key::SHORTCUT_CAPTURE_IMAGE_FILE => (
            "画像ファイルを開く",
            "Open image file",
            "이미지 파일 열기",
        ),
        key::SHORTCUT_CAPTURE_IMAGE_FILE_DESC => (
            "画像ファイルを選んで、キャプチャとして表示します",
            "Choose an image file and show it as a capture",
            "이미지 파일을 선택해 캡처로 표시합니다",
        ),
        key::SHORTCUT_CAPTURE_CLIPBOARD_IMAGE => (
            "クリップボード画像を開く",
            "Open clipboard image",
            "클립보드 이미지 열기",
        ),
        key::SHORTCUT_CAPTURE_CLIPBOARD_IMAGE_DESC => (
            "クリップボードの画像をキャプチャとして表示します",
            "Shows the clipboard image as a capture",
            "클립보드 이미지를 캡처로 표시합니다",
        ),
        key::SHORTCUT_CAPTURE_BRING_ALL => (
            "キャプチャを前面へ",
            "Bring captures to front",
            "캡처를 앞으로",
        ),
        key::SHORTCUT_CAPTURE_BRING_ALL_DESC => (
            "表示中のキャプチャウィンドウを前面へ戻します",
            "Brings the visible capture windows back to the front",
            "표시 중인 캡처 창을 앞으로 가져옵니다",
        ),
        key::SHORTCUT_CAPTURE_CLIPBOARD_PATH => (
            "クリップボードのパスを開く",
            "Open clipboard path",
            "클립보드 경로 열기",
        ),
        key::SHORTCUT_CAPTURE_CLIPBOARD_PATH_DESC => (
            "クリップボードのファイルパスまたは URL を開きます",
            "Opens the file path or URL on the clipboard",
            "클립보드의 파일 경로나 URL을 엽니다",
        ),
        key::SHORTCUT_CAPTURE_DESKTOP_ICONS => (
            "デスクトップアイコン切替",
            "Toggle desktop icons",
            "바탕 화면 아이콘 전환",
        ),
        key::SHORTCUT_CAPTURE_DESKTOP_ICONS_DESC => (
            "デスクトップアイコンの表示と非表示を切り替えます",
            "Shows or hides the desktop icons",
            "바탕 화면 아이콘을 표시하거나 숨깁니다",
        ),
        key::SHORTCUT_CLOCK_DESKTOP => (
            "デスクトップ時計の表示切替",
            "Toggle desktop clock",
            "바탕 화면 시계 전환",
        ),
        key::SHORTCUT_CLOCK_DESKTOP_DESC => (
            "デスクトップ時計を表示、または隠します",
            "Shows or hides the desktop clock",
            "바탕 화면 시계를 표시하거나 숨깁니다",
        ),
        key::SHORTCUT_SETTINGS_OPEN => ("設定を開く", "Open settings", "설정 열기"),
        key::SHORTCUT_SETTINGS_OPEN_DESC => (
            "ScrollPocket2 の設定画面を開きます",
            "Opens ScrollPocket2 settings",
            "ScrollPocket2 설정을 엽니다",
        ),
        key::SHORTCUT_EXPLORER_NEW_FILE => (
            "Explorer で新規ファイル",
            "New file in Explorer",
            "Explorer에 새 파일",
        ),
        key::SHORTCUT_EXPLORER_NEW_FILE_DESC => (
            "前面の Explorer フォルダーに空のテキストファイルを作り、名前変更を始めます",
            "Creates an empty text file in the front Explorer folder and starts renaming it",
            "앞쪽 Explorer 폴더에 빈 텍스트 파일을 만들고 이름 변경을 시작합니다",
        ),
        key::EXPLORER_NEW_FILE_NAME => ("新しいファイル", "New file", "새 파일"),

        key::UP => ("上へ", "Up", "위로"),
        key::DOWN => ("下へ", "Down", "아래로"),

        key::TRAY_SETTINGS => ("設定", "Settings", "설정"),
        key::TRAY_SHOW_NOTCH => ("ノッチを表示", "Show notch", "노치 표시"),
        key::TRAY_PAUSE_NOTCH => ("ノッチを一時停止", "Pause notch", "노치 일시 중지"),
        key::TRAY_RESTART => ("再起動", "Restart", "다시 시작"),
        key::TRAY_QUIT => ("終了", "Quit", "종료"),
        key::CTL_LOADING => ("コントロールを読み込み中…", "Loading controls…", "컨트롤 불러오는 중…"),
        key::CTL_NO_OUTPUT => ("出力デバイスがありません", "No output device", "출력 장치 없음"),
        key::CTL_NOT_ADJUSTABLE => ("この画面では調整できません", "Not adjustable on this screen", "이 화면에서는 조정할 수 없음"),
        key::CTL_SOUND_OUTPUT => ("サウンド出力", "Sound output", "사운드 출력"),
        key::CTL_WORKING => ("処理中…", "Working on it…", "처리 중…"),
        key::CTL_CONNECTED_SECURED => ("接続済み（セキュリティ保護）", "Connected, secured", "연결됨, 보안됨"),
        key::CTL_CONNECTED => ("接続済み", "Connected", "연결됨"),
        key::CTL_SECURED => ("セキュリティ保護", "Secured", "보안됨"),
        key::CTL_OPEN_NETWORK => ("オープン", "Open", "개방형"),
        key::CTL_CONNECT => ("接続", "Connect", "연결"),
        key::CTL_DISCONNECT => ("切断", "Disconnect", "연결 해제"),
        key::CTL_PAIRED => ("ペアリング済み", "Paired", "페어링됨"),
        key::CTL_MAGNIFIER => ("拡大鏡", "Magnifier", "돋보기"),
        key::CTL_COLOR_FILTERS => ("カラーフィルター", "Color filters", "색상 필터"),
        key::CTL_NARRATOR => ("ナレーター", "Narrator", "내레이터"),
        key::CTL_MONO_AUDIO => ("モノラル オーディオ", "Mono audio", "모노 오디오"),
        key::CTL_LIVE_CAPTIONS => ("ライブ キャプション", "Live captions", "실시간 자막"),
        key::CTL_STICKY_KEYS => ("固定キー", "Sticky keys", "고정 키"),
        key::CTL_VOICE_ACCESS => ("音声アクセス", "Voice access", "음성 액세스"),
        key::CTL_ACCESSIBILITY => ("アクセシビリティ", "Accessibility", "접근성"),
        key::CTL_PROJECT => ("プロジェクト", "Project", "프로젝트"),
        key::CTL_CAST => ("キャスト", "Cast", "캐스트"),
        key::CTL_MORE_WIFI => ("Wi-Fi の設定をもっと見る", "More Wi-Fi settings", "추가 Wi-Fi 설정"),
        key::CTL_MORE_BLUETOOTH => ("Bluetooth の設定をもっと見る", "More Bluetooth settings", "추가 Bluetooth 설정"),
        key::CTL_MORE_ACCESSIBILITY => ("アクセシビリティの設定をもっと見る", "More accessibility settings", "추가 접근성 설정"),
        key::CTL_MORE_DISPLAY => ("ディスプレイの設定をもっと見る", "More display settings", "추가 디스플레이 설정"),
        key::CTL_BT_NOT_FOUND => ("Windows が Bluetooth デバイスを見つけられません。Windows の Bluetooth ページでも検索が続く場合は、問題を調べられます。", "Windows hasn't found your Bluetooth devices. If its own Bluetooth page keeps searching too, Windows can look for the problem.", "Windows가 Bluetooth 기기를 찾지 못했습니다. Windows의 Bluetooth 페이지에서도 계속 검색 중이라면 문제를 확인할 수 있습니다."),
        key::CTL_LOOKING_WIFI => ("検索中… 先に位置情報の許可を求められることがあります", "Looking… Windows may ask for your location first", "찾는 중… 먼저 위치 권한을 요청할 수 있습니다"),
        key::CTL_LOOKING => ("検索中…", "Looking…", "찾는 중…"),
        key::CTL_WIFI_OFF => ("Wi-Fi はオフです", "Wi-Fi is off", "Wi-Fi가 꺼져 있습니다"),
        key::CTL_NO_NETWORKS => ("ネットワークが見つかりません", "No networks found", "네트워크를 찾을 수 없습니다"),
        key::CTL_BLUETOOTH_OFF => ("Bluetooth はオフです", "Bluetooth is off", "Bluetooth가 꺼져 있습니다"),
        key::CTL_NO_PAIRED => ("ペアリング済みデバイスがありません", "No paired devices", "페어링된 기기가 없습니다"),
        key::CTL_NO_CAST => ("ワイヤレス ディスプレイが見つかりません", "No wireless displays found", "무선 디스플레이를 찾을 수 없습니다"),
        key::CTL_NOT_AVAILABLE => ("利用できません", "Not available", "사용할 수 없음"),
        key::CTL_TROUBLESHOOT => ("トラブルシューティング", "Troubleshoot", "문제 해결"),
        key::CTL_AIRPLANE => ("機内モード", "Airplane mode", "비행기 모드"),
        key::CTL_ENERGY_SAVER => ("バッテリー節約機能", "Energy saver", "절전 모드"),
        key::CTL_NIGHT_LIGHT => ("夜間モード", "Night light", "야간 모드"),
        key::CTL_HOTSPOT => ("モバイル ホットスポット", "Mobile hotspot", "모바일 핫스팟"),
        key::CTL_NEARBY => ("近距離共有", "Nearby sharing", "근처 공유"),
        key::CTL_MICROPHONE => ("マイク", "Microphone", "마이크"),
        key::CTL_PROJECT_PC_ONLY => ("PC 画面のみ", "PC screen only", "PC 화면만"),
        key::CTL_PROJECT_DUPLICATE => ("複製", "Duplicate", "복제"),
        key::CTL_PROJECT_EXTEND => ("拡張", "Extend", "확장"),
        key::CTL_PROJECT_SECOND => ("セカンド スクリーンのみ", "Second screen only", "두 번째 화면만"),
        key::CTL_ERR_COLOR_FILTER => ("設定でカラーフィルターのショートカットを一度オンにしてください", "Turn on the color filter shortcut in Settings once", "설정에서 색상 필터 바로 가기를 한 번 켜세요"),
        key::CTL_ERR_STICKY => ("固定キーを利用できません", "Sticky keys aren't available", "고정 키를 사용할 수 없습니다"),
        key::CTL_ERR_BT_SETTINGS => ("このデバイスは Windows の Bluetooth 設定からでないと接続できません", "That device can only be connected from Windows' Bluetooth settings", "이 기기는 Windows의 Bluetooth 설정에서만 연결할 수 있습니다"),
        key::CTL_ERR_HOTSPOT_UNAVAILABLE => ("この接続ではモバイル ホットスポットを利用できません", "Mobile hotspot isn't available on this connection", "이 연결에서는 모바일 핫스팟을 사용할 수 없습니다"),
        key::CTL_ERR_HOTSPOT_UNCHANGED => ("Windows がモバイル ホットスポットを変更しませんでした", "Windows didn't change the mobile hotspot", "Windows가 모바일 핫스팟을 변경하지 않았습니다"),
        key::CTL_ERR_NIGHT_LIGHT => ("この Windows では夜間モードを変更できません", "Night light can't be changed on this Windows build", "이 Windows에서는 야간 모드를 변경할 수 없습니다"),
        key::CTL_ERR_PROJECT => ("Windows が表示モードを切り替えられませんでした", "Windows couldn't switch the display mode", "Windows가 디스플레이 모드를 전환하지 못했습니다"),
        key::CTL_ERR_NO_SOUND => ("サウンド デバイスがありません", "No sound device", "사운드 장치가 없습니다"),
        key::CTL_ERR_BRIGHTNESS => ("この画面では明るさを変更できません", "Brightness can't be changed on this screen", "이 화면에서는 밝기를 변경할 수 없습니다"),
        key::CTL_ERR_NO_WIFI => ("Wi-Fi アダプターがありません", "No Wi-Fi adapter", "Wi-Fi 어댑터가 없습니다"),
        key::CTL_ERR_WIFI_LIST => ("Windows が Wi-Fi ネットワークを一覧できませんでした", "Windows couldn't list Wi-Fi networks", "Windows가 Wi-Fi 네트워크 목록을 가져오지 못했습니다"),
        key::CTL_ERR_WIFI_JOIN => ("{name} に接続できませんでした", "Windows couldn't join {name}", "{name}에 연결하지 못했습니다"),
        key::CTL_ERR_TURN_ON => ("Windows が{name}をオンにしませんでした", "Windows didn't turn {name} on", "Windows가 {name}을(를) 켜지 않았습니다"),
        key::CTL_ERR_KEPT_ON => ("Windows が{name}をオンのままにしました", "Windows kept {name} on", "Windows가 {name}을(를) 켠 상태로 두었습니다"),
        key::CTL_ERR_REFUSED => ("Windows が変更を拒否しました（{code}）", "Windows refused the change ({code})", "Windows가 변경을 거부했습니다({code})"),
        key::CTL_WIFI_NEEDS_PASSWORD => ("パスワードが必要です。Windows の Wi-Fi 一覧を開きます", "Needs a password: opening Windows' Wi-Fi list", "비밀번호가 필요합니다. Windows Wi-Fi 목록을 엽니다"),
        key::CTL_WIFI_LOCATION_OFF => ("ネットワークを見るにはデスクトップ アプリの位置情報をオンにしてください", "Turn on location for desktop apps to see networks", "네트워크를 보려면 데스크톱 앱의 위치를 켜세요"),
        key::TOOL_CONVERT_FILES => ("ファイルを変換", "Convert files", "파일 변환"),
        key::TOOL_DROP => ("画像、動画、文書をここにドロップ", "Drop pictures, videos or documents here", "사진, 동영상, 문서를 여기에 놓으세요"),
        key::TOOL_CHOOSE_FILES => ("ファイルを選ぶ", "Choose files", "파일 선택"),
        key::TOOL_CHOOSE_TITLE => ("変換するファイル", "Files to convert", "변환할 파일"),
        key::TOOL_CHOOSE_FILTER => ("変換できるファイル", "Files that can be converted", "변환할 수 있는 파일"),
        key::TOOL_COUNT_PICTURES => ("画像 {n} 件", "{n} pictures", "사진 {n}개"),
        key::TOOL_COUNT_SOUNDS => ("音声ファイル {n} 件", "{n} sound files", "오디오 파일 {n}개"),
        key::TOOL_COUNT_VIDEOS => ("動画 {n} 件", "{n} videos", "동영상 {n}개"),
        key::TOOL_COUNT_DOCUMENTS => ("文書 {n} 件", "{n} documents", "문서 {n}개"),
        key::TOOL_COUNT_PDFS => ("PDF {n} 件", "{n} PDFs", "PDF {n}개"),
        key::TOOL_COUNT_SHEETS => ("スプレッドシート {n} 件", "{n} spreadsheets", "스프레드시트 {n}개"),
        key::TOOL_COUNT_SLIDES => ("プレゼンテーション {n} 件", "{n} presentations", "프레젠테이션 {n}개"),
        key::TOOL_SAVED_AS => ("{name} として保存しました", "Saved as {name}", "{name}(으)로 저장됨"),
        key::TOOL_SAVED_COUNT => ("ファイル {n} 件を保存しました", "{n} files saved", "파일 {n}개를 저장했습니다"),
        key::TOOL_REST_STOPPED => ("停止しました。残りは変換されていません", "Stopped; the rest wasn't converted", "중지했습니다. 나머지는 변환되지 않았습니다"),
        key::TOOL_REST_NEXT => ("元のファイルの隣にあります（元はそのままです）", "Next to the original, which is unchanged", "원본 옆에 있습니다(원본은 그대로입니다)"),
        key::TOOL_NOT_CONVERTED_ONE => ("変換できませんでした: {name}", "Not converted: {name}", "변환하지 못함: {name}"),
        key::TOOL_NOT_CONVERTED_MORE => ("変換できませんでした: {name} ほか {n} 件", "Not converted: {name} and {n} more", "변환하지 못함: {name} 외 {n}개"),
        key::TOOL_WAIT => ("先にこちらが終わるまで待ってください", "Wait for this one first", "먼저 이 작업이 끝날 때까지 기다리세요"),
        key::TOOL_KIND_UNSUPPORTED => ("この種類のファイルは変換できません", "That kind of file can't be converted", "이 종류의 파일은 변환할 수 없습니다"),
        key::TOOL_CONVERTED => ("変換しました", "Converted", "변환 완료"),
        key::TOOL_NOT_ALL => ("すべては変換できませんでした", "Not all converted", "일부만 변환됨"),
        key::TOOL_NOT_CONVERTED => ("変換できませんでした", "Not converted", "변환하지 못함"),
        key::TOOL_HINT_PDF_OFFICE => ("Word へは Office か LibreOffice が必要です", "Into Word it needs Office or LibreOffice", "Word로 변환하려면 Office나 LibreOffice가 필요합니다"),
        key::TOOL_HINT_OFFICE => ("Office か LibreOffice（無料）が必要です", "Needs Office or LibreOffice (free)", "Office나 LibreOffice(무료)가 필요합니다"),
        key::TOOL_HINT_PICTURES_PDF => ("変換先を選んでください（まとめて1つの PDF もできます）", "Make them… (one PDF for all)", "변환 형식을 선택하세요(하나의 PDF로도 가능)"),
        key::TOOL_HINT_MAKE => ("変換先を選んでください", "Make it…", "변환 형식을 선택하세요"),
        key::TOOL_GET_LIBRE => ("LibreOffice を入手", "Get LibreOffice", "LibreOffice 받기"),
        key::TOOL_TO_PROGRESS => ("{format} へ変換中 · {n}%", "To {format} · {n}%", "{format}(으)로 변환 중 · {n}%"),
        key::TOOL_SHOW_IT => ("フォルダーで表示", "Show it", "폴더에서 보기"),
        key::TOOL_MORE_FILES => ("ほかのファイル", "More files", "다른 파일"),
        key::TOOL_TEXT_FORMAT => ("テキスト", "Text", "텍스트"),
        key::TOOL_ERR_PICTURE_UNREADABLE => ("Windows がこの画像を読めません", "Windows can't read that picture", "Windows가 이 사진을 읽을 수 없습니다"),
        key::TOOL_ERR_PICTURE_SUPPORT => ("Windows の画像機能がありません", "Windows' picture support is missing", "Windows의 사진 기능이 없습니다"),
        key::TOOL_ERR_PICTURE_WRITE => ("この画像を書き込めませんでした", "That picture couldn't be written", "이 사진을 쓸 수 없었습니다"),
        key::TOOL_ERR_FOLDER_WRITE => ("このフォルダーに書き込めません", "That folder can't be written to", "이 폴더에 쓸 수 없습니다"),
        key::TOOL_ERR_NO_NAME => ("このファイルには名前がありません", "That file has no name", "이 파일에는 이름이 없습니다"),
        key::TOOL_ERR_NO_ROOM => ("作業する場所がありません", "There is no room to work in", "작업할 공간이 없습니다"),
        key::TOOL_ERR_NOTHING => ("このファイルから何もできませんでした", "Nothing came out of that file", "이 파일에서 아무것도 나오지 않았습니다"),
        key::TOOL_ERR_OFFICE_TIMEOUT => ("Office の処理に時間がかかりすぎました", "Office took too long", "Office 처리에 시간이 너무 오래 걸렸습니다"),
        key::TOOL_ERR_OFFICE_CONVERT => ("Office がこのファイルを変換できませんでした", "Office couldn't convert that file", "Office가 이 파일을 변환하지 못했습니다"),
        key::TOOL_ERR_OFFICE_START => ("Office を起動できませんでした", "Office couldn't be started", "Office를 시작할 수 없었습니다"),
        key::TOOL_ERR_FILE_READ => ("このファイルを読めません", "That file can't be read", "이 파일을 읽을 수 없습니다"),
        key::TOOL_ERR_NEEDS_OFFICE => ("Microsoft Office か LibreOffice が必要です", "This needs Microsoft Office or LibreOffice", "Microsoft Office나 LibreOffice가 필요합니다"),
        key::TOOL_ERR_LIBRE_GONE => ("LibreOffice が見つかりません", "LibreOffice isn't there any more", "LibreOffice를 찾을 수 없습니다"),
        key::TOOL_ERR_LIBRE_CONVERT => ("LibreOffice がこのファイルを変換できませんでした", "LibreOffice couldn't convert that file", "LibreOffice가 이 파일을 변환하지 못했습니다"),
        key::TOOL_ERR_LIBRE_TIMEOUT => ("LibreOffice の処理に時間がかかりすぎました", "LibreOffice took too long", "LibreOffice 처리에 시간이 너무 오래 걸렸습니다"),
        key::TOOL_ERR_MEDIA_CODEC => ("Windows がこのファイル形式に対応していません", "Windows has no support for this file's format", "Windows가 이 파일 형식을 지원하지 않습니다"),
        key::TOOL_ERR_MEDIA_PROFILE => ("このファイルはその形式にできません", "This file can't be made into that format", "이 파일은 해당 형식으로 만들 수 없습니다"),
        key::TOOL_ERR_MEDIA_CONVERT => ("このファイルを変換できませんでした", "This file couldn't be converted", "이 파일을 변환하지 못했습니다"),
        key::TOOL_ERR_PDF_PASSWORD => ("このファイルにはパスワードがあります", "That file has a password", "이 파일에는 비밀번호가 있습니다"),
        key::TOOL_ERR_PDF_READ => ("この PDF を読めません", "That PDF can't be read", "이 PDF를 읽을 수 없습니다"),
        key::TOOL_ERR_PDF_ROOM => ("画像を置く場所がありません", "There is no room for the pictures", "사진을 둘 공간이 없습니다"),
        key::CALSUB_GOOGLE_1 => ("下のボタンで Google カレンダーの設定を開きます。", "Open Google Calendar's settings with the button below.", "아래 버튼으로 Google 캘린더 설정을 엽니다."),
        key::CALSUB_GOOGLE_2 => ("左側の「マイカレンダーの設定」でカレンダーを選びます。", "On the left, under “Settings for my calendars”, pick a calendar.", "왼쪽의 “내 캘린더 설정”에서 캘린더를 선택합니다."),
        key::CALSUB_GOOGLE_3 => ("「iCal 形式の非公開 URL」をコピーして、「リンクを貼り付け」を押します。家族用・会社用など、カレンダーごとに繰り返すと重ねて表示できます。非公開 URL はパスワードと同じなので、他人に渡さないでください。", "Copy “Secret address in iCal format”, then press Paste link. Repeat for each calendar (family, work, …) to overlay them. The secret address is like a password: never share it.", "“iCal 형식의 비공개 주소”를 복사한 뒤 “링크 붙여넣기”를 누릅니다. 가족용·회사용 등 캘린더마다 반복하면 중첩해서 표시할 수 있습니다. 비공개 주소는 비밀번호와 같으니 다른 사람에게 주지 마세요."),
        key::CALSUB_OUTLOOK_1 => ("下のボタンで Outlook の共有カレンダー設定を開きます。", "Open Outlook's shared calendar settings with the button below.", "아래 버튼으로 Outlook 공유 캘린더 설정을 엽니다."),
        key::CALSUB_OUTLOOK_2 => ("「予定表を発行する」でカレンダーと「すべての詳細を表示できます」を選んで発行します。", "Under “Publish a calendar”, pick a calendar and “Can view all details”, then Publish.", "“캘린더 게시”에서 캘린더와 “모든 세부 정보 보기 가능”을 선택한 뒤 게시합니다."),
        key::CALSUB_OUTLOOK_3 => ("ICS リンクをコピーして、「リンクを貼り付け」を押します。", "Copy the ICS link, then press Paste link.", "ICS 링크를 복사한 뒤 “링크 붙여넣기”를 누릅니다."),
        key::CALSUB_TODOIST_1 => ("下のボタンで Todoist の連携設定を開きます。", "Open Todoist's integration settings with the button below.", "아래 버튼으로 Todoist 연동 설정을 엽니다."),
        key::CALSUB_TODOIST_2 => ("「Calendar Subscription URL」（またはプロジェクトの「Project calendar feed」）を見つけます。", "Find “Calendar Subscription URL” (or a project's “Project calendar feed”).", "“Calendar Subscription URL”(또는 프로젝트의 “Project calendar feed”)을 찾습니다."),
        key::CALSUB_TODOIST_3 => ("リンクをコピーして、「リンクを貼り付け」を押します。", "Copy the link, then press Paste link.", "링크를 복사한 뒤 “링크 붙여넣기”를 누릅니다."),
        key::CALSUB_OPEN => ("{name} を開く", "Open {name}", "{name} 열기"),
        key::CALSUB_PASTE => ("リンクを貼り付け", "Paste link", "링크 붙여넣기"),
        key::CALSUB_IDLE => ("読み取り専用です。ScrollPocket2 がカレンダーを変更することはありません。", "Only read: ScrollPocket2 never changes your calendar.", "읽기 전용입니다. ScrollPocket2가 캘린더를 변경하지 않습니다."),
        key::CALSUB_CHECKING => ("リンクを確認中…", "Checking the link…", "링크 확인 중…"),
        key::CALSUB_FOUND => ("{name} に予定 {n} 件が見つかりました ✓", "Found {n} {unit} in {name} ✓", "{name}에서 일정 {n}개를 찾았습니다 ✓"),
        key::CALSUB_EVENT_ONE => ("件", "event", "개"),
        key::CALSUB_EVENT_MANY => ("件", "events", "개"),
        key::CALSUB_NOT_A_LINK => ("カレンダーのリンクではありません。先にリンクをコピーして「リンクを貼り付け」を押してください。", "That isn't a calendar link: copy the link first, then press Paste link.", "캘린더 링크가 아닙니다. 먼저 링크를 복사한 뒤 “링크 붙여넣기”를 누르세요."),
        key::CALSUB_NOT_CALENDAR => ("そのリンクは Web ページで、カレンダーではありません。非公開（iCal）アドレスをコピーしてください。", "That link gives a web page, not a calendar: copy the secret (iCal) address.", "그 링크는 웹 페이지이며 캘린더가 아닙니다. 비공개(iCal) 주소를 복사하세요."),
        key::CALSUB_NO_ANSWER => ("リンクが応答しません。インターネット接続を確認するか、コピーし直してください。", "The link didn't answer: check the internet connection, or copy it again.", "링크가 응답하지 않습니다. 인터넷 연결을 확인하거나 다시 복사하세요."),
        key::CALSUB_ALREADY => ("そのカレンダーはすでに追加されています。", "That calendar is here already.", "그 캘린더는 이미 추가되어 있습니다."),
        key::CALSUB_TOO_MANY => ("フォローできるカレンダーは {n} 件までです。", "Up to {n} calendars can be followed.", "캘린더는 최대 {n}개까지 팔로우할 수 있습니다."),
        key::CALSUB_EVENTS => ("予定 {n} 件", "{n} {unit}", "일정 {n}개"),
        key::CALSUB_NOT_READ => ("まだ読まれていません", "Not read yet", "아직 읽지 않음"),
        key::CLIP_EMPTY_TITLE => ("まだ何もコピーされていません", "Nothing copied yet", "아직 복사한 내용이 없습니다"),
        key::CLIP_EMPTY_SUB => ("テキスト、リンク、画像、ファイルをコピーするとここに表示されます", "Copy text, links, pictures or files and they show up here", "텍스트, 링크, 사진, 파일을 복사하면 여기에 표시됩니다"),
        key::CLIP_NO_MATCH_TITLE => ("一致するものがありません", "No matches", "일치하는 항목이 없습니다"),
        key::CLIP_NO_MATCH_SUB => ("別の言葉か、別のタブを試してください", "Try another word, or another tab", "다른 단어나 다른 탭을 시도하세요"),
        key::CLIP_TAB_ALL => ("すべて", "All", "전체"),
        key::CLIP_TAB_TEXT => ("テキスト", "Text", "텍스트"),
        key::CLIP_TAB_LINKS => ("リンク", "Links", "링크"),
        key::CLIP_TAB_IMAGES => ("画像", "Images", "이미지"),
        key::CLIP_TAB_FILES => ("ファイル", "Files", "파일"),
        key::CLIP_NOW => ("今", "now", "지금"),
        key::CLIP_PAGE => ("履歴", "History", "기록"),
        key::CLIP_PAGE_PREV => ("前のページ", "Previous page", "이전 페이지"),
        key::CLIP_PAGE_NEXT => ("次のページ", "Next page", "다음 페이지"),
        key::CLIP_MODE_COPY_TIP => (
            "クリックはコピーのみです。押すと、すぐ貼り付けるモードに切り替わります",
            "A click only copies. Press to switch to pasting immediately",
            "클릭은 복사만 합니다. 누르면 바로 붙여넣는 모드로 바뀝니다",
        ),
        key::CLIP_MODE_PASTE_TIP => (
            "クリックですぐ貼り付けます。押すと、コピーのみのモードに切り替わります",
            "A click pastes immediately. Press to switch to copy only",
            "클릭하면 바로 붙여넣습니다. 누르면 복사만 하는 모드로 바뀝니다",
        ),
        key::CLIP_COPIED => ("コピーしました", "Copied", "복사했습니다"),
        key::CLIP_PAUSE_TIP => ("記録を一時停止", "Pause capture", "기록 일시 중지"),
        key::CLIP_RESUME_TIP => ("記録を再開", "Resume capture", "기록 다시 시작"),
        key::CLIP_CLEAR_TIP => ("ピン以外を削除", "Delete unpinned", "고정 외 삭제"),
        key::CLIP_DELETE_TIP => ("削除", "Delete", "삭제"),
        key::TIP_BACK => ("戻る", "Back", "뒤로"),
        key::TIP_REFRESH => ("更新", "Refresh", "새로 고침"),
        key::TIP_MUTE => ("ミュート", "Mute", "음소거"),
        key::TIP_UNMUTE => ("ミュート解除", "Unmute", "음소거 해제"),
        key::TIP_CLEAR_SEARCH => ("検索をクリア", "Clear search", "검색 지우기"),
        key::TIP_MORE => ("その他", "More", "더 보기"),
        key::TIP_END_TASK => ("タスクの終了", "End task", "작업 끝내기"),
        key::TIP_OPEN_TASKMGR => ("タスクマネージャーを開く", "Open Task Manager", "작업관리자 열기"),
        key::TIP_REMOVE_PLACE => ("場所を外す", "Remove place", "장소 삭제"),
        key::TIP_EARLIER_HOURS => ("前の時間", "Earlier hours", "이전 시간"),
        key::TIP_LATER_HOURS => ("次の時間", "Later hours", "다음 시간"),
        key::TIP_PREVIOUS_LINES => ("前の路線", "Previous lines", "이전 노선"),
        key::TIP_NEXT_LINES => ("次の路線", "Next lines", "다음 노선"),
        key::TIP_PREVIOUS_GROUP => ("前のグループ", "Previous group", "이전 그룹"),
        key::TIP_NEXT_GROUP => ("次のグループ", "Next group", "다음 그룹"),
        key::TIP_PREVIOUS_PRESETS => ("前のプリセット", "Previous presets", "이전 프리셋"),
        key::TIP_NEXT_PRESETS => ("次のプリ셋", "Next presets", "다음 프리셋"),
        key::TIP_PREVIOUS_YEAR => ("前年", "Previous year", "이전 해"),
        key::TIP_PREVIOUS_MONTH => ("前の月", "Previous month", "이전 달"),
        key::TIP_NEXT_MONTH => ("次の月", "Next month", "다음 달"),
        key::TIP_NEXT_YEAR => ("次年", "Next year", "다음 해"),
        key::TIP_ADD_TASK => ("タスクを追加", "Add task", "할 일 추가"),
        key::TIP_MARK_DONE => ("完了にする", "Mark done", "완료로 표시"),
        key::TIP_MARK_NOT_DONE => ("未完了に戻す", "Mark not done", "완료 해제"),
        key::TIP_CLEAR_FILES => ("ファイルを外す", "Clear files", "파일 지우기"),
        key::TIP_SHOW_LINE => ("この路線を表示", "Show this line", "이 노선 표시"),
        key::TIP_HIDE_LINE => ("この路線を隠す", "Hide this line", "이 노선 숨기기"),
        key::TIP_MOVE_UP => ("上へ", "Move up", "위로"),
        key::TIP_MOVE_DOWN => ("下へ", "Move down", "아래로"),
        key::TIP_REMOVE_REMINDER => ("リマインダーを外す", "Remove reminder", "알림 삭제"),
        key::TIP_REMOVE_CALENDAR => ("カレンダーを外す", "Remove calendar", "캘린더 제거"),
        key::TIP_SEARCH => ("検索", "Search", "검색"),
        key::TIP_STRIKE => ("取り消し線", "Strikethrough", "취소선"),
        key::TIP_NUMBERING => ("番号付きリスト", "Numbered list", "번호 매기기"),
        key::TIP_ALIGN_LEFT => ("左揃え", "Align left", "왼쪽 정렬"),
        key::TIP_ALIGN_CENTER => ("中央揃え", "Align center", "가운데 정렬"),
        key::TIP_ALIGN_RIGHT => ("右揃え", "Align right", "오른쪽 정렬"),
        key::TIP_INSERT_DATE => ("日付を挿入", "Insert date", "날짜 삽입"),
        key::TIP_INSERT_TIME => ("時刻を挿入", "Insert time", "시간 삽입"),
        key::TIP_STICKY_MENU => ("メニュー", "Menu", "메뉴"),
        _ => return key,
    };
    match language {
        Language::Ja => ja,
        Language::En => en,
        Language::Ko => ko,
    }
}

/// 文字列リソースのキー。
pub mod key {
    pub const SETTINGS_TITLE: &str = "settings.title";
    pub const SETTINGS_OPEN: &str = "settings.open";
    pub const TABS_SCROLL_LEFT: &str = "tabs.scroll_left";
    pub const TABS_SCROLL_RIGHT: &str = "tabs.scroll_right";
    pub const LANGUAGE_LABEL: &str = "settings.language";
    pub const TEXT_SIZE_LABEL: &str = "settings.text_size";
    pub const TEXT_SIZE_DESC: &str = "settings.text_size.desc";
    pub const TEXT_SIZE_SMALL: &str = "text_size.small";
    pub const TEXT_SIZE_NORMAL: &str = "text_size.normal";
    pub const TEXT_SIZE_LARGE: &str = "text_size.large";
    pub const LANGUAGE_DESC: &str = "settings.language.desc";
    pub const LANGUAGE_JA: &str = "language.ja";
    pub const LANGUAGE_EN: &str = "language.en";
    pub const LANGUAGE_KO: &str = "language.ko";

    pub const PAGE_GENERAL: &str = "settings.page.general";
    pub const PAGE_APPEARANCE: &str = "settings.page.appearance";
    pub const PAGE_BEHAVIOUR: &str = "settings.page.behaviour";
    pub const PAGE_SHORTCUTS: &str = "settings.page.shortcuts";
    pub const PAGE_POPUPS: &str = "settings.page.popups";
    pub const PAGE_TABS: &str = "settings.page.tabs";
    pub const PAGE_TEAM: &str = "settings.page.team";
    pub const PAGE_DATA_ABOUT: &str = "settings.page.data_about";

    pub const TEAM_MODE: &str = "settings.team.mode";
    pub const DESC_TEAM_MODE: &str = "settings.team.mode.desc";
    pub const TEAM_ROOT: &str = "settings.team.root";
    pub const DESC_TEAM_ROOT: &str = "settings.team.root.desc";
    pub const TEAM_ROOT_HINT: &str = "settings.team.root.hint";
    pub const TEAM_BROWSE: &str = "settings.team.browse";
    pub const TEAM_APPLY: &str = "settings.team.apply";
    pub const TEAM_STATUS: &str = "settings.team.status";
    pub const TEAM_STATUS_DISABLED: &str = "settings.team.status.disabled";
    pub const TEAM_STATUS_NOT_SET: &str = "settings.team.status.not_set";
    pub const TEAM_STATUS_CHECKING: &str = "settings.team.status.checking";
    pub const TEAM_STATUS_REACHABLE: &str = "settings.team.status.reachable";
    pub const TEAM_STATUS_UNREACHABLE: &str = "settings.team.status.unreachable";
    pub const PERSONAL: &str = "team.personal";
    pub const TEAM_SCOPE: &str = "team.scope";
    pub const TEAM_WORK_FOLDER: &str = "team.work_folder";
    pub const TEAM_EXTERNAL_UPDATE: &str = "team.external_update";
    pub const TEAM_EXTERNAL_UPDATE_EDITING: &str = "team.external_update_editing";
    pub const TEAM_CONFLICT: &str = "team.conflict";
    pub const TEAM_LOCKED_BY: &str = "team.locked_by";
    pub const TEAM_LOCKED: &str = "team.locked";
    pub const TEAM_SAVE_FAILED: &str = "team.save_failed";
    pub const TEAM_DRAFT_SAVED: &str = "team.draft_saved";
    pub const TEAM_READ_ONLY: &str = "team.read_only";
    pub const TEAM_RELOAD: &str = "team.reload";
    pub const TEAM_RELOAD_DISCARD: &str = "team.reload_discard";

    pub const TAB_CALENDAR: &str = "panel.calendar";
    pub const TAB_NOTES: &str = "panel.notes";
    pub const TAB_STICKY: &str = "panel.sticky";
    pub const STICKY_NEW: &str = "sticky.new";
    pub const STICKY_PIN: &str = "sticky.pin";
    pub const STICKY_UNPIN: &str = "sticky.unpin";
    pub const STICKY_HIDE: &str = "sticky.hide";
    pub const STICKY_DELETE: &str = "sticky.delete";
    pub const STICKY_RESTORE: &str = "sticky.restore";
    pub const STICKY_PURGE: &str = "sticky.purge";
    pub const STICKY_ALL: &str = "sticky.all";
    pub const STICKY_TRASH: &str = "sticky.trash";
    pub const STICKY_EMPTY: &str = "sticky.empty";
    pub const STICKY_TRASH_EMPTY: &str = "sticky.trash_empty";
    pub const STICKY_SELECT_PROMPT: &str = "sticky.select_prompt";
    pub const STICKY_TITLE_HINT: &str = "sticky.title_hint";
    pub const STICKY_BODY_HINT: &str = "sticky.body_hint";
    pub const STICKY_UNTITLED: &str = "sticky.untitled";
    pub const STICKY_VISIBLE: &str = "sticky.visible";
    pub const STICKY_HIDDEN: &str = "sticky.hidden";
    pub const STICKY_MENU_NEW: &str = "sticky.menu_new";
    pub const STICKY_MENU_RENAME: &str = "sticky.menu_rename";
    pub const STICKY_MENU_COLLAPSE: &str = "sticky.menu_collapse";
    pub const STICKY_MENU_EXPAND: &str = "sticky.menu_expand";
    pub const STICKY_MENU_COLOR: &str = "sticky.menu_color";
    pub const STICKY_MENU_TOPMOST: &str = "sticky.menu_topmost";
    pub const STICKY_MENU_KEEP_VISIBLE: &str = "sticky.menu_keep_visible";
    pub const STICKY_DELETE_CONFIRM: &str = "sticky.delete_confirm";
    pub const STICKY_MENU_REMINDER: &str = "sticky.menu_reminder";
    pub const STICKY_REMINDER_OFF: &str = "sticky.reminder_off";
    pub const STICKY_REMINDER_10M: &str = "sticky.reminder_10m";
    pub const STICKY_REMINDER_1H: &str = "sticky.reminder_1h";
    pub const STICKY_REMINDER_TOMORROW: &str = "sticky.reminder_tomorrow";
    pub const STICKY_REMINDER_DAILY: &str = "sticky.reminder_daily";
    pub const STICKY_REMINDER_WEEKLY: &str = "sticky.reminder_weekly";
    pub const STICKY_MENU_FORMAT: &str = "sticky.menu_format";
    pub const STICKY_MENU_BOLD: &str = "sticky.menu_bold";
    pub const STICKY_MENU_ITALIC: &str = "sticky.menu_italic";
    pub const STICKY_MENU_UNDERLINE: &str = "sticky.menu_underline";
    pub const STICKY_MENU_BULLETS: &str = "sticky.menu_bullets";
    pub const STICKY_MENU_UNDO: &str = "sticky.menu_undo";
    pub const STICKY_MENU_CUT: &str = "sticky.menu_cut";
    pub const STICKY_MENU_COPY: &str = "sticky.menu_copy";
    pub const STICKY_MENU_PASTE: &str = "sticky.menu_paste";
    pub const STICKY_MENU_PASTE_PLAIN: &str = "sticky.menu_paste_plain";
    pub const STICKY_MENU_DELETE_SELECTION: &str = "sticky.menu_delete_selection";
    pub const STICKY_MENU_SELECT_ALL: &str = "sticky.menu_select_all";
    pub const STICKY_MENU_CLEAR_FORMAT: &str = "sticky.menu_clear_format";
    pub const STICKY_FORMAT_SIZE: &str = "sticky.format_size";
    pub const STICKY_FORMAT_STYLE: &str = "sticky.format_style";
    pub const STICKY_FORMAT_PARAGRAPH: &str = "sticky.format_paragraph";
    pub const STICKY_FORMAT_INSERT: &str = "sticky.format_insert";
    pub const STICKY_COLOR_YELLOW: &str = "sticky.color_yellow";
    pub const STICKY_COLOR_BLUE: &str = "sticky.color_blue";
    pub const STICKY_COLOR_GREEN: &str = "sticky.color_green";
    pub const STICKY_COLOR_PINK: &str = "sticky.color_pink";
    pub const STICKY_COLOR_PURPLE: &str = "sticky.color_purple";
    pub const STICKY_COLOR_WHITE: &str = "sticky.color_white";
    pub const MEMO_SEARCH: &str = "memo.search";
    pub const MEMO_SEARCHING: &str = "memo.searching";
    pub const MEMO_SEARCH_RESULTS: &str = "memo.search_results";
    pub const MEMO_NEW_MEMO: &str = "memo.new_memo";
    pub const MEMO_NEW_GROUP: &str = "memo.new_group";
    pub const MEMO_NEW_SUBGROUP: &str = "memo.new_subgroup";
    pub const MEMO_RENAME: &str = "memo.rename";
    pub const MEMO_DELETE: &str = "memo.delete";
    pub const MEMO_DELETE_GROUP: &str = "memo.delete_group";
    pub const MEMO_DELETE_TO_TRASH: &str = "memo.delete_to_trash";
    pub const MEMO_OPEN: &str = "memo.open";
    pub const MEMO_DUPLICATE: &str = "memo.duplicate";
    pub const MEMO_MOVE_TO_GROUP: &str = "memo.move_to_group";
    pub const MEMO_ROOT_GROUP: &str = "memo.root_group";
    pub const MEMO_EMPTY: &str = "memo.empty";
    pub const MEMO_NO_MATCH: &str = "memo.no_match";
    pub const MEMO_SELECT_PROMPT: &str = "memo.select_prompt";
    pub const MEMO_PREVIEW: &str = "memo.preview";
    pub const MEMO_EDIT: &str = "memo.edit";
    pub const MEMO_SAVED: &str = "memo.saved";
    pub const MEMO_UNSAVED: &str = "memo.unsaved";
    pub const MEMO_SAVE_FAILED: &str = "memo.save_failed";
    pub const MEMO_NAME: &str = "memo.name";
    pub const MEMO_GROUP_NAME: &str = "memo.group_name";
    pub const MEMO_NEW_MEMO_TITLE: &str = "memo.new_memo_title";
    pub const MEMO_NEW_GROUP_TITLE: &str = "memo.new_group_title";
    pub const MEMO_RENAME_MEMO: &str = "memo.rename_memo";
    pub const MEMO_RENAME_GROUP: &str = "memo.rename_group";
    pub const MEMO_OK: &str = "memo.ok";
    pub const MEMO_CANCEL: &str = "memo.cancel";
    pub const MEMO_FONT_SMALLER: &str = "memo.font_smaller";
    pub const MEMO_FONT_LARGER: &str = "memo.font_larger";
    pub const MEMO_DEFAULT_NAME: &str = "memo.default_name";
    pub const MEMO_DEFAULT_GROUP: &str = "memo.default_group";
    pub const MEMO_UNTITLED: &str = "memo.untitled";
    pub const MEMO_SHOW_IN_EXPLORER: &str = "memo.show_in_explorer";
    pub const MEMO_SEND_TODO: &str = "memo.send_todo";
    pub const MEMO_SEND_CALENDAR: &str = "memo.send_calendar";
    pub const MEMO_SENT_TODO: &str = "memo.sent_todo";
    pub const MEMO_SENT_CALENDAR: &str = "memo.sent_calendar";
    pub const MEMO_SEND_FAILED: &str = "memo.send_failed";
    pub const MEMO_TRANSFER_FROM: &str = "memo.transfer_from";
    pub const MEMO_READ_ONLY: &str = "memo.read_only";
    pub const MEMO_DISCONNECTED: &str = "memo.disconnected";
    pub const MEMO_LOCKED: &str = "memo.locked";
    pub const MEMO_CONFLICT_SAVED: &str = "memo.conflict_saved";
    pub const MEMO_TARGET_MISSING: &str = "memo.target_missing";
    pub const MEMO_MOVE_LEFT: &str = "memo.move_left";
    pub const MEMO_MOVE_RIGHT: &str = "memo.move_right";
    pub const MEMO_SHARED: &str = "memo.shared";
    pub const MEMO_WORK_FOLDER_OPEN: &str = "memo.work_folder_open";
    pub const MEMO_WORK_FOLDER_ADD: &str = "memo.work_folder_add";
    pub const MEMO_WORK_FOLDER_ADD_LOCAL: &str = "memo.work_folder_add_local";
    pub const MEMO_WORK_FOLDER_ADD_SHARED: &str = "memo.work_folder_add_shared";
    pub const MEMO_WORK_FOLDER_REMOVE: &str = "memo.work_folder_remove";
    pub const MEMO_WORK_FOLDER_REMOVE_CONFIRM: &str = "memo.work_folder_remove_confirm";
    pub const MEMO_WORK_FOLDER_PRIMARY_KEEP: &str = "memo.work_folder_primary_keep";
    pub const MEMO_WORK_FOLDER_TEAM_KEEP: &str = "memo.work_folder_team_keep";
    pub const MEMO_WORK_FOLDER_DUPLICATE: &str = "memo.work_folder_duplicate";
    pub const MEMO_WORK_FOLDER_MISSING: &str = "memo.work_folder_missing";
    pub const MEMO_WORK_FOLDER_UNREADABLE: &str = "memo.work_folder_unreadable";
    pub const MEMO_WORK_FOLDER_NETWORK_AS_LOCAL: &str = "memo.work_folder_network_as_local";
    pub const MEMO_WORK_FOLDER_LOCAL_AS_SHARED: &str = "memo.work_folder_local_as_shared";
    pub const MEMO_WORK_FOLDER_ADDED: &str = "memo.work_folder_added";
    pub const MEMO_WORK_FOLDER_REMOVED: &str = "memo.work_folder_removed";
    pub const TAB_TEXT_TEMPLATE: &str = "panel.texttemplate";
    pub const TAB_CAPTURE: &str = "panel.capture";
    pub const TEXT_TEMPLATE_SEARCH: &str = "texttemplate.search";
    pub const TEXT_TEMPLATE_NEW: &str = "texttemplate.new";
    pub const TEXT_TEMPLATE_NEW_MAIL: &str = "texttemplate.new_mail";
    pub const TEXT_TEMPLATE_DEFAULT_NAME: &str = "texttemplate.default_name";
    pub const TEXT_TEMPLATE_DEFAULT_MAIL: &str = "texttemplate.default_mail";
    pub const TEXT_TEMPLATE_NAME_HINT: &str = "texttemplate.name_hint";
    pub const TEXT_TEMPLATE_TAGS_HINT: &str = "texttemplate.tags_hint";
    pub const TEXT_TEMPLATE_KIND_GENERAL: &str = "texttemplate.kind.general";
    pub const TEXT_TEMPLATE_KIND_MAIL: &str = "texttemplate.kind.mail";
    pub const TEXT_TEMPLATE_BODY: &str = "texttemplate.body";
    pub const TEXT_TEMPLATE_TO: &str = "texttemplate.to";
    pub const TEXT_TEMPLATE_CC: &str = "texttemplate.cc";
    pub const TEXT_TEMPLATE_BCC: &str = "texttemplate.bcc";
    pub const TEXT_TEMPLATE_SUBJECT: &str = "texttemplate.subject";
    pub const TEXT_TEMPLATE_COPY: &str = "texttemplate.copy";
    pub const TEXT_TEMPLATE_COPY_FULL: &str = "texttemplate.copy_full";
    pub const TEXT_TEMPLATE_INSERT: &str = "texttemplate.insert";
    pub const TEXT_TEMPLATE_DELETE: &str = "texttemplate.delete";
    pub const TEXT_TEMPLATE_DELETE_SURE: &str = "texttemplate.delete_sure";
    pub const TEXT_TEMPLATE_EMPTY: &str = "texttemplate.empty";
    pub const TEXT_TEMPLATE_NO_MATCH: &str = "texttemplate.no_match";
    pub const TEXT_TEMPLATE_UNTITLED: &str = "texttemplate.untitled";
    pub const TEXT_TEMPLATE_UPDATED: &str = "texttemplate.updated";
    pub const TEXT_TEMPLATE_COPIED: &str = "texttemplate.copied";
    pub const TEXT_TEMPLATE_COPY_FAILED: &str = "texttemplate.copy_failed";
    pub const TEXT_TEMPLATE_INSERTED: &str = "texttemplate.inserted";
    pub const TEXT_TEMPLATE_UNRESOLVED: &str = "texttemplate.unresolved";
    pub const TEXT_TEMPLATE_CATEGORY_ALL: &str = "texttemplate.category.all";
    pub const CAPTURE_REGION: &str = "capture.region";
    pub const CAPTURE_WINDOW: &str = "capture.window";
    pub const CAPTURE_FULLSCREEN: &str = "capture.fullscreen";
    pub const CAPTURE_IMAGE_FILE: &str = "capture.image_file";
    pub const CAPTURE_CLIPBOARD_IMAGE: &str = "capture.clipboard_image";
    pub const CAPTURE_OPEN_PATH: &str = "capture.open_path";
    pub const CAPTURE_BRING_ALL: &str = "capture.bring_all";
    pub const CAPTURE_COMPARE: &str = "capture.compare";
    pub const CAPTURE_REFRESH: &str = "capture.refresh";
    pub const CAPTURE_FILTER_ALL: &str = "capture.filter.all";
    pub const CAPTURE_FILTER_ACTIVE: &str = "capture.filter.active";
    pub const CAPTURE_FILTER_ARCHIVED: &str = "capture.filter.archived";
    pub const CAPTURE_ONLY_CLIPBOARD: &str = "capture.only_clipboard";
    pub const CAPTURE_PATH_QUICK_MENU: &str = "capture.path_quick_menu";
    pub const CAPTURE_EMPTY: &str = "capture.empty";
    pub const CAPTURE_NO_MATCH: &str = "capture.no_match";
    pub const CAPTURE_PIN: &str = "capture.pin";
    pub const CAPTURE_SHOW: &str = "capture.show";
    pub const CAPTURE_ORIGINAL_SIZE: &str = "capture.original_size";
    pub const CAPTURE_TOPMOST: &str = "capture.topmost";
    pub const CAPTURE_OPACITY: &str = "capture.opacity";
    pub const CAPTURE_INK: &str = "capture.ink";
    pub const CAPTURE_COPY_PATH: &str = "capture.copy_path";
    pub const CAPTURE_ARCHIVE: &str = "capture.archive";
    pub const CAPTURE_COPY: &str = "capture.copy";
    pub const CAPTURE_DELETE: &str = "capture.delete";
    pub const CAPTURE_DELETE_SURE: &str = "capture.delete_sure";
    pub const CAPTURE_COPIED: &str = "capture.copied";
    pub const CAPTURE_COPY_FAILED: &str = "capture.copy_failed";
    pub const CAPTURE_SAVED: &str = "capture.saved";
    pub const CAPTURE_ACTIVE: &str = "capture.active";
    pub const CAPTURE_ARCHIVED: &str = "capture.archived";
    pub const CAPTURE_UNTITLED: &str = "capture.untitled";
    pub const CAPTURE_OPEN_FOLDER: &str = "capture.open_folder";
    pub const CAPTURE_COMPARE_NEED_TWO: &str = "capture.compare_need_two";
    pub const CAPTURE_FAILED: &str = "capture.failed";
    pub const CAPTURE_NO_IMAGE: &str = "capture.no_image";
    pub const CAPTURE_PATH_OPENED: &str = "capture.path_opened";
    pub const CAPTURE_PATH_FAILED: &str = "capture.path_failed";
    pub const CAPTURE_ONLY_CLIPBOARD_HINT: &str = "capture.only_clipboard_hint";
    pub const CAPTURE_REGION_HINT: &str = "capture.region_hint";
    pub const CAPTURE_WINDOW_HINT: &str = "capture.window_hint";
    pub const TAB_WEATHER: &str = "panel.weather";
    pub const WEATHER_TITLE: &str = "weather.title";
    pub const WEATHER_ADD_PLACE: &str = "weather.add_place";
    pub const WEATHER_EDIT_PLACE: &str = "weather.edit_place";
    pub const WEATHER_PLACE_HINT: &str = "weather.place_hint";
    pub const WEATHER_TYPE_PLACE: &str = "weather.type_place";
    pub const WEATHER_LOOKING: &str = "weather.looking";
    pub const WEATHER_NO_PLACE: &str = "weather.no_place";
    pub const WEATHER_OFFLINE: &str = "weather.offline";
    pub const WEATHER_FEELS: &str = "weather.feels";
    pub const WEATHER_TODAY: &str = "weather.today";
    pub const WEATHER_NOW: &str = "weather.now";
    pub const WEATHER_RAIN_SHORT: &str = "weather.rain_short";
    pub const WEATHER_HUMIDITY: &str = "weather.humidity";
    pub const WEATHER_WIND: &str = "weather.wind";
    pub const WEATHER_HOURLY: &str = "weather.hourly";
    pub const WEATHER_UPDATED: &str = "weather.updated";
    pub const WEATHER_INTERVAL: &str = "weather.interval";
    pub const DESC_WEATHER_INTERVAL: &str = "weather.interval.desc";
    pub const WEATHER_INTERVAL_1H: &str = "weather.interval.1h";
    pub const WEATHER_INTERVAL_3H: &str = "weather.interval.3h";
    pub const WEATHER_CLEAR: &str = "weather.clear";
    pub const WEATHER_MOSTLY_CLEAR: &str = "weather.mostly_clear";
    pub const WEATHER_PARTLY_CLOUDY: &str = "weather.partly_cloudy";
    pub const WEATHER_CLOUDY: &str = "weather.cloudy";
    pub const WEATHER_FOG: &str = "weather.fog";
    pub const WEATHER_DRIZZLE: &str = "weather.drizzle";
    pub const WEATHER_RAIN: &str = "weather.rain";
    pub const WEATHER_HEAVY_RAIN: &str = "weather.heavy_rain";
    pub const WEATHER_SHOWERS: &str = "weather.showers";
    pub const WEATHER_SNOW: &str = "weather.snow";
    pub const WEATHER_THUNDERSTORM: &str = "weather.thunderstorm";
    pub const WEATHER_SOURCE: &str = "weather.source";
    pub const DESC_WEATHER_SOURCE: &str = "weather.source.desc";
    pub const DESC_WEATHER_PLACES: &str = "weather.places.desc";
    pub const WEATHER_SOURCE_YAHOO: &str = "weather.source.yahoo";
    pub const WEATHER_SOURCE_OPENMETEO: &str = "weather.source.openmeteo";
    pub const WEATHER_SOURCE_JMA: &str = "weather.source.jma";
    pub const WEATHER_CACHED: &str = "weather.cached";
    pub const WEATHER_SEARCHING: &str = "weather.searching";
    pub const WEATHER_USE_TYPED: &str = "weather.use_typed";
    pub const TAB_TRAIN: &str = "panel.train";
    pub const TRAIN_TITLE: &str = "train.title";
    pub const TRAIN_JR: &str = "train.jr";
    pub const TRAIN_HANKYU: &str = "train.hankyu";
    pub const TRAIN_REFRESH: &str = "train.refresh";
    pub const TRAIN_OPEN_PAGE: &str = "train.open_page";
    pub const TRAIN_UPDATED: &str = "train.updated";
    pub const TRAIN_ADD_LINES: &str = "train.add_lines";
    pub const TRAIN_MANAGE_LINES: &str = "train.manage_lines";
    pub const TRAIN_DONE: &str = "train.done";
    pub const TRAIN_NO_LINES: &str = "train.no_lines";
    pub const TRAIN_NO_LINES_HINT: &str = "train.no_lines.hint";
    pub const TRAIN_JR_SHORT: &str = "train.jr_short";
    pub const TRAIN_HANKYU_SHORT: &str = "train.hankyu_short";
    pub const TRAIN_ORDER_HINT: &str = "train.order_hint";
    pub const DESC_TRAIN_LINES: &str = "train.lines.desc";
    pub const TRAIN_NO_DATA: &str = "train.no_data";
    pub const TRAIN_LOADING: &str = "train.loading";
    pub const TRAIN_CACHED: &str = "train.cached";
    pub const TRAIN_OFFLINE: &str = "train.offline";
    pub const TRAIN_NORMAL: &str = "train.normal";
    pub const TRAIN_DELAY: &str = "train.delay";
    pub const TRAIN_SUSPENDED: &str = "train.suspended";
    pub const TRAIN_NOTICE: &str = "train.notice";
    pub const TRAIN_SHOW_NORMAL: &str = "train.show_normal";
    pub const DESC_TRAIN_SHOW_NORMAL: &str = "train.show_normal.desc";
    pub const TRAIN_SHOW_OFFICIAL_IMAGE: &str = "train.show_official_image";
    pub const DESC_TRAIN_SHOW_OFFICIAL_IMAGE: &str = "train.show_official_image.desc";
    pub const TRAIN_REFRESH_INTERVAL: &str = "train.refresh_interval";
    pub const DESC_TRAIN_REFRESH_INTERVAL: &str = "train.refresh_interval.desc";
    pub const TRAIN_REFRESH_5: &str = "train.refresh.5";
    pub const TRAIN_REFRESH_10: &str = "train.refresh.10";
    pub const TRAIN_REFRESH_30: &str = "train.refresh.30";
    pub const TRAIN_ALERT_ABNORMAL: &str = "train.alert_abnormal";
    pub const DESC_TRAIN_ALERT_ABNORMAL: &str = "train.alert_abnormal.desc";
    pub const TRAIN_ALERT_REPEAT: &str = "train.alert_repeat";
    pub const DESC_TRAIN_ALERT_REPEAT: &str = "train.alert_repeat.desc";
    pub const TRAIN_ALERT_REPEAT_NEVER: &str = "train.alert_repeat.never";
    pub const TRAIN_ALERT_REPEAT_1: &str = "train.alert_repeat.1";
    pub const TRAIN_ALERT_REPEAT_3: &str = "train.alert_repeat.3";
    pub const TRAIN_ALERT_REPEAT_6: &str = "train.alert_repeat.6";
    pub const TRAIN_ALERT_REPEAT_12: &str = "train.alert_repeat.12";
    pub const TRAIN_ALERT_REPEAT_24: &str = "train.alert_repeat.24";
    pub const AUTH_REQUIRED: &str = "auth.required";
    pub const AUTH_OPEN_SITE: &str = "auth.open_site";
    pub const AUTH_RETRYING: &str = "auth.retrying";
    pub const TAB_TOOLS: &str = "panel.tools";
    pub const TAB_SHELF: &str = "panel.shelf";
    pub const SHELF_DROP_TITLE: &str = "shelf.drop_title";
    pub const SHELF_DROP_DETAIL: &str = "shelf.drop_detail";
    pub const SHELF_KEEP_TITLE: &str = "shelf.keep_title";
    pub const SHELF_KEEP_DETAIL: &str = "shelf.keep_detail";
    pub const SHELF_CONVERT_TITLE: &str = "shelf.convert_title";
    pub const SHELF_CONVERT_DETAIL: &str = "shelf.convert_detail";
    pub const SHELF_CLEAR_ALL: &str = "shelf.clear_all";
    pub const SHELF_DRAG_ALL: &str = "shelf.drag_all";
    pub const SHELF_DRAG_SELECTED: &str = "shelf.drag_selected";
    pub const SHELF_COPY: &str = "shelf.copy";
    pub const SHELF_MOVE: &str = "shelf.move";
    pub const SHELF_OPEN_SELECTED: &str = "shelf.open_selected";
    pub const SHELF_COPY_SELECTED: &str = "shelf.copy_selected";
    pub const SHELF_REMOVE_SELECTED: &str = "shelf.remove_selected";
    pub const SHELF_REMOVE_MISSING: &str = "shelf.remove_missing";
    pub const SHELF_OPEN: &str = "shelf.open";
    pub const SHELF_OPEN_FOLDER: &str = "shelf.open_folder";
    pub const SHELF_COPY_FILE: &str = "shelf.copy_file";
    pub const SHELF_COPY_PATH: &str = "shelf.copy_path";
    pub const SHELF_REMOVE: &str = "shelf.remove";
    pub const SHELF_NOT_THERE: &str = "shelf.not_there";
    pub const SHELF_HOLD_TO_DRAG: &str = "shelf.hold_to_drag";
    pub const SHELF_MENU_HINT: &str = "shelf.menu_hint";
    pub const SHELF_FULL: &str = "shelf.full";
    pub const SHELF_NOTHING_TO_DRAG: &str = "shelf.nothing_to_drag";
    pub const SHELF_NOTHING_TO_ADD: &str = "shelf.nothing_to_add";
    pub const SHELF_COPY_FAILED: &str = "shelf.copy_failed";
    pub const SHELF_OPEN_FAILED: &str = "shelf.open_failed";
    pub const SHELF_PATHS_COPIED: &str = "shelf.paths_copied";
    pub const TAB_TASKMGR: &str = "panel.taskmgr";
    pub const TAB_CLIPBOARD: &str = "panel.clipboard";
    pub const TAB_CONTROLS: &str = "panel.controls";
    pub const TAB_TODO: &str = "panel.todo";
    pub const TAB_TIMER: &str = "panel.timer";
    pub const TAB_CLOCK: &str = "panel.clock";
    pub const CLOCK_DESKTOP_OPEN: &str = "clock.desktop_open";
    pub const CLOCK_DESKTOP_CLOSE: &str = "clock.desktop_close";
    pub const CLOCK_SECOND: &str = "clock.second";
    pub const CLOCK_SMOOTH: &str = "clock.smooth";
    pub const CLOCK_NUMBERS: &str = "clock.numbers";
    pub const CLOCK_DATE: &str = "clock.date";
    pub const CLOCK_DESKTOP_THEME: &str = "clock.desktop_theme";
    pub const CLOCK_DARK: &str = "clock.dark";
    pub const CLOCK_LIGHT: &str = "clock.light";
    pub const CLOCK_OPACITY: &str = "clock.opacity";
    pub const TAB_FAVORITES: &str = "panel.favorites";

    pub const FAVORITES_SEARCH: &str = "favorites.search";
    pub const FAVORITES_EMPTY: &str = "favorites.empty";
    pub const FAVORITES_NO_ITEMS: &str = "favorites.no_items";
    pub const FAVORITES_NO_MATCH: &str = "favorites.no_match";
    pub const FAVORITES_UNTITLED: &str = "favorites.untitled";
    pub const FAV_TAB_SETTINGS: &str = "favorites.tab_settings";
    pub const FAV_NEW_ITEM: &str = "favorites.new_item";
    pub const FAV_LINK_NEW: &str = "favorites.link_new";
    pub const FAV_LINK_EDIT: &str = "favorites.link_edit";
    pub const FAV_EDIT_ITEM: &str = "favorites.edit_item";
    pub const FAV_EDIT_FOLDER: &str = "favorites.edit_folder";
    pub const FAV_NEW_FOLDER: &str = "favorites.new_folder";
    pub const FAV_FOLDERS: &str = "favorites.folders";
    pub const FAV_FOLDER: &str = "favorites.folder";
    pub const FAV_MISSING: &str = "favorites.missing";
    pub const FAV_ITEMS: &str = "favorites.items";
    pub const FAV_SEARCH_RESULTS: &str = "favorites.search_results";
    pub const FAV_KIND: &str = "favorites.kind";
    pub const FAV_NAME: &str = "favorites.name";
    pub const FAV_PATH: &str = "favorites.path";
    pub const FAV_ICON: &str = "favorites.icon";
    pub const FAV_ARGS: &str = "favorites.args";
    pub const FAV_MEMO: &str = "favorites.memo";
    pub const FAV_COLOR: &str = "favorites.color";
    pub const FAV_IS_EXCEL: &str = "favorites.is_excel";
    pub const FAV_DOUBLE_CLICK: &str = "favorites.double_click";
    pub const FAV_RDP_SERVER: &str = "favorites.rdp_server";
    pub const FAV_RDP_USER: &str = "favorites.rdp_user";
    pub const FAV_RDP_PASSWORD: &str = "favorites.rdp_password";
    pub const FAV_RDP_WIDTH: &str = "favorites.rdp_width";
    pub const FAV_RDP_HEIGHT: &str = "favorites.rdp_height";
    pub const FAV_RDP_MULTIMON: &str = "favorites.rdp_multimon";
    pub const FAV_RDP_WAIT: &str = "favorites.rdp_wait";
    pub const FAV_ICON_AUTO: &str = "favorites.icon_auto";
    pub const FAV_ICON_SPECIFY: &str = "favorites.icon_specify";
    pub const FAV_RDP_SCREEN: &str = "favorites.rdp_screen";
    pub const FAV_RDP_CUSTOM: &str = "favorites.rdp_custom";
    pub const FAV_RDP_CREDENTIAL: &str = "favorites.rdp_credential";
    pub const FAV_BROWSE: &str = "favorites.browse";
    pub const FAV_BROWSE_SHORT: &str = "favorites.browse_short";
    pub const FAV_SAVE: &str = "favorites.save";
    pub const FAV_CANCEL: &str = "favorites.cancel";
    pub const FAV_DEFAULT_COLOR: &str = "favorites.default_color";
    pub const FAV_TAB_NAME: &str = "favorites.tab_name";
    pub const FAV_PASSWORD_NOTE: &str = "favorites.password_note";
    pub const FAV_EDIT_MODE: &str = "favorites.edit_mode";
    pub const FAV_EDIT_LOCKED_STATUS: &str = "favorites.edit_locked_status";
    pub const FAV_EDITING_STATUS: &str = "favorites.editing_status";
    pub const FAV_UNSAVED_STATUS: &str = "favorites.unsaved_status";
    pub const FAV_EDIT_REQUIRED: &str = "favorites.edit_required";
    pub const FAV_TAB_SETTINGS_NOTE: &str = "favorites.tab_settings_note";
    pub const FAV_DROP_EDIT_CONFIRM: &str = "favorites.drop_edit_confirm";
    pub const FAV_KIND_DIR: &str = "favorites.kind_dir";
    pub const FAV_KIND_FILE: &str = "favorites.kind_file";
    pub const FAV_KIND_COMMAND: &str = "favorites.kind_command";
    pub const FAV_KIND_URL: &str = "favorites.kind_url";
    pub const FAV_KIND_RDP: &str = "favorites.kind_rdp";
    pub const FAV_KIND_NULL: &str = "favorites.kind_null";
    pub const FAV_DOUBLE_OPEN: &str = "favorites.double_open";
    pub const FAV_DOUBLE_NULL: &str = "favorites.double_null";
    pub const FAV_READ_ONLY: &str = "favorites.read_only";
    pub const FAV_COPY_OPEN: &str = "favorites.copy_open";
    pub const FAV_NO_FOLDERS: &str = "favorites.no_folders";
    pub const FAV_ADD_TAB: &str = "favorites.add_tab";
    pub const FAV_RENAME_TAB: &str = "favorites.rename_tab";
    pub const FAV_DELETE_TAB: &str = "favorites.delete_tab";
    pub const FAV_MOVE_LEFT: &str = "favorites.move_left";
    pub const FAV_MOVE_RIGHT: &str = "favorites.move_right";
    pub const FAV_ADD_FOLDER: &str = "favorites.add_folder";
    pub const FAV_ADD_CHILD_FOLDER: &str = "favorites.add_child_folder";
    pub const FAV_RENAME_FOLDER: &str = "favorites.rename_folder";
    pub const FAV_DELETE_FOLDER: &str = "favorites.delete_folder";
    pub const FAV_MOVE_UP: &str = "favorites.move_up";
    pub const FAV_MOVE_DOWN: &str = "favorites.move_down";
    pub const FAV_ADD: &str = "favorites.add";
    pub const FAV_CHANGE: &str = "favorites.change";
    pub const FAV_EDIT: &str = "favorites.edit";
    pub const FAV_DUPLICATE: &str = "favorites.duplicate";
    pub const FAV_DELETE: &str = "favorites.delete";
    pub const FAV_OPEN: &str = "favorites.open";
    pub const FAV_OPEN_FOLDER: &str = "favorites.open_folder";
    pub const FAV_COPY_PATH: &str = "favorites.copy_path";
    pub const FAV_COPY_FOLDER_PATH: &str = "favorites.copy_folder_path";
    pub const FAV_MOVE_TO: &str = "favorites.move_to";
    pub const FAV_PROPERTIES: &str = "favorites.properties";
    pub const FAV_CONFIRM_DELETE_TAB: &str = "favorites.confirm_delete_tab";
    pub const FAV_CONFIRM_DELETE_FOLDER: &str = "favorites.confirm_delete_folder";
    pub const FAV_CONFIRM_DELETE_ITEM: &str = "favorites.confirm_delete_item";
    pub const FAV_ERROR_NAME: &str = "favorites.error_name";
    pub const FAV_ERROR_PATH: &str = "favorites.error_path";
    pub const FAV_ERROR_URL: &str = "favorites.error_url";
    pub const FAV_REJECT_SCHEME: &str = "favorites.reject_scheme";
    pub const FAV_REJECT_CONTROL: &str = "favorites.reject_control";
    pub const FAV_EXCEL_READONLY_FAILED: &str = "favorites.excel_readonly_failed";
    pub const FAV_ERROR_RDP: &str = "favorites.error_rdp";
    pub const FAV_ERROR_COLOR: &str = "favorites.error_color";
    pub const FAV_ERROR_NUMBER: &str = "favorites.error_number";
    pub const FAV_ERROR_SAVE: &str = "favorites.error_save";
    pub const FAV_NEW_TAB: &str = "favorites.new_tab";
    pub const FAV_TEAM_LAUNCH_TITLE: &str = "favorites.team_launch_title";
    pub const FAV_TEAM_LAUNCH_BODY: &str = "favorites.team_launch_body";
    pub const FAV_TEAM_LAUNCH_TARGET: &str = "favorites.team_launch_target";
    pub const FAV_TEAM_LAUNCH_ARGS: &str = "favorites.team_launch_args";
    pub const FAV_TEAM_LAUNCH_NO_ARGS: &str = "favorites.team_launch_no_args";
    pub const FAV_TEAM_LAUNCH_RUN: &str = "favorites.team_launch_run";

    pub const TIMER_COUNTDOWN: &str = "timer.countdown";
    pub const TIMER_START: &str = "timer.start";
    pub const TIMER_PAUSE: &str = "timer.pause";
    pub const TIMER_RESUME: &str = "timer.resume";
    pub const TIMER_RESET: &str = "timer.reset";
    pub const TIMER_POMODORO: &str = "timer.pomodoro";
    pub const TIMER_WORK: &str = "timer.work";
    pub const TIMER_SHORT_BREAK: &str = "timer.short_break";
    pub const TIMER_LONG_BREAK: &str = "timer.long_break";
    pub const TIMER_ROUND: &str = "timer.round";
    pub const TIMER_HOUR_UNIT: &str = "timer.hour_unit";
    pub const TIMER_MINUTE_UNIT: &str = "timer.minute_unit";
    pub const TIMER_ALARM: &str = "timer.alarm";
    pub const TIMER_ALARM_TIME_HINT: &str = "timer.alarm_time_hint";
    pub const TIMER_ALARM_LABEL_HINT: &str = "timer.alarm_label_hint";
    pub const TIMER_ALARM_NEXT: &str = "timer.alarm_next";
    pub const TIMER_ALARM_ON: &str = "timer.alarm_on";
    pub const TIMER_ALARM_OFF: &str = "timer.alarm_off";
    pub const TIMER_ALARM_ENABLE: &str = "timer.alarm_enable";
    pub const TIMER_ALARM_DISABLE: &str = "timer.alarm_disable";
    pub const TIMER_ALARM_INVALID: &str = "timer.alarm_invalid";
    pub const TIMER_SAVE: &str = "timer.save";
    pub const TIMER_ALARM_NOTIFY: &str = "timer.alarm_notify";
    pub const CLIP_SAVED_AT: &str = "clipboard.saved_at";

    pub const TODO_DONE_SHORT: &str = "todo.done_short";
    pub const TODO_ADD_HINT: &str = "todo.add_hint";
    pub const TODO_RENAME_HINT: &str = "todo.rename_hint";
    pub const TODO_ADD_GROUP_HINT: &str = "todo.add_group_hint";
    pub const TODO_RENAME_GROUP_HINT: &str = "todo.rename_group_hint";
    pub const TODO_EMPTY: &str = "todo.empty";
    pub const TODO_PRIORITY_HIGH: &str = "todo.priority_high";
    pub const TODO_PRIORITY_LOW: &str = "todo.priority_low";
    pub const TODO_DUE: &str = "todo.due";
    pub const TODO_OVERDUE: &str = "todo.overdue";
    pub const START_WITH_WINDOWS: &str = "settings.start_with_windows";
    pub const DESC_START_WITH_WINDOWS: &str = "settings.start_with_windows.desc";
    pub const SCREEN: &str = "settings.screen";
    pub const DESC_SCREEN: &str = "settings.screen.desc";
    pub const OPT_FOLLOW_MOUSE: &str = "settings.follow_mouse";
    pub const OPT_MAIN_SCREEN: &str = "settings.main_screen";
    pub const HIDE_IN_FULLSCREEN: &str = "settings.hide_in_fullscreen";
    pub const DESC_HIDE_IN_FULLSCREEN: &str = "settings.hide_in_fullscreen.desc";
    pub const DESC_POPUP_TOGGLE: &str = "settings.popup_toggle.desc";
    pub const CENTER_ALERTS: &str = "settings.center_alerts";
    pub const DESC_CENTER_ALERTS: &str = "settings.center_alerts.desc";
    pub const ALERT_CALENDAR: &str = "alert.calendar";
    pub const ALERT_TODO: &str = "alert.todo";
    pub const ALERT_TIMER: &str = "alert.timer";
    pub const ALERT_STICKY: &str = "alert.sticky";
    pub const ALERT_TRAIN: &str = "alert.train";
    pub const ALERT_TOOLS: &str = "alert.tools";
    pub const ALERT_DISMISS: &str = "alert.dismiss";
    pub const ALERT_OPEN: &str = "alert.open";
    pub const ALERT_SNOOZE: &str = "alert.snooze";
    pub const ALERT_WAITING: &str = "alert.waiting";
    pub const TIMER_DONE: &str = "timer.done";
    pub const TIMER_DONE_DETAIL: &str = "timer.done_detail";
    pub const DESC_TAB_TOGGLE: &str = "settings.tab_toggle.desc";
    pub const SHOW_PILL: &str = "settings.show_pill";
    pub const DESC_SHOW_PILL: &str = "settings.show_pill.desc";
    pub const OVER_MAXIMISED: &str = "settings.over_maximised";
    pub const DESC_OVER_MAXIMISED: &str = "settings.over_maximised.desc";
    pub const OPT_THIN_LINE: &str = "settings.thin_line";
    pub const OPT_KEEP_PILL: &str = "settings.keep_pill";
    pub const CLOCK_FORMAT: &str = "settings.clock_format";
    pub const DESC_CLOCK_FORMAT: &str = "settings.clock_format.desc";
    pub const OPT_24H: &str = "settings.24h";
    pub const OPT_12H: &str = "settings.12h";
    pub const WHEN_NOTHING_PLAYING: &str = "settings.when_nothing_playing";
    pub const DESC_WHEN_NOTHING_PLAYING: &str = "settings.when_nothing_playing.desc";
    pub const OPT_CLOCK: &str = "settings.clock";
    pub const OPT_EMPTY_PILL: &str = "settings.empty_pill";

    pub const THEME: &str = "settings.theme";
    pub const DESC_THEME: &str = "settings.theme.desc";
    pub const SHAPE: &str = "settings.shape";
    pub const DESC_SHAPE: &str = "settings.shape.desc";
    pub const OPT_HANGING: &str = "settings.hanging";
    pub const OPT_FLOATING: &str = "settings.floating";
    pub const OPT_NONE: &str = "settings.none";
    pub const CLOSED_WIDTH: &str = "settings.closed_width";
    pub const CLOSED_HEIGHT: &str = "settings.closed_height";
    pub const OPEN_WIDTH: &str = "settings.open_width";
    pub const OPEN_HEIGHT: &str = "settings.open_height";
    pub const CLOSED_CORNERS: &str = "settings.closed_corners";
    pub const OPEN_CORNERS: &str = "settings.open_corners";
    pub const GAP_FROM_TOP: &str = "settings.gap_from_top";
    pub const DESC_GAP_FROM_TOP: &str = "settings.gap_from_top.desc";
    pub const POSITION: &str = "settings.position";
    pub const DESC_POSITION: &str = "settings.position.desc";
    pub const RESET_POSITION: &str = "settings.reset_position";
    pub const DESC_RESET_POSITION: &str = "settings.reset_position.desc";
    pub const RESET_POSITION_BUTTON: &str = "settings.reset_position.button";

    pub const OPEN_ON_HOVER: &str = "settings.open_on_hover";
    pub const DESC_OPEN_ON_HOVER: &str = "settings.open_on_hover.desc";
    pub const OPEN_AFTER_HOVERING: &str = "settings.open_after_hovering";
    pub const DESC_OPEN_AFTER_HOVERING: &str = "settings.open_after_hovering.desc";
    pub const CLOSE_AFTER_LEAVING: &str = "settings.close_after_leaving";
    pub const POPUP_TIME: &str = "settings.popup_time";
    pub const DESC_POPUP_TIME: &str = "settings.popup_time.desc";

    pub const AUDIO_TITLE: &str = "audio.title";
    pub const AUDIO_PLAYBACK_DEVICES: &str = "audio.playback_devices";
    pub const AUDIO_RECORDING_DEVICES: &str = "audio.recording_devices";
    pub const AUDIO_ROLE_CONSOLE: &str = "audio.role_console";
    pub const AUDIO_ROLE_MULTIMEDIA: &str = "audio.role_multimedia";
    pub const AUDIO_ROLE_COMMUNICATIONS: &str = "audio.role_communications";
    pub const AUDIO_ROLE_CONSOLE_SHORT: &str = "audio.role_console_short";
    pub const AUDIO_ROLE_MULTIMEDIA_SHORT: &str = "audio.role_multimedia_short";
    pub const AUDIO_ROLE_COMMUNICATIONS_SHORT: &str = "audio.role_communications_short";
    pub const AUDIO_STATE_ACTIVE: &str = "audio.state_active";
    pub const AUDIO_STATE_DISABLED: &str = "audio.state_disabled";
    pub const AUDIO_STATE_UNPLUGGED: &str = "audio.state_unplugged";
    pub const AUDIO_STATE_NOT_PRESENT: &str = "audio.state_not_present";
    pub const AUDIO_STATE_UNKNOWN: &str = "audio.state_unknown";
    pub const AUDIO_MUTED: &str = "audio.muted";
    pub const AUDIO_NONE: &str = "audio.none";
    pub const AUDIO_NO_DEVICES: &str = "audio.no_devices";
    pub const AUDIO_APP_AUDIO: &str = "audio.app_audio";
    pub const AUDIO_NO_SESSIONS: &str = "audio.no_sessions";
    pub const AUDIO_ASSIGN: &str = "audio.assign";
    pub const AUDIO_CHANGE: &str = "audio.change";
    pub const AUDIO_RESET: &str = "audio.reset";
    pub const AUDIO_SYSTEM_SOUNDS: &str = "audio.system_sounds";
    pub const AUDIO_UNKNOWN_APP: &str = "audio.unknown_app";
    pub const AUDIO_APP_ASSIGN_UNSUPPORTED: &str = "audio.app_assign_unsupported";
    pub const AUDIO_SESSION_DEFAULT: &str = "audio.session_default";
    pub const AUDIO_SESSION_PLAYING: &str = "audio.session_playing";
    pub const AUDIO_SESSION_INACTIVE: &str = "audio.session_inactive";
    pub const AUDIO_CHOOSE_DEVICE: &str = "audio.choose_device";
    pub const AUDIO_USE_DEFAULT: &str = "audio.use_default";
    pub const AUDIO_MIC_PRIVACY: &str = "audio.mic_privacy";
    pub const AUDIO_MIC_ALLOWED: &str = "audio.mic_allowed";
    pub const AUDIO_MIC_BLOCKED: &str = "audio.mic_blocked";
    pub const AUDIO_MIC_UNKNOWN: &str = "audio.mic_unknown";
    pub const AUDIO_MIC_NO_APPS: &str = "audio.mic_no_apps";
    pub const AUDIO_MIC_LEVEL: &str = "audio.mic_level";
    pub const AUDIO_MIC_LEVEL_UNAVAILABLE: &str = "audio.mic_level_unavailable";
    pub const AUDIO_MIC_TEST: &str = "audio.mic_test";
    pub const AUDIO_TESTING: &str = "audio.testing";
    pub const AUDIO_TEST_OK: &str = "audio.test_ok";
    pub const AUDIO_TEST_NO_SIGNAL: &str = "audio.test_no_signal";
    pub const AUDIO_TEST_FAILED: &str = "audio.test_failed";
    pub const AUDIO_SPEAKER_TEST: &str = "audio.speaker_test";
    pub const AUDIO_TEST_TONE_PLAYED: &str = "audio.test_tone_played";
    pub const AUDIO_OPEN_MIC_SETTINGS: &str = "audio.open_mic_settings";
    pub const AUDIO_DIAGNOSTICS: &str = "audio.diagnostics";
    pub const AUDIO_DEFAULTS: &str = "audio.defaults";
    pub const AUDIO_NO_WARNINGS: &str = "audio.no_warnings";
    pub const AUDIO_WARN_NO_DEFAULT: &str = "audio.warn_no_default";
    pub const AUDIO_WARN_COMM_DEFAULT: &str = "audio.warn_comm_default";
    pub const AUDIO_WARN_COMM_DEVICE: &str = "audio.warn_comm_device";
    pub const AUDIO_WARN_MUTED: &str = "audio.warn_muted";
    pub const AUDIO_WARN_DISABLED: &str = "audio.warn_disabled";
    pub const AUDIO_MORE_SETTINGS: &str = "audio.more_settings";
    pub const AUDIO_REFRESH: &str = "audio.refresh";
    pub const AUDIO_NOT_AVAILABLE: &str = "audio.not_available";
    pub const AUDIO_DEFAULT_TAG: &str = "audio.default_tag";
    pub const AUDIO_APP_ACCESS_ALLOWED: &str = "audio.app_access_allowed";
    pub const AUDIO_APP_ACCESS_DENIED: &str = "audio.app_access_denied";
    pub const AUDIO_PRIVACY_MORE: &str = "audio.privacy_more";

    pub const AUDIO_FLOW_RENDER: &str = "audio.flow_render";
    pub const AUDIO_FLOW_CAPTURE: &str = "audio.flow_capture";
    pub const AUDIO_SPEAKER: &str = "audio.speaker";
    pub const AUDIO_NOT_SUPPORTED: &str = "audio.not_supported";
    pub const AUDIO_ERR_NO_MIC: &str = "audio.err_no_mic";
    pub const AUDIO_ERR_NO_SPEAKERS: &str = "audio.err_no_speakers";
    pub const AUDIO_ERR_MUTED: &str = "audio.err_muted";
    pub const AUDIO_ERR_FORMAT: &str = "audio.err_format";
    pub const AUDIO_UNKNOWN_DEVICE: &str = "audio.unknown_device";
    pub const VOLUME: &str = "settings.volume";
    pub const MICROPHONE_MUTE: &str = "settings.microphone_mute";
    pub const CAPS_LOCK: &str = "settings.caps_lock";
    pub const BRIGHTNESS: &str = "settings.brightness";
    pub const BLUETOOTH_DEVICES: &str = "settings.bluetooth_devices";

    pub const PREVIEW_FILES: &str = "settings.preview_files";
    pub const DESC_PREVIEW_FILES: &str = "settings.preview_files.desc";
    pub const TEMPERATURE: &str = "settings.temperature";
    pub const DESC_TEMPERATURE: &str = "settings.temperature.desc";
    pub const OPT_AUTO: &str = "settings.auto";
    pub const TASK_MANAGER_ROWS: &str = "settings.task_manager_rows";
    pub const DESC_TASK_MANAGER_ROWS: &str = "settings.task_manager_rows.desc";
    pub const TASK_MANAGER_ORDER: &str = "settings.task_manager_order";
    pub const OPT_CPU: &str = "settings.cpu";
    pub const OPT_MEMORY: &str = "settings.memory";
    pub const TASK_SEARCH: &str = "taskmgr.search";
    pub const TASK_APPS: &str = "taskmgr.apps";
    pub const TASK_PROCESSES: &str = "taskmgr.processes";
    pub const TASK_STARTUP: &str = "taskmgr.startup";
    pub const TASK_NAME: &str = "taskmgr.name";
    pub const TASK_ADMIN: &str = "taskmgr.admin";
    pub const TASK_ON: &str = "taskmgr.on";
    pub const TASK_OFF: &str = "taskmgr.off";
    pub const TASK_SOURCE_USER: &str = "taskmgr.source.user";
    pub const TASK_SOURCE_ALL_USERS: &str = "taskmgr.source.all_users";
    pub const TASK_SOURCE_FOLDER: &str = "taskmgr.source.folder";
    pub const TASK_NO_STARTUP: &str = "taskmgr.no_startup";
    pub const TASK_NO_MATCH: &str = "taskmgr.no_match";

    pub const YOUR_CALENDARS: &str = "settings.your_calendars";
    pub const DESC_YOUR_CALENDARS: &str = "settings.your_calendars.desc";
    pub const NOTE_BEFORE_EVENTS: &str = "settings.note_before_events";
    pub const DESC_NOTE_BEFORE_EVENTS: &str = "settings.note_before_events.desc";
    pub const HOLIDAYS_JAPAN: &str = "settings.holidays_japan";
    pub const DESC_HOLIDAYS_JAPAN: &str = "settings.holidays_japan.desc";
    pub const HOLIDAYS_KOREA: &str = "settings.holidays_korea";
    pub const DESC_HOLIDAYS_KOREA: &str = "settings.holidays_korea.desc";
    pub const HOLIDAYS_USA: &str = "settings.holidays_usa";
    pub const DESC_HOLIDAYS_USA: &str = "settings.holidays_usa.desc";

    pub const CALENDAR_ADD_EVENT: &str = "calendar.add_event";
    pub const CALENDAR_EDIT_EVENT: &str = "calendar.edit_event";
    pub const CALENDAR_TITLE: &str = "calendar.title";
    pub const CALENDAR_DATE: &str = "calendar.date";
    pub const CALENDAR_ALL_DAY: &str = "calendar.all_day";
    pub const CALENDAR_START: &str = "calendar.start";
    pub const CALENDAR_END: &str = "calendar.end";
    pub const CALENDAR_CATEGORY: &str = "calendar.category";
    pub const CALENDAR_REMINDER: &str = "calendar.reminder";
    pub const CALENDAR_MEMO: &str = "calendar.memo";
    pub const CALENDAR_SAVE: &str = "calendar.save";
    pub const CALENDAR_CANCEL: &str = "calendar.cancel";
    pub const CALENDAR_DELETE: &str = "calendar.delete";
    pub const CALENDAR_TODAY: &str = "calendar.today";
    pub const CALENDAR_TOMORROW: &str = "calendar.tomorrow";
    pub const CALENDAR_NO_EVENTS: &str = "calendar.no_events";
    pub const CALENDAR_HOLIDAY: &str = "calendar.holiday";
    pub const CALENDAR_WEEK_START: &str = "calendar.week_start";
    pub const CALENDAR_WEEK_STARTS_SUNDAY: &str = "calendar.week_starts_sunday";
    pub const CALENDAR_WEEK_STARTS_MONDAY: &str = "calendar.week_starts_monday";
    pub const CALENDAR_UNTITLED: &str = "calendar.untitled";
    pub const CALENDAR_REMINDER_NONE: &str = "calendar.reminder_none";
    pub const CALENDAR_REMINDER_AT_START: &str = "calendar.reminder_at_start";
    pub const CALENDAR_REMINDER_BEFORE_5: &str = "calendar.reminder_before_5";
    pub const CALENDAR_REMINDER_BEFORE_15: &str = "calendar.reminder_before_15";
    pub const CALENDAR_REMINDER_BEFORE_30: &str = "calendar.reminder_before_30";
    pub const CALENDAR_REMINDER_ALL_DAY_MORNING: &str = "calendar.reminder_all_day_morning";
    pub const CALENDAR_REMINDER_ALL_DAY_NOON: &str = "calendar.reminder_all_day_noon";
    pub const CALENDAR_REMINDER_DAY_BEFORE: &str = "calendar.reminder_day_before";
    pub const CALENDAR_REMINDER_CUSTOM: &str = "calendar.reminder_custom";
    pub const CALENDAR_REMINDER_TIME: &str = "calendar.reminder_time";
    pub const CALENDAR_CATEGORY_PERSONAL: &str = "calendar.category_personal";
    pub const CALENDAR_CATEGORY_WORK: &str = "calendar.category_work";
    pub const CALENDAR_CATEGORY_IMPORTANT: &str = "calendar.category_important";
    pub const CALENDAR_TITLE_REQUIRED: &str = "calendar.title_required";
    pub const CALENDAR_BAD_DATE: &str = "calendar.bad_date";
    pub const CALENDAR_TIME_INVALID: &str = "calendar.time_invalid";
    pub const CALENDAR_END_BEFORE_START: &str = "calendar.end_before_start";
    pub const CALENDAR_DELETE_SURE: &str = "calendar.delete_sure";
    pub const CALENDAR_MORE: &str = "calendar.more";
    pub const CALENDAR_NOTHING_ON_DAY: &str = "calendar.nothing_on_day";
    pub const CALENDAR_NEXT: &str = "calendar.next";
    pub const CALENDAR_EVENTS: &str = "calendar.events";
    pub const CALENDAR_SOURCE_THIS_PC: &str = "calendar.source.this_pc";
    pub const CALENDAR_SOURCE_TEAM: &str = "calendar.source.team";
    pub const CALENDAR_SAVE_TO: &str = "calendar.save_to";
    pub const CALENDAR_FEED_READONLY_GOOGLE: &str = "calendar.feed.readonly_google";
    pub const CALENDAR_FEED_READONLY: &str = "calendar.feed.readonly";
    pub const CALENDAR_SYNC_INTERVAL: &str = "calendar.sync_interval";
    pub const DESC_CALENDAR_SYNC_INTERVAL: &str = "calendar.sync_interval.desc";
    pub const CALENDAR_SYNC_5: &str = "calendar.sync.5";
    pub const CALENDAR_SYNC_15: &str = "calendar.sync.15";
    pub const CALENDAR_SYNC_30: &str = "calendar.sync.30";
    pub const CALENDAR_SYNC_60: &str = "calendar.sync.60";
    pub const CALENDAR_SYNC_180: &str = "calendar.sync.180";
    pub const CALENDAR_SYNC_360: &str = "calendar.sync.360";
    pub const CALENDAR_SYNC_720: &str = "calendar.sync.720";
    pub const CALENDAR_SYNC_1440: &str = "calendar.sync.1440";

    pub const CLIPBOARD_HISTORY: &str = "settings.clipboard_history";
    pub const DESC_CLIPBOARD_HISTORY: &str = "settings.clipboard_history.desc";
    pub const PASTE_ON_CLICK: &str = "settings.paste_on_click";
    pub const DESC_PASTE_ON_CLICK: &str = "settings.paste_on_click.desc";
    pub const ITEMS_TO_KEEP: &str = "settings.items_to_keep";
    pub const DESC_ITEMS_TO_KEEP: &str = "settings.items_to_keep.desc";

    pub const CLIP_PIN: &str = "clipboard.pin";
    pub const CLIP_UNPIN: &str = "clipboard.unpin";
    pub const CLIP_CLEAR_UNPINNED: &str = "clipboard.clear_unpinned";
    pub const CLIP_SEARCH: &str = "clipboard.search";
    pub const CLIP_PAUSED: &str = "clipboard.paused";
    pub const CLIP_IMAGE: &str = "clipboard.image";
    pub const CLIP_EDIT: &str = "clipboard.edit";
    pub const CLIP_PASTE: &str = "clipboard.paste";
    pub const CLIP_PASTE_PLAIN: &str = "clipboard.paste_plain";
    pub const CLIP_EDIT_TITLE: &str = "clipboard.edit_title";
    pub const CLIP_EDIT_HINT: &str = "clipboard.edit_hint";
    pub const CLIP_NO_TEXT: &str = "clipboard.no_text";

    pub const APP_VERSION: &str = "settings.app_version";
    pub const DESC_APP_VERSION: &str = "settings.app_version.desc";
    pub const UPDATE_CHECK_ON_STARTUP: &str = "settings.update.check_on_startup";
    pub const DESC_UPDATE_CHECK_ON_STARTUP: &str = "settings.update.check_on_startup.desc";
    pub const UPDATE_CHECK_NOW: &str = "settings.update.check_now";
    pub const DESC_UPDATE_CHECK_NOW: &str = "settings.update.check_now.desc";
    pub const UPDATE_CHECKING: &str = "update.checking";
    pub const UPDATE_UP_TO_DATE: &str = "update.up_to_date";
    pub const UPDATE_CHECK_FAILED: &str = "update.check_failed";
    pub const UPDATE_AVAILABLE_TITLE: &str = "update.available.title";
    pub const UPDATE_AVAILABLE_BODY: &str = "update.available.body";
    pub const UPDATE_NOW: &str = "update.now";
    pub const UPDATE_LATER: &str = "update.later";
    pub const UPDATE_SKIP_VERSION: &str = "update.skip_version";
    pub const UPDATE_RELEASE_NOTES: &str = "update.release_notes";
    pub const UPDATE_DOWNLOADING: &str = "update.downloading";
    pub const UPDATE_FAILED: &str = "update.failed";
    pub const UPDATE_SKIPPED: &str = "update.skipped";
    pub const UPDATE_NOT_WRITABLE: &str = "update.not_writable";
    pub const BRIDGE_ENABLED: &str = "settings.bridge.enabled";
    pub const DESC_BRIDGE_ENABLED: &str = "settings.bridge.enabled.desc";
    pub const BRIDGE_SCHEDULE: &str = "settings.bridge.schedule";
    pub const DESC_BRIDGE_SCHEDULE: &str = "settings.bridge.schedule.desc";
    pub const BRIDGE_TODO: &str = "settings.bridge.todo";
    pub const DESC_BRIDGE_TODO: &str = "settings.bridge.todo.desc";
    pub const BRIDGE_WEATHER: &str = "settings.bridge.weather";
    pub const DESC_BRIDGE_WEATHER: &str = "settings.bridge.weather.desc";
    pub const BRIDGE_TOKEN: &str = "settings.bridge.token";
    pub const DESC_BRIDGE_TOKEN: &str = "settings.bridge.token.desc";
    pub const BRIDGE_COPY: &str = "settings.bridge.copy";
    pub const BRIDGE_COPIED: &str = "settings.bridge.copied";
    pub const BRIDGE_REGENERATE: &str = "settings.bridge.regenerate";
    pub const DATA_FOLDER: &str = "settings.data_folder";
    pub const DESC_DATA_FOLDER: &str = "settings.data_folder.desc";
    pub const IMPORT_BACKUP: &str = "settings.import_backup";
    pub const DESC_IMPORT_BACKUP: &str = "settings.import_backup.desc";
    pub const IMPORT_BACKUP_BUTTON: &str = "settings.import_backup.button";
    pub const IMPORT_BACKUP_ZIP_BUTTON: &str = "settings.import_backup.zip_button";
    pub const IMPORT_BACKUP_RUNNING: &str = "settings.import_backup.running";
    pub const IMPORT_BACKUP_HINT: &str = "settings.import_backup.hint";
    pub const FIRST_GEN_IMPORT_TITLE: &str = "first_gen_import.title";
    pub const FIRST_GEN_IMPORT_MESSAGE: &str = "first_gen_import.message";
    pub const SHORTCUT_HINT: &str = "shortcuts.hint";
    pub const SHORTCUT_PRESS_KEYS: &str = "shortcuts.press_keys";
    pub const SHORTCUT_OFF: &str = "shortcuts.off";
    pub const SHORTCUT_RESET: &str = "shortcuts.reset";
    pub const SHORTCUT_CONFLICT: &str = "shortcuts.conflict";
    pub const SHORTCUT_NEED_MODIFIER: &str = "shortcuts.need_modifier";

    pub const SHORTCUT_TOGGLE_ISLAND: &str = "shortcuts.toggle_island";
    pub const SHORTCUT_TOGGLE_ISLAND_DESC: &str = "shortcuts.toggle_island.desc";
    pub const SHORTCUT_STICKY_CREATE: &str = "shortcuts.sticky_create";
    pub const SHORTCUT_STICKY_CREATE_DESC: &str = "shortcuts.sticky_create.desc";
    pub const SHORTCUT_STICKY_HIDE: &str = "shortcuts.sticky_hide";
    pub const SHORTCUT_STICKY_HIDE_DESC: &str = "shortcuts.sticky_hide.desc";
    pub const SHORTCUT_STICKY_DELETE: &str = "shortcuts.sticky_delete";
    pub const SHORTCUT_STICKY_DELETE_DESC: &str = "shortcuts.sticky_delete.desc";
    pub const SHORTCUT_STICKY_SHOW_ALL: &str = "shortcuts.sticky_show_all";
    pub const SHORTCUT_STICKY_SHOW_ALL_DESC: &str = "shortcuts.sticky_show_all.desc";
    pub const SHORTCUT_STICKY_HIDE_ALL: &str = "shortcuts.sticky_hide_all";
    pub const SHORTCUT_STICKY_HIDE_ALL_DESC: &str = "shortcuts.sticky_hide_all.desc";
    pub const SHORTCUT_CAPTURE_REGION: &str = "shortcuts.capture_region";
    pub const SHORTCUT_CAPTURE_REGION_DESC: &str = "shortcuts.capture_region.desc";
    pub const SHORTCUT_CAPTURE_IMAGE_FILE: &str = "shortcuts.capture_image_file";
    pub const SHORTCUT_CAPTURE_IMAGE_FILE_DESC: &str = "shortcuts.capture_image_file.desc";
    pub const SHORTCUT_CAPTURE_CLIPBOARD_IMAGE: &str = "shortcuts.capture_clipboard_image";
    pub const SHORTCUT_CAPTURE_CLIPBOARD_IMAGE_DESC: &str = "shortcuts.capture_clipboard_image.desc";
    pub const SHORTCUT_CAPTURE_BRING_ALL: &str = "shortcuts.capture_bring_all";
    pub const SHORTCUT_CAPTURE_BRING_ALL_DESC: &str = "shortcuts.capture_bring_all.desc";
    pub const SHORTCUT_CAPTURE_CLIPBOARD_PATH: &str = "shortcuts.capture_clipboard_path";
    pub const SHORTCUT_CAPTURE_CLIPBOARD_PATH_DESC: &str = "shortcuts.capture_clipboard_path.desc";
    pub const SHORTCUT_CAPTURE_DESKTOP_ICONS: &str = "shortcuts.capture_desktop_icons";
    pub const SHORTCUT_CAPTURE_DESKTOP_ICONS_DESC: &str = "shortcuts.capture_desktop_icons.desc";
    pub const SHORTCUT_CLOCK_DESKTOP: &str = "shortcuts.clock_desktop";
    pub const SHORTCUT_CLOCK_DESKTOP_DESC: &str = "shortcuts.clock_desktop.desc";
    pub const SHORTCUT_SETTINGS_OPEN: &str = "shortcuts.settings_open";
    pub const SHORTCUT_SETTINGS_OPEN_DESC: &str = "shortcuts.settings_open.desc";
    pub const SHORTCUT_EXPLORER_NEW_FILE: &str = "shortcuts.explorer_new_file";
    pub const SHORTCUT_EXPLORER_NEW_FILE_DESC: &str = "shortcuts.explorer_new_file.desc";
    pub const EXPLORER_NEW_FILE_NAME: &str = "explorer.new_file_name";
    pub const UP: &str = "settings.up";
    pub const DOWN: &str = "settings.down";

    pub const TRAY_SETTINGS: &str = "tray.settings";
    pub const TRAY_SHOW_NOTCH: &str = "tray.show_notch";
    pub const TRAY_PAUSE_NOTCH: &str = "tray.pause_notch";
    pub const TRAY_RESTART: &str = "tray.restart";
    pub const TRAY_QUIT: &str = "tray.quit";
    pub const CTL_LOADING: &str = "controls.loading";
    pub const CTL_NO_OUTPUT: &str = "controls.no_output";
    pub const CTL_NOT_ADJUSTABLE: &str = "controls.not_adjustable";
    pub const CTL_SOUND_OUTPUT: &str = "controls.sound_output";
    pub const CTL_WORKING: &str = "controls.working";
    pub const CTL_CONNECTED_SECURED: &str = "controls.connected_secured";
    pub const CTL_CONNECTED: &str = "controls.connected";
    pub const CTL_SECURED: &str = "controls.secured";
    pub const CTL_OPEN_NETWORK: &str = "controls.open_network";
    pub const CTL_CONNECT: &str = "controls.connect";
    pub const CTL_DISCONNECT: &str = "controls.disconnect";
    pub const CTL_PAIRED: &str = "controls.paired";
    pub const CTL_MAGNIFIER: &str = "controls.magnifier";
    pub const CTL_COLOR_FILTERS: &str = "controls.color_filters";
    pub const CTL_NARRATOR: &str = "controls.narrator";
    pub const CTL_MONO_AUDIO: &str = "controls.mono_audio";
    pub const CTL_LIVE_CAPTIONS: &str = "controls.live_captions";
    pub const CTL_STICKY_KEYS: &str = "controls.sticky_keys";
    pub const CTL_VOICE_ACCESS: &str = "controls.voice_access";
    pub const CTL_ACCESSIBILITY: &str = "controls.accessibility";
    pub const CTL_PROJECT: &str = "controls.project";
    pub const CTL_CAST: &str = "controls.cast";
    pub const CTL_MORE_WIFI: &str = "controls.more_wifi";
    pub const CTL_MORE_BLUETOOTH: &str = "controls.more_bluetooth";
    pub const CTL_MORE_ACCESSIBILITY: &str = "controls.more_accessibility";
    pub const CTL_MORE_DISPLAY: &str = "controls.more_display";
    pub const CTL_BT_NOT_FOUND: &str = "controls.bt_not_found";
    pub const CTL_LOOKING_WIFI: &str = "controls.looking_wifi";
    pub const CTL_LOOKING: &str = "controls.looking";
    pub const CTL_WIFI_OFF: &str = "controls.wifi_off";
    pub const CTL_NO_NETWORKS: &str = "controls.no_networks";
    pub const CTL_BLUETOOTH_OFF: &str = "controls.bluetooth_off";
    pub const CTL_NO_PAIRED: &str = "controls.no_paired";
    pub const CTL_NO_CAST: &str = "controls.no_cast";
    pub const CTL_NOT_AVAILABLE: &str = "controls.not_available";
    pub const CTL_TROUBLESHOOT: &str = "controls.troubleshoot";
    pub const CTL_AIRPLANE: &str = "controls.airplane";
    pub const CTL_ENERGY_SAVER: &str = "controls.energy_saver";
    pub const CTL_NIGHT_LIGHT: &str = "controls.night_light";
    pub const CTL_HOTSPOT: &str = "controls.hotspot";
    pub const CTL_NEARBY: &str = "controls.nearby";
    pub const CTL_MICROPHONE: &str = "controls.microphone";
    pub const CTL_PROJECT_PC_ONLY: &str = "controls.project_pc_only";
    pub const CTL_PROJECT_DUPLICATE: &str = "controls.project_duplicate";
    pub const CTL_PROJECT_EXTEND: &str = "controls.project_extend";
    pub const CTL_PROJECT_SECOND: &str = "controls.project_second";
    pub const CTL_ERR_COLOR_FILTER: &str = "controls.err_color_filter";
    pub const CTL_ERR_STICKY: &str = "controls.err_sticky";
    pub const CTL_ERR_BT_SETTINGS: &str = "controls.err_bt_settings";
    pub const CTL_ERR_HOTSPOT_UNAVAILABLE: &str = "controls.err_hotspot_unavailable";
    pub const CTL_ERR_HOTSPOT_UNCHANGED: &str = "controls.err_hotspot_unchanged";
    pub const CTL_ERR_NIGHT_LIGHT: &str = "controls.err_night_light";
    pub const CTL_ERR_PROJECT: &str = "controls.err_project";
    pub const CTL_ERR_NO_SOUND: &str = "controls.err_no_sound";
    pub const CTL_ERR_BRIGHTNESS: &str = "controls.err_brightness";
    pub const CTL_ERR_NO_WIFI: &str = "controls.err_no_wifi";
    pub const CTL_ERR_WIFI_LIST: &str = "controls.err_wifi_list";
    pub const CTL_ERR_WIFI_JOIN: &str = "controls.err_wifi_join";
    pub const CTL_ERR_TURN_ON: &str = "controls.err_turn_on";
    pub const CTL_ERR_KEPT_ON: &str = "controls.err_kept_on";
    pub const CTL_ERR_REFUSED: &str = "controls.err_refused";
    pub const CTL_WIFI_NEEDS_PASSWORD: &str = "controls.wifi_needs_password";
    pub const CTL_WIFI_LOCATION_OFF: &str = "controls.wifi_location_off";
    pub const TOOL_CONVERT_FILES: &str = "tools.convert_files";
    pub const TOOL_DROP: &str = "tools.drop";
    pub const TOOL_CHOOSE_FILES: &str = "tools.choose_files";
    pub const TOOL_CHOOSE_TITLE: &str = "tools.choose_title";
    pub const TOOL_CHOOSE_FILTER: &str = "tools.choose_filter";
    pub const TOOL_COUNT_PICTURES: &str = "tools.count_pictures";
    pub const TOOL_COUNT_SOUNDS: &str = "tools.count_sounds";
    pub const TOOL_COUNT_VIDEOS: &str = "tools.count_videos";
    pub const TOOL_COUNT_DOCUMENTS: &str = "tools.count_documents";
    pub const TOOL_COUNT_PDFS: &str = "tools.count_pdfs";
    pub const TOOL_COUNT_SHEETS: &str = "tools.count_sheets";
    pub const TOOL_COUNT_SLIDES: &str = "tools.count_slides";
    pub const TOOL_SAVED_AS: &str = "tools.saved_as";
    pub const TOOL_SAVED_COUNT: &str = "tools.saved_count";
    pub const TOOL_REST_STOPPED: &str = "tools.rest_stopped";
    pub const TOOL_REST_NEXT: &str = "tools.rest_next";
    pub const TOOL_NOT_CONVERTED_ONE: &str = "tools.not_converted_one";
    pub const TOOL_NOT_CONVERTED_MORE: &str = "tools.not_converted_more";
    pub const TOOL_WAIT: &str = "tools.wait";
    pub const TOOL_KIND_UNSUPPORTED: &str = "tools.kind_unsupported";
    pub const TOOL_CONVERTED: &str = "tools.converted";
    pub const TOOL_NOT_ALL: &str = "tools.not_all";
    pub const TOOL_NOT_CONVERTED: &str = "tools.not_converted";
    pub const TOOL_HINT_PDF_OFFICE: &str = "tools.hint_pdf_office";
    pub const TOOL_HINT_OFFICE: &str = "tools.hint_office";
    pub const TOOL_HINT_PICTURES_PDF: &str = "tools.hint_pictures_pdf";
    pub const TOOL_HINT_MAKE: &str = "tools.hint_make";
    pub const TOOL_GET_LIBRE: &str = "tools.get_libre";
    pub const TOOL_TO_PROGRESS: &str = "tools.to_progress";
    pub const TOOL_SHOW_IT: &str = "tools.show_it";
    pub const TOOL_MORE_FILES: &str = "tools.more_files";
    pub const TOOL_TEXT_FORMAT: &str = "tools.text_format";
    pub const TOOL_ERR_PICTURE_UNREADABLE: &str = "tools.err_picture_unreadable";
    pub const TOOL_ERR_PICTURE_SUPPORT: &str = "tools.err_picture_support";
    pub const TOOL_ERR_PICTURE_WRITE: &str = "tools.err_picture_write";
    pub const TOOL_ERR_FOLDER_WRITE: &str = "tools.err_folder_write";
    pub const TOOL_ERR_NO_NAME: &str = "tools.err_no_name";
    pub const TOOL_ERR_NO_ROOM: &str = "tools.err_no_room";
    pub const TOOL_ERR_NOTHING: &str = "tools.err_nothing";
    pub const TOOL_ERR_OFFICE_TIMEOUT: &str = "tools.err_office_timeout";
    pub const TOOL_ERR_OFFICE_CONVERT: &str = "tools.err_office_convert";
    pub const TOOL_ERR_OFFICE_START: &str = "tools.err_office_start";
    pub const TOOL_ERR_FILE_READ: &str = "tools.err_file_read";
    pub const TOOL_ERR_NEEDS_OFFICE: &str = "tools.err_needs_office";
    pub const TOOL_ERR_LIBRE_GONE: &str = "tools.err_libre_gone";
    pub const TOOL_ERR_LIBRE_CONVERT: &str = "tools.err_libre_convert";
    pub const TOOL_ERR_LIBRE_TIMEOUT: &str = "tools.err_libre_timeout";
    pub const TOOL_ERR_MEDIA_CODEC: &str = "tools.err_media_codec";
    pub const TOOL_ERR_MEDIA_PROFILE: &str = "tools.err_media_profile";
    pub const TOOL_ERR_MEDIA_CONVERT: &str = "tools.err_media_convert";
    pub const TOOL_ERR_PDF_PASSWORD: &str = "tools.err_pdf_password";
    pub const TOOL_ERR_PDF_READ: &str = "tools.err_pdf_read";
    pub const TOOL_ERR_PDF_ROOM: &str = "tools.err_pdf_room";
    pub const CALSUB_GOOGLE_1: &str = "settings.calendars.google_1";
    pub const CALSUB_GOOGLE_2: &str = "settings.calendars.google_2";
    pub const CALSUB_GOOGLE_3: &str = "settings.calendars.google_3";
    pub const CALSUB_OUTLOOK_1: &str = "settings.calendars.outlook_1";
    pub const CALSUB_OUTLOOK_2: &str = "settings.calendars.outlook_2";
    pub const CALSUB_OUTLOOK_3: &str = "settings.calendars.outlook_3";
    pub const CALSUB_TODOIST_1: &str = "settings.calendars.todoist_1";
    pub const CALSUB_TODOIST_2: &str = "settings.calendars.todoist_2";
    pub const CALSUB_TODOIST_3: &str = "settings.calendars.todoist_3";
    pub const CALSUB_OPEN: &str = "settings.calendars.open";
    pub const CALSUB_PASTE: &str = "settings.calendars.paste";
    pub const CALSUB_IDLE: &str = "settings.calendars.idle";
    pub const CALSUB_CHECKING: &str = "settings.calendars.checking";
    pub const CALSUB_FOUND: &str = "settings.calendars.found";
    pub const CALSUB_EVENT_ONE: &str = "settings.calendars.event_one";
    pub const CALSUB_EVENT_MANY: &str = "settings.calendars.event_many";
    pub const CALSUB_NOT_A_LINK: &str = "settings.calendars.not_a_link";
    pub const CALSUB_NOT_CALENDAR: &str = "settings.calendars.not_calendar";
    pub const CALSUB_NO_ANSWER: &str = "settings.calendars.no_answer";
    pub const CALSUB_ALREADY: &str = "settings.calendars.already";
    pub const CALSUB_TOO_MANY: &str = "settings.calendars.too_many";
    pub const CALSUB_EVENTS: &str = "settings.calendars.events";
    pub const CALSUB_NOT_READ: &str = "settings.calendars.not_read";
    pub const CLIP_EMPTY_TITLE: &str = "clipboard.empty_title";
    pub const CLIP_EMPTY_SUB: &str = "clipboard.empty_sub";
    pub const CLIP_NO_MATCH_TITLE: &str = "clipboard.no_match_title";
    pub const CLIP_NO_MATCH_SUB: &str = "clipboard.no_match_sub";
    pub const CLIP_TAB_ALL: &str = "clipboard.tab_all";
    pub const CLIP_TAB_TEXT: &str = "clipboard.tab_text";
    pub const CLIP_TAB_LINKS: &str = "clipboard.tab_links";
    pub const CLIP_TAB_IMAGES: &str = "clipboard.tab_images";
    pub const CLIP_TAB_FILES: &str = "clipboard.tab_files";
    pub const CLIP_NOW: &str = "clipboard.now";
    pub const CLIP_PAGE: &str = "clipboard.page";
    pub const CLIP_PAGE_PREV: &str = "clipboard.page_prev";
    pub const CLIP_PAGE_NEXT: &str = "clipboard.page_next";
    pub const CLIP_MODE_COPY_TIP: &str = "clipboard.mode_copy_tip";
    pub const CLIP_MODE_PASTE_TIP: &str = "clipboard.mode_paste_tip";
    pub const CLIP_COPIED: &str = "clipboard.copied";
    pub const CLIP_PAUSE_TIP: &str = "clipboard.pause_tip";
    pub const CLIP_RESUME_TIP: &str = "clipboard.resume_tip";
    pub const CLIP_CLEAR_TIP: &str = "clipboard.clear_tip";
    pub const CLIP_DELETE_TIP: &str = "clipboard.delete_tip";

    pub const TIP_BACK: &str = "tip.back";
    pub const TIP_REFRESH: &str = "tip.refresh";
    pub const TIP_MUTE: &str = "tip.mute";
    pub const TIP_UNMUTE: &str = "tip.unmute";
    pub const TIP_CLEAR_SEARCH: &str = "tip.clear_search";
    pub const TIP_MORE: &str = "tip.more";
    pub const TIP_END_TASK: &str = "tip.end_task";
    pub const TIP_OPEN_TASKMGR: &str = "tip.open_taskmgr";
    pub const TIP_REMOVE_PLACE: &str = "tip.remove_place";
    pub const TIP_EARLIER_HOURS: &str = "tip.earlier_hours";
    pub const TIP_LATER_HOURS: &str = "tip.later_hours";
    pub const TIP_PREVIOUS_LINES: &str = "tip.previous_lines";
    pub const TIP_NEXT_LINES: &str = "tip.next_lines";
    pub const TIP_PREVIOUS_GROUP: &str = "tip.previous_group";
    pub const TIP_NEXT_GROUP: &str = "tip.next_group";
    pub const TIP_PREVIOUS_PRESETS: &str = "tip.previous_presets";
    pub const TIP_NEXT_PRESETS: &str = "tip.next_presets";
    pub const TIP_PREVIOUS_YEAR: &str = "tip.previous_year";
    pub const TIP_PREVIOUS_MONTH: &str = "tip.previous_month";
    pub const TIP_NEXT_MONTH: &str = "tip.next_month";
    pub const TIP_NEXT_YEAR: &str = "tip.next_year";
    pub const TIP_ADD_TASK: &str = "tip.add_task";
    pub const TIP_MARK_DONE: &str = "tip.mark_done";
    pub const TIP_MARK_NOT_DONE: &str = "tip.mark_not_done";
    pub const TIP_CLEAR_FILES: &str = "tip.clear_files";
    pub const TIP_SHOW_LINE: &str = "tip.show_line";
    pub const TIP_HIDE_LINE: &str = "tip.hide_line";
    pub const TIP_MOVE_UP: &str = "tip.move_up";
    pub const TIP_MOVE_DOWN: &str = "tip.move_down";
    pub const TIP_REMOVE_REMINDER: &str = "tip.remove_reminder";
    pub const TIP_REMOVE_CALENDAR: &str = "tip.remove_calendar";
    pub const TIP_SEARCH: &str = "tip.search";
    pub const TIP_STRIKE: &str = "tip.strike";
    pub const TIP_NUMBERING: &str = "tip.numbering";
    pub const TIP_ALIGN_LEFT: &str = "tip.align_left";
    pub const TIP_ALIGN_CENTER: &str = "tip.align_center";
    pub const TIP_ALIGN_RIGHT: &str = "tip.align_right";
    pub const TIP_INSERT_DATE: &str = "tip.insert_date";
    pub const TIP_INSERT_TIME: &str = "tip.insert_time";
    pub const TIP_STICKY_MENU: &str = "tip.sticky_menu";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_codes_are_parsed() {
        assert_eq!(Language::from_code("ja"), Language::Ja);
        assert_eq!(Language::from_code("en"), Language::En);
        assert_eq!(Language::from_code("ko"), Language::Ko);
        assert_eq!(Language::En.code(), "en");
    }

    #[test]
    fn unknown_language_codes_fall_back_to_japanese() {
        for code in ["", "EN", "fr", "ja-JP"] {
            assert_eq!(Language::from_code(code), Language::Ja, "{code}");
        }
    }

    #[test]
    fn icon_button_tooltips_are_translated() {
        for key in [
            key::TIP_BACK,
            key::TIP_REFRESH,
            key::TIP_MUTE,
            key::TIP_UNMUTE,
            key::TIP_CLEAR_SEARCH,
            key::TIP_MORE,
            key::TIP_END_TASK,
            key::TIP_OPEN_TASKMGR,
            key::TIP_REMOVE_PLACE,
            key::TIP_EARLIER_HOURS,
            key::TIP_LATER_HOURS,
            key::TIP_PREVIOUS_LINES,
            key::TIP_NEXT_LINES,
            key::TIP_PREVIOUS_GROUP,
            key::TIP_NEXT_GROUP,
            key::TIP_PREVIOUS_PRESETS,
            key::TIP_NEXT_PRESETS,
            key::TIP_PREVIOUS_YEAR,
            key::TIP_PREVIOUS_MONTH,
            key::TIP_NEXT_MONTH,
            key::TIP_NEXT_YEAR,
            key::TIP_ADD_TASK,
            key::TIP_MARK_DONE,
            key::TIP_MARK_NOT_DONE,
            key::TIP_CLEAR_FILES,
            key::TIP_SHOW_LINE,
            key::TIP_HIDE_LINE,
            key::TIP_MOVE_UP,
            key::TIP_MOVE_DOWN,
            key::TIP_REMOVE_REMINDER,
            key::TIP_REMOVE_CALENDAR,
            key::TIP_SEARCH,
            key::TIP_STRIKE,
            key::TIP_NUMBERING,
            key::TIP_ALIGN_LEFT,
            key::TIP_ALIGN_CENTER,
            key::TIP_ALIGN_RIGHT,
            key::TIP_INSERT_DATE,
            key::TIP_INSERT_TIME,
            key::TIP_STICKY_MENU,
        ] {
            for language in [Language::Ja, Language::En, Language::Ko] {
                let text = text_in(language, key);
                assert_ne!(text, key, "{language:?} {key}");
                assert!(!text.is_empty(), "{language:?} {key}");
            }
        }
    }

    #[test]
    fn strings_are_looked_up_per_language() {
        assert_eq!(text_in(Language::Ja, key::TRAY_SETTINGS), "設定");
        assert_eq!(text_in(Language::En, key::TRAY_SETTINGS), "Settings");
        assert_eq!(text_in(Language::Ko, key::TRAY_SETTINGS), "설정");
        assert_eq!(text_in(Language::En, "missing.key"), "missing.key");
    }

    #[test]
    fn opening_settings_from_the_pocket_is_translated() {
        assert_eq!(text_in(Language::Ja, key::SETTINGS_OPEN), "設定を開く");
        assert_eq!(text_in(Language::En, key::SETTINGS_OPEN), "Open settings");
        assert_eq!(text_in(Language::Ko, key::SETTINGS_OPEN), "설정 열기");
    }

    #[test]
    fn tab_strip_scroll_labels_are_translated() {
        for language in [Language::Ja, Language::En, Language::Ko] {
            for key in [key::TABS_SCROLL_LEFT, key::TABS_SCROLL_RIGHT] {
                let text = text_in(language, key);
                assert_ne!(text, key, "{language:?} {key}");
                assert!(!text.is_empty(), "{language:?} {key}");
            }
        }
    }

    #[test]
    fn audio_detail_strings_are_translated() {
        assert_eq!(text_in(Language::Ja, key::AUDIO_TITLE), "サウンドの詳細");
        assert_eq!(text_in(Language::En, key::AUDIO_TITLE), "Audio details");
        assert_eq!(text_in(Language::Ko, key::AUDIO_TITLE), "오디오 상세");
        for language in [Language::Ja, Language::En, Language::Ko] {
            for key in [
                key::AUDIO_TITLE,
                key::AUDIO_PLAYBACK_DEVICES,
                key::AUDIO_RECORDING_DEVICES,
                key::AUDIO_ROLE_CONSOLE,
                key::AUDIO_ROLE_MULTIMEDIA,
                key::AUDIO_ROLE_COMMUNICATIONS,
                key::AUDIO_APP_AUDIO,
                key::AUDIO_NO_SESSIONS,
                key::AUDIO_ASSIGN,
                key::AUDIO_RESET,
                key::AUDIO_CHOOSE_DEVICE,
                key::AUDIO_USE_DEFAULT,
                key::AUDIO_MIC_PRIVACY,
                key::AUDIO_MIC_ALLOWED,
                key::AUDIO_MIC_BLOCKED,
                key::AUDIO_MIC_LEVEL,
                key::AUDIO_MIC_TEST,
                key::AUDIO_SPEAKER_TEST,
                key::AUDIO_TEST_OK,
                key::AUDIO_TEST_NO_SIGNAL,
                key::AUDIO_TEST_FAILED,
                key::AUDIO_TEST_TONE_PLAYED,
                key::AUDIO_DIAGNOSTICS,
                key::AUDIO_DEFAULTS,
                key::AUDIO_NO_WARNINGS,
                key::AUDIO_WARN_NO_DEFAULT,
                key::AUDIO_WARN_COMM_DEFAULT,
                key::AUDIO_WARN_MUTED,
                key::AUDIO_WARN_DISABLED,
                key::AUDIO_MORE_SETTINGS,
                key::AUDIO_NOT_AVAILABLE,
                key::AUDIO_FLOW_RENDER,
                key::AUDIO_FLOW_CAPTURE,
                key::AUDIO_SPEAKER,
                key::AUDIO_UNKNOWN_DEVICE,
                key::AUDIO_NOT_SUPPORTED,
                key::AUDIO_ERR_NO_MIC,
                key::AUDIO_ERR_NO_SPEAKERS,
                key::AUDIO_ERR_MUTED,
                key::AUDIO_ERR_FORMAT,
            ] {
                let text = text_in(language, key);
                assert_ne!(text, key, "{language:?} {key}");
                assert!(!text.is_empty(), "{language:?} {key}");
            }
        }
    }

    #[test]
    fn favorites_strings_are_translated() {
        assert_eq!(text_in(Language::Ja, key::TAB_FAVORITES), "お気に入り");
        assert_eq!(text_in(Language::En, key::TAB_FAVORITES), "Favorites");
        assert_eq!(text_in(Language::Ko, key::TAB_FAVORITES), "즐겨찾기");
        assert_eq!(text_in(Language::Ja, key::FAV_ADD), "追加");
        assert_eq!(text_in(Language::En, key::FAV_ADD), "Add");
        assert_eq!(text_in(Language::Ko, key::FAV_ADD), "추가");
        for language in [Language::Ja, Language::En, Language::Ko] {
            for key in [
                key::FAV_ADD,
                key::FAVORITES_SEARCH,
                key::FAVORITES_EMPTY,
                key::FAVORITES_NO_ITEMS,
                key::FAVORITES_NO_MATCH,
                key::FAVORITES_UNTITLED,
                key::FAV_TEAM_LAUNCH_TITLE,
                key::FAV_TEAM_LAUNCH_BODY,
                key::FAV_TEAM_LAUNCH_TARGET,
                key::FAV_TEAM_LAUNCH_ARGS,
                key::FAV_TEAM_LAUNCH_NO_ARGS,
                key::FAV_TEAM_LAUNCH_RUN,
                key::FAV_EDIT_MODE,
                key::FAV_EDIT_LOCKED_STATUS,
                key::FAV_EDITING_STATUS,
                key::FAV_UNSAVED_STATUS,
                key::FAV_EDIT_REQUIRED,
                key::FAV_TAB_SETTINGS_NOTE,
                key::FAV_DROP_EDIT_CONFIRM,
                key::FAV_PASSWORD_NOTE,
            ] {
                let text = text_in(language, key);
                assert_ne!(text, key, "{language:?} {key}");
                assert!(!text.is_empty(), "{language:?} {key}");
            }
        }
    }

    #[test]
    fn todo_strings_are_translated_and_japanese_by_default() {
        assert_eq!(text_in(Language::Ja, key::TAB_TODO), "Todo");
        for language in [Language::Ja, Language::En, Language::Ko] {
            for key in [
                key::TAB_TODO,
                key::TODO_DONE_SHORT,
                key::TODO_ADD_HINT,
                key::TODO_RENAME_HINT,
                key::TODO_ADD_GROUP_HINT,
                key::TODO_RENAME_GROUP_HINT,
                key::TODO_EMPTY,
                key::TODO_PRIORITY_HIGH,
                key::TODO_PRIORITY_LOW,
                key::TODO_DUE,
                key::TODO_OVERDUE,
            ] {
                let text = text_in(language, key);
                assert_ne!(text, key, "{language:?} {key}");
                assert!(!text.is_empty(), "{language:?} {key}");
            }
        }
    }

    #[test]
    fn timer_strings_are_translated_and_japanese_by_default() {
        assert_eq!(text_in(Language::Ja, key::TAB_TIMER), "タイマー");
        assert_eq!(text_in(Language::Ja, key::TIMER_START), "開始");
        for language in [Language::Ja, Language::En, Language::Ko] {
            for key in [
                key::TAB_TIMER,
                key::TIMER_COUNTDOWN,
                key::TIMER_START,
                key::TIMER_PAUSE,
                key::TIMER_RESUME,
                key::TIMER_RESET,
                key::TIMER_POMODORO,
                key::TIMER_WORK,
                key::TIMER_SHORT_BREAK,
                key::TIMER_LONG_BREAK,
                key::TIMER_ROUND,
                key::TIMER_HOUR_UNIT,
                key::TIMER_MINUTE_UNIT,
                key::TIMER_ALARM,
                key::TIMER_ALARM_TIME_HINT,
                key::TIMER_ALARM_LABEL_HINT,
                key::TIMER_ALARM_NEXT,
                key::TIMER_ALARM_ON,
                key::TIMER_ALARM_OFF,
                key::TIMER_ALARM_ENABLE,
                key::TIMER_ALARM_DISABLE,
                key::TIMER_ALARM_INVALID,
                key::TIMER_SAVE,
                key::TIMER_ALARM_NOTIFY,
                key::CLIP_SAVED_AT,
            ] {
                let text = text_in(language, key);
                assert_ne!(text, key, "{language:?} {key}");
                assert!(!text.is_empty(), "{language:?} {key}");
            }
        }
    }

    #[test]
    fn weather_strings_are_translated() {
        assert_eq!(text_in(Language::Ja, key::TAB_WEATHER), "天気");
        assert_eq!(text_in(Language::En, key::WEATHER_TODAY), "Today");
        assert_eq!(text_in(Language::Ko, key::WEATHER_RAIN), "비");
        for language in [Language::Ja, Language::En, Language::Ko] {
            for key in [
                key::TAB_WEATHER,
                key::WEATHER_TITLE,
                key::WEATHER_ADD_PLACE,
                key::WEATHER_EDIT_PLACE,
                key::WEATHER_PLACE_HINT,
                key::WEATHER_TYPE_PLACE,
                key::WEATHER_LOOKING,
                key::WEATHER_NO_PLACE,
                key::WEATHER_OFFLINE,
                key::WEATHER_FEELS,
                key::WEATHER_TODAY,
                key::WEATHER_NOW,
                key::WEATHER_RAIN_SHORT,
                key::WEATHER_HUMIDITY,
                key::WEATHER_WIND,
                key::WEATHER_HOURLY,
                key::WEATHER_UPDATED,
                key::WEATHER_INTERVAL,
                key::DESC_WEATHER_INTERVAL,
                key::WEATHER_INTERVAL_1H,
                key::WEATHER_INTERVAL_3H,
                key::WEATHER_CLEAR,
                key::WEATHER_MOSTLY_CLEAR,
                key::WEATHER_PARTLY_CLOUDY,
                key::WEATHER_CLOUDY,
                key::WEATHER_FOG,
                key::WEATHER_DRIZZLE,
                key::WEATHER_RAIN,
                key::WEATHER_HEAVY_RAIN,
                key::WEATHER_SHOWERS,
                key::WEATHER_SNOW,
                key::WEATHER_THUNDERSTORM,
                key::WEATHER_SOURCE,
                key::DESC_WEATHER_SOURCE,
                key::DESC_WEATHER_PLACES,
                key::WEATHER_SOURCE_YAHOO,
                key::WEATHER_SOURCE_OPENMETEO,
                key::WEATHER_SOURCE_JMA,
                key::WEATHER_CACHED,
                key::WEATHER_SEARCHING,
                key::WEATHER_USE_TYPED,
                key::AUTH_REQUIRED,
                key::AUTH_OPEN_SITE,
                key::AUTH_RETRYING,
            ] {
                let text = text_in(language, key);
                assert_ne!(text, key, "{language:?} {key}");
                assert!(!text.is_empty(), "{language:?} {key}");
            }
        }
    }

    #[test]
    fn task_manager_strings_are_translated() {
        assert_eq!(text_in(Language::En, key::TASK_PROCESSES), "Processes");
        assert_eq!(text_in(Language::Ko, key::TASK_STARTUP), "시작 프로그램");
        for language in [Language::Ja, Language::En, Language::Ko] {
            for key in [
                key::TASK_SEARCH,
                key::TASK_APPS,
                key::TASK_PROCESSES,
                key::TASK_STARTUP,
                key::TASK_NAME,
                key::TASK_ADMIN,
                key::TASK_ON,
                key::TASK_OFF,
                key::TASK_SOURCE_USER,
                key::TASK_SOURCE_ALL_USERS,
                key::TASK_SOURCE_FOLDER,
                key::TASK_NO_STARTUP,
                key::TASK_NO_MATCH,
            ] {
                let text = text_in(language, key);
                assert_ne!(text, key, "{language:?} {key}");
                assert!(!text.is_empty(), "{language:?} {key}");
            }
        }
    }

    #[test]
    fn memo_strings_are_translated() {
        assert_eq!(text_in(Language::Ja, key::TAB_NOTES), "メモ");
        assert_eq!(text_in(Language::En, key::TAB_NOTES), "Memo");
        assert_eq!(text_in(Language::Ko, key::TAB_NOTES), "메모");
        for language in [Language::Ja, Language::En, Language::Ko] {
            for key in [
                key::MEMO_SEARCH,
                key::MEMO_SEARCHING,
                key::MEMO_SEARCH_RESULTS,
                key::MEMO_NEW_MEMO,
                key::MEMO_NEW_GROUP,
                key::MEMO_NEW_SUBGROUP,
                key::MEMO_RENAME,
                key::MEMO_DELETE,
                key::MEMO_DELETE_GROUP,
                key::MEMO_DELETE_TO_TRASH,
                key::MEMO_OPEN,
                key::MEMO_DUPLICATE,
                key::MEMO_MOVE_TO_GROUP,
                key::MEMO_ROOT_GROUP,
                key::MEMO_EMPTY,
                key::MEMO_NO_MATCH,
                key::MEMO_SELECT_PROMPT,
                key::MEMO_PREVIEW,
                key::MEMO_EDIT,
                key::MEMO_SAVED,
                key::MEMO_UNSAVED,
                key::MEMO_SAVE_FAILED,
                key::MEMO_NAME,
                key::MEMO_GROUP_NAME,
                key::MEMO_NEW_MEMO_TITLE,
                key::MEMO_NEW_GROUP_TITLE,
                key::MEMO_RENAME_MEMO,
                key::MEMO_RENAME_GROUP,
                key::MEMO_OK,
                key::MEMO_CANCEL,
                key::MEMO_FONT_SMALLER,
                key::MEMO_FONT_LARGER,
                key::MEMO_DEFAULT_NAME,
                key::MEMO_DEFAULT_GROUP,
                key::MEMO_UNTITLED,
                key::MEMO_SHOW_IN_EXPLORER,
                key::MEMO_SEND_TODO,
                key::MEMO_SEND_CALENDAR,
                key::MEMO_SENT_TODO,
                key::MEMO_SENT_CALENDAR,
                key::MEMO_SEND_FAILED,
                key::MEMO_TRANSFER_FROM,
                key::MEMO_READ_ONLY,
                key::MEMO_DISCONNECTED,
                key::MEMO_LOCKED,
                key::MEMO_CONFLICT_SAVED,
                key::MEMO_TARGET_MISSING,
                key::MEMO_MOVE_LEFT,
                key::MEMO_MOVE_RIGHT,
                key::MEMO_SHARED,
                key::MEMO_WORK_FOLDER_OPEN,
                key::MEMO_WORK_FOLDER_ADD,
                key::MEMO_WORK_FOLDER_ADD_LOCAL,
                key::MEMO_WORK_FOLDER_ADD_SHARED,
                key::MEMO_WORK_FOLDER_REMOVE,
                key::MEMO_WORK_FOLDER_REMOVE_CONFIRM,
                key::MEMO_WORK_FOLDER_PRIMARY_KEEP,
                key::MEMO_WORK_FOLDER_TEAM_KEEP,
                key::MEMO_WORK_FOLDER_DUPLICATE,
                key::MEMO_WORK_FOLDER_MISSING,
                key::MEMO_WORK_FOLDER_UNREADABLE,
                key::MEMO_WORK_FOLDER_NETWORK_AS_LOCAL,
                key::MEMO_WORK_FOLDER_LOCAL_AS_SHARED,
                key::MEMO_WORK_FOLDER_ADDED,
                key::MEMO_WORK_FOLDER_REMOVED,
            ] {
                let text = text_in(language, key);
                assert_ne!(text, key, "{language:?} {key}");
                assert!(!text.is_empty(), "{language:?} {key}");
            }
        }
    }

    #[test]
    fn clipboard_edit_and_plain_text_strings_are_translated() {
        assert_eq!(
            text_in(Language::Ja, key::CLIP_PASTE_PLAIN),
            "プレーンテキストとして貼り付け"
        );
        assert_eq!(
            text_in(Language::En, key::CLIP_PASTE_PLAIN),
            "Paste as plain text"
        );
        assert_eq!(
            text_in(Language::Ko, key::CLIP_PASTE_PLAIN),
            "일반 텍스트로 붙여넣기"
        );
        for language in [Language::Ja, Language::En, Language::Ko] {
            for key in [
                key::CLIP_EDIT,
                key::CLIP_PASTE,
                key::CLIP_PASTE_PLAIN,
                key::CLIP_EDIT_TITLE,
                key::CLIP_EDIT_HINT,
                key::CLIP_NO_TEXT,
            ] {
                let text = text_in(language, key);
                assert_ne!(text, key, "{language:?} {key}");
                assert!(!text.is_empty(), "{language:?} {key}");
            }
        }
    }

    #[test]
    fn the_first_gen_prompt_and_zip_button_are_translated() {
        for language in [Language::Ja, Language::En, Language::Ko] {
            for key in [
                key::IMPORT_BACKUP_ZIP_BUTTON,
                key::FIRST_GEN_IMPORT_TITLE,
                key::FIRST_GEN_IMPORT_MESSAGE,
            ] {
                let text = text_in(language, key);
                assert_ne!(text, key, "{language:?} {key}");
                assert!(!text.is_empty(), "{language:?} {key}");
            }
            for key in [key::FIRST_GEN_IMPORT_TITLE, key::FIRST_GEN_IMPORT_MESSAGE] {
                assert!(
                    text_in(language, key).contains("ScrollPocket"),
                    "{language:?} {key}"
                );
            }
        }
    }
    #[test]
    fn position_settings_are_translated() {
        for language in [Language::Ja, Language::En, Language::Ko] {
            for key in [
                key::POSITION,
                key::DESC_POSITION,
                key::RESET_POSITION,
                key::DESC_RESET_POSITION,
                key::RESET_POSITION_BUTTON,
            ] {
                let text = text_in(language, key);
                assert_ne!(text, key, "{language:?} {key}");
                assert!(!text.is_empty(), "{language:?} {key}");
            }
        }
    }

    #[test]
    fn clipboard_preview_strings_are_translated() {
        for language in [Language::Ja, Language::En, Language::Ko] {
            for key in [
                key::CLIP_SEARCH,
                key::CLIP_PAUSED,
                key::CLIP_IMAGE,
            ] {
                let text = text_in(language, key);
                assert_ne!(text, key, "{language:?} {key}");
                assert!(!text.is_empty(), "{language:?} {key}");
            }
        }
    }

    #[test]
    fn clipboard_paging_and_click_mode_strings_are_translated() {
        assert_eq!(text_in(Language::Ja, key::CLIP_PAGE), "履歴");
        assert_eq!(text_in(Language::En, key::CLIP_PAGE), "History");
        assert_eq!(text_in(Language::Ko, key::CLIP_PAGE), "기록");
        assert_eq!(text_in(Language::Ja, key::CLIP_COPIED), "コピーしました");
        assert_eq!(text_in(Language::En, key::CLIP_COPIED), "Copied");
        assert_eq!(text_in(Language::Ko, key::CLIP_COPIED), "복사했습니다");
        for language in [Language::Ja, Language::En, Language::Ko] {
            for key in [
                key::CLIP_PAGE,
                key::CLIP_PAGE_PREV,
                key::CLIP_PAGE_NEXT,
                key::CLIP_MODE_COPY_TIP,
                key::CLIP_MODE_PASTE_TIP,
                key::CLIP_COPIED,
                key::CLIP_PAUSE_TIP,
                key::CLIP_RESUME_TIP,
                key::CLIP_CLEAR_TIP,
                key::CLIP_DELETE_TIP,
                key::CLIP_PIN,
                key::CLIP_UNPIN,
            ] {
                let text = text_in(language, key);
                assert_ne!(text, key, "{language:?} {key}");
                assert!(!text.is_empty(), "{language:?} {key}");
            }
        }
    }

    #[test]
    fn calendar_strings_are_translated() {
        let keys = [
            key::CALENDAR_ADD_EVENT,
            key::CALENDAR_EDIT_EVENT,
            key::CALENDAR_TITLE,
            key::CALENDAR_DATE,
            key::CALENDAR_ALL_DAY,
            key::CALENDAR_START,
            key::CALENDAR_END,
            key::CALENDAR_CATEGORY,
            key::CALENDAR_REMINDER,
            key::CALENDAR_MEMO,
            key::CALENDAR_SAVE,
            key::CALENDAR_CANCEL,
            key::CALENDAR_DELETE,
            key::CALENDAR_TODAY,
            key::CALENDAR_TOMORROW,
            key::CALENDAR_NO_EVENTS,
            key::CALENDAR_HOLIDAY,
            key::HOLIDAYS_JAPAN,
            key::DESC_HOLIDAYS_JAPAN,
            key::HOLIDAYS_KOREA,
            key::DESC_HOLIDAYS_KOREA,
            key::HOLIDAYS_USA,
            key::DESC_HOLIDAYS_USA,
            key::CALENDAR_WEEK_START,
            key::CALENDAR_WEEK_STARTS_SUNDAY,
            key::CALENDAR_WEEK_STARTS_MONDAY,
            key::CALENDAR_UNTITLED,
            key::CALENDAR_REMINDER_NONE,
            key::CALENDAR_REMINDER_AT_START,
            key::CALENDAR_REMINDER_BEFORE_5,
            key::CALENDAR_REMINDER_BEFORE_15,
            key::CALENDAR_REMINDER_BEFORE_30,
            key::CALENDAR_REMINDER_ALL_DAY_MORNING,
            key::CALENDAR_REMINDER_ALL_DAY_NOON,
            key::CALENDAR_REMINDER_DAY_BEFORE,
            key::CALENDAR_REMINDER_CUSTOM,
            key::CALENDAR_REMINDER_TIME,
            key::CALENDAR_CATEGORY_PERSONAL,
            key::CALENDAR_CATEGORY_WORK,
            key::CALENDAR_CATEGORY_IMPORTANT,
            key::CALENDAR_TITLE_REQUIRED,
            key::CALENDAR_BAD_DATE,
            key::CALENDAR_TIME_INVALID,
            key::CALENDAR_END_BEFORE_START,
            key::CALENDAR_DELETE_SURE,
            key::CALENDAR_MORE,
            key::CALENDAR_NOTHING_ON_DAY,
            key::CALENDAR_NEXT,
            key::CALENDAR_EVENTS,
            key::CALENDAR_SOURCE_THIS_PC,
            key::CALENDAR_SOURCE_TEAM,
            key::CALENDAR_SAVE_TO,
            key::CALENDAR_FEED_READONLY_GOOGLE,
            key::CALENDAR_FEED_READONLY,
        ];
        for language in [Language::Ja, Language::En, Language::Ko] {
            for key in keys {
                let text = text_in(language, key);
                assert_ne!(text, key, "{language:?} {key}");
                assert!(!text.is_empty(), "{language:?} {key}");
            }
        }
        for key in [
            key::CALENDAR_ADD_EVENT,
            key::CALENDAR_TODAY,
            key::CALENDAR_REMINDER_BEFORE_5,
            key::CALENDAR_CATEGORY_PERSONAL,
        ] {
            let ja = text_in(Language::Ja, key);
            let en = text_in(Language::En, key);
            let ko = text_in(Language::Ko, key);
            assert_ne!(ja, en, "{key}");
            assert_ne!(ja, ko, "{key}");
            assert_ne!(en, ko, "{key}");
        }
    }
    #[test]
    fn team_mode_strings_are_translated() {
        for language in [Language::Ja, Language::En, Language::Ko] {
            for key in [
                key::PAGE_TEAM,
                key::TEAM_MODE,
                key::DESC_TEAM_MODE,
                key::TEAM_ROOT,
                key::DESC_TEAM_ROOT,
                key::TEAM_BROWSE,
                key::TEAM_APPLY,
                key::TEAM_STATUS,
                key::TEAM_STATUS_DISABLED,
                key::TEAM_STATUS_NOT_SET,
                key::TEAM_STATUS_CHECKING,
                key::TEAM_STATUS_REACHABLE,
                key::TEAM_STATUS_UNREACHABLE,
                key::PERSONAL,
                key::TEAM_SCOPE,
                key::TEAM_WORK_FOLDER,
                key::TEAM_EXTERNAL_UPDATE,
                key::TEAM_EXTERNAL_UPDATE_EDITING,
                key::TEAM_CONFLICT,
                key::TEAM_LOCKED_BY,
                key::TEAM_LOCKED,
                key::TEAM_SAVE_FAILED,
                key::TEAM_DRAFT_SAVED,
                key::TEAM_READ_ONLY,
                key::TEAM_RELOAD,
                key::TEAM_RELOAD_DISCARD,
            ] {
                let text = text_in(language, key);
                assert_ne!(text, key, "{language:?} {key}");
                assert!(!text.is_empty(), "{language:?} {key}");
            }
        }
    }
    #[test]
    fn sticky_strings_are_translated() {
        assert_eq!(text_in(Language::Ja, key::TAB_STICKY), "付箋");
        assert_eq!(text_in(Language::En, key::TAB_STICKY), "Sticky notes");
        assert_eq!(text_in(Language::Ko, key::TAB_STICKY), "메모지");
        for language in [Language::Ja, Language::En, Language::Ko] {
            for key in [
                key::TAB_STICKY,
                key::STICKY_NEW,
                key::STICKY_PIN,
                key::STICKY_UNPIN,
                key::STICKY_HIDE,
                key::STICKY_DELETE,
                key::STICKY_RESTORE,
                key::STICKY_PURGE,
                key::STICKY_ALL,
                key::STICKY_TRASH,
                key::STICKY_EMPTY,
                key::STICKY_TRASH_EMPTY,
                key::STICKY_SELECT_PROMPT,
                key::STICKY_TITLE_HINT,
                key::STICKY_BODY_HINT,
                key::STICKY_UNTITLED,
                key::STICKY_VISIBLE,
                key::STICKY_HIDDEN,
                key::STICKY_MENU_NEW,
                key::STICKY_MENU_RENAME,
                key::STICKY_MENU_COLLAPSE,
                key::STICKY_MENU_EXPAND,
                key::STICKY_MENU_COLOR,
                key::STICKY_MENU_TOPMOST,
                key::STICKY_MENU_KEEP_VISIBLE,
                key::STICKY_MENU_FORMAT,
                key::STICKY_MENU_BOLD,
                key::STICKY_MENU_ITALIC,
                key::STICKY_MENU_UNDERLINE,
                key::STICKY_MENU_BULLETS,
                key::STICKY_MENU_UNDO,
                key::STICKY_MENU_CUT,
                key::STICKY_MENU_COPY,
                key::STICKY_MENU_PASTE,
                key::STICKY_MENU_PASTE_PLAIN,
                key::STICKY_MENU_DELETE_SELECTION,
                key::STICKY_MENU_SELECT_ALL,
                key::STICKY_MENU_CLEAR_FORMAT,
                key::STICKY_FORMAT_SIZE,
                key::STICKY_FORMAT_STYLE,
                key::STICKY_FORMAT_PARAGRAPH,
                key::STICKY_FORMAT_INSERT,
                key::STICKY_DELETE_CONFIRM,
                key::STICKY_COLOR_YELLOW,
                key::STICKY_COLOR_BLUE,
                key::STICKY_COLOR_GREEN,
                key::STICKY_COLOR_PINK,
                key::STICKY_COLOR_PURPLE,
                key::STICKY_COLOR_WHITE,
            ] {
                let text = text_in(language, key);
                assert_ne!(text, key, "{language:?} {key}");
                assert!(!text.is_empty(), "{language:?} {key}");
            }
        }
    }

    #[test]
    fn taskmgr_strings_are_translated() {
        assert_eq!(text_in(Language::Ja, key::TAB_TASKMGR), "タスクマネージャー");
        assert_eq!(text_in(Language::En, key::TAB_TASKMGR), "Task Manager");
        assert_eq!(text_in(Language::Ko, key::TAB_TASKMGR), "작업관리자");
    }

    #[test]
    fn clock_strings_are_translated() {
        assert_eq!(text_in(Language::Ja, key::TAB_CLOCK), "アナログ時計");
        assert_eq!(text_in(Language::En, key::TAB_CLOCK), "Analog clock");
        assert_eq!(text_in(Language::Ko, key::TAB_CLOCK), "아날로그 시계");
        for language in [Language::Ja, Language::En, Language::Ko] {
            for key in [
                key::TAB_CLOCK,
                key::CLOCK_DESKTOP_OPEN,
                key::CLOCK_DESKTOP_CLOSE,
                key::CLOCK_SECOND,
                key::CLOCK_SMOOTH,
                key::CLOCK_NUMBERS,
                key::CLOCK_DATE,
                key::CLOCK_DESKTOP_THEME,
                key::CLOCK_DARK,
                key::CLOCK_LIGHT,
                key::CLOCK_OPACITY,
            ] {
                let text = text_in(language, key);
                assert_ne!(text, key, "{language:?} {key}");
                assert!(!text.is_empty(), "{language:?} {key}");
            }
        }
    }
    #[test]
    fn capture_and_text_template_strings_are_translated() {
        assert_eq!(text_in(Language::Ja, key::TAB_CAPTURE), "キャプチャ");
        assert_eq!(text_in(Language::En, key::TAB_CAPTURE), "Capture");
        assert_eq!(text_in(Language::Ko, key::TAB_CAPTURE), "캡처");
        assert_eq!(
            text_in(Language::Ja, key::TAB_TEXT_TEMPLATE),
            "テンプレート"
        );
        assert_eq!(text_in(Language::En, key::TAB_TEXT_TEMPLATE), "Templates");
        assert_eq!(text_in(Language::Ko, key::TAB_TEXT_TEMPLATE), "템플릿");
        for language in [Language::Ja, Language::En, Language::Ko] {
            for key in [
                key::TEXT_TEMPLATE_SEARCH,
                key::TEXT_TEMPLATE_NEW,
                key::TEXT_TEMPLATE_NEW_MAIL,
                key::TEXT_TEMPLATE_DEFAULT_NAME,
                key::TEXT_TEMPLATE_DEFAULT_MAIL,
                key::TEXT_TEMPLATE_NAME_HINT,
                key::TEXT_TEMPLATE_TAGS_HINT,
                key::TEXT_TEMPLATE_KIND_GENERAL,
                key::TEXT_TEMPLATE_KIND_MAIL,
                key::TEXT_TEMPLATE_BODY,
                key::TEXT_TEMPLATE_TO,
                key::TEXT_TEMPLATE_CC,
                key::TEXT_TEMPLATE_BCC,
                key::TEXT_TEMPLATE_SUBJECT,
                key::TEXT_TEMPLATE_COPY,
                key::TEXT_TEMPLATE_COPY_FULL,
                key::TEXT_TEMPLATE_INSERT,
                key::TEXT_TEMPLATE_DELETE,
                key::TEXT_TEMPLATE_DELETE_SURE,
                key::TEXT_TEMPLATE_EMPTY,
                key::TEXT_TEMPLATE_NO_MATCH,
                key::TEXT_TEMPLATE_UNTITLED,
                key::TEXT_TEMPLATE_UPDATED,
                key::TEXT_TEMPLATE_COPIED,
                key::TEXT_TEMPLATE_COPY_FAILED,
                key::TEXT_TEMPLATE_INSERTED,
                key::TEXT_TEMPLATE_UNRESOLVED,
                key::TEXT_TEMPLATE_CATEGORY_ALL,
                key::CAPTURE_REGION,
                key::CAPTURE_WINDOW,
                key::CAPTURE_FULLSCREEN,
                key::CAPTURE_IMAGE_FILE,
                key::CAPTURE_CLIPBOARD_IMAGE,
                key::CAPTURE_OPEN_PATH,
                key::CAPTURE_BRING_ALL,
                key::CAPTURE_COMPARE,
                key::CAPTURE_REFRESH,
                key::CAPTURE_FILTER_ALL,
                key::CAPTURE_FILTER_ACTIVE,
                key::CAPTURE_FILTER_ARCHIVED,
                key::CAPTURE_ONLY_CLIPBOARD,
                key::CAPTURE_PATH_QUICK_MENU,
                key::CAPTURE_EMPTY,
                key::CAPTURE_NO_MATCH,
                key::CAPTURE_PIN,
                key::CAPTURE_SHOW,
                key::CAPTURE_ORIGINAL_SIZE,
                key::CAPTURE_TOPMOST,
                key::CAPTURE_OPACITY,
                key::CAPTURE_ARCHIVE,
                key::CAPTURE_COPY,
                key::CAPTURE_DELETE,
                key::CAPTURE_DELETE_SURE,
                key::CAPTURE_COPIED,
                key::CAPTURE_COPY_FAILED,
                key::CAPTURE_SAVED,
                key::CAPTURE_ACTIVE,
                key::CAPTURE_ARCHIVED,
                key::CAPTURE_UNTITLED,
                key::CAPTURE_OPEN_FOLDER,
                key::CAPTURE_COMPARE_NEED_TWO,
                key::CAPTURE_FAILED,
                key::CAPTURE_NO_IMAGE,
                key::CAPTURE_PATH_OPENED,
                key::CAPTURE_PATH_FAILED,
                key::CAPTURE_ONLY_CLIPBOARD_HINT,
                key::CAPTURE_INK,
                key::CAPTURE_COPY_PATH,
                key::CAPTURE_REGION_HINT,
                key::CAPTURE_WINDOW_HINT,
            ] {
                let text = text_in(language, key);
                assert_ne!(text, key, "{language:?} {key}");
                assert!(!text.is_empty(), "{language:?} {key}");
            }
        }
    }
    #[test]
    fn shortcut_strings_are_translated() {
        assert_eq!(text_in(Language::Ja, key::PAGE_SHORTCUTS), "ショートカット");
        assert_eq!(text_in(Language::En, key::PAGE_SHORTCUTS), "Shortcuts");
        assert_eq!(text_in(Language::Ko, key::PAGE_SHORTCUTS), "단축키");
        assert_eq!(
            text_in(Language::Ja, key::SHORTCUT_EXPLORER_NEW_FILE_DESC),
            "前面の Explorer フォルダーに空のテキストファイルを作り、名前変更を始めます",
        );
        assert_eq!(
            text_in(Language::En, key::SHORTCUT_EXPLORER_NEW_FILE_DESC),
            "Creates an empty text file in the front Explorer folder and starts renaming it",
        );
        assert_eq!(
            text_in(Language::Ko, key::SHORTCUT_EXPLORER_NEW_FILE_DESC),
            "앞쪽 Explorer 폴더에 빈 텍스트 파일을 만들고 이름 변경을 시작합니다",
        );
        assert_eq!(text_in(Language::Ja, key::EXPLORER_NEW_FILE_NAME), "新しいファイル");
        assert_eq!(text_in(Language::En, key::EXPLORER_NEW_FILE_NAME), "New file");
        assert_eq!(text_in(Language::Ko, key::EXPLORER_NEW_FILE_NAME), "새 파일");
        for language in [Language::Ja, Language::En, Language::Ko] {
            for key in [
                key::SHORTCUT_HINT,
                key::SHORTCUT_PRESS_KEYS,
                key::SHORTCUT_OFF,
                key::SHORTCUT_RESET,
                key::SHORTCUT_CONFLICT,
                key::SHORTCUT_NEED_MODIFIER,
                key::SHORTCUT_TOGGLE_ISLAND,
                key::SHORTCUT_TOGGLE_ISLAND_DESC,
                key::SHORTCUT_STICKY_CREATE,
                key::SHORTCUT_STICKY_CREATE_DESC,
                key::SHORTCUT_STICKY_HIDE,
                key::SHORTCUT_STICKY_HIDE_DESC,
                key::SHORTCUT_STICKY_DELETE,
                key::SHORTCUT_STICKY_DELETE_DESC,
                key::SHORTCUT_STICKY_SHOW_ALL,
                key::SHORTCUT_STICKY_SHOW_ALL_DESC,
                key::SHORTCUT_STICKY_HIDE_ALL,
                key::SHORTCUT_STICKY_HIDE_ALL_DESC,
                key::SHORTCUT_CAPTURE_REGION,
                key::SHORTCUT_CAPTURE_REGION_DESC,
                key::SHORTCUT_CAPTURE_IMAGE_FILE,
                key::SHORTCUT_CAPTURE_IMAGE_FILE_DESC,
                key::SHORTCUT_CAPTURE_CLIPBOARD_IMAGE,
                key::SHORTCUT_CAPTURE_CLIPBOARD_IMAGE_DESC,
                key::SHORTCUT_CAPTURE_BRING_ALL,
                key::SHORTCUT_CAPTURE_BRING_ALL_DESC,
                key::SHORTCUT_CAPTURE_CLIPBOARD_PATH,
                key::SHORTCUT_CAPTURE_CLIPBOARD_PATH_DESC,
                key::SHORTCUT_CAPTURE_DESKTOP_ICONS,
                key::SHORTCUT_CAPTURE_DESKTOP_ICONS_DESC,
                key::SHORTCUT_CLOCK_DESKTOP,
                key::SHORTCUT_CLOCK_DESKTOP_DESC,
                key::SHORTCUT_SETTINGS_OPEN,
                key::SHORTCUT_SETTINGS_OPEN_DESC,
                key::SHORTCUT_EXPLORER_NEW_FILE,
                key::SHORTCUT_EXPLORER_NEW_FILE_DESC,
                key::EXPLORER_NEW_FILE_NAME,
            ] {
                let text = text_in(language, key);
                assert_ne!(text, key, "{language:?} {key}");
                assert!(!text.is_empty(), "{language:?} {key}");
            }
        }
    }

    #[test]
    fn controls_tools_calendars_and_clipboard_strings_are_translated() {
        assert_eq!(text_in(Language::Ja, key::CTL_AIRPLANE), "機内モード");
        assert_eq!(text_in(Language::En, key::TOOL_CONVERTED), "Converted");
        assert_eq!(text_in(Language::Ko, key::CLIP_EMPTY_TITLE), "아직 복사한 내용이 없습니다");
        for language in [Language::Ja, Language::En, Language::Ko] {
            for key in [
                key::CTL_LOADING,
                key::CTL_NO_OUTPUT,
                key::CTL_NOT_ADJUSTABLE,
                key::CTL_SOUND_OUTPUT,
                key::CTL_WORKING,
                key::CTL_CONNECTED_SECURED,
                key::CTL_CONNECTED,
                key::CTL_SECURED,
                key::CTL_OPEN_NETWORK,
                key::CTL_CONNECT,
                key::CTL_DISCONNECT,
                key::CTL_PAIRED,
                key::CTL_MAGNIFIER,
                key::CTL_COLOR_FILTERS,
                key::CTL_NARRATOR,
                key::CTL_MONO_AUDIO,
                key::CTL_LIVE_CAPTIONS,
                key::CTL_STICKY_KEYS,
                key::CTL_VOICE_ACCESS,
                key::CTL_ACCESSIBILITY,
                key::CTL_PROJECT,
                key::CTL_CAST,
                key::CTL_MORE_WIFI,
                key::CTL_MORE_BLUETOOTH,
                key::CTL_MORE_ACCESSIBILITY,
                key::CTL_MORE_DISPLAY,
                key::CTL_BT_NOT_FOUND,
                key::CTL_LOOKING_WIFI,
                key::CTL_LOOKING,
                key::CTL_WIFI_OFF,
                key::CTL_NO_NETWORKS,
                key::CTL_BLUETOOTH_OFF,
                key::CTL_NO_PAIRED,
                key::CTL_NO_CAST,
                key::CTL_NOT_AVAILABLE,
                key::CTL_TROUBLESHOOT,
                key::CTL_AIRPLANE,
                key::CTL_ENERGY_SAVER,
                key::CTL_NIGHT_LIGHT,
                key::CTL_HOTSPOT,
                key::CTL_NEARBY,
                key::CTL_MICROPHONE,
                key::CTL_PROJECT_PC_ONLY,
                key::CTL_PROJECT_DUPLICATE,
                key::CTL_PROJECT_EXTEND,
                key::CTL_PROJECT_SECOND,
                key::CTL_ERR_COLOR_FILTER,
                key::CTL_ERR_STICKY,
                key::CTL_ERR_BT_SETTINGS,
                key::CTL_ERR_HOTSPOT_UNAVAILABLE,
                key::CTL_ERR_HOTSPOT_UNCHANGED,
                key::CTL_ERR_NIGHT_LIGHT,
                key::CTL_ERR_PROJECT,
                key::CTL_ERR_NO_SOUND,
                key::CTL_ERR_BRIGHTNESS,
                key::CTL_ERR_NO_WIFI,
                key::CTL_ERR_WIFI_LIST,
                key::CTL_ERR_WIFI_JOIN,
                key::CTL_ERR_TURN_ON,
                key::CTL_ERR_KEPT_ON,
                key::CTL_ERR_REFUSED,
                key::CTL_WIFI_NEEDS_PASSWORD,
                key::CTL_WIFI_LOCATION_OFF,
                key::TOOL_CONVERT_FILES,
                key::TOOL_DROP,
                key::TOOL_CHOOSE_FILES,
                key::TOOL_CHOOSE_TITLE,
                key::TOOL_CHOOSE_FILTER,
                key::TOOL_COUNT_PICTURES,
                key::TOOL_COUNT_SOUNDS,
                key::TOOL_COUNT_VIDEOS,
                key::TOOL_COUNT_DOCUMENTS,
                key::TOOL_COUNT_PDFS,
                key::TOOL_COUNT_SHEETS,
                key::TOOL_COUNT_SLIDES,
                key::TOOL_SAVED_AS,
                key::TOOL_SAVED_COUNT,
                key::TOOL_REST_STOPPED,
                key::TOOL_REST_NEXT,
                key::TOOL_NOT_CONVERTED_ONE,
                key::TOOL_NOT_CONVERTED_MORE,
                key::TOOL_WAIT,
                key::TOOL_KIND_UNSUPPORTED,
                key::TOOL_CONVERTED,
                key::TOOL_NOT_ALL,
                key::TOOL_NOT_CONVERTED,
                key::TOOL_HINT_PDF_OFFICE,
                key::TOOL_HINT_OFFICE,
                key::TOOL_HINT_PICTURES_PDF,
                key::TOOL_HINT_MAKE,
                key::TOOL_GET_LIBRE,
                key::TOOL_TO_PROGRESS,
                key::TOOL_SHOW_IT,
                key::TOOL_MORE_FILES,
                key::TOOL_TEXT_FORMAT,
                key::TOOL_ERR_PICTURE_UNREADABLE,
                key::TOOL_ERR_PICTURE_SUPPORT,
                key::TOOL_ERR_PICTURE_WRITE,
                key::TOOL_ERR_FOLDER_WRITE,
                key::TOOL_ERR_NO_NAME,
                key::TOOL_ERR_NO_ROOM,
                key::TOOL_ERR_NOTHING,
                key::TOOL_ERR_OFFICE_TIMEOUT,
                key::TOOL_ERR_OFFICE_CONVERT,
                key::TOOL_ERR_OFFICE_START,
                key::TOOL_ERR_FILE_READ,
                key::TOOL_ERR_NEEDS_OFFICE,
                key::TOOL_ERR_LIBRE_GONE,
                key::TOOL_ERR_LIBRE_CONVERT,
                key::TOOL_ERR_LIBRE_TIMEOUT,
                key::TOOL_ERR_MEDIA_CODEC,
                key::TOOL_ERR_MEDIA_PROFILE,
                key::TOOL_ERR_MEDIA_CONVERT,
                key::TOOL_ERR_PDF_PASSWORD,
                key::TOOL_ERR_PDF_READ,
                key::TOOL_ERR_PDF_ROOM,
                key::CALSUB_GOOGLE_1,
                key::CALSUB_GOOGLE_2,
                key::CALSUB_GOOGLE_3,
                key::CALSUB_OUTLOOK_1,
                key::CALSUB_OUTLOOK_2,
                key::CALSUB_OUTLOOK_3,
                key::CALSUB_TODOIST_1,
                key::CALSUB_TODOIST_2,
                key::CALSUB_TODOIST_3,
                key::CALSUB_OPEN,
                key::CALSUB_PASTE,
                key::CALSUB_IDLE,
                key::CALSUB_CHECKING,
                key::CALSUB_FOUND,
                key::CALSUB_EVENT_ONE,
                key::CALSUB_EVENT_MANY,
                key::CALSUB_NOT_A_LINK,
                key::CALSUB_NOT_CALENDAR,
                key::CALSUB_NO_ANSWER,
                key::CALSUB_ALREADY,
                key::CALSUB_TOO_MANY,
                key::CALSUB_EVENTS,
                key::CALSUB_NOT_READ,
                key::CLIP_EMPTY_TITLE,
                key::CLIP_EMPTY_SUB,
                key::CLIP_NO_MATCH_TITLE,
                key::CLIP_NO_MATCH_SUB,
                key::CLIP_TAB_ALL,
                key::CLIP_TAB_TEXT,
                key::CLIP_TAB_LINKS,
                key::CLIP_TAB_IMAGES,
                key::CLIP_TAB_FILES,
                key::CLIP_NOW,
            ] {
                let text = text_in(language, key);
                assert_ne!(text, key, "{language:?} {key}");
                assert!(!text.is_empty(), "{language:?} {key}");
            }
        }
    }
}

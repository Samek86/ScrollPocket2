//! ScrollPocket2 がインターネットへ送る少数の要求。それぞれユーザーが求めた
//! もの（歌詞、天気など）だけ。Cookie は使わず、Windows の Web キャッシュにも
//! 置かない。保持するものは呼び出し側がデータ／キャッシュルートに置く。

use windows::Foundation::Uri;
use windows::Storage::Streams::{DataReader, InputStreamOptions};
use windows::Web::Http::Filters::{HttpBaseProtocolFilter, HttpCacheReadBehavior, HttpCacheWriteBehavior, HttpCookieUsageBehavior};
use windows::Web::Http::{HttpClient, HttpCompletionOption, HttpResponseMessage};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::{HSTRING, Result};

use crate::log;

const USER_AGENT: &str = "ScrollPocket2";
/// Larger answers are refused.
const MAX_BYTES: u32 = 40 * 1024 * 1024;

/// What a caller knows the answer should look like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expect {
    Json,
    /// Text that is only on the real page, not on a sign-in page.
    Html(&'static [&'static str]),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    /// Where the request ended (a sign-in page, after a redirect).
    pub url: String,
    pub status: u16,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchError {
    Offline,
    Http(u16),
    Auth { url: String },
}

pub struct Net(HttpClient);

impl Net {
    pub fn new() -> Result<Net> {
        let filter = HttpBaseProtocolFilter::new()?;
        filter.SetAllowUI(false)?;
        // The company proxy, when there is one, is the way out.
        filter.SetUseProxy(true)?;
        // Windows' own unpacking fails on the weather service's compressed
        // answers (0x80072F8F: decoding failed), so plain ones are asked for.
        filter.SetAutomaticDecompression(false)?;
        filter.SetCookieUsageBehavior(HttpCookieUsageBehavior::NoCookies)?;
        let cache = filter.CacheControl()?;
        cache.SetReadBehavior(HttpCacheReadBehavior::NoCache)?;
        cache.SetWriteBehavior(HttpCacheWriteBehavior::NoCache)?;
        let client = HttpClient::Create(&filter)?;
        client.DefaultRequestHeaders()?.UserAgent()?.TryParseAdd(&HSTRING::from(USER_AGENT))?;
        Ok(Net(client))
    }

    /// The answer, when the server gave one ("not found" and the like: `None`).
    fn get(&self, url: &str) -> Result<Option<HttpResponseMessage>> {
        let resp = self.0.GetAsync(&Uri::CreateUri(&HSTRING::from(url))?)?.join()?;
        Ok(resp.IsSuccessStatusCode()?.then_some(resp))
    }

    /// Fetches `url` and tells a sign-in page (a proxy that needs
    /// authentication) from the content the caller asked for.
    pub fn fetch(&self, url: &str, expected_host: &str, expect: Expect) -> std::result::Result<Answer, FetchError> {
        let resp = self
            .0
            .GetAsync(&Uri::CreateUri(&HSTRING::from(url)).map_err(|_| FetchError::Offline)?)
            .and_then(|op| op.join())
            .map_err(|_| FetchError::Offline)?;
        let status = resp.StatusCode().map(|s| s.0 as u16).unwrap_or(0);
        let (final_url, final_host) = answer_location(&resp, url);
        let body = resp
            .Content()
            .and_then(|c| c.ReadAsStringAsync())
            .and_then(|op| op.join())
            .map(|s| s.to_string_lossy())
            .unwrap_or_default();
        if auth_required(status, &final_host, &body, expected_host, expect) {
            return Err(FetchError::Auth { url: final_url });
        }
        if !(200..300).contains(&status) {
            return Err(FetchError::Http(status));
        }
        Ok(Answer { url: final_url, status, body })
    }

    pub fn json(&self, url: &str) -> Result<Option<serde_json::Value>> {
        let Some(resp) = self.get(url)? else { return Ok(None) };
        let body = resp.Content()?.ReadAsStringAsync()?.join()?;
        Ok(serde_json::from_str(&body.to_string_lossy()).ok())
    }

    pub fn bytes(&self, url: &str) -> Result<Option<Vec<u8>>> {
        self.bytes_up_to(url, MAX_BYTES)
    }

    /// The answer's bytes, when there are at most `most` of them.
    pub fn bytes_up_to(&self, url: &str, most: u32) -> Result<Option<Vec<u8>>> {
        // Only the headers first: the body is read below, a piece at a time.
        let resp = self.0.GetWithOptionAsync(&Uri::CreateUri(&HSTRING::from(url))?, HttpCompletionOption::ResponseHeadersRead)?.join()?;
        if !resp.IsSuccessStatusCode()? {
            return Ok(None);
        }
        read_body(&resp, most)
    }

    /// A binary answer with the same proxy sign-in detection as `fetch`.
    /// The caller checks that the bytes are the content it wanted; a sign-in
    /// page that came back as 200 is reported as `Auth` when its text gives
    /// it away.
    pub fn fetch_bytes(&self, url: &str, expected_host: &str) -> std::result::Result<Vec<u8>, FetchError> {
        let fetched = self.fetch_raw(url, expected_host)?;
        if !looks_binary(&fetched.bytes)
            && sign_in_page(&String::from_utf8_lossy(
                &fetched.bytes[..fetched.bytes.len().min(64 * 1024)],
            ))
        {
            return Err(FetchError::Auth { url: fetched.url });
        }
        Ok(fetched.bytes)
    }

    /// Like `fetch`, but the body is the raw bytes decoded by
    /// `decode_html_bytes` rather than `ReadAsStringAsync`. That API follows
    /// the HTTP charset, and a `text/html` answer with none is then read as
    /// a Western single-byte encoding.
    pub fn fetch_text_decoded(
        &self,
        url: &str,
        expected_host: &str,
        expect: Expect,
    ) -> std::result::Result<Answer, FetchError> {
        let fetched = self.fetch_raw(url, expected_host)?;
        let body = decode_html_bytes(&fetched.bytes);
        if auth_required(fetched.status, &fetched.host, &body, expected_host, expect) {
            return Err(FetchError::Auth { url: fetched.url });
        }
        Ok(Answer {
            url: fetched.url,
            status: fetched.status,
            body,
        })
    }

    fn fetch_raw(&self, url: &str, expected_host: &str) -> std::result::Result<FetchedBytes, FetchError> {
        let resp = self
            .0
            .GetWithOptionAsync(
                &Uri::CreateUri(&HSTRING::from(url)).map_err(|_| FetchError::Offline)?,
                HttpCompletionOption::ResponseHeadersRead,
            )
            .and_then(|op| op.join())
            .map_err(|_| FetchError::Offline)?;
        let status = resp.StatusCode().map(|s| s.0 as u16).unwrap_or(0);
        let (final_url, final_host) = answer_location(&resp, url);
        if matches!(status, 401 | 403 | 407)
            || (!final_host.is_empty() && !host_matches(&final_host, expected_host))
        {
            return Err(FetchError::Auth { url: final_url });
        }
        if !(200..300).contains(&status) {
            return Err(FetchError::Http(status));
        }
        let bytes = read_body(&resp, MAX_BYTES)
            .map_err(|_| FetchError::Offline)?
            .ok_or(FetchError::Http(status))?;
        Ok(FetchedBytes {
            url: final_url,
            host: final_host,
            status,
            bytes,
        })
    }
}

struct FetchedBytes {
    url: String,
    host: String,
    status: u16,
    bytes: Vec<u8>,
}

/// Where a request ended, and the host it ended on.
fn answer_location(resp: &HttpResponseMessage, fallback: &str) -> (String, String) {
    let request = resp.RequestMessage().ok();
    let url = request
        .as_ref()
        .and_then(|r| r.RequestUri().ok())
        .and_then(|u| u.AbsoluteUri().ok())
        .map(|u| u.to_string_lossy())
        .unwrap_or_else(|| fallback.to_string());
    let host = request
        .as_ref()
        .and_then(|r| r.RequestUri().ok())
        .and_then(|u| u.Host().ok())
        .map(|h| h.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    (url, host)
}

/// The body of `resp`, a piece at a time, when it has at most `most` bytes.
fn read_body(resp: &HttpResponseMessage, most: u32) -> Result<Option<Vec<u8>>> {
    // Refused before reading, when the server says how long it is.
    let said = resp.Content()?.Headers()?.ContentLength().ok().and_then(|n| n.Value().ok());
    if said.is_some_and(|n| n > u64::from(most)) {
        return Ok(None);
    }
    let reader = DataReader::CreateDataReader(&resp.Content()?.ReadAsInputStreamAsync()?.join()?)?;
    reader.SetInputStreamOptions(InputStreamOptions::Partial)?;
    read_capped(
        || {
            let n = reader.LoadAsync(PIECE)?.join()?;
            let mut piece = vec![0u8; n as usize];
            reader.ReadBytes(&mut piece)?;
            Ok(piece)
        },
        most,
    )
}

/// An image or another binary answer, not a sign-in page to read.
fn looks_binary(bytes: &[u8]) -> bool {
    const MAGICS: [&[u8]; 4] = [b"GIF87a", b"GIF89a", b"\x89PNG\r\n\x1a\n", b"\xFF\xD8\xFF"];
    MAGICS.iter().any(|magic| bytes.starts_with(magic))
        || bytes.iter().take(4096).any(|&b| b == 0)
}

/// How much of an answer is read at a time.
const PIECE: u32 = 64 * 1024;

/// The pieces `next` gives until an empty one, or `None` as soon as they
/// come to more than `most` bytes (the rest is never read).
fn read_capped(mut next: impl FnMut() -> Result<Vec<u8>>, most: u32) -> Result<Option<Vec<u8>>> {
    let mut out = Vec::new();
    loop {
        let piece = next()?;
        if piece.is_empty() {
            return Ok(Some(out));
        }
        out.extend_from_slice(&piece);
        if out.len() > most as usize {
            return Ok(None);
        }
    }
}

/// Runs `job` on a thread of its own, ready for `Net`.
pub fn spawn(name: &str, job: impl FnOnce() + Send + 'static) {
    let spawned = std::thread::Builder::new().name(name.into()).spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        job();
    });
    if let Err(e) = spawned {
        log::debug(&format!("{name} thread failed: {e}"));
    }
}

/// Whether `host` is `expected` or one of its subdomains.
fn host_matches(host: &str, expected: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let expected = expected.trim_end_matches('.').to_ascii_lowercase();
    host == expected || host.strip_suffix(&expected).is_some_and(|rest| rest.ends_with('.'))
}

/// A proxy's sign-in page, a refused request, or content that is not what the
/// service normally returns. Real pages carry `expect`'s markers, so a word
/// like "login" in their menus does not make them a sign-in page.
pub fn auth_required(status: u16, final_host: &str, body: &str, expected_host: &str, expect: Expect) -> bool {
    if matches!(status, 401 | 403 | 407) {
        return true;
    }
    if !final_host.is_empty() && !host_matches(final_host, expected_host) {
        return true;
    }
    let expected_content = match expect {
        Expect::Json => {
            let text = body.trim_start();
            text.starts_with('{') || text.starts_with('[')
        }
        Expect::Html(markers) => markers.is_empty() || markers.iter().any(|m| body.contains(m)),
    };
    if expected_content {
        return false;
    }
    sign_in_page(body)
}

/// Whether a text answer carries the words of a proxy's sign-in page.
///
/// Only phrases that ask for sign-in count. A bare "ログイン" link or the
/// letters `sso` inside `lesson` are part of ordinary pages, so short
/// markers must stand as their own word and the Japanese/Korean ones must
/// be part of a "sign-in is required" phrase. The redirect host is the
/// primary signal (see `auth_required`); this is the backup for a login
/// page served without one.
fn sign_in_page(body: &str) -> bool {
    let lower = body.to_ascii_lowercase();
    /// Long or specific enough to match anywhere.
    const PHRASES: [&str; 20] = [
        "netskope",
        "proxy authentication",
        "authentication required",
        "access denied",
        "request was blocked",
        "blocked by your administrator",
        "login.microsoftonline",
        "adfs/ls",
        "single sign-on",
        "captive portal",
        "認証が必要です",
        "認証してください",
        "ログインが必要です",
        "ログインしてください",
        "サインインが必要です",
        "サインインしてください",
        "로그인이 필요합니다",
        "로그인해 주세요",
        "인증이 필요합니다",
        "인증해 주세요",
    ];
    if PHRASES.iter().any(|m| lower.contains(m)) {
        return true;
    }
    /// Short markers, only as a word of their own (`/sso/`, `SSO login`),
    /// never inside another word (`lesson`, `associate`).
    const WORDS: [&str; 5] = ["authenticate", "saml", "sign in", "signin", "sso"];
    WORDS.iter().any(|w| contains_word(&lower, w))
}

/// Whether `word` occurs in `text` bounded by non-alphanumeric characters
/// (or the ends of the text) on both sides.
fn contains_word(text: &str, word: &str) -> bool {
    let boundary = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    text.match_indices(word).any(|(at, _)| {
        boundary(text[..at].chars().next_back())
            && boundary(text[at + word.len()..].chars().next())
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HtmlCharset {
    Utf8,
    ShiftJis,
}

/// The text of an HTML document's bytes.
///
/// A UTF-16 BOM is kept as UTF-16, and a UTF-8 BOM is stripped. An explicit
/// Shift_JIS label is used when the bytes are not UTF-8. Otherwise the bytes
/// are UTF-8 when they are valid UTF-8, and Shift_JIS when they are not.
/// A label this does not decode (Windows-1252, ISO-8859-1, and the rest) is
/// not applied, so a wrong Western charset cannot win over UTF-8 bytes.
///
/// The HTTP Content-Type is ignored. `ReadAsStringAsync` follows it, and the
/// 阪急 include is served as `text/html` with no charset: that call then
/// reads the UTF-8 body as Latin-1 / Windows-1252.
pub fn decode_html_bytes(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return decode_utf16(rest, true);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return decode_utf16(rest, false);
    }
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match meta_charset(body) {
        Some(HtmlCharset::ShiftJis) if std::str::from_utf8(body).is_err() => decode_shift_jis(body),
        Some(HtmlCharset::Utf8) | Some(HtmlCharset::ShiftJis) | None => match std::str::from_utf8(body) {
            Ok(text) => text.to_string(),
            Err(_) => decode_shift_jis(body),
        },
    }
}

/// `charset` in the first part of the document: `<meta charset="utf-8">`
/// or `content="text/html; charset=Shift_JIS"`. Only UTF-8 and Shift_JIS
/// are recognised; anything else is left for the UTF-8 / Shift_JIS rule.
fn meta_charset(bytes: &[u8]) -> Option<HtmlCharset> {
    let head = &bytes[..bytes.len().min(4096)];
    let mut lower = head.to_vec();
    lower.make_ascii_lowercase();
    let mut from = 0usize;
    while let Some(rel) = lower.get(from..).and_then(|slice| slice.windows(7).position(|w| w == b"charset")) {
        let mut i = from + rel + "charset".len();
        i = skip_ascii_ws(&lower, i);
        if lower.get(i) != Some(&b'=') {
            from = (from + rel + 1).min(lower.len());
            continue;
        }
        i = skip_ascii_ws(&lower, i + 1);
        let Some(quote_or_name) = lower.get(i).copied() else {
            break;
        };
        let quote = if quote_or_name == b'"' || quote_or_name == b'\'' {
            i += 1;
            Some(quote_or_name)
        } else {
            None
        };
        let start = i;
        while let Some(c) = lower.get(i).copied() {
            let done = match quote {
                Some(q) => c == q,
                None => !(c.is_ascii_alphanumeric() || c == b'_' || c == b'-'),
            };
            if done {
                break;
            }
            i += 1;
        }
        if let Some(charset) = known_charset(lower[start..i].trim_ascii()) {
            return Some(charset);
        }
        from = i.max(from + rel + 1).min(lower.len());
    }
    None
}

fn skip_ascii_ws(bytes: &[u8], mut i: usize) -> usize {
    while bytes.get(i).is_some_and(|c| c.is_ascii_whitespace()) {
        i += 1;
    }
    i
}

fn known_charset(name: &[u8]) -> Option<HtmlCharset> {
    match name {
        b"utf-8" | b"utf8" => Some(HtmlCharset::Utf8),
        b"shift_jis" | b"shift-jis" | b"sjis" | b"x-sjis" | b"windows-31j" | b"cp932" | b"ms932" | b"ms_kanji" => {
            Some(HtmlCharset::ShiftJis)
        }
        _ => None,
    }
}

fn decode_utf16(bytes: &[u8], little_endian: bool) -> String {
    let units: Vec<u16> = bytes
        .chunks(2)
        .filter(|chunk| chunk.len() == 2)
        .map(|chunk| {
            if little_endian {
                u16::from_le_bytes([chunk[0], chunk[1]])
            } else {
                u16::from_be_bytes([chunk[0], chunk[1]])
            }
        })
        .collect();
    String::from_utf16_lossy(&units)
}

/// Code page 932, the same conversion the holiday CSV uses for Shift_JIS.
#[cfg(windows)]
fn decode_shift_jis(bytes: &[u8]) -> String {
    use windows::Win32::Globalization::MultiByteToWideChar;
    const SHIFT_JIS: u32 = 932;
    unsafe {
        let len = MultiByteToWideChar(SHIFT_JIS, Default::default(), bytes, None);
        if len <= 0 {
            return String::new();
        }
        let mut wide = vec![0u16; len as usize];
        let written = MultiByteToWideChar(SHIFT_JIS, Default::default(), bytes, Some(&mut wide));
        String::from_utf16_lossy(&wide[..written.max(0) as usize])
    }
}

#[cfg(not(windows))]
fn decode_shift_jis(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_too_long_is_given_up_without_reading_the_rest() {
        let mut asked = 0;
        let got = read_capped(
            || {
                asked += 1;
                Ok(vec![7u8; 4])
            },
            10,
        );
        assert_eq!(got.unwrap(), None);
        assert_eq!(asked, 3, "stopped at the chunk that went over");
        let mut parts = vec![vec![1u8, 2], vec![3], vec![]].into_iter();
        assert_eq!(read_capped(|| Ok(parts.next().unwrap_or_default()), 3).unwrap(), Some(vec![1, 2, 3]), "exactly the most is fine");
    }

    #[test]
    fn query_values_are_percent_encoded() {
        assert_eq!(url_encode("AC/DC & Me ü"), "AC%2FDC%20%26%20Me%20%C3%BC");
        assert_eq!(url_encode("a-b_c.d~"), "a-b_c.d~");
    }

    #[test]
    fn a_proxy_sign_in_page_is_not_taken_for_the_service() {
        let login = "<html><body>Netskope authentication required. Please sign in.</body></html>";
        assert!(auth_required(200, "tenant.goskope.com", login, "weather.yahoo.co.jp", Expect::Html(&["yjw_pinpoint"])));
        assert!(auth_required(401, "weather.yahoo.co.jp", "", "weather.yahoo.co.jp", Expect::Json));
        assert!(auth_required(200, "login.example.com", "hello", "westjr.co.jp", Expect::Json));
        // The real page has a login link; it is still the real page.
        let page = "<html><a href=\"/login\">ログイン</a><div id=\"yjw_pinpoint_today\">x</div></html>";
        assert!(!auth_required(200, "weather.yahoo.co.jp", page, "weather.yahoo.co.jp", Expect::Html(&["yjw_pinpoint"])));
        let json = "{\"generationtime_ms\":0.1}";
        assert!(!auth_required(200, "api.open-meteo.com", json, "open-meteo.com", Expect::Json));
        // Valid JSON that happens to mention a login is still the service.
        assert!(!auth_required(200, "api.example.com", "{\"note\":\"login\"}", "example.com", Expect::Json));
        // Something else that is not a sign-in page is an ordinary failure.
        assert!(!auth_required(500, "api.example.com", "<h1>error</h1>", "example.com", Expect::Json));
        assert!(host_matches("weather.yahoo.co.jp", "yahoo.co.jp"));
        assert!(!host_matches("yahoo.co.jp.evil.example", "yahoo.co.jp"));
    }

    #[test]
    fn short_markers_inside_other_words_are_not_a_sign_in_page() {
        // "sso" inside ordinary words, and a bare login link or heading.
        for page in [
            "<p>Today's lesson for associates</p>",
            "<a href=\"/login\">ログイン</a><h1>認証</h1>",
            "<p>로그인</p><p>인증</p>",
            "<p>SSO2 and myssologin</p>",
        ] {
            assert!(!sign_in_page(page), "{page}");
            assert!(
                !auth_required(200, "weather.yahoo.co.jp", page, "yahoo.co.jp", Expect::Html(&["yjw_pinpoint"])),
                "{page}"
            );
        }
    }

    #[test]
    fn html_bytes_prefer_utf8_and_honour_a_bom_or_shift_jis() {
        let utf8 = "神戸線".as_bytes();
        assert_eq!(decode_html_bytes(utf8), "神戸線");

        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend_from_slice(utf8);
        assert_eq!(decode_html_bytes(&bom), "神戸線");

        // UTF-16 LE BOM + 神 (U+795E).
        assert_eq!(decode_html_bytes(&[0xFF, 0xFE, 0x5E, 0x79]), "神");

        let mut labeled = b"<meta charset=\"utf-8\">".to_vec();
        labeled.extend_from_slice(utf8);
        assert!(decode_html_bytes(&labeled).contains("神戸線"));

        // A Western label must not turn the UTF-8 bytes into Latin-1.
        for label in ["windows-1252", "ISO-8859-1"] {
            let mut wrong = format!("<meta charset=\"{label}\">").into_bytes();
            wrong.extend_from_slice(utf8);
            let text = decode_html_bytes(&wrong);
            assert!(text.contains("神戸線"), "{label}: {text}");
            assert!(!text.contains('ç'), "{label}");
        }

        // 神戸線, 宝塚線, 京都線 in code page 932, with no label: not valid UTF-8.
        let sjis = b"\x90_\x8c\xcb\x90\xfc,\x95\xf3\x92\xcb\x90\xfc,\x8b\x9e\x93s\x90\xfc";
        assert_eq!(decode_html_bytes(sjis), "神戸線,宝塚線,京都線");

        let mut tagged = b"<meta http-equiv=\"Content-Type\" content=\"text/html; charset=Shift_JIS\">".to_vec();
        tagged.extend_from_slice(b"\x90_\x8c\xcb\x90\xfc");
        assert!(decode_html_bytes(&tagged).contains("神戸線"));
    }

    #[test]
    fn a_real_sign_in_page_still_counts() {
        for page in [
            "<p>Please sign in to continue</p>",
            "<a href=\"https://idp.example/sso/login\">SSO</a>",
            "<p>SAML authentication</p>",
            "<p>ログインが必要です</p>",
            "<p>認証してください</p>",
            "<p>로그인이 필요합니다</p>",
            "<p>Netskope</p>",
        ] {
            assert!(sign_in_page(page), "{page}");
        }
    }
}

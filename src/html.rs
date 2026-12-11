//! 小さな HTML の読み取り。WebView は使わず、サーバーが返す HTML から
//! テキスト・表・属性だけを取り出す。完全な DOM ではない。

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cell {
    pub attrs: String,
    /// The cell's inner HTML, for a span with a class inside it.
    pub html: String,
    pub text: String,
    pub alt: String,
    pub img: String,
}

pub fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let Some(end) = tail.find(';') else {
            out.push_str(tail);
            return out;
        };
        let entity = &tail[1..end];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ => entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match decoded {
            Some(c) => out.push(c),
            None => out.push_str(&tail[..=end]),
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

pub fn clean(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The value of `name` in a tag's attributes (`class="x"`).
pub fn attr(attrs: &str, name: &str) -> Option<String> {
    let mut rest = attrs;
    while let Some(i) = rest.find(name) {
        let after = &rest[i + name.len()..];
        let after = after.trim_start();
        let Some(after) = after.strip_prefix('=') else {
            rest = &rest[i + name.len()..];
            continue;
        };
        let after = after.trim_start();
        let quote = after.chars().next()?;
        if quote != '"' && quote != '\'' {
            return None;
        }
        let value = &after[1..];
        let end = value.find(quote)?;
        return Some(decode_entities(&value[..end]));
    }
    None
}

fn tag_end(html: &str, from: usize) -> Option<usize> {
    html[from..].find('>').map(|i| from + i)
}

/// Text as a browser's `innerText` would give it, for the simple pages here.
pub fn text(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let mut rest = html;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let Some(end) = rest[i..].find('>') else {
            break;
        };
        rest = &rest[i + end + 1..];
    }
    out.push_str(rest);
    clean(&decode_entities(&out))
}

/// Cell text, with an image's alt words when the cell has no text of its own.
fn cell_text(inner: &str) -> (String, String, String) {
    let mut alt = String::new();
    let mut img = String::new();
    let scan = inner;
    while let Some(i) = scan.find("<img") {
        let Some(end) = tag_end(scan, i) else {
            break;
        };
        let attrs = &scan[i + 4..end];
        if let Some(a) = attr(attrs, "alt") {
            alt = a;
        }
        if let Some(src) = attr(attrs, "src") {
            img = src;
        }
        break;
    }
    let mut value = text(inner);
    if !alt.is_empty() && !value.contains(&alt) {
        value = clean(&format!("{alt} {value}"));
    }
    (value, alt, img)
}

/// The `<td>`/`<th>` cells of one `<tr>`.
pub fn cells(row: &str) -> Vec<Cell> {
    let mut out = Vec::new();
    let mut rest = row;
    while let Some(i) = rest.find('<') {
        let tail = &rest[i..];
        let is_cell = tail.starts_with("<td") || tail.starts_with("<th");
        let Some(end) = tag_end(tail, 0) else {
            break;
        };
        if !is_cell {
            rest = &tail[end + 1..];
            continue;
        }
        let name = if tail.starts_with("<td") { "td" } else { "th" };
        let attrs = tail[1 + name.len()..end].to_string();
        let after = &tail[end + 1..];
        let close = format!("</{name}");
        let Some(stop) = after.find(&close) else {
            break;
        };
        let (text, alt, img) = cell_text(&after[..stop]);
        out.push(Cell { attrs, html: after[..stop].to_string(), text, alt, img });
        rest = &after[stop + close.len()..];
    }
    out
}

/// All rows of a table.
pub fn rows(table: &str) -> Vec<Vec<Cell>> {
    let mut out = Vec::new();
    let mut rest = table;
    while let Some(i) = rest.find("<tr") {
        let tail = &rest[i..];
        let Some(end) = tail.find("</tr>") else {
            break;
        };
        out.push(cells(&tail[..end]));
        rest = &tail[end + 5..];
    }
    out
}

/// The first table after `marker`.
pub fn table_after<'a>(html: &'a str, marker: &str) -> Option<&'a str> {
    let at = html.find(marker)?;
    let tail = &html[at..];
    let start = tail.find("<table")?;
    let tail = &tail[start..];
    let end = tail.find("</table>")? + "</table>".len();
    Some(&tail[..end])
}

/// The first element of `tag` whose `id` or `class` contains `what`,
/// including nested elements of the same tag.
pub fn element<'a>(html: &'a str, tag: &str, attr_name: &str, what: &str) -> Option<&'a str> {
    let open = format!("<{tag}");
    let close = format!("</{tag}");
    let mut scan = html;
    while let Some(i) = scan.find(&open) {
        let tail = &scan[i..];
        let end = tag_end(tail, 0)?;
        let attrs = &tail[..end];
        let matches = attr(attrs, attr_name).is_some_and(|v| v.split_whitespace().any(|p| p == what))
            || (attr_name == "id" && attrs.contains(&format!("id=\"{what}\"")));
        if !matches {
            scan = &tail[end + 1..];
            continue;
        }
        let mut depth = 1usize;
        let mut at = end + 1;
        while depth > 0 {
            let next_open = tail[at..].find(&open).map(|n| at + n);
            let next_close = tail[at..].find(&close).map(|n| at + n);
            match (next_open, next_close) {
                (Some(o), Some(c)) if o < c => {
                    depth += 1;
                    at = o + open.len();
                }
                (_, Some(c)) => {
                    depth -= 1;
                    at = c + close.len();
                }
                _ => return None,
            }
        }
        let stop = tail[at..].find('>').map(|n| at + n + 1).unwrap_or(at);
        return Some(&tail[..stop]);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entities_and_tags_become_plain_text() {
        assert_eq!(text("<p>A &gt; B&nbsp;<b>C</b></p>"), "A > B C");
        assert_eq!(decode_entities("&#x96ea;&#42;") , "雪*");
        assert_eq!(attr("<td class=\"chien\" id='x'>", "class").as_deref(), Some("chien"));
        assert_eq!(attr("<td class=\"chien\" id='x'>", "id").as_deref(), Some("x"));
    }

    #[test]
    fn table_cells_keep_image_words_and_row_labels() {
        let table = "<table><tr><th>天気</th><td><img src=\"30_day.png\" alt=\"曇り\"></td></tr>\
                     <tr><th>気温</th><td>14<span>℃</span></td></tr></table>";
        let rows = rows(table);
        assert_eq!(rows[0][0].text, "天気");
        assert_eq!(rows[0][1].text, "曇り");
        assert_eq!(rows[0][1].img, "30_day.png");
        assert_eq!(rows[1][1].text, "14℃");
        assert!(table_after("<div id=\"t\"><table><tr><td>x</td></tr></table></div>", "id=\"t\"").is_some());
    }

    #[test]
    fn nested_elements_are_read_whole() {
        let html = "<div id=\"outer\"><div>inside</div></div><div id=\"next\">x</div>";
        assert_eq!(text(element(html, "div", "id", "outer").unwrap()), "inside");
        assert_eq!(text(element(html, "div", "id", "next").unwrap()), "x");
    }
}

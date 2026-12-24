/// Elements whose content is not part of the text a reader came for.
const SKIPPED: [&str; 10] =
    ["script", "style", "head", "noscript", "svg", "template", "nav", "footer", "iframe", "select"];
/// Elements that sit inside a line of text.
const INLINE: [&str; 17] = [
    "a", "abbr", "b", "bdi", "cite", "code", "em", "font", "i", "mark", "s", "small", "span", "strong",
    "sub", "sup", "u",
];

/// The readable text of a web page, one line per paragraph. It only has to
/// be good enough for a model to read, so it doesn't build a document tree.
pub fn html_text(html: &str) -> String {
    let mut text = String::new();
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        text.push_str(&entities(&rest[..start]));
        rest = &rest[start..];
        if let Some(comment) = rest.strip_prefix("<!--") {
            rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
            continue;
        }
        let name: String = rest[1..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '/').collect();
        let name = name.to_ascii_lowercase();
        // "a < b" is text, not a tag.
        if name.is_empty() && !rest[1..].starts_with(['!', '?']) {
            text.push('<');
            rest = &rest[1..];
            continue;
        }
        rest = after_tag(rest);
        if SKIPPED.contains(&name.as_str()) {
            rest = after_element(rest, &name);
        }
        if !INLINE.contains(&name.trim_matches('/')) {
            text.push_str(if name == "li" { "\n- " } else { "\n" });
        }
    }
    text.push_str(&entities(rest));

    let words = text.lines().map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "));
    words.filter(|line| !matches!(line.as_str(), "" | "-")).collect::<Vec<_>>().join("\n")
}

/// Skips to the end of the tag. A quoted attribute may contain `>`.
fn after_tag(html: &str) -> &str {
    let mut quote = None;
    for (at, c) in html.char_indices() {
        match (quote, c) {
            (None, '>') => return &html[at + 1..],
            (None, '"' | '\'') => quote = Some(c),
            (Some(open), _) if open == c => quote = None,
            _ => {}
        }
    }
    ""
}

fn after_element<'a>(html: &'a str, name: &str) -> &'a str {
    let close = format!("</{name}");
    let at = html
        .match_indices("</")
        .map(|(at, _)| at)
        .find(|at| html.get(*at..at + close.len()).is_some_and(|tag| tag.eq_ignore_ascii_case(&close)));
    at.map_or("", |at| after_tag(&html[at..]))
}

fn entities(text: &str) -> String {
    let mut clean = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        clean.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest.char_indices().take(10).find(|(_, c)| *c == ';').map(|(at, _)| at);
        match end.and_then(|end| Some((end, entity(&rest[1..end])?))) {
            Some((end, c)) => {
                clean.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                clean.push('&');
                rest = &rest[1..];
            }
        }
    }
    clean.push_str(rest);
    clean
}

fn entity(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => number.parse().ok()?,
        };
        return char::from_u32(code).filter(|c| *c != '\0');
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "ndash" => '–',
        "mdash" => '—',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "bull" | "middot" => '•',
        "hellip" => '…',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_what_a_reader_sees() {
        let page = r#"<!DOCTYPE html><html><head><title>Jobs</title><style>p > a { color: red }</style></head>
            <body><nav><a href="/">Home</a></nav><!-- <p>Old</p> -->
            <h1>Rust <em>Engineer</em></h1><p title="a > b">You&#8217;ll build R&amp;D tools &mdash; pay &lt; market</p>
            <script>if (a < b) document.write("<p>no</p>")</script>
            <ul><li>Tokio</li><li><span>SQL</span></li></ul>Ünïcode &unknown; 5 < 6<footer>Imprint</footer></body></html>"#;
        let expected =
            "Rust Engineer\nYou’ll build R&D tools — pay < market\n- Tokio\n- SQL\nÜnïcode &unknown; 5 < 6";
        assert_eq!(html_text(page), expected);
    }

    #[test]
    fn survives_broken_pages() {
        for page in
            ["", "<", "<p", "</", "<!--", "&", "&#xffffffff;", "<script>never closed", "<a title='", "é<ü"]
        {
            html_text(page);
        }
        assert_eq!(html_text("<div>One<br>Two"), "One\nTwo");
    }
}

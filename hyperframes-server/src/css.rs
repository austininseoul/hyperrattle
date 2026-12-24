//! Finds the files a CSS value refers to.

use std::iter::Peekable;
use std::str::Chars;

/// Every URL in a CSS value, unescaped.
///
/// The result feeds an access check, so text that only might be a URL, such as `url(...)` inside
/// a string or a comment, counts too.
pub fn css_urls(css: &str) -> Vec<String> {
    let mut urls = Vec::new();
    let mut chars = css.chars().peekable();
    // One entry for each open parenthesis: whether bare strings in it are URLs.
    let mut open = Vec::new();
    let mut name = String::new();
    while let Some(c) = chars.next() {
        match c {
            '\\' => name.extend(escaped(&mut chars)),
            '(' if name.eq_ignore_ascii_case("url") || name.eq_ignore_ascii_case("src") => {
                name.clear();
                urls.push(url_body(&mut chars));
            }
            '(' => {
                // `image-set("a.png" 1x)` and `image("a.png")`
                open.push(name.to_ascii_lowercase().contains("image"));
                name.clear();
            }
            ')' => {
                open.pop();
                name.clear();
            }
            '"' | '\'' => {
                name.clear();
                let text = string(&mut chars, c);
                if open.contains(&true) {
                    urls.push(text);
                } else {
                    urls.extend(css_urls(&text));
                }
            }
            c if c.is_alphanumeric() || matches!(c, '-' | '_') => name.push(c),
            _ => name.clear(),
        }
    }
    urls
}

fn url_body(chars: &mut Peekable<Chars>) -> String {
    while chars.next_if(|c| c.is_whitespace()).is_some() {}
    if let Some(quote) = chars.next_if(|c| matches!(c, '"' | '\'')) {
        return string(chars, quote);
    }
    let mut url = String::new();
    while let Some(c) = chars.next() {
        match c {
            ')' => break,
            '\\' => url.extend(escaped(chars)),
            c => url.push(c),
        }
    }
    url.truncate(url.trim_end().len());
    url
}

fn string(chars: &mut Peekable<Chars>, quote: char) -> String {
    let mut text = String::new();
    while let Some(c) = chars.next() {
        match c {
            // CSS ends a string without its closing quote at the end of the line.
            '\n' => break,
            '\\' => text.extend(escaped(chars)),
            c if c == quote => break,
            c => text.push(c),
        }
    }
    text
}

/// The character after a backslash; `None` for an escaped line break.
fn escaped(chars: &mut Peekable<Chars>) -> Option<char> {
    let mut code = 0;
    let mut digits = 0;
    while digits < 6
        && let Some(digit) = chars.peek().and_then(|c| c.to_digit(16))
    {
        code = code * 16 + digit;
        digits += 1;
        chars.next();
    }
    if digits == 0 {
        return chars.next().filter(|c| *c != '\n');
    }
    chars.next_if(|c| c.is_whitespace());
    Some(char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER))
}

#[cfg(test)]
mod tests {
    use super::css_urls;

    #[test]
    fn finds_every_spelling_of_a_url() {
        for css in [
            "url(../x.png)",
            "#fff URL( ../x.png ) no-repeat",
            "url(\n\"../x.png\"\t)",
            "u\\72l(../x.png)",
            "\\55 RL('../x.png')",
            "url(\\2e\\2e/x.png)",
            "url(../x.png",
            "image-set(\"../x.png\" 1x)",
            "linear-gradient(red, blue), url('../x.png')",
            "/* don't */ url(../x.png)",
            "\"a\n url(../x.png)",
        ] {
            assert_eq!(css_urls(css), ["../x.png"], "{css}");
        }
    }

    #[test]
    fn keeps_quoted_urls_whole() {
        let data = "data:image/svg+xml,<svg fill='rgb(1,2,3)' mask='url(../../m)'/>";
        assert_eq!(css_urls(&format!("url(\"{data}\") center")), [data]);
        assert_eq!(css_urls("url('assets/a (1).png')"), ["assets/a (1).png"]);
        assert_eq!(css_urls("url(assets/a\\(1\\).png)"), ["assets/a(1).png"]);
        assert!(css_urls("rgb(1, 2, 3) \"/\" curl(x) var(--url)").is_empty());
    }
}

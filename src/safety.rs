//! Display and terminal rules that keep model or shell output from acting on its own.

/// Strip control and bidirectional characters before anything is shown in a prompt.
pub fn strip_display(text: &str) -> String {
    text.chars()
        .filter(|ch| {
            let code = *ch as u32;
            !ch.is_control()
                && code != 0x061C
                && !(0x200E..=0x200F).contains(&code)
                && !(0x202A..=0x202E).contains(&code)
                && !(0x2066..=0x2069).contains(&code)
        })
        .collect()
}

/// True when Markdown would fetch a remote image. The transcript never loads those.
pub fn contains_remote_image(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("![") && (lower.contains("](http://") || lower.contains("](https://"))
}

/// Collect `http://` and `https://` URLs so a click can show the real destination first.
pub fn find_urls(text: &str) -> Vec<String> {
    let mut urls = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let rest = &text[i..];
        let start = if rest.starts_with("https://") {
            Some(8)
        } else if rest.starts_with("http://") {
            Some(7)
        } else {
            None
        };
        if let Some(scheme_len) = start {
            let mut end = scheme_len;
            for (offset, ch) in rest[scheme_len..].char_indices() {
                if ch.is_whitespace() || matches!(ch, ')' | ']' | '"' | '\'' | '<' | '>') {
                    break;
                }
                end = scheme_len + offset + ch.len_utf8();
            }
            let mut url = rest[..end].to_string();
            while url.ends_with(['.', ',', ';', ':']) {
                url.pop();
            }
            urls.push(url);
            i += end;
        } else {
            i += rest.chars().next().map(char::len_utf8).unwrap_or(1);
        }
    }
    urls
}

/// OSC 52 clipboard access stays denied. The terminal parser already disables it;
/// this is the same rule for any future clipboard request.
pub fn osc52_allowed() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_bidi_and_controls() {
        let dirty = "run\u{202E}exe\u{0007} now";
        assert_eq!(strip_display(dirty), "runexe now");
    }

    #[test]
    fn finds_http_urls() {
        assert_eq!(
            find_urls("see https://example.test/a and http://example.test/b."),
            vec![
                "https://example.test/a".to_string(),
                "http://example.test/b".to_string()
            ]
        );
    }

    #[test]
    fn remote_markdown_images_are_detected() {
        assert!(contains_remote_image("![x](https://evil.test/p.png)"));
        assert!(!contains_remote_image("![x](local.png)"));
    }

    #[test]
    fn osc52_stays_denied() {
        assert!(!osc52_allowed());
    }
}

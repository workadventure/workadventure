/// Escapes HTML special characters in `s` and returns the escaped `String`.
pub fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    push_escaped_html(s, &mut out);
    out
}

/// Appends `s` to `out` with HTML special characters escaped.
pub fn push_escaped_html(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '/' => out.push_str("&#x2F;"),
            '`' => out.push_str("&#x60;"),
            '=' => out.push_str("&#x3D;"),
            c => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_all_five_core_html_chars_and_mustache_extras() {
        assert_eq!(escape_html(r#"&"'><"#), "&amp;&quot;&#39;&gt;&lt;");
        assert_eq!(escape_html("a/b`c=d"), "a&#x2F;b&#x60;c&#x3D;d");
        assert_eq!(escape_html("plain text 123"), "plain text 123");
    }

    #[test]
    fn push_escaped_html_appends_to_existing_buffer() {
        let mut buf = String::from("prefix:");
        push_escaped_html("<script>", &mut buf);
        assert_eq!(buf, "prefix:&lt;script&gt;");
    }
}

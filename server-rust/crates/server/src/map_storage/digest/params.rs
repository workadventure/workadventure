//! HTTP Digest credentials. Keep values intact, folding only the scheme and parameter names.

use std::collections::HashMap;

fn token(input: &str) -> Option<(&str, &str)> {
    let len = input.bytes().take_while(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(b)).count();
    (len > 0).then(|| input.split_at(len))
}

fn quoted(input: &str) -> Option<(String, &str)> {
    let mut chars = input.strip_prefix('"')?.chars();
    let mut value = String::new();
    loop {
        let ch = match chars.next()? {
            '"' => return Some((value, chars.as_str())),
            '\\' => chars.next()?,
            ch => ch,
        };
        if ch != '\t' && ch.is_ascii_control() {
            return None;
        }
        value.push(ch);
    }
}

pub(super) fn parse(header: &str) -> Option<HashMap<String, String>> {
    let (scheme, mut rest) = header.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("Digest") {
        return None;
    }
    let mut params = HashMap::new();
    loop {
        let (name, after_name) = token(rest.trim_start_matches([' ', '\t']))?;
        let input = after_name.trim_start_matches([' ', '\t']).strip_prefix('=')?.trim_start_matches([' ', '\t']);
        let (value, after_value) = if input.starts_with('"') {
            quoted(input)?
        } else {
            let (value, tail) = token(input)?;
            (value.to_owned(), tail)
        };
        if params.insert(name.to_ascii_lowercase(), value).is_some() {
            return None;
        }
        rest = after_value.trim_start_matches([' ', '\t']);
        if rest.is_empty() {
            return Some(params);
        }
        rest = rest.strip_prefix(',')?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quoted_pairs_without_splitting_commas_or_equals() {
        let params =
            parse(r#"dIgEsT   UserName = "Zoë, \"Z\" \\x", URI="/maps/a?x=a,b=y", realm="", nonce="a\,b\=c""#).unwrap();
        assert_eq!(params.len(), 4);
        assert_eq!(params["username"], r#"Zoë, "Z" \x"#);
        assert_eq!(params["uri"], "/maps/a?x=a,b=y");
        assert_eq!(params["realm"], "");
        assert_eq!(params["nonce"], "a,b=c");
    }

    #[test]
    fn preserves_token_case_and_skips_optional_whitespace() {
        let params =
            parse("Digest QOP=auth,\t Nc \t=\t0000000A \t, algorithm=MD5-sess, x*=a!#$%&'*+-.^_`|~  ").unwrap();
        assert_eq!(params["qop"], "auth");
        assert_eq!(params["nc"], "0000000A");
        assert_eq!(params["algorithm"], "MD5-sess");
        assert_eq!(params["x*"], "a!#$%&'*+-.^_`|~");
    }

    #[test]
    fn rejects_ambiguous_or_malformed_credentials() {
        for header in [
            "",
            "Basic a=b",
            "Digest",
            "Digest  ",
            "Digestx a=b",
            "Digest a=b,A=c",
            "Digest =b",
            "Digest a",
            "Digest a=",
            "Digest ,a=b",
            "Digest a=b,",
            "Digest a=b,,c=d",
            "Digest a=b c=d",
            "Digest a=b=c",
            "Digest a=/path",
            "Digest bad name=b",
            "Digest a=b\r\n",
            "Digest a=\"bad\n\"",
            "Digest a=\"bad\\\r\"",
            "Digest a=\"bad\x7f\"",
            "Digest a=\"bad\"tail",
            "Digest a=\"bad",
            "Digest a=\"bad\\",
        ] {
            assert!(parse(header).is_none(), "{header:?}");
        }
    }
}

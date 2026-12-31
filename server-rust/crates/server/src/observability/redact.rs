use serde_json::Value;

pub(super) fn redact_diagnostic(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    for chunk in input.split_inclusive('\n') {
        let (line, ending) = if let Some(line) = chunk.strip_suffix("\r\n") {
            (line, "\r\n")
        } else if let Some(line) = chunk.strip_suffix('\n') {
            (line, "\n")
        } else {
            (chunk, "")
        };
        output.push_str(&redact_line(line));
        output.push_str(ending);
    }
    output
}

fn redact_line(line: &str) -> String {
    let line = redact_json_values(line);
    let words: Vec<_> = line.split_whitespace().collect();
    let mut output = Vec::with_capacity(words.len());
    let mut index = 0;
    while index < words.len() {
        let word = words[index];
        if let Some(prefix) = diagnostic_header_prefix(word) {
            output.push(format!("{prefix} [REDACTED]"));
            break;
        }
        let url_redacted = redact_urls(word);
        if let Some((replacement, consumed, open_quote, skip_value)) =
            redact_sensitive_assignment(&url_redacted, words.get(index + 1).copied())
        {
            output.push(redact_emails(&redact_jwts(&replacement)));
            index += consumed;
            if let Some(quote) = open_quote {
                while index < words.len() {
                    let closes_quote = words[index].contains(quote);
                    index += 1;
                    if closes_quote {
                        break;
                    }
                }
            } else if skip_value {
                index = skip_credential_value(&words, index);
            }
            continue;
        }
        if let Some(scheme) = auth_scheme(&url_redacted) {
            output.push(format!("{scheme} [REDACTED]"));
            index = skip_credential_value(&words, index + 1);
            continue;
        }
        output.push(redact_emails(&redact_jwts(&url_redacted)));
        index += 1;
    }
    output.join(" ")
}

fn redact_json_values(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut cursor = 0;
    let mut index = 0;
    let bytes = input.as_bytes();
    while index < bytes.len() {
        if bytes[index] != b'"' {
            let ch = input[index..].chars().next().expect("valid character boundary");
            index += ch.len_utf8();
            continue;
        }
        let Some(key_end) = scan_json_string(input, index) else {
            break;
        };
        let key = &input[index + 1..key_end - 1];
        let mut after_key = key_end;
        while after_key < bytes.len() && bytes[after_key].is_ascii_whitespace() {
            after_key += 1;
        }
        if bytes.get(after_key) != Some(&b':') {
            index = key_end;
            continue;
        }
        if !is_sensitive_key(&normalized_sensitive_key(key)) {
            index = after_key + 1;
            continue;
        }
        let mut val_start = after_key + 1;
        while val_start < bytes.len() && bytes[val_start].is_ascii_whitespace() {
            val_start += 1;
        }
        let Some(val_end) = scan_json_value_end(input, val_start) else {
            index = after_key + 1;
            continue;
        };
        if &input[val_start..val_end] == "\"[REDACTED]\"" {
            index = val_end;
            continue;
        }
        output.push_str(&input[cursor..val_start]);
        output.push_str("\"[REDACTED]\"");
        cursor = val_end;
        index = val_end;
    }
    output.push_str(&input[cursor..]);
    output
}

fn scan_json_string(input: &str, start: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut index = start + 1;
    while index < bytes.len() {
        if bytes[index] == b'\\' {
            index += 1;
            let escaped = input.get(index..)?.chars().next()?;
            index += escaped.len_utf8();
            continue;
        }
        if bytes[index] == b'"' {
            return Some(index + 1);
        }
        let ch = input[index..].chars().next()?;
        index += ch.len_utf8();
    }
    None
}

fn scan_json_value_end(input: &str, start: usize) -> Option<usize> {
    let first = *input.as_bytes().get(start)?;
    match first {
        b'"' => Some(scan_json_string(input, start).unwrap_or(input.len())),
        b'{' | b'[' => {
            let mut depth = 0usize;
            let mut index = start;
            let bytes = input.as_bytes();
            while index < bytes.len() {
                match bytes[index] {
                    b'"' => {
                        index = scan_json_string(input, index).unwrap_or(input.len());
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            return Some(index + 1);
                        }
                    }
                    _ => {}
                }
                let ch = input[index..].chars().next().expect("valid character boundary");
                index += ch.len_utf8();
            }
            Some(input.len())
        }
        _ => {
            for literal in ["true", "false", "null"] {
                if let Some(rest) = input[start..].strip_prefix(literal)
                    && rest.bytes().next().is_none_or(|b| b.is_ascii_whitespace() || matches!(b, b',' | b'}' | b']'))
                {
                    return Some(start + literal.len());
                }
            }
            if matches!(first, b'-' | b'0'..=b'9') {
                let mut end = start + 1;
                let bytes = input.as_bytes();
                while end < bytes.len()
                    && !bytes[end].is_ascii_whitespace()
                    && !matches!(bytes[end], b',' | b'}' | b']')
                {
                    end += 1;
                }
                if serde_json::from_str::<f64>(&input[start..end]).is_ok() {
                    return Some(end);
                }
            }
            None
        }
    }
}

fn diagnostic_header_prefix(word: &str) -> Option<&str> {
    let start = word.find(|character: char| character.is_ascii_alphanumeric())?;
    let rest = &word[start..];
    let colon = rest.find(':')?;
    let key = rest[..colon].trim_matches(|character| character == '"' || character == '\'');
    if key.eq_ignore_ascii_case("authorization")
        || key.eq_ignore_ascii_case("cookie")
        || key.eq_ignore_ascii_case("set-cookie")
    {
        Some(&word[..start + colon + 1])
    } else {
        None
    }
}

fn is_already_redacted_token(value: &str) -> bool {
    let trimmed = value.trim_end_matches([',', ';', '}', ']', ')']);
    let unquoted = trimmed
        .strip_prefix('"')
        .and_then(|inner| inner.strip_suffix('"'))
        .or_else(|| trimmed.strip_prefix('\'').and_then(|inner| inner.strip_suffix('\'')))
        .unwrap_or(trimmed);
    unquoted == "[REDACTED]"
}

fn redact_sensitive_assignment(word: &str, next: Option<&str>) -> Option<(String, usize, Option<char>, bool)> {
    let mut output = String::new();
    let mut copied = 0;
    let mut segment_start = 0;
    let mut pos = 0;
    let mut changed = false;

    while pos < word.len() {
        let ch = word[pos..].chars().next().expect("valid character boundary");
        let ch_len = ch.len_utf8();
        if matches!(ch, ',' | ';' | '{' | '}' | '[' | ']' | '(' | ')') {
            pos += ch_len;
            segment_start = pos;
            continue;
        }
        if !matches!(ch, '=' | ':') {
            pos += ch_len;
            continue;
        }

        let delim_end = pos + ch_len;
        let key = normalized_sensitive_key(&word[segment_start..pos]);
        if !is_sensitive_key(&key) {
            pos = delim_end;
            segment_start = delim_end;
            continue;
        }

        let value = &word[delim_end..];
        if value.is_empty() {
            if next.is_some_and(is_already_redacted_token) {
                return None;
            }
            output.push_str(&word[copied..delim_end]);
            output.push_str("[REDACTED]");
            return Some((output, 1, None, true));
        }

        if let Some(quote) = value.chars().next().filter(|quote| matches!(*quote, '"' | '\'')) {
            let after_open = &value[quote.len_utf8()..];
            let Some(close_rel) = after_open.find(quote) else {
                output.push_str(&word[copied..delim_end]);
                output.push_str("[REDACTED]");
                return Some((output, 1, Some(quote), false));
            };
            let quoted_end = delim_end + quote.len_utf8() + close_rel + quote.len_utf8();
            if is_already_redacted_token(&word[delim_end..quoted_end]) {
                pos = quoted_end;
                segment_start = quoted_end;
                continue;
            }
            if quoted_end == word.len() {
                output.push_str(&word[copied..delim_end]);
                output.push_str("[REDACTED]");
                return Some((output, 1, None, false));
            }
            output.push_str(&word[copied..delim_end]);
            output.push_str("[REDACTED]");
            copied = quoted_end;
            pos = quoted_end;
            segment_start = quoted_end;
            changed = true;
            continue;
        }

        let scheme_value = value.trim_matches(|character: char| !character.is_ascii_alphanumeric());
        if auth_scheme(scheme_value).is_some() {
            output.push_str(&word[copied..delim_end]);
            output.push_str("[REDACTED]");
            return Some((output, 1, None, true));
        }

        if let Some(sep_rel) = value
            .char_indices()
            .find(|(idx, c)| matches!(c, ',' | ';') && value[*idx + c.len_utf8()..].contains(['=', ':']))
            .map(|(idx, _)| idx)
        {
            let value_end = delim_end + sep_rel;
            if !is_already_redacted_token(&word[delim_end..value_end]) {
                output.push_str(&word[copied..delim_end]);
                output.push_str("[REDACTED]");
                copied = value_end;
                changed = true;
            }
            pos = value_end;
            segment_start = value_end;
            continue;
        }

        if is_already_redacted_token(value) {
            return if changed {
                output.push_str(&word[copied..]);
                Some((output, 1, None, false))
            } else {
                None
            };
        }

        output.push_str(&word[copied..delim_end]);
        output.push_str("[REDACTED]");
        return Some((output, 1, None, false));
    }

    if changed {
        output.push_str(&word[copied..]);
        return Some((output, 1, None, false));
    }

    let key = normalized_sensitive_key(&word[segment_start..]);
    if !is_sensitive_key(&key) {
        return None;
    }
    let value_token = next?;
    let delimiter = value_token.chars().next().filter(|character| matches!(*character, '=' | ':'))?;
    let value = &value_token[delimiter.len_utf8()..];
    let open_quote = value
        .chars()
        .next()
        .filter(|quote| matches!(*quote, '"' | '\''))
        .filter(|quote| !value[quote.len_utf8()..].contains(*quote));
    let scheme_value = value.trim_matches(|character: char| !character.is_ascii_alphanumeric());
    let (consumed, skip_value) = if value.is_empty() {
        (2, true)
    } else if auth_scheme(scheme_value).is_some() {
        (1, true)
    } else {
        (2, false)
    };
    Some((format!("{word}{delimiter}[REDACTED]"), consumed, open_quote, skip_value))
}

fn normalized_sensitive_key(key: &str) -> String {
    key.trim_matches(|character: char| !character.is_ascii_alphanumeric())
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|character| character.to_ascii_lowercase())
        .collect()
}

fn skip_credential_value(words: &[&str], mut index: usize) -> usize {
    if words.get(index).is_some_and(|word| auth_scheme(word).is_some()) {
        index += 1;
    }
    let Some(word) = words.get(index) else { return index };
    let quote = word.chars().next().filter(|quote| matches!(quote, '"' | '\''));
    if let Some(quote) = quote.filter(|quote| !word[quote.len_utf8()..].contains(*quote)) {
        while let Some(word) = words.get(index) {
            let closes_quote = word.contains(quote);
            index += 1;
            if closes_quote {
                break;
            }
        }
    } else {
        index += 1;
    }
    index
}

fn auth_scheme(word: &str) -> Option<&'static str> {
    let token = word.trim_matches(|character: char| !character.is_ascii_alphanumeric());
    if token.eq_ignore_ascii_case("bearer") {
        Some("Bearer")
    } else if token.eq_ignore_ascii_case("basic") {
        Some("Basic")
    } else {
        None
    }
}

const URL_SCHEMES: [&str; 4] = ["https://", "http://", "wss://", "ws://"];

fn has_url_scheme_at(input: &str, index: usize) -> bool {
    let Some(rest) = input.as_bytes().get(index..) else { return false };
    URL_SCHEMES
        .iter()
        .any(|scheme| rest.len() >= scheme.len() && rest[..scheme.len()].eq_ignore_ascii_case(scheme.as_bytes()))
}

fn redact_urls(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut cursor = 0;
    while let Some((start, _)) = next_url(input, cursor) {
        let mut end = scan_url_end(input, start);
        while end > start && matches!(input.as_bytes()[end - 1], b',' | b';') {
            end -= 1;
        }
        output.push_str(&input[cursor..start]);
        output.push_str(&strip_url_secrets(&input[start..end]));
        cursor = end;
    }
    output.push_str(&input[cursor..]);
    output
}

fn scan_url_end(input: &str, start: usize) -> usize {
    let mut seen_query_or_fragment = false;
    for (offset, character) in input[start..].char_indices() {
        if offset == 0 {
            continue;
        }
        if matches!(character, '?' | '#') {
            seen_query_or_fragment = true;
        }
        if character.is_whitespace() || matches!(character, '"' | '\'' | ')' | ']' | '}' | '<' | '>') {
            return start + offset;
        }
        if matches!(character, ',' | ';')
            && !seen_query_or_fragment
            && has_url_scheme_at(input, start + offset + character.len_utf8())
        {
            return start + offset;
        }
    }
    input.len()
}

fn next_url(input: &str, mut cursor: usize) -> Option<(usize, usize)> {
    loop {
        let (start, scheme_length) = URL_SCHEMES
            .iter()
            .filter_map(|scheme| {
                input
                    .as_bytes()
                    .get(cursor..)?
                    .windows(scheme.len())
                    .position(|candidate| candidate.eq_ignore_ascii_case(scheme.as_bytes()))
                    .map(|offset| (cursor + offset, scheme.len()))
            })
            .min_by_key(|(start, _)| *start)?;
        let boundary = input[..start]
            .chars()
            .next_back()
            .is_none_or(|character| !character.is_ascii_alphanumeric() && !matches!(character, '+' | '-' | '.'));
        if boundary {
            return Some((start, scheme_length));
        }
        cursor = start + 1;
    }
}

fn strip_url_secrets(url: &str) -> String {
    let Some(scheme_end) = url.find("://") else { return url.to_owned() };
    let authority_start = scheme_end + 3;
    let authority_end =
        url[authority_start..].find(['/', '?', '#']).map_or(url.len(), |offset| authority_start + offset);
    let authority = &url[authority_start..authority_end];
    let safe_authority = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    let path_end = url[authority_end..].find(['?', '#']).map_or(url.len(), |offset| authority_end + offset);
    format!("{}://{}{}", &url[..scheme_end], safe_authority, &url[authority_end..path_end])
}

fn redact_jwts(input: &str) -> String {
    let mut output = String::new();
    let mut cursor = 0;
    let mut index = 0;
    while index < input.len() {
        let character = input[index..].chars().next().expect("valid character boundary");
        if !is_jwt_character(character) {
            index += character.len_utf8();
            continue;
        }
        let start = index;
        while index < input.len() {
            let character = input[index..].chars().next().expect("valid character boundary");
            if !is_jwt_character(character) {
                break;
            }
            index += character.len_utf8();
        }
        let token = &input[start..index];
        let candidate = token.trim_end_matches('.');
        if is_jwt(candidate) {
            let candidate_end = start + candidate.len();
            output.push_str(&input[cursor..start]);
            output.push_str("[REDACTED]");
            output.push_str(&input[candidate_end..index]);
            cursor = index;
        }
    }
    output.push_str(&input[cursor..]);
    output
}

fn is_jwt_character(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
}

fn is_jwt(token: &str) -> bool {
    use base64::Engine as _;

    let mut parts = token.split('.');
    let (Some(header), Some(payload), Some(signature)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    if parts.next().is_some() || header.is_empty() || payload.is_empty() || signature.is_empty() {
        return false;
    }
    let Ok(decoded) = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(header) else { return false };
    serde_json::from_slice::<Value>(&decoded)
        .ok()
        .and_then(|header| header.get("alg").and_then(Value::as_str).map(str::to_owned))
        .is_some()
}

fn redact_emails(input: &str) -> String {
    let mut output = String::new();
    let mut cursor = 0;
    let mut search = 0;
    while search < input.len() {
        let Some(offset) = input[search..].find('@') else { break };
        let at = search + offset;
        let local_start =
            input[..at].rfind(|character: char| !is_email_local_character(character)).map_or(0, |index| index + 1);
        let mut domain_end = input[at + 1..]
            .find(|character: char| !character.is_ascii_alphanumeric() && !matches!(character, '.' | '-'))
            .map_or(input.len(), |offset| at + 1 + offset);
        while domain_end > at + 1 && input.as_bytes()[domain_end - 1] == b'.' {
            domain_end -= 1;
        }
        let local = &input[local_start..at];
        let domain = &input[at + 1..domain_end];
        let valid = !local.is_empty()
            && !local.starts_with('.')
            && !local.ends_with('.')
            && domain.contains('.')
            && !domain.starts_with('.')
            && !domain.ends_with('.')
            && domain.split('.').all(|part| !part.is_empty());
        if valid {
            output.push_str(&input[cursor..local_start]);
            output.push_str("[REDACTED]");
            cursor = domain_end;
            search = domain_end;
        } else {
            search = at + 1;
        }
    }
    output.push_str(&input[cursor..]);
    output
}

fn is_email_local_character(character: char) -> bool {
    character.is_ascii_alphanumeric() || ".!#$%&'*+/=?^_`{|}~-".contains(character)
}

fn is_sensitive_key(key: &str) -> bool {
    ["token", "password", "secret", "apikey", "authorization", "cookie"].iter().any(|needle| key.contains(needle))
}

#[cfg(test)]
mod tests {
    use super::redact_diagnostic;

    #[test]
    fn diagnostic_redaction_strips_url_credentials_and_preserves_safe_diagnostics() {
        let quoted_url = r#"GET "https://alice:private@example.test:8443/path?token=query-secret#fragment""#;
        assert_eq!(redact_diagnostic(quoted_url), r#"GET "https://example.test:8443/path""#,);

        let parenthesized_wss = "(wss://admin.example.com:8443/ws?ticket=private#fragment)";
        assert_eq!(redact_diagnostic(parenthesized_wss), "(wss://admin.example.com:8443/ws)",);

        let websocket_url = "ws://alice:private@example.test:8443/path?token=query-secret#fragment";
        assert_eq!(redact_diagnostic(websocket_url), "ws://example.test:8443/path");

        let uppercase_https = "HTTPS://alice:private@example.test:8443/path?token=query-secret#fragment";
        assert_eq!(redact_diagnostic(uppercase_https), "HTTPS://example.test:8443/path");

        let safe_diagnostics = "workadventure-1.2.3 1.25.3-hotfix admin.example.com:443";
        assert_eq!(redact_diagnostic(safe_diagnostics), safe_diagnostics);

        let comma_query_url = "https://host/p?a=1,secret=2";
        assert_eq!(redact_diagnostic(comma_query_url), "https://host/p");

        let semicolon_userinfo_url = "https://u:p;q@host/p";
        assert_eq!(redact_diagnostic(semicolon_userinfo_url), "https://host/p");
    }

    #[test]
    fn diagnostic_redaction_removes_basic_cookie_and_assignment_secrets() {
        let cases: &[(&str, &[&str])] = &[
            ("Authorization: Basic dXNlcjpwYXNz", &["dXNlcjpwYXNz"]),
            ("Cookie: sid=private; refresh=refresh-secret", &["private", "refresh-secret"]),
            ("Set-Cookie: sid=private; refresh=refresh-secret; Path=/", &["private", "refresh-secret"]),
            ("api_key=phc_private", &["phc_private"]),
            ("password = hunter2", &["hunter2"]),
            ("password =hunter2", &["hunter2"]),
            ("apiKey=ak-secret", &["ak-secret"]),
            ("\"Bearer quoted-secret\"", &["quoted-secret"]),
            ("password: colon-secret", &["colon-secret"]),
            ("error:token=secret-123", &["secret-123"]),
            (r#"{"user":"alice","access_token":"secret-123"}"#, &["secret-123"]),
            (
                "jwt eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJ1In0.signature",
                &["eyJhbGciOiJIUzI1NiJ9", "eyJzdWIiOiJ1In0", "signature"],
            ),
        ];

        for (input, secrets) in cases {
            let sanitized = redact_diagnostic(input);
            for secret in *secrets {
                assert!(!sanitized.contains(secret), "diagnostic leaked {secret}: {sanitized}");
            }
        }

        let compact_json = redact_diagnostic(r#"{"user":"alice","access_token":"secret-123"}"#);
        assert!(compact_json.contains("\"user\":\"alice\""), "non-secret JSON field lost: {compact_json}");

        let colon_prefixed = redact_diagnostic("error:token=secret-123");
        assert!(colon_prefixed.starts_with("error:token="), "prefix lost: {colon_prefixed}");
    }
}

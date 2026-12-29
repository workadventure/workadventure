use serde_json::Value;

/// RFC 6902 compares numbers by value, including inside containers. Converting every
/// integer to f64 would make distinct integers above 2^53 compare equal.
pub fn equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(a), Value::Number(b)) if a.is_f64() != b.is_f64() => {
            let (float, integer) = if a.is_f64() { (a, b) } else { (b, a) };
            let exact = integer.as_i64().map(i128::from).or_else(|| integer.as_u64().map(i128::from));
            float.as_f64().is_some_and(|n| n.fract() == 0.0 && Some(n as i128) == exact)
        }
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(x, y)| equal(x, y)),
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len() && a.iter().all(|(k, x)| b.get(k).is_some_and(|y| equal(x, y)))
        }
        _ => left == right,
    }
}

/// Browser writes use JSON.stringify, including for numbers nested inside arrays and objects.
/// Preserve integer precision and the source key order when serializing map data.
pub fn stringify(value: &Value) -> String {
    use serde::Serialize;
    let mut output = Vec::new();
    value
        .serialize(&mut serde_json::Serializer::with_formatter(&mut output, BrowserNumbers))
        .expect("JSON values serialize into a byte buffer");
    String::from_utf8(output).expect("JSON is UTF-8")
}

struct BrowserNumbers;

impl serde_json::ser::Formatter for BrowserNumbers {
    fn write_f64<W: std::io::Write + ?Sized>(&mut self, writer: &mut W, number: f64) -> std::io::Result<()> {
        if number == 0.0 {
            writer.write_all(b"0")
        } else if (1e-6..1e21).contains(&number.abs()) {
            write!(writer, "{number}")
        } else if number.abs() >= 1e21 {
            let exponent = format!("{number:e}");
            writer.write_all(exponent.replace('e', "e+").as_bytes())
        } else {
            write!(writer, "{number:e}")
        }
    }
}

/// As in GameRoom, retain the result of JSON.parse followed by JSON.stringify.
/// The live event keeps its original JSON, including whitespace and duplicate fields.
pub fn item_snapshot(input: &str) -> Option<String> {
    match serde_json::from_str(input) {
        Ok(value) => Some(stringify(&value)),
        Err(_) => {
            // Valid JSON can contain numbers outside f64, escaped lone surrogates or
            // deeper nesting than Value supports. Validate before handling these cases.
            serde_json::from_str::<serde::de::IgnoredAny>(input).ok()?;
            let normalized = replace_overflowing_numbers(input);
            Some(serde_json::from_str(&normalized).map_or_else(|_| normalized.into_owned(), |v| stringify(&v)))
        }
    }
}

// Only run on already validated JSON. Skip quoted strings, including their escapes.
// JavaScript parses an overflowing number as infinity and stringifies it as null.
fn replace_overflowing_numbers(input: &str) -> std::borrow::Cow<'_, str> {
    use std::sync::LazyLock;
    static TOKENS: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r#""(?:[^"\\]|\\.)*"|-?[0-9][0-9.eE+-]*"#).expect("JSON string or number"));
    TOKENS.replace_all(input, |captures: &regex::Captures<'_>| {
        let token = &captures[0];
        if !token.starts_with('"') && token.parse::<f64>().is_ok_and(f64::is_infinite) {
            "null".to_owned()
        } else {
            token.to_owned()
        }
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_valid_item_states_are_replayed_and_overflow_does_not_change_strings() {
        let input = r#"{"value":1e400,"nested":[-1e999,"say \"1e400\""]}"#;
        let expected = r#"{"value":null,"nested":[null,"say \"1e400\""]}"#;
        assert_eq!(super::item_snapshot(input).as_deref(), Some(expected));
        assert_eq!(super::item_snapshot("[1e400,]"), None);
        assert_eq!(super::item_snapshot(r#""\ud800""#).as_deref(), Some(r#""\ud800""#));
    }

    #[test]
    fn browser_numbers_switch_to_exponents_at_the_javascript_boundaries() {
        let values = serde_json::json!([-0.0, 1.0, 0.000001, 1e-7, 1e20, -1e21, 9007199254740993u64]);
        assert_eq!(super::stringify(&values), "[0,1,0.000001,1e-7,100000000000000000000,-1e+21,9007199254740993]");
    }
}

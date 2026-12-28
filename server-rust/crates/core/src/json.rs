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

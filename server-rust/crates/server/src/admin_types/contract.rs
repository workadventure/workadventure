use super::{map_answer, room_access_answer};
use serde::Deserialize;
use serde_json::Value;
use std::io::BufRead;

#[derive(Deserialize)]
struct Case {
    endpoint: String,
    label: String,
    input: Value,
    expected: Option<Value>,
}

#[test]
#[ignore = "requires WA_ADMIN_MATRIX from tools/admin-contract.ts"]
fn admin_contract_matches_pusher() {
    let file = std::fs::File::open(std::env::var("WA_ADMIN_MATRIX").unwrap()).unwrap();
    let mut failures = Vec::new();
    let mut counts = [0; 2];
    for line in std::io::BufReader::new(file).lines() {
        let Case { endpoint, label, input, expected } = serde_json::from_str(&line.unwrap()).unwrap();
        let actual = match endpoint.as_str() {
            "map" => {
                counts[0] += 1;
                map_answer(&input)
            }
            "access" => {
                counts[1] += 1;
                room_access_answer(&input)
            }
            _ => panic!("unknown endpoint {endpoint}"),
        };
        if actual != expected {
            failures.push(format!("{endpoint}/{label}"));
        }
    }
    println!("Admin cases: {} map, {} access", counts[0], counts[1]);
    assert!(counts.iter().all(|n| *n > 0));
    assert!(failures.is_empty(), "mismatches: {failures:?}");
}

use qoin_vector_engine::{decide, EngineConfig, ForceObservation};
use serde::Deserialize;
use std::io::{self, Read};

#[derive(Deserialize)]
struct DecisionCase {
    input: ForceObservation,
    config: EngineConfig,
    has_open_position: bool,
}

fn main() {
    let mut payload = String::new();
    io::stdin()
        .read_to_string(&mut payload)
        .expect("read decision cases");
    let cases: Vec<DecisionCase> = serde_json::from_str(&payload).expect("parse decision cases");
    let results: Vec<serde_json::Value> = cases
        .into_iter()
        .map(
            |case| match decide(case.input, &case.config, case.has_open_position) {
                Ok(signal) => serde_json::json!({"ok": true, "signal": signal}),
                Err(error) => serde_json::json!({"ok": false, "error": error.to_string()}),
            },
        )
        .collect();
    println!(
        "{}",
        serde_json::to_string(&results).expect("serialize decision results")
    );
}

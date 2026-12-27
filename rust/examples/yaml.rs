//! For tests/contract/yaml_check.py: a JSON list of texts parsed (`read`), or of values written (`write`).
use serde_json::{Value, json};
fn main() {
    let all: Vec<Value> = serde_json::from_reader(std::io::stdin()).unwrap();
    let read = std::env::args().nth(1).as_deref() == Some("read");
    let out: Vec<Value> = all.iter().map(|v| if read {
        llmselfbot::yaml::parse(v.as_str().unwrap()).unwrap_or_else(|e| json!({ "ERROR": e }))
    } else { llmselfbot::yaml::dump(v, false).into() }).collect();
    println!("{}", Value::Array(out));
}

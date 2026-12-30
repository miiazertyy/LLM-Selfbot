//! For tests/contract/start_check.py: the data folder made ready, as when the app starts, and what is said about it.
use llmselfbot::{paths::Paths, start};
fn main() { start::begin(&Paths::find(), &|line| println!("{line}")).unwrap() }

//! LLM-Selfbot in Rust, as far as it is (docs/RUST_PORT.md). It stands in front of the Python app: what is here answers,
//! and everything else goes to Python as it came.
pub mod accounts;
pub mod adding;
pub mod address;
pub mod ai;
pub mod appearance;
pub mod apptools;
pub mod ask;
pub mod calls;
pub mod captions;
pub mod careful;
pub mod cards;
pub mod cast;
pub mod clock;
pub mod config;
pub mod convert;
pub mod db;
pub mod dice;
pub mod engine;
pub mod env;
pub mod exports;
pub mod from_chats;
pub mod gallery;
pub mod health;
pub mod hours;
pub mod http;
pub mod ipc;
pub mod keys;
pub mod left;
pub mod link;
pub mod local;
pub mod logs;
pub mod looks;
pub mod manner;
pub mod memory;
pub mod minecraft;
pub mod models;
pub mod onboard;
pub mod own;
pub mod paths;
pub mod people;
pub mod prefs;
pub mod personas;
pub mod pictures;
pub mod providers;
pub mod proxy;
pub mod py;
pub mod reply;
pub mod settings_io;
pub mod slots;
pub mod sound;
pub mod speech;
pub mod stats;
pub mod summary;
pub mod tasks;
pub mod ui;
pub mod usage;
pub mod videos;
#[cfg(feature = "voice")]
pub mod voice;
pub mod web;
pub mod workers;
pub mod yaml;

/// A release's number is put in when it is built; without one this is honestly a development build (app/version.py).
/// The Python half says its own as it starts this one.
pub static VERSION: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| std::env::var("LLMSELFBOT_VERSION").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| option_env!("LLMSELFBOT_VERSION").unwrap_or("0.0.0-dev").into()));

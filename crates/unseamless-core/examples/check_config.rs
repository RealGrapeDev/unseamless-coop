//! Check a config file with the mod's own parser, without starting the game:
//!
//! ```text
//! cargo run -p unseamless-core --example check_config -- <path>\unseamless-coop\unseamless_coop.toml
//! ```
//!
//! Prints what the mod would run with (never the password itself) and every warning the loader
//! would log. Exit code 1 when the file is missing or malformed, or when a start-up guard would
//! close the game (a too-short password).

use unseamless_core::config::{Config, MIN_PASSWORD_LEN};

fn main() {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: check_config <path to unseamless_coop.toml>");
        std::process::exit(2);
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("cannot read {path}: {e}");
            std::process::exit(1);
        }
    };
    let (config, warnings) = match Config::from_toml_str(&text) {
        Ok(parsed) => parsed,
        Err(e) => {
            eprintln!("malformed config (the mod would fall back to its defaults): {e}");
            std::process::exit(1);
        }
    };
    println!("save file extension: {}", config.save.file_extension);
    println!("co-op password: {}", if config.password_is_valid() { "set, long enough" } else { "MISSING OR TOO SHORT" });
    println!("overlay: {}", if config.debug.overlay { "on" } else { "off" });
    println!("logging: {} (level {:?})", if config.debug.enabled { "on" } else { "off" }, config.debug.level);
    println!("max players: {}", config.session.max_players);
    for w in &warnings {
        println!("warning: {w}");
    }
    if !config.password_is_valid() {
        eprintln!("the mod would close the game: the co-op password needs at least {MIN_PASSWORD_LEN} characters");
        std::process::exit(1);
    }
}

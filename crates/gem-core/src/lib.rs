#![forbid(unsafe_code)]

//! Core Dota 2 replay parsing engine for gem.

pub mod binary;
pub mod collectors;
pub mod post_parse;
pub mod proto;
pub mod replay;
pub mod schema;
pub mod state;
pub mod world;

/// Returns the version of the Rust replay engine crate.
pub fn engine_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::engine_version;

    #[test]
    fn engine_version_matches_package_version() {
        let version = engine_version();
        assert!(!version.is_empty());
        assert_eq!(version, env!("CARGO_PKG_VERSION"));
    }
}

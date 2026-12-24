pub mod input;
pub mod runtime;
pub mod sc;
pub mod security;
pub mod verse;

pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

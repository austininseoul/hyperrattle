#![forbid(unsafe_code)]

pub fn server_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

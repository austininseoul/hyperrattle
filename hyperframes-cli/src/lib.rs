//! The `hyperframes` command line (alias `hyperrattle`) and its MCP server.

#![forbid(unsafe_code)]

pub mod blocks;
pub mod cli;
pub mod commands;
pub mod mcp;
pub mod output;

pub use cli::main_entry;

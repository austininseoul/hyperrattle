//! One result shape for every command, printed as text or as a single JSON document.

use std::io::Write;
use std::process::ExitCode;

use hyperframes_server::HfError;
use serde_json::{Map, Value, json};

/// Bad arguments; a failed command exits with 1.
pub const EXIT_USAGE: u8 = 2;

pub type CmdResult = Result<Report, HfError>;

/// What a command prints. `json` must be an object.
#[derive(Debug, Default)]
pub struct Report {
    pub json: Map<String, Value>,
    pub text: String,
    /// The command ran but its verdict is negative, such as lint errors.
    pub failed: bool,
}

impl Report {
    pub fn new(json: Value, text: impl Into<String>) -> Self {
        let json = match json {
            Value::Object(m) => m,
            other => Map::from_iter([("result".to_string(), other)]),
        };
        Self { json, text: text.into(), failed: false }
    }

    #[must_use]
    pub fn failed_if(mut self, failed: bool) -> Self {
        self.failed = failed;
        self
    }
}

pub fn usage_error(message: impl Into<String>) -> HfError {
    HfError::new("usage_error", message)
}

pub fn emit(result: CmdResult, json: bool) -> ExitCode {
    match result {
        Ok(report) => {
            if json {
                let mut body = report.json;
                body.insert("ok".to_string(), Value::Bool(!report.failed));
                print_json(body);
            } else if !report.text.is_empty() {
                print_line(&report.text);
            }
            ExitCode::from(u8::from(report.failed))
        }
        Err(e) => {
            let code = if e.code == "usage_error" { EXIT_USAGE } else { 1 };
            if json {
                print_json(Map::from_iter([("ok".to_string(), Value::Bool(false)), ("error".to_string(), json!(e))]));
            } else {
                eprintln!("error: {} [{}]", e.message, e.code);
                if let Some(hint) = &e.hint {
                    eprintln!("  hint: {hint}");
                }
            }
            ExitCode::from(code)
        }
    }
}

pub fn print_json(mut body: Map<String, Value>) {
    body.insert("_meta".to_string(), json!({ "version": env!("CARGO_PKG_VERSION") }));
    print_line(&Value::Object(body).to_string());
}

/// Ignores a closed pipe: `hyperframes effects | head` must not panic.
pub fn print_line(text: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{text}").and_then(|()| out.flush());
}

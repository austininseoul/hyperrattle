//! One result shape for every command, printed as text or as a single JSON document.

use std::io::{self, ErrorKind, Write};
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
    /// Adds the `warnings` of the payload to the text, so that no command can forget them.
    pub fn new(json: Value, text: impl Into<String>) -> Self {
        let json = match json {
            Value::Object(m) => m,
            other => Map::from_iter([("result".to_string(), other)]),
        };
        let mut text = text.into();
        for warning in json.get("warnings").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
            text.push_str(&format!("\nwarning: {warning}"));
        }
        Self { json, text, failed: false }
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
    let (code, written) = match result {
        Ok(report) => {
            let written = if json {
                let mut body = report.json;
                body.insert("ok".to_string(), Value::Bool(!report.failed));
                print_json(body)
            } else if !report.text.is_empty() {
                print_line(&report.text)
            } else {
                Ok(())
            };
            (u8::from(report.failed), written)
        }
        Err(e) => {
            let code = if e.code == "usage_error" { EXIT_USAGE } else { 1 };
            let written = if json {
                print_json(Map::from_iter([("ok".to_string(), Value::Bool(false)), ("error".to_string(), json!(e))]))
            } else {
                eprintln!("error: {} [{}]", e.message, e.code);
                if let Some(hint) = &e.hint {
                    eprintln!("  hint: {hint}");
                }
                Ok(())
            };
            (code, written)
        }
    };
    exit_code(code, written)
}

/// Lost output is a failure even if the command itself succeeded.
pub fn exit_code(code: u8, written: io::Result<()>) -> ExitCode {
    match written {
        Err(e) if e.kind() != ErrorKind::BrokenPipe => {
            eprintln!("error: cannot write to stdout: {e}");
            ExitCode::from(code.max(1))
        }
        _ => ExitCode::from(code),
    }
}

pub fn print_json(mut body: Map<String, Value>) -> io::Result<()> {
    body.insert("_meta".to_string(), json!({ "version": env!("CARGO_PKG_VERSION") }));
    print_line(&Value::Object(body).to_string())
}

/// A closed pipe is no error: the reader of `hyperframes effects | head` has all it wants.
pub fn print_line(text: &str) -> io::Result<()> {
    let mut out = io::stdout().lock();
    match writeln!(out, "{text}").and_then(|()| out.flush()) {
        Err(e) if e.kind() == ErrorKind::BrokenPipe => Ok(()),
        written => written,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_shows_the_warnings_of_any_payload() {
        assert_eq!(Report::new(json!({ "warnings": ["a", "b"] }), "Done").text, "Done\nwarning: a\nwarning: b");
        assert_eq!(Report::new(json!({}), "Done").text, "Done");
    }
}

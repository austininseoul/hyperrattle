//! Lightweight opt-in render profiler.
//!
//! Set `RATTLEFX_PROFILE=1` to print a per-stage timing breakdown (layer sources, every effect,
//! 2D warps, layer styles, blending, 3D bins) to stderr. When disabled, scopes cost one relaxed
//! atomic load and never allocate.

use std::sync::OnceLock;
use std::time::Instant;

fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("RATTLEFX_PROFILE").is_ok_and(|v| !v.is_empty() && v != "0"))
}

/// A timing scope that reports its wall-clock duration on drop when profiling is enabled.
pub struct Scope {
    start: Option<(Instant, String)>,
}

/// Starts a profiling scope; `label` is only evaluated when profiling is enabled.
pub fn scope(label: impl FnOnce() -> String) -> Scope {
    if enabled() {
        Scope { start: Some((Instant::now(), label())) }
    } else {
        Scope { start: None }
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        if let Some((t0, label)) = self.start.take() {
            eprintln!("[profile] {:>9.2} ms  {}", t0.elapsed().as_secs_f64() * 1000.0, label);
        }
    }
}

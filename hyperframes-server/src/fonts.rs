//! Fonts of the project.

use std::env;
use std::path::Path;

use rattlefx_engine::text::global_font_library;

/// Loads `assets/fonts` next to the project file `path`, or in it if it is a directory.
///
/// The engine loads its fonts once per process, relative to the working directory, and draws text
/// with a pixel font if it finds none. So this must run before the first text is drawn, and while
/// no other thread uses relative paths. Without project fonts the engine's own search applies.
pub fn load_project_fonts(path: &Path) {
    let dir = if path.is_dir() { Some(path) } else { path.parent().filter(|p| !p.as_os_str().is_empty()) };
    let Some(dir) = dir.filter(|d| {
        d.join("assets/fonts").is_dir() || d.join("Fonts").is_dir() || d.join("fonts").is_dir()
    }) else {
        return;
    };
    let Ok(cwd) = env::current_dir() else { return };
    if env::set_current_dir(dir).is_ok() {
        global_font_library();
        if let Err(e) = env::set_current_dir(&cwd) {
            eprintln!("warning: cannot return to {}: {e}", cwd.display());
        }
    }
}

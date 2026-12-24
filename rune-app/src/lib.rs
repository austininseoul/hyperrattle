//! RattleFX Desktop & Web Studio Application (built with the Rune GPU UI framework).

#![forbid(unsafe_code)]

use rune::{App, AppSpec, ColorScheme};

pub mod app;
pub mod dialogs;
pub mod hyperframes;
pub mod keymap;
pub mod panels;
pub mod render;
pub mod scenes;
pub mod shell;
pub mod state;
pub mod tools;
pub mod ui;
pub mod widgets;

pub use state::AppState;

fn init() -> AppState {
    AppState::new(rune::is_headless())
}

/// Starts the RattleFX studio application.
#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen(start))]
pub fn start() {
    rune::set_app_id("dev.rattlefx.studio");
    let spec = AppSpec::<AppState> {
        min_size: Some((1080.0, 680.0)),
        on_key: Some(keymap::on_key),
        poll: Some(AppState::poll),
        scenes: scenes::all(),
        ..AppSpec::new("RattleFX", (1440.0, 900.0), init, shell::view)
    };
    let app = App::new(spec).color_scheme(ColorScheme::Dark);
    #[cfg(not(target_arch = "wasm32"))]
    let app = app.on_open_files(|st, paths, tx| {
        let html = paths.iter().find(|p| {
            p.extension().is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"))
        });
        if let Some(path) = html {
            st.open_hyperframes_path(path.clone(), tx);
        }
    });
    app.run();
}

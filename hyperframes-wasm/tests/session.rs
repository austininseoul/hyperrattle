//! End-to-end session behaviour through the real parser, compiler, patcher and compositor.

use hyperframes_wasm::session::Session;
use rattlefx_engine::export::{decode_image_bytes, encode_png};
use rattlefx_engine::model::ImageF32;
use serde_json::json;

const HTML: &str = r##"<!doctype html>
<html><body>
<div id="stage" data-composition-id="main" data-width="320" data-height="180" data-duration="4" data-fps="30" style="background:#102030">
  <div id="box" data-kind="shape" data-start="0" data-duration="4" data-track-index="0" style="position:absolute;left:40px;top:30px;width:120px;height:80px;background:#ff8040;opacity:0.5"></div>
  <img id="pic" src="logo.png" data-start="0" data-duration="4" data-track-index="1" style="position:absolute;left:200px;top:40px;width:64px;height:64px">
</div>
</body></html>
"##;

fn session() -> Session {
    Session::new(HTML).unwrap()
}

fn move_box(x: f64) -> String {
    json!({ "op": "set_transform", "element_id": "box", "x": x }).to_string()
}

fn box_x(s: &Session) -> f64 {
    s.document().elements.iter().find(|e| e.id == "box").unwrap().rect.x
}

#[test]
fn a_drag_is_one_undo_step_and_undo_ends_it() {
    let mut s = session();
    for x in [50.0, 60.0, 70.0] {
        s.apply_patches_json(&move_box(x), "drag").unwrap();
    }
    assert_eq!(box_x(&s), 70.0);
    assert!(s.undo().unwrap());
    assert_eq!(s.html(), HTML);
    assert!(!s.can_undo());
    assert!(s.redo().unwrap());
    assert_eq!(box_x(&s), 70.0);

    // Same key after an undo/redo is a new gesture.
    s.apply_patches_json(&move_box(90.0), "drag").unwrap();
    assert!(s.undo().unwrap());
    assert_eq!(box_x(&s), 70.0);
}

#[test]
fn empty_keys_never_merge_and_history_is_capped() {
    let mut s = session();
    for i in 0..205 {
        s.apply_patches_json(&move_box(f64::from(i) + 1000.0), "").unwrap();
    }
    let mut undone = 0;
    while s.undo().unwrap() {
        undone += 1;
    }
    assert_eq!(undone, 200);
    assert_eq!(box_x(&s), 1004.0);
}

#[test]
fn a_failing_op_rolls_back_the_whole_batch() {
    let mut s = session();
    let revision = s.revision();
    let ops = json!([
        { "op": "set_transform", "element_id": "box", "x": 5.0 },
        { "op": "delete_element", "element_id": "missing" }
    ]);
    assert!(s.apply_patches_json(&ops.to_string(), "").is_err());
    assert!(s.apply_patches_json("{\"op\":\"nope\"}", "").is_err());
    assert_eq!((s.html(), s.revision(), s.can_undo()), (HTML, revision, false));
}

#[test]
fn html_that_does_not_parse_keeps_the_previous_state() {
    let mut s = session();
    assert!(s.set_html("", "").is_err());
    assert!(s.load("").is_err());
    assert_eq!(s.html(), HTML);
    assert!(!s.can_undo());
}

#[test]
fn edit_result_matches_the_studio_contract() {
    let result = session().edit_result().unwrap();
    assert_eq!(result["html"], HTML);
    assert_eq!(result["can_undo"], false);
    assert!(result["document"].get("raw_html").is_none());
    assert_eq!(result["document"]["elements"][0]["id"], "box");
}

#[test]
fn frames_match_png_export_pixels() {
    let mut s = session();
    let image = s.render_image(1.0, 0.5, false, false).unwrap();
    let decoded = decode_image_bytes(&encode_png(&image).unwrap()).unwrap();
    let frame = s.render_frame(1.0, 0.5, false, false).unwrap();
    assert_eq!((frame.width, frame.height), (160, 90));
    assert_eq!(frame.pixels, decoded.to_rgba8());
    // CSS colours reach the canvas unchanged: background #102030 at the corner.
    assert_eq!(frame.pixels[..4], [0x10, 0x20, 0x30, 255]);
}

#[test]
fn bypass_removes_effects_only() {
    let mut s = session();
    let plain = s.render_frame(1.0, 0.5, false, false).unwrap().pixels;
    let blur = json!({ "op": "add_effect", "element_id": "box",
        "effect": { "effect_id": "ec.stylize.glow", "params": { "glow_threshold": 0.0, "glow_intensity": 3.0 } } });
    s.apply_patches_json(&blur.to_string(), "").unwrap();
    assert_ne!(s.render_frame(1.0, 0.5, false, false).unwrap().pixels, plain);
    assert_eq!(s.render_frame(1.0, 0.5, false, true).unwrap().pixels, plain);
}

#[test]
fn assets_are_requested_until_registered_and_then_drawn() {
    let mut s = session();
    assert_eq!(s.missing_assets().into_iter().collect::<Vec<_>>(), ["logo.png"]);
    let before = s.render_frame(1.0, 1.0, false, false).unwrap().pixels;
    assert!(s.register_asset("logo.png", b"not an image").is_err());
    assert_eq!(s.missing_assets().len(), 1);
    let png = encode_png(&ImageF32::filled(8, 8, [0.0, 1.0, 0.0, 1.0])).unwrap();
    s.register_asset("logo.png", &png).unwrap();
    assert!(s.missing_assets().is_empty());
    assert!(!s.can_undo());
    let after = s.render_frame(1.0, 1.0, false, false).unwrap().pixels;
    let center = (72 * 320 + 232) * 4;
    assert_ne!(before[center..center + 4], after[center..center + 4]);
    assert_eq!(after[center..center + 4], [0, 255, 0, 255]);
}

#[test]
fn commands_accept_element_ids_and_make_one_undo_step() {
    let mut s = session();
    s.exec("effect.add", json!({ "layer": "box", "effectId": "ec.stylize.glow" })).unwrap();
    assert_eq!(s.document().elements[0].vfx_effects.len(), 1);
    assert!(s.undo().unwrap());
    assert_eq!(s.html(), HTML);
}

#[test]
fn commands_that_fail_or_only_query_change_nothing() {
    let mut s = session();
    let revision = s.revision();
    assert_eq!(s.exec("render.frame", json!({})).unwrap_err().code, "unavailable-command");
    assert_eq!(s.exec("effect.add", json!({ "layer": "box", "effectId": "nope" })).unwrap_err().code, "command-failed");
    let (list, unsynced) = s.exec("layer.list", json!({})).unwrap();
    assert!(!list.is_null());
    assert!(unsynced.is_empty(), "{unsynced:?}");
    assert_eq!((s.html(), s.revision(), s.can_undo()), (HTML, revision, false));
}

#[test]
fn presets_become_dialect_edits() {
    let mut s = session();
    s.apply_preset("box", "preset.text.fade_up_words").unwrap();
    let keys = &s.document().elements[0].keyframes;
    assert!(keys.iter().any(|k| k.property == "opacity" && k.time == 0.6 && k.value == json!(0.5)));
    assert!(keys.iter().any(|k| k.property == "y" && k.time == 0.0 && k.value == json!(66.0)));
    assert!(s.undo().unwrap());
    assert_eq!(s.html(), HTML);
    assert_eq!(s.apply_preset("missing", "preset.text.fade_up_words").unwrap_err().code, "unknown-element");
}

#[test]
fn exports_step_to_completion() {
    let mut s = session();
    assert_eq!(s.export_bytes("html", 30.0, 1.0).unwrap(), HTML.as_bytes());
    assert!(serde_json::from_slice::<serde_json::Value>(&s.export_bytes("ecproj", 30.0, 1.0).unwrap()).is_ok());
    assert!(s.export_bytes("lottie", 30.0, 1.0).unwrap().starts_with(b"PK"));

    assert_eq!(s.export_begin("png", 30.0, 0.5, 0.0, 0.0, 1.0).unwrap(), 1);
    assert_eq!(s.export_finish().unwrap_err().code, "export-incomplete");
    assert_eq!(s.export_step().unwrap(), 1);
    let png = decode_image_bytes(&s.export_finish().unwrap()).unwrap();
    assert_eq!(png.to_rgba8(), s.render_frame(1.0, 0.5, false, false).unwrap().pixels);

    s.export_begin("gif", 10.0, 0.25, 0.0, 0.5, 0.0).unwrap();
    s.export_cancel();
    assert_eq!(s.export_step().unwrap_err().code, "no-export");
}

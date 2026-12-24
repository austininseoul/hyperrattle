//! HyperRattle WebAssembly engine: HyperFrames HTML in, 32-bit float compositor frames and
//! encoded media out, with no server, no nested browser and no FFmpeg.

#![forbid(unsafe_code)]

pub mod bridge;
pub mod catalog;
pub mod export;
pub mod geometry;
pub mod outline;
pub mod session;
pub mod temporal;

use bridge::BridgeError;
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;

/// JavaScript view of [`session::Session`]. JSON crosses as strings; the shapes are in
/// `web-studio/src/core/types.ts`. Methods returning an edit result return `EditResult`.
#[wasm_bindgen(js_name = HyperRattleWasmSession)]
pub struct WasmSession {
    inner: session::Session,
    frame_size: (u32, u32),
}

fn js(error: BridgeError) -> JsError {
    JsError::new(&error.to_string())
}

#[wasm_bindgen(js_class = HyperRattleWasmSession)]
impl WasmSession {
    #[wasm_bindgen(constructor)]
    pub fn new(html: &str) -> Result<WasmSession, JsError> {
        let inner = session::Session::new(html).map_err(js)?;
        Ok(Self { inner, frame_size: (0, 0) })
    }

    fn after(&self, edit: Result<(), BridgeError>) -> Result<String, JsError> {
        edit.and_then(|()| self.inner.edit_result()).map(|v| v.to_string()).map_err(js)
    }

    fn frame(&mut self, time: f64, scale: f64, draft: bool, bypass: bool) -> Result<Vec<u8>, JsError> {
        let frame = self.inner.render_frame(time, scale, draft, bypass).map_err(js)?;
        self.frame_size = (frame.width, frame.height);
        Ok(frame.pixels)
    }

    #[wasm_bindgen(js_name = loadHtml)]
    pub fn load_html(&mut self, html: &str) -> Result<String, JsError> {
        let edit = self.inner.load(html);
        self.after(edit)
    }

    #[wasm_bindgen(js_name = getHtml)]
    pub fn get_html(&self) -> String {
        self.inner.html().to_owned()
    }

    #[wasm_bindgen(js_name = getDocumentJson)]
    pub fn get_document_json(&self) -> Result<String, JsError> {
        self.inner.document_json().map(|v| v.to_string()).map_err(js)
    }

    /// Current state as an `EditResult`, for use after `undo()` / `redo()`.
    #[wasm_bindgen(js_name = getStateJson)]
    pub fn get_state_json(&self) -> Result<String, JsError> {
        self.after(Ok(()))
    }

    #[wasm_bindgen(js_name = getLintJson)]
    pub fn get_lint_json(&self) -> Result<String, JsError> {
        self.inner.lint_json().map(|v| v.to_string()).map_err(js)
    }

    #[wasm_bindgen(js_name = getEffectsCatalogJson)]
    pub fn get_effects_catalog_json(&self) -> String {
        catalog::effects().to_string()
    }

    #[wasm_bindgen(js_name = getPresetsCatalogJson)]
    pub fn get_presets_catalog_json(&self) -> String {
        catalog::presets().to_string()
    }

    #[wasm_bindgen(js_name = getCommandsCatalogJson)]
    pub fn get_commands_catalog_json(&self) -> String {
        catalog::commands().to_string()
    }

    #[wasm_bindgen(js_name = applyPatchJson)]
    pub fn apply_patch_json(&mut self, op_json: &str) -> Result<String, JsError> {
        let edit = self.inner.apply_patches_json(op_json, "");
        self.after(edit)
    }

    #[wasm_bindgen(js_name = applyPatchesJson)]
    pub fn apply_patches_json(&mut self, ops_json: &str, coalesce_key: Option<String>) -> Result<String, JsError> {
        let edit = self.inner.apply_patches_json(ops_json, coalesce_key.as_deref().unwrap_or(""));
        self.after(edit)
    }

    #[wasm_bindgen(js_name = setHtml)]
    pub fn set_html(&mut self, html: &str, coalesce_key: Option<String>) -> Result<String, JsError> {
        let edit = self.inner.set_html(html, coalesce_key.as_deref().unwrap_or(""));
        self.after(edit)
    }

    #[wasm_bindgen(js_name = applyPreset)]
    pub fn apply_preset(&mut self, element_id: &str, preset_id: &str) -> Result<String, JsError> {
        let edit = self.inner.apply_preset(element_id, preset_id);
        self.after(edit)
    }

    #[wasm_bindgen(js_name = execCommand)]
    pub fn exec_command(&mut self, cmd_id: &str, params_json: &str) -> Result<String, JsError> {
        let params = if params_json.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str::<Value>(params_json).map_err(|e| js(BridgeError::new("invalid-json", e.to_string())))?
        };
        let (result, unsynced) = self.inner.exec(cmd_id, params).map_err(js)?;
        let mut edit = self.inner.edit_result().map_err(js)?;
        if let Some(map) = edit.as_object_mut() {
            map.insert("result".to_owned(), result);
            map.insert("unsynced".to_owned(), json!(unsynced));
        }
        Ok(edit.to_string())
    }

    pub fn undo(&mut self) -> Result<bool, JsError> {
        self.inner.undo().map_err(js)
    }

    pub fn redo(&mut self) -> Result<bool, JsError> {
        self.inner.redo().map_err(js)
    }

    #[wasm_bindgen(js_name = canUndo)]
    pub fn can_undo(&self) -> bool {
        self.inner.can_undo()
    }

    #[wasm_bindgen(js_name = canRedo)]
    pub fn can_redo(&self) -> bool {
        self.inner.can_redo()
    }

    /// Straight-alpha sRGB RGBA8, sized `lastFrameWidth` x `lastFrameHeight`.
    #[wasm_bindgen(js_name = renderFrameRgba)]
    pub fn render_frame_rgba(&mut self, time_secs: f64, scale: f64, draft: bool) -> Result<Vec<u8>, JsError> {
        self.frame(time_secs, scale, draft, false)
    }

    #[wasm_bindgen(js_name = renderFrameBypassedRgba)]
    pub fn render_frame_bypassed_rgba(&mut self, time_secs: f64, scale: f64, draft: bool) -> Result<Vec<u8>, JsError> {
        self.frame(time_secs, scale, draft, true)
    }

    #[wasm_bindgen(getter, js_name = lastFrameWidth)]
    pub fn last_frame_width(&self) -> u32 {
        self.frame_size.0
    }

    #[wasm_bindgen(getter, js_name = lastFrameHeight)]
    pub fn last_frame_height(&self) -> u32 {
        self.frame_size.1
    }

    #[wasm_bindgen(js_name = registerAsset)]
    pub fn register_asset(&mut self, src: &str, bytes: &[u8]) -> Result<String, JsError> {
        let edit = self.inner.register_asset(src, bytes);
        self.after(edit)
    }

    #[wasm_bindgen(js_name = getMissingAssetsJson)]
    pub fn get_missing_assets_json(&self) -> String {
        json!(self.inner.missing_assets()).to_string()
    }

    #[wasm_bindgen(js_name = exportBytes)]
    pub fn export_bytes(&mut self, format: &str, fps: f64, scale: f64) -> Result<Vec<u8>, JsError> {
        self.inner.export_bytes(format, fps, scale).map_err(js)
    }

    #[wasm_bindgen(js_name = exportBegin)]
    pub fn export_begin(
        &mut self,
        format: &str,
        fps: f64,
        scale: f64,
        start: f64,
        end: f64,
        time: f64,
    ) -> Result<u32, JsError> {
        self.inner.export_begin(format, fps, scale, start, end, time).map_err(js)
    }

    #[wasm_bindgen(js_name = exportStep)]
    pub fn export_step(&mut self) -> Result<u32, JsError> {
        self.inner.export_step().map_err(js)
    }

    #[wasm_bindgen(js_name = exportFinish)]
    pub fn export_finish(&mut self) -> Result<Vec<u8>, JsError> {
        self.inner.export_finish().map_err(js)
    }

    /// JSON `string[]`: what the last finished export could not represent.
    #[wasm_bindgen(js_name = exportWarningsJson)]
    pub fn export_warnings_json(&self) -> Result<String, JsError> {
        serde_json::to_string(self.inner.export_warnings()).map_err(|e| JsError::new(&e.to_string()))
    }

    /// JSON `Record<element id, LayerGeometry>`.
    #[wasm_bindgen(js_name = getLayerGeometryJson)]
    pub fn layer_geometry_json(&self, time_secs: f64) -> Result<String, JsError> {
        serde_json::to_string(&self.inner.layer_geometry(time_secs)).map_err(|e| JsError::new(&e.to_string()))
    }

    #[wasm_bindgen(js_name = exportCancel)]
    pub fn export_cancel(&mut self) {
        self.inner.export_cancel();
    }
}

//! dotLottie from the live project.

use hyperframes_bridge::api::{BridgeError, CompositionDocument};
use rattlefx_engine::lottie::export_comp_to_dotlottie;

use crate::bridge::Compiled;

/// The `.lottie` archive and one readable sentence per thing it could not represent.
pub fn export(_doc: &CompositionDocument, compiled: &Compiled) -> Result<(Vec<u8>, Vec<String>), BridgeError> {
    let comp = compiled
        .project
        .comp_by_id(compiled.comp_id)
        .ok_or_else(|| BridgeError::new("no-composition", "The project has no composition"))?;
    export_comp_to_dotlottie(comp, Some(&compiled.project)).map_err(|e| BridgeError::new("lottie-error", e))
}

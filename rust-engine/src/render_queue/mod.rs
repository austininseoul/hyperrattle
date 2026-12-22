//! Render Queue module: Render Source Protection, duplicate destination detection,
//! default output auto-numbering, and queue execution runner.

#![forbid(unsafe_code)]

pub mod protection;
pub mod runner;

pub use protection::{
    MAX_DYNAMIC_FOLDER_SEQUENCE_FRAMES, check_item_source_protection, check_queue_conflicts,
    format_sequence_frame_path, next_available_output_path, normalize_path_lexical, path_comparison_key,
    paths_conflict, sequence_has_frame_token_in_folder,
};
pub use runner::{
    RenderProgress, RenderQueueOptions, RenderQueueSummary, run_render_queue, run_render_queue_with_audio,
};

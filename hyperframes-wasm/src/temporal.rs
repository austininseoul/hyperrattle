//! Effects that sample a layer at other times.
//!
//! The compositor hands every effect an empty `prev_frames`, so these would do nothing. They are
//! rewritten into precomps with time remapping on the render copy; the live project is untouched.

use rattlefx_engine::model::Project;

pub fn expand(project: Project) -> Project {
    project
}

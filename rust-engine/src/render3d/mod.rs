//! 3D rendering engine: cameras, transforms, Depth-of-Field iris bokeh, Blinn-Phong + Metal
//! lighting, Wavefront OBJ/MTL & Binary/ASCII STL mesh loading/rasterization, true per-pixel
//! Z-buffered intersecting 3D layer cards, and multi-sample soft ray-traced penumbra shadows.

#![forbid(unsafe_code)]

pub mod camera;
pub mod lights;
pub mod mesh;
pub mod shadows;

pub use camera::{
    CameraState, CameraView, Mat4, Vec3, Vec4, apply_depth_of_field, build_camera_state, build_layer_world_matrix, compute_coc_radius,
    dolly_camera, eval_layer_local_matrix, orbit_camera, pan_camera,
};
pub use lights::{ResolvedLight, ResolvedMaterial, collect_scene_lights, eval_light_falloff, resolve_material, shade_surface_point};
pub use mesh::{Mesh3D, MeshMaterial, MeshTriangle, load_obj_file, load_obj_str, load_stl_bytes, load_stl_file, rasterize_mesh_into_frame};
pub use shadows::{LayerCard3D, Scene3DOptions, render_3d_scene};

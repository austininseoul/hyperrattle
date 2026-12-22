//! Pure-Rust Wavefront OBJ/MTL and Binary/ASCII STL 3D mesh loader plus scanline-parallel
//! perspective-correct Z-buffered 3D mesh rasterizer.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use rayon::prelude::*;

use crate::model::{ImageF32, RenderFrame};

use super::camera::{CameraState, Mat4, Vec3, vec3_cross, vec3_len_sq, vec3_lerp, vec3_normalize, vec3_sub};
use super::lights::{ResolvedLight, ResolvedMaterial, shade_surface_point};

/// Surface material loaded from an `.mtl` library or assigned by default.
#[derive(Clone, Debug)]
pub struct MeshMaterial {
    pub name: String,
    pub diffuse: [f32; 3],
    pub specular: [f32; 3],
    pub shininess: f32,
    pub opacity: f32,
}

impl Default for MeshMaterial {
    fn default() -> Self {
        Self { name: "default".to_string(), diffuse: [0.8, 0.8, 0.8], specular: [0.5, 0.5, 0.5], shininess: 32.0, opacity: 1.0 }
    }
}

/// Single indexed/expanded 3D mesh triangle with per-vertex positions, normals, UVs, and material index.
#[derive(Clone, Debug)]
pub struct MeshTriangle {
    pub positions: [Vec3; 3],
    pub normals: [Vec3; 3],
    pub uvs: [[f32; 2]; 3],
    pub material_idx: usize,
}

/// Complete 3D triangle mesh with material table.
#[derive(Clone, Debug, Default)]
pub struct Mesh3D {
    pub name: String,
    pub triangles: Vec<MeshTriangle>,
    pub materials: Vec<MeshMaterial>,
}

impl Mesh3D {
    /// Computes the axis-aligned bounding box `(min, max)` of the mesh in local space, if non-empty.
    pub fn bounds(&self) -> Option<(Vec3, Vec3)> {
        let first = self.triangles.first()?.positions[0];
        let mut mn = first;
        let mut mx = first;
        for tri in &self.triangles {
            for p in tri.positions {
                for c in 0..3 {
                    mn[c] = mn[c].min(p[c]);
                    mx[c] = mx[c].max(p[c]);
                }
            }
        }
        Some((mn, mx))
    }
}

// ---------------------------------------------------------------------------
// Wavefront OBJ / MTL Loader
// ---------------------------------------------------------------------------

fn parse_mtl_str(mtl_src: &str, materials: &mut Vec<MeshMaterial>, mat_map: &mut HashMap<String, usize>) {
    let mut current: Option<usize> = None;

    for raw_line in mtl_src.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(cmd) = parts.next() else {
            continue;
        };
        match cmd {
            "newmtl" => {
                let name = parts.collect::<Vec<_>>().join(" ");
                if name.is_empty() {
                    continue;
                }
                if let Some(&existing) = mat_map.get(&name) {
                    current = Some(existing);
                } else {
                    let idx = materials.len();
                    materials.push(MeshMaterial { name: name.clone(), ..MeshMaterial::default() });
                    mat_map.insert(name, idx);
                    current = Some(idx);
                }
            }
            "Kd" => {
                if let Some(idx) = current
                    && let (Some(r), Some(g), Some(b)) = (parse_f32(parts.next()), parse_f32(parts.next()), parse_f32(parts.next()))
                {
                    materials[idx].diffuse = [r, g, b];
                }
            }
            "Ks" => {
                if let Some(idx) = current
                    && let (Some(r), Some(g), Some(b)) = (parse_f32(parts.next()), parse_f32(parts.next()), parse_f32(parts.next()))
                {
                    materials[idx].specular = [r, g, b];
                }
            }
            "Ns" => {
                if let Some(idx) = current
                    && let Some(ns) = parse_f32(parts.next())
                {
                    materials[idx].shininess = ns.max(1.0);
                }
            }
            "d" => {
                if let Some(idx) = current
                    && let Some(d) = parse_f32(parts.next())
                {
                    materials[idx].opacity = d.clamp(0.0, 1.0);
                }
            }
            "Tr" => {
                if let Some(idx) = current
                    && let Some(tr) = parse_f32(parts.next())
                {
                    materials[idx].opacity = (1.0 - tr).clamp(0.0, 1.0);
                }
            }
            _ => {}
        }
    }
}

#[inline]
fn parse_f32(tok: Option<&str>) -> Option<f32> {
    tok?.parse::<f32>().ok().filter(|v| v.is_finite())
}

fn resolve_obj_index(raw: isize, len: usize) -> Result<usize, String> {
    if raw > 0 {
        let idx = (raw - 1) as usize;
        if idx < len { Ok(idx) } else { Err(format!("OBJ index {raw} out of range (len {len})")) }
    } else if raw < 0 {
        let off = (-raw) as usize;
        if off <= len { Ok(len - off) } else { Err(format!("OBJ relative index {raw} out of range (len {len})")) }
    } else {
        Err("OBJ 1-based index cannot be 0".to_string())
    }
}

/// Parses a Wavefront `.obj` string (and optional `.mtl` material library string) into a [`Mesh3D`].
///
/// Supports `v`, `vt`, `vn`, `f` (`v`, `v/vt`, `v//vn`, `v/vt/vn`), negative relative indices,
/// arbitrary N-gon triangulation via triangle fan, `o`/`g` names, and `usemtl` material assignments.
pub fn load_obj_str(obj_src: &str, mtl_src: Option<&str>) -> Result<Mesh3D, String> {
    let mut materials = vec![MeshMaterial::default()];
    let mut mat_map: HashMap<String, usize> = HashMap::new();
    mat_map.insert("default".to_string(), 0);

    if let Some(mtl) = mtl_src {
        parse_mtl_str(mtl, &mut materials, &mut mat_map);
    }

    let mut positions: Vec<Vec3> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut normals: Vec<Vec3> = Vec::new();
    let mut triangles: Vec<MeshTriangle> = Vec::new();
    let mut name = String::new();
    let mut active_mat: usize = 0;

    for (line_no, raw_line) in obj_src.lines().enumerate() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(cmd) = parts.next() else {
            continue;
        };

        match cmd {
            "o" | "g" => {
                if name.is_empty() {
                    name = parts.collect::<Vec<_>>().join(" ");
                }
            }
            "v" => {
                let x = parse_f32(parts.next()).ok_or_else(|| format!("OBJ line {}: invalid vertex X", line_no + 1))?;
                let y = parse_f32(parts.next()).ok_or_else(|| format!("OBJ line {}: invalid vertex Y", line_no + 1))?;
                let z = parse_f32(parts.next()).ok_or_else(|| format!("OBJ line {}: invalid vertex Z", line_no + 1))?;
                positions.push([x, y, z]);
            }
            "vt" => {
                let u = parse_f32(parts.next()).ok_or_else(|| format!("OBJ line {}: invalid UV u", line_no + 1))?;
                let v = parse_f32(parts.next()).unwrap_or(0.0);
                uvs.push([u, v]);
            }
            "vn" => {
                let nx = parse_f32(parts.next()).ok_or_else(|| format!("OBJ line {}: invalid normal X", line_no + 1))?;
                let ny = parse_f32(parts.next()).ok_or_else(|| format!("OBJ line {}: invalid normal Y", line_no + 1))?;
                let nz = parse_f32(parts.next()).ok_or_else(|| format!("OBJ line {}: invalid normal Z", line_no + 1))?;
                normals.push(vec3_normalize([nx, ny, nz]));
            }
            "usemtl" => {
                let mat_name = parts.collect::<Vec<_>>().join(" ");
                if let Some(&idx) = mat_map.get(&mat_name) {
                    active_mat = idx;
                } else if !mat_name.is_empty() {
                    let idx = materials.len();
                    materials.push(MeshMaterial { name: mat_name.clone(), ..MeshMaterial::default() });
                    mat_map.insert(mat_name, idx);
                    active_mat = idx;
                }
            }
            "f" => {
                let mut face_verts: Vec<(Vec3, [f32; 2], Option<Vec3>)> = Vec::new();
                for tok in parts {
                    let mut comps = tok.split('/');
                    let v_tok = comps.next().unwrap_or("");
                    let vt_tok = comps.next();
                    let vn_tok = comps.next();

                    let v_raw = v_tok.parse::<isize>().map_err(|_| format!("OBJ line {}: invalid face vertex '{tok}'", line_no + 1))?;
                    let v_idx = resolve_obj_index(v_raw, positions.len())?;
                    let pos = positions[v_idx];

                    let uv = match vt_tok {
                        Some(s) if !s.is_empty() => {
                            let vt_raw = s.parse::<isize>().map_err(|_| format!("OBJ line {}: invalid UV index '{tok}'", line_no + 1))?;
                            let vt_idx = resolve_obj_index(vt_raw, uvs.len())?;
                            uvs[vt_idx]
                        }
                        _ => [0.0, 0.0],
                    };

                    let norm = match vn_tok {
                        Some(s) if !s.is_empty() => {
                            let vn_raw = s.parse::<isize>().map_err(|_| format!("OBJ line {}: invalid normal index '{tok}'", line_no + 1))?;
                            let vn_idx = resolve_obj_index(vn_raw, normals.len())?;
                            Some(normals[vn_idx])
                        }
                        _ => None,
                    };

                    face_verts.push((pos, uv, norm));
                }

                if face_verts.len() < 3 {
                    continue;
                }

                // Fan-triangulate polygon (0, i, i + 1).
                let v0 = face_verts[0];
                for i in 1..(face_verts.len() - 1) {
                    let v1 = face_verts[i];
                    let v2 = face_verts[i + 1];
                    let face_n = compute_face_normal(v0.0, v1.0, v2.0);
                    let n0 = v0.2.unwrap_or(face_n);
                    let n1 = v1.2.unwrap_or(face_n);
                    let n2 = v2.2.unwrap_or(face_n);

                    triangles.push(MeshTriangle {
                        positions: [v0.0, v1.0, v2.0],
                        normals: [n0, n1, n2],
                        uvs: [v0.1, v1.1, v2.1],
                        material_idx: active_mat,
                    });
                }
            }
            _ => {}
        }
    }

    if triangles.is_empty() {
        return Err("OBJ source contains no valid triangles".to_string());
    }

    if name.is_empty() {
        name = "Mesh".to_string();
    }

    Ok(Mesh3D { name, triangles, materials })
}

/// Loads a Wavefront `.obj` file from disk, automatically resolving any referenced sibling `.mtl` files.
pub fn load_obj_file(path: &Path) -> Result<Mesh3D, String> {
    let obj_src = fs::read_to_string(path).map_err(|e| format!("Failed to read OBJ '{}': {e}", path.display()))?;

    // Gather all referenced `mtllib` files relative to the OBJ directory.
    let mut combined_mtl = String::new();
    if let Some(parent) = path.parent() {
        for raw_line in obj_src.lines() {
            let line = raw_line.split('#').next().unwrap_or("").trim();
            if let Some(rest) = line.strip_prefix("mtllib") {
                let mtl_rel = rest.trim();
                if !mtl_rel.is_empty() {
                    let mtl_path = parent.join(mtl_rel);
                    if let Ok(contents) = fs::read_to_string(&mtl_path) {
                        combined_mtl.push_str(&contents);
                        combined_mtl.push('\n');
                    }
                }
            }
        }
    }

    let mtl_opt = if combined_mtl.is_empty() { None } else { Some(combined_mtl.as_str()) };
    let mut mesh = load_obj_str(&obj_src, mtl_opt)?;
    if mesh.name == "Mesh"
        && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
    {
        mesh.name = stem.to_string();
    }
    Ok(mesh)
}

// ---------------------------------------------------------------------------
// Binary & ASCII STL Loader
// ---------------------------------------------------------------------------

#[inline]
fn compute_face_normal(p0: Vec3, p1: Vec3, p2: Vec3) -> Vec3 {
    let e1 = vec3_sub(p1, p0);
    let e2 = vec3_sub(p2, p0);
    let c = vec3_cross(e1, e2);
    if vec3_len_sq(c) > 1e-12 { vec3_normalize(c) } else { [0.0, 0.0, 1.0] }
}

#[inline]
fn read_f32_le(bytes: &[u8], offset: usize) -> f32 {
    f32::from_le_bytes([bytes[offset], bytes[offset + 1], bytes[offset + 2], bytes[offset + 3]])
}

fn parse_stl_binary(bytes: &[u8]) -> Result<Mesh3D, String> {
    if bytes.len() < 84 {
        return Err("Binary STL shorter than 84-byte header".to_string());
    }
    let count = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
    let expected = 84usize.saturating_add(count.saturating_mul(50));
    if bytes.len() < expected || count == 0 {
        return Err(format!("Invalid binary STL length: got {} bytes for {count} triangles", bytes.len()));
    }

    let header_str = String::from_utf8_lossy(&bytes[0..80]).trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string();
    let name = if header_str.is_empty() { "STL Mesh".to_string() } else { header_str };

    let mut triangles = Vec::with_capacity(count);
    for i in 0..count {
        let base = 84 + i * 50;
        let nx = read_f32_le(bytes, base);
        let ny = read_f32_le(bytes, base + 4);
        let nz = read_f32_le(bytes, base + 8);
        let v0 = [read_f32_le(bytes, base + 12), read_f32_le(bytes, base + 16), read_f32_le(bytes, base + 20)];
        let v1 = [read_f32_le(bytes, base + 24), read_f32_le(bytes, base + 28), read_f32_le(bytes, base + 32)];
        let v2 = [read_f32_le(bytes, base + 36), read_f32_le(bytes, base + 40), read_f32_le(bytes, base + 44)];

        let raw_n = [nx, ny, nz];
        let n = if vec3_len_sq(raw_n) > 1e-10 && nx.is_finite() && ny.is_finite() && nz.is_finite() {
            vec3_normalize(raw_n)
        } else {
            compute_face_normal(v0, v1, v2)
        };

        triangles.push(MeshTriangle { positions: [v0, v1, v2], normals: [n, n, n], uvs: [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]], material_idx: 0 });
    }

    Ok(Mesh3D { name, triangles, materials: vec![MeshMaterial::default()] })
}

fn parse_stl_ascii(text: &str) -> Result<Mesh3D, String> {
    let mut name = String::new();
    let mut triangles = Vec::new();
    let mut current_normal: Option<Vec3> = None;
    let mut verts: Vec<Vec3> = Vec::with_capacity(3);

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(first) = parts.next() else {
            continue;
        };

        if first.eq_ignore_ascii_case("solid") && name.is_empty() {
            name = parts.collect::<Vec<_>>().join(" ");
        } else if first.eq_ignore_ascii_case("facet") {
            if let Some(second) = parts.next()
                && second.eq_ignore_ascii_case("normal")
                && let (Some(nx), Some(ny), Some(nz)) = (parse_f32(parts.next()), parse_f32(parts.next()), parse_f32(parts.next()))
            {
                let raw_n = [nx, ny, nz];
                current_normal = if vec3_len_sq(raw_n) > 1e-10 { Some(vec3_normalize(raw_n)) } else { None };
            }
            verts.clear();
        } else if first.eq_ignore_ascii_case("vertex") {
            let x = parse_f32(parts.next()).ok_or_else(|| "Invalid ASCII STL vertex X".to_string())?;
            let y = parse_f32(parts.next()).ok_or_else(|| "Invalid ASCII STL vertex Y".to_string())?;
            let z = parse_f32(parts.next()).ok_or_else(|| "Invalid ASCII STL vertex Z".to_string())?;
            verts.push([x, y, z]);
        } else if first.eq_ignore_ascii_case("endfacet") {
            if verts.len() >= 3 {
                let p0 = verts[0];
                let p1 = verts[1];
                let p2 = verts[2];
                let n = current_normal.unwrap_or_else(|| compute_face_normal(p0, p1, p2));
                triangles.push(MeshTriangle {
                    positions: [p0, p1, p2],
                    normals: [n, n, n],
                    uvs: [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
                    material_idx: 0,
                });
            }
            verts.clear();
            current_normal = None;
        }
    }

    if triangles.is_empty() {
        return Err("ASCII STL contains no valid triangles".to_string());
    }
    if name.is_empty() {
        name = "STL Mesh".to_string();
    }
    Ok(Mesh3D { name, triangles, materials: vec![MeshMaterial::default()] })
}

/// Parses an STL byte buffer, automatically detecting Binary vs ASCII STL formats.
pub fn load_stl_bytes(bytes: &[u8]) -> Result<Mesh3D, String> {
    if bytes.is_empty() {
        return Err("STL input is empty".to_string());
    }

    // Check if the buffer is clearly ASCII STL first (must be valid UTF-8 containing "facet" and "vertex").
    let looks_ascii = std::str::from_utf8(bytes)
        .ok()
        .map(|s| {
            let trimmed = s.trim_start();
            (trimmed.starts_with("solid") || trimmed.starts_with("SOLID"))
                && s.contains("facet")
                && s.contains("vertex")
        })
        .unwrap_or(false);

    if looks_ascii
        && let Ok(text) = std::str::from_utf8(bytes)
        && let Ok(mesh) = parse_stl_ascii(text)
    {
        return Ok(mesh);
    }

    // Check exact binary STL size match: 84 + count * 50.
    if bytes.len() >= 84 {
        let count = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
        let expected = 84usize.saturating_add(count.saturating_mul(50));
        if count > 0 && bytes.len() == expected {
            return parse_stl_binary(bytes);
        }
    }

    // Fallback: try ASCII, then tolerant binary.
    if let Ok(text) = std::str::from_utf8(bytes)
        && let Ok(mesh) = parse_stl_ascii(text)
    {
        return Ok(mesh);
    }
    parse_stl_binary(bytes)
}

/// Loads a Binary or ASCII `.stl` file from disk.
pub fn load_stl_file(path: &Path) -> Result<Mesh3D, String> {
    let bytes = fs::read(path).map_err(|e| format!("Failed to read STL '{}': {e}", path.display()))?;
    let mut mesh = load_stl_bytes(&bytes)?;
    if (mesh.name.is_empty() || mesh.name == "STL Mesh")
        && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
    {
        mesh.name = stem.to_string();
    }
    Ok(mesh)
}

// ---------------------------------------------------------------------------
// Near-Plane Clipping & Z-Buffered Mesh Rasterizer
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
pub(crate) struct ClipVertex {
    pub world_pos: Vec3,
    pub world_normal: Vec3,
    pub uv: [f32; 2],
    pub cam_z: f32,
}

#[inline]
fn lerp_clip_vertex(a: ClipVertex, b: ClipVertex, t: f32) -> ClipVertex {
    ClipVertex {
        world_pos: vec3_lerp(a.world_pos, b.world_pos, t),
        world_normal: vec3_normalize(vec3_lerp(a.world_normal, b.world_normal, t)),
        uv: [a.uv[0] + (b.uv[0] - a.uv[0]) * t, a.uv[1] + (b.uv[1] - a.uv[1]) * t],
        cam_z: a.cam_z + (b.cam_z - a.cam_z) * t,
    }
}

/// Sutherland-Hodgman clips a triangle against `cam_z >= near`, returning 0, 1, or 2 triangles.
pub(crate) fn clip_triangle_near(tri: [ClipVertex; 3], near: f32) -> ([Option<[ClipVertex; 3]>; 2], usize) {
    let mut poly = [tri[0]; 4];
    let mut count = 0usize;

    for i in 0..3 {
        let curr = tri[i];
        let next = tri[(i + 1) % 3];
        let curr_in = curr.cam_z >= near;
        let next_in = next.cam_z >= near;

        if curr_in {
            poly[count] = curr;
            count += 1;
        }
        if curr_in != next_in {
            let denom = next.cam_z - curr.cam_z;
            let t = if denom.abs() > 1e-8 { ((near - curr.cam_z) / denom).clamp(0.0, 1.0) } else { 0.0 };
            poly[count] = lerp_clip_vertex(curr, next, t);
            count += 1;
        }
    }

    match count {
        3 => ([Some([poly[0], poly[1], poly[2]]), None], 1),
        4 => ([Some([poly[0], poly[1], poly[2]]), Some([poly[0], poly[2], poly[3]])], 2),
        _ => ([None, None], 0),
    }
}

#[derive(Clone, Copy)]
struct ScreenTri {
    sx: [f32; 3],
    sy: [f32; 3],
    inv_w: [f32; 3],
    cam_z: [f32; 3],
    world_pos: [Vec3; 3],
    world_normal: [Vec3; 3],
    uv: [[f32; 2]; 3],
    inv_area: f32,
    min_x: usize,
    max_x: usize,
    min_y: usize,
    max_y: usize,
    material_idx: usize,
}

#[inline]
fn edge_fn(ax: f32, ay: f32, bx: f32, by: f32, px: f32, py: f32) -> f32 {
    (bx - ax) * (py - ay) - (by - ay) * (px - ax)
}

/// Rasterizes `mesh` into `frame` with perspective-correct Z-buffering, per-pixel normal/UV
/// interpolation, optional texture sampling, Blinn-Phong lighting, and AOV population
/// (`frame.depth`, `frame.object_ids`, `frame.normals`).
#[allow(clippy::too_many_arguments)]
pub fn rasterize_mesh_into_frame(
    mesh: &Mesh3D,
    world_matrix: &Mat4,
    layer_uid: u64,
    texture: Option<&ImageF32>,
    mat: &ResolvedMaterial,
    lights: &[ResolvedLight],
    camera: &CameraState,
    frame: &mut RenderFrame,
) {
    if mesh.triangles.is_empty() || frame.color.is_empty() || mat.casts_shadows == 2 {
        return;
    }

    let width = frame.color.width as usize;
    let height = frame.color.height as usize;
    let w_f = width as f32;
    let h_f = height as f32;
    let near = camera.near.max(1e-3);

    // Normal matrix = transpose(inverse(world_matrix)) for non-uniform scale correctness.
    let normal_matrix = world_matrix.inverse().map(|inv| inv.transpose()).unwrap_or(*world_matrix);

    // Prepare clipped screen-space triangles in parallel.
    let screen_tris: Vec<ScreenTri> = mesh
        .triangles
        .par_iter()
        .flat_map_iter(|tri| {
            let mut verts = [ClipVertex { world_pos: [0.0; 3], world_normal: [0.0, 0.0, 1.0], uv: [0.0; 2], cam_z: 0.0 }; 3];
            for i in 0..3 {
                let wp = world_matrix.transform_point(tri.positions[i]);
                let wn = vec3_normalize(normal_matrix.transform_dir(tri.normals[i]));
                let cp = camera.view_matrix.transform_point(wp);
                verts[i] = ClipVertex { world_pos: wp, world_normal: wn, uv: tri.uvs[i], cam_z: cp[2] };
            }

            let (clipped, count) = clip_triangle_near(verts, near);
            let mut out = Vec::with_capacity(count);

            for slot in clipped.into_iter().take(count).flatten() {
                let mut sx = [0.0_f32; 3];
                let mut sy = [0.0_f32; 3];
                let mut inv_w = [0.0_f32; 3];
                let mut cam_z = [0.0_f32; 3];
                let mut wp = [[0.0_f32; 3]; 3];
                let mut wn = [[0.0_f32; 3]; 3];
                let mut uv = [[0.0_f32; 2]; 3];

                let mut valid = true;
                for i in 0..3 {
                    let clip = camera.view_proj.mul_vec4([slot[i].world_pos[0], slot[i].world_pos[1], slot[i].world_pos[2], 1.0]);
                    if clip[3].abs() < 1e-6 || !clip[3].is_finite() {
                        valid = false;
                        break;
                    }
                    let iw = 1.0 / clip[3];
                    let ndc_x = clip[0] * iw;
                    let ndc_y = clip[1] * iw;
                    sx[i] = (ndc_x + 1.0) * 0.5 * w_f;
                    sy[i] = (1.0 - ndc_y) * 0.5 * h_f;
                    inv_w[i] = iw;
                    cam_z[i] = slot[i].cam_z;
                    wp[i] = slot[i].world_pos;
                    wn[i] = slot[i].world_normal;
                    uv[i] = slot[i].uv;
                }
                if !valid {
                    continue;
                }

                let mut area = edge_fn(sx[0], sy[0], sx[1], sy[1], sx[2], sy[2]);
                if area.abs() < 1e-5 || !area.is_finite() {
                    continue;
                }
                if area < 0.0 {
                    sx.swap(1, 2);
                    sy.swap(1, 2);
                    inv_w.swap(1, 2);
                    cam_z.swap(1, 2);
                    wp.swap(1, 2);
                    wn.swap(1, 2);
                    uv.swap(1, 2);
                    area = -area;
                }

                let min_xf = sx[0].min(sx[1]).min(sx[2]).floor();
                let max_xf = sx[0].max(sx[1]).max(sx[2]).ceil();
                let min_yf = sy[0].min(sy[1]).min(sy[2]).floor();
                let max_yf = sy[0].max(sy[1]).max(sy[2]).ceil();

                if max_xf < 0.0 || max_yf < 0.0 || min_xf >= w_f || min_yf >= h_f {
                    continue;
                }

                out.push(ScreenTri {
                    sx,
                    sy,
                    inv_w,
                    cam_z,
                    world_pos: wp,
                    world_normal: wn,
                    uv,
                    inv_area: 1.0 / area,
                    min_x: (min_xf.max(0.0) as usize).min(width - 1),
                    max_x: (max_xf.min(w_f - 1.0).max(0.0) as usize).min(width - 1),
                    min_y: (min_yf.max(0.0) as usize).min(height - 1),
                    max_y: (max_yf.min(h_f - 1.0).max(0.0) as usize).min(height - 1),
                    material_idx: tri.material_idx,
                });
            }
            out
        })
        .collect();

    if screen_tris.is_empty() {
        return;
    }

    frame.ensure_depth();
    frame.ensure_object_ids();
    frame.ensure_normals();

    let color_data = &mut frame.color.data;
    let depth_data = frame.depth.as_mut().expect("depth ensured");
    let ids_data = frame.object_ids.as_mut().expect("object_ids ensured");
    let norms_data = frame.normals.as_mut().expect("normals ensured");
    let tex_ref = texture.filter(|t| !t.is_empty());
    let uid_u32 = layer_uid as u32;

    // Parallel scanline rasterization with zero data races.
    color_data
        .par_chunks_exact_mut(width * 4)
        .zip(depth_data.par_chunks_exact_mut(width))
        .zip(ids_data.par_chunks_exact_mut(width))
        .zip(norms_data.par_chunks_exact_mut(width))
        .enumerate()
        .for_each(|(y, (((color_row, depth_row), id_row), norm_row))| {
            let py = y as f32 + 0.5;
            for tri in &screen_tris {
                if y < tri.min_y || y > tri.max_y {
                    continue;
                }
                let mesh_mat = mesh.materials.get(tri.material_idx);
                let mat_diff = mesh_mat.map(|m| m.diffuse).unwrap_or([0.8, 0.8, 0.8]);
                let mat_opacity = mesh_mat.map(|m| m.opacity).unwrap_or(1.0);
                if mat_opacity <= 1e-4 {
                    continue;
                }

                let mut eff_mat = *mat;
                if let Some(mm) = mesh_mat {
                    let spec_luma = 0.2126 * mm.specular[0] + 0.7152 * mm.specular[1] + 0.0722 * mm.specular[2];
                    eff_mat.specular_intensity = (mat.specular_intensity * spec_luma * 2.0).max(0.0);
                    if mm.shininess > 1.0 {
                        eff_mat.specular_shininess = mm.shininess;
                    }
                }

                for x in tri.min_x..=tri.max_x {
                    let px = x as f32 + 0.5;
                    let w0 = edge_fn(tri.sx[1], tri.sy[1], tri.sx[2], tri.sy[2], px, py) * tri.inv_area;
                    if w0 < -1e-5 {
                        continue;
                    }
                    let w1 = edge_fn(tri.sx[2], tri.sy[2], tri.sx[0], tri.sy[0], px, py) * tri.inv_area;
                    if w1 < -1e-5 {
                        continue;
                    }
                    let w2 = 1.0 - w0 - w1;
                    if w2 < -1e-5 {
                        continue;
                    }

                    let p0 = w0 * tri.inv_w[0];
                    let p1 = w1 * tri.inv_w[1];
                    let p2 = w2 * tri.inv_w[2];
                    let inv_w_sum = p0 + p1 + p2;
                    if inv_w_sum <= 1e-9 {
                        continue;
                    }
                    let w_interp = 1.0 / inv_w_sum;
                    let z_cam = (p0 * tri.cam_z[0] + p1 * tri.cam_z[1] + p2 * tri.cam_z[2]) * w_interp;

                    if z_cam < near || z_cam >= depth_row[x] {
                        continue;
                    }

                    let wp = [
                        (p0 * tri.world_pos[0][0] + p1 * tri.world_pos[1][0] + p2 * tri.world_pos[2][0]) * w_interp,
                        (p0 * tri.world_pos[0][1] + p1 * tri.world_pos[1][1] + p2 * tri.world_pos[2][1]) * w_interp,
                        (p0 * tri.world_pos[0][2] + p1 * tri.world_pos[1][2] + p2 * tri.world_pos[2][2]) * w_interp,
                    ];
                    let wn = vec3_normalize([
                        (p0 * tri.world_normal[0][0] + p1 * tri.world_normal[1][0] + p2 * tri.world_normal[2][0]) * w_interp,
                        (p0 * tri.world_normal[0][1] + p1 * tri.world_normal[1][1] + p2 * tri.world_normal[2][1]) * w_interp,
                        (p0 * tri.world_normal[0][2] + p1 * tri.world_normal[1][2] + p2 * tri.world_normal[2][2]) * w_interp,
                    ]);

                    let (albedo, alpha) = if let Some(tex) = tex_ref {
                        let u = ((p0 * tri.uv[0][0] + p1 * tri.uv[1][0] + p2 * tri.uv[2][0]) * w_interp).rem_euclid(1.0);
                        let v = ((p0 * tri.uv[0][1] + p1 * tri.uv[1][1] + p2 * tri.uv[2][1]) * w_interp).rem_euclid(1.0);
                        let sample = tex.sample_bilinear_clamped(u * (tex.width.saturating_sub(1)) as f32, (1.0 - v) * (tex.height.saturating_sub(1)) as f32);
                        (
                            [sample[0] * mat_diff[0], sample[1] * mat_diff[1], sample[2] * mat_diff[2]],
                            (sample[3] * mat_opacity).clamp(0.0, 1.0),
                        )
                    } else {
                        (mat_diff, mat_opacity.clamp(0.0, 1.0))
                    };

                    if alpha <= 1e-4 {
                        continue;
                    }

                    let shaded = shade_surface_point(albedo, wp, wn, camera.position, &eff_mat, lights, &[]);
                    let c_idx = x * 4;
                    if alpha >= 0.999 {
                        color_row[c_idx] = shaded[0];
                        color_row[c_idx + 1] = shaded[1];
                        color_row[c_idx + 2] = shaded[2];
                        color_row[c_idx + 3] = 1.0;
                    } else {
                        let da = color_row[c_idx + 3].clamp(0.0, 1.0);
                        let out_a = alpha + da * (1.0 - alpha);
                        if out_a > 1e-6 {
                            let inv_a = 1.0 / out_a;
                            let dw = da * (1.0 - alpha);
                            color_row[c_idx] = (shaded[0] * alpha + color_row[c_idx] * dw) * inv_a;
                            color_row[c_idx + 1] = (shaded[1] * alpha + color_row[c_idx + 1] * dw) * inv_a;
                            color_row[c_idx + 2] = (shaded[2] * alpha + color_row[c_idx + 2] * dw) * inv_a;
                            color_row[c_idx + 3] = out_a;
                        }
                    }

                    depth_row[x] = z_cam;
                    id_row[x] = uid_u32;
                    norm_row[x] = wn;
                }
            }
        });
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Comp, FrameRate, LightFalloff, LightKind};
    use crate::render3d::camera::{CameraView, build_camera_state};

    #[test]
    fn parse_obj_with_mtl_quads_and_negative_indices() {
        let mtl = r#"
            newmtl RedPlastic
            Kd 0.9 0.1 0.1
            Ks 1.0 1.0 1.0
            Ns 64.0
            d 0.95
        "#;
        let obj = r#"
            # Test quad
            o TestQuad
            usemtl RedPlastic
            v -1.0 -1.0 0.0
            v  1.0 -1.0 0.0
            v  1.0  1.0 0.0
            v -1.0  1.0 0.0
            vt 0.0 0.0
            vt 1.0 0.0
            vt 1.0 1.0
            vt 0.0 1.0
            vn 0.0 0.0 -1.0
            f -4/-4/-1 -3/-3/-1 -2/-2/-1 -1/-1/-1
        "#;

        let mesh = load_obj_str(obj, Some(mtl)).expect("OBJ+MTL should parse");
        assert_eq!(mesh.name, "TestQuad");
        assert_eq!(mesh.triangles.len(), 2);
        let mat = &mesh.materials[mesh.triangles[0].material_idx];
        assert_eq!(mat.name, "RedPlastic");
        assert!((mat.diffuse[0] - 0.9).abs() < 1e-5);
        assert!((mat.shininess - 64.0).abs() < 1e-5);
        assert!((mat.opacity - 0.95).abs() < 1e-5);
    }

    #[test]
    fn parse_stl_ascii_and_binary() {
        let ascii_stl = r#"
            solid UnitTri
              facet normal 0 0 -1
                outer loop
                  vertex 0 0 0
                  vertex 10 0 0
                  vertex 0 10 0
                endloop
              endfacet
            endsolid UnitTri
        "#;
        let ascii_mesh = load_stl_bytes(ascii_stl.as_bytes()).expect("ASCII STL should parse");
        assert_eq!(ascii_mesh.name, "UnitTri");
        assert_eq!(ascii_mesh.triangles.len(), 1);
        assert!((ascii_mesh.triangles[0].normals[0][2] - (-1.0)).abs() < 1e-5);

        // Build a valid 1-triangle Binary STL buffer (84 + 50 = 134 bytes).
        let mut bin = vec![0_u8; 84 + 50];
        bin[0..6].copy_from_slice(b"BinBox");
        bin[80..84].copy_from_slice(&1_u32.to_le_bytes());
        let floats: [f32; 12] = [
            0.0, 0.0, 0.0, // zero normal -> auto computed
            0.0, 0.0, 0.0, // v0
            1.0, 0.0, 0.0, // v1
            0.0, 1.0, 0.0, // v2
        ];
        for (i, &f) in floats.iter().enumerate() {
            let off = 84 + i * 4;
            bin[off..off + 4].copy_from_slice(&f.to_le_bytes());
        }
        let bin_mesh = load_stl_bytes(&bin).expect("Binary STL should parse");
        assert_eq!(bin_mesh.name, "BinBox");
        assert_eq!(bin_mesh.triangles.len(), 1);
        assert!(bin_mesh.triangles[0].normals[0][2].abs() > 0.99);
    }

    #[test]
    fn rasterize_mesh_populates_color_depth_ids_and_normals() {
        let obj = r#"
            v -50 -50 0
            v  50 -50 0
            v  50  50 0
            v -50  50 0
            f 1 2 3 4
        "#;
        let mesh = load_obj_str(obj, None).expect("quad OBJ");
        let comp = Comp::new(1, "MeshComp", 128, 128, FrameRate::FPS_30, 1.0);
        let cam = build_camera_state(&comp, CameraView::ActiveCamera, 128, 128, 0.0);
        let world = Mat4::translate(64.0, 64.0, 0.0);
        let light = ResolvedLight {
            uid: 1,
            kind: LightKind::Point,
            position: [64.0, 64.0, -200.0],
            direction: [0.0, 0.0, 1.0],
            color: [1.0, 1.0, 1.0],
            intensity: 1.5,
            cone_angle_rad: 1.0,
            cone_feather: 0.5,
            falloff: LightFalloff::None,
            radius: 500.0,
            falloff_distance: 500.0,
            casts_shadows: false,
            shadow_darkness: 1.0,
            shadow_diffusion: 0.0,
        };
        let mut frame = RenderFrame::new(128, 128);
        rasterize_mesh_into_frame(&mesh, &world, 42, None, &ResolvedMaterial::default(), &[light], &cam, &mut frame);

        let center = frame.color.get_pixel(64, 64);
        assert!(center[3] > 0.99);
        assert!(center[0] > 0.3);
        let depth = frame.depth.as_ref().unwrap()[64 * 128 + 64];
        assert!(depth.is_finite() && depth > 0.0);
        let oid = frame.object_ids.as_ref().unwrap()[64 * 128 + 64];
        assert_eq!(oid, 42);
    }
}

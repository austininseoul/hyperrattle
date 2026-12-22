//! Puppet mesh auto-generation, Moving Least Squares (MLS) deformation supporting all 5
//! `PuppetPinKind` variants (`Position`, `Advanced`, `Bend`, `Starch`, `Overlap`),
//! optional damped harmonic spring follow-through physics, and painter-sorted affine
//! textured triangle rasterization.

#![forbid(unsafe_code)]

use crate::model::{ImageF32, PuppetMesh, PuppetPin, PuppetPinKind};

/// Optional spring follow-through & gravity physics configuration for Puppet deformation.
#[derive(Clone, Debug)]
pub struct PuppetPhysicsConfig {
    pub enable_spring: bool,
    pub stiffness: f32,
    pub damping: f32,
    pub gravity_y: f32,
    pub fps: f64,
}

impl Default for PuppetPhysicsConfig {
    fn default() -> Self {
        Self {
            enable_spring: false,
            stiffness: 120.0,
            damping: 14.0,
            gravity_y: 0.0,
            fps: 30.0,
        }
    }
}

/// Generates a triangulated 2D mesh `(vertices, triangles)` covering the opaque silhouette
/// (`alpha > 0.01`) of `image`, expanded outward by `expansion` pixels at resolution `density`.
pub fn generate_mesh_from_image(
    image: &ImageF32,
    density: u32,
    expansion: f64,
) -> (Vec<[f32; 2]>, Vec<[u32; 3]>) {
    if image.is_empty() {
        return (Vec::new(), Vec::new());
    }

    let w = image.width as usize;
    let h = image.height as usize;

    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0usize;
    let mut max_y = 0usize;
    let mut found = false;

    for y in 0..h {
        for x in 0..w {
            let a = image.data[(y * w + x) * 4 + 3];
            if a > 0.01 {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
                found = true;
            }
        }
    }

    if !found {
        return (Vec::new(), Vec::new());
    }

    let exp = expansion.max(0.0) as f32;
    let x0 = min_x as f32 - exp;
    let y0 = min_y as f32 - exp;
    let x1 = max_x as f32 + exp;
    let y1 = max_y as f32 + exp;

    let bw = (x1 - x0).max(1.0);
    let bh = (y1 - y0).max(1.0);

    let target_div = if density == 0 {
        16
    } else {
        density.clamp(2, 128)
    };

    let (cols, rows) = if bw >= bh {
        let c = target_div as usize;
        let r = ((target_div as f32 * (bh / bw)).round() as usize).clamp(2, c);
        (c, r)
    } else {
        let r = target_div as usize;
        let c = ((target_div as f32 * (bw / bh)).round() as usize).clamp(2, r);
        (c, r)
    };

    let cell_w = bw / cols as f32;
    let cell_h = bh / rows as f32;

    // Mark grid cells overlapping any opaque pixel (`alpha > 0.01`).
    let mut cell_opaque = vec![false; cols * rows];
    for y in min_y..=max_y {
        let cy = (((y as f32 - y0) / cell_h).floor() as isize).clamp(0, rows as isize - 1) as usize;
        for x in min_x..=max_x {
            let a = image.data[(y * w + x) * 4 + 3];
            if a > 0.01 {
                let cx = (((x as f32 - x0) / cell_w).floor() as isize)
                    .clamp(0, cols as isize - 1) as usize;
                cell_opaque[cy * cols + cx] = true;
            }
        }
    }

    // Dilate active cells to cover `expansion` cleanly around the silhouette.
    let mut cell_active = cell_opaque.clone();
    if exp > 0.0 {
        let pad_c = (exp / cell_w).ceil() as isize;
        let pad_r = (exp / cell_h).ceil() as isize;
        let radius_sq = (exp + 0.5 * (cell_w * cell_w + cell_h * cell_h).sqrt()).powi(2);

        for cy in 0..rows {
            for cx in 0..cols {
                if !cell_opaque[cy * cols + cx] {
                    continue;
                }
                let ny_min = (cy as isize - pad_r).max(0) as usize;
                let ny_max = (cy as isize + pad_r).min(rows as isize - 1) as usize;
                let nx_min = (cx as isize - pad_c).max(0) as usize;
                let nx_max = (cx as isize + pad_c).min(cols as isize - 1) as usize;
                for ny in ny_min..=ny_max {
                    let dy = (ny as f32 - cy as f32) * cell_h;
                    for nx in nx_min..=nx_max {
                        let dx = (nx as f32 - cx as f32) * cell_w;
                        if dx * dx + dy * dy <= radius_sq {
                            cell_active[ny * cols + nx] = true;
                        }
                    }
                }
            }
        }
    }

    // Compact vertex pool for corners of active cells.
    let grid_vw = cols + 1;
    let grid_vh = rows + 1;
    let mut grid_to_compact: Vec<Option<u32>> = vec![None; grid_vw * grid_vh];
    let mut vertices: Vec<[f32; 2]> = Vec::new();
    let mut triangles: Vec<[u32; 3]> = Vec::new();

    let mut get_or_insert_vert = |gx: usize, gy: usize| -> u32 {
        let key = gy * grid_vw + gx;
        if let Some(id) = grid_to_compact[key] {
            return id;
        }
        let vx = x0 + gx as f32 * cell_w;
        let vy = y0 + gy as f32 * cell_h;
        let id = vertices.len() as u32;
        vertices.push([vx, vy]);
        grid_to_compact[key] = Some(id);
        id
    };

    for cy in 0..rows {
        for cx in 0..cols {
            if !cell_active[cy * cols + cx] {
                continue;
            }
            let v00 = get_or_insert_vert(cx, cy);
            let v10 = get_or_insert_vert(cx + 1, cy);
            let v01 = get_or_insert_vert(cx, cy + 1);
            let v11 = get_or_insert_vert(cx + 1, cy + 1);

            // Alternate quad diagonals for isotropic deformation.
            if (cx + cy) % 2 == 0 {
                triangles.push([v00, v01, v11]);
                triangles.push([v00, v11, v10]);
            } else {
                triangles.push([v00, v01, v10]);
                triangles.push([v10, v01, v11]);
            }
        }
    }

    (vertices, triangles)
}

/// Deforms `image` using `mesh` at `time` without spring physics.
pub fn deform_image_with_puppet(image: &ImageF32, mesh: &PuppetMesh, time: f64) -> ImageF32 {
    deform_image_with_puppet_physics(image, mesh, time, &PuppetPhysicsConfig::default())
}

/// Deforms `image` using `mesh` at `time`, applying all 5 `PuppetPinKind` behaviors
/// (`Position`, `Advanced`, `Bend`, `Starch`, `Overlap`) and optional damped spring physics.
pub fn deform_image_with_puppet_physics(
    image: &ImageF32,
    mesh: &PuppetMesh,
    time: f64,
    physics: &PuppetPhysicsConfig,
) -> ImageF32 {
    if !mesh.enabled || image.is_empty() || mesh.pins.is_empty() {
        return image.clone();
    }

    let (generated_verts, generated_tris);
    let (rest_verts, tris): (&[[f32; 2]], &[[u32; 3]]) =
        if mesh.vertices.is_empty() || mesh.triangles.is_empty() {
            let density = if mesh.density == 0 { 16 } else { mesh.density };
            let (v, t) = generate_mesh_from_image(image, density, mesh.expansion);
            generated_verts = v;
            generated_tris = t;
            (&generated_verts, &generated_tris)
        } else {
            (&mesh.vertices, &mesh.triangles)
        };

    if rest_verts.is_empty() || tris.is_empty() {
        return image.clone();
    }

    // 1. Evaluate all pins at `time` (with optional damped spring integration on animated pins).
    let deform_pins = evaluate_deform_pins(&mesh.pins, time, physics);
    let starch_pins = evaluate_starch_pins(&mesh.pins, time);
    let overlap_pins = evaluate_overlap_pins(&mesh.pins, time);

    // 2. Compute deformed vertex positions via Similarity MLS + Advanced/Bend local transforms.
    let mut deformed_verts: Vec<[f32; 2]> = rest_verts
        .iter()
        .map(|&v| deform_vertex(v, &deform_pins))
        .collect();

    // 3. Apply optional gravity sag to secondary (unpinned) vertices when spring physics enabled.
    if physics.enable_spring && physics.gravity_y.abs() > 1e-5 {
        apply_gravity_sag(
            rest_verts,
            &mut deformed_verts,
            &deform_pins,
            &starch_pins,
            physics,
        );
    }

    // 4. Apply Starch pins: enforce local rigidity (Kabsch 2D rigid fit) within `starch_extent`.
    if !starch_pins.is_empty() {
        apply_starch_rigidity(rest_verts, &mut deformed_verts, &starch_pins);
    }

    // 5. Compute per-vertex Overlap z-depth and painter-sort triangles back-to-front.
    let vertex_z = compute_overlap_depths(rest_verts, &overlap_pins);
    let mut sorted_tris: Vec<(usize, f32)> = tris
        .iter()
        .enumerate()
        .filter_map(|(ti, &[i0, i1, i2])| {
            let (i0, i1, i2) = (i0 as usize, i1 as usize, i2 as usize);
            if i0 >= rest_verts.len() || i1 >= rest_verts.len() || i2 >= rest_verts.len() {
                return None;
            }
            let z = (vertex_z[i0] + vertex_z[i1] + vertex_z[i2]) / 3.0;
            Some((ti, z))
        })
        .collect();

    sorted_tris.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));

    // 6. Rasterize deformed textured triangles back-to-front with bilinear sampling.
    rasterize_deformed_mesh(image, rest_verts, &deformed_verts, tris, &sorted_tris)
}

// ---------------------------------------------------------------------------
// Pin Evaluation & Spring Follow-Through Physics
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct EvalDeformPin {
    kind: PuppetPinKind,
    rest: [f32; 2],
    target: [f32; 2],
    rotation_rad: f32,
    scale: f32,
}

#[derive(Clone, Debug)]
struct EvalStarchPin {
    rest: [f32; 2],
    rigidity: f32,
    extent: f32,
}

#[derive(Clone, Debug)]
struct EvalOverlapPin {
    rest: [f32; 2],
    in_front: f32,
    extent: f32,
}

fn evaluate_deform_pins(
    pins: &[PuppetPin],
    time: f64,
    physics: &PuppetPhysicsConfig,
) -> Vec<EvalDeformPin> {
    let mut out = Vec::new();
    for pin in pins {
        if !matches!(
            pin.kind,
            PuppetPinKind::Position | PuppetPinKind::Advanced | PuppetPinKind::Bend
        ) {
            continue;
        }
        let rest = [pin.rest_position[0] as f32, pin.rest_position[1] as f32];
        let raw_target = match pin.kind {
            PuppetPinKind::Bend => rest,
            _ => {
                let p = pin.position.eval_at(time).as_vec2().unwrap_or(pin.rest_position);
                [p[0] as f32, p[1] as f32]
            }
        };

        let target = if physics.enable_spring && pin.kind != PuppetPinKind::Bend && pin.position.is_animated() {
            simulate_spring_vec2(pin, time, physics)
        } else {
            raw_target
        };

        let (rotation_rad, scale) = match pin.kind {
            PuppetPinKind::Advanced | PuppetPinKind::Bend => {
                let rot_deg = if physics.enable_spring && pin.rotation.is_animated() {
                    simulate_spring_scalar(&pin.rotation, time, physics)
                } else {
                    pin.rotation.eval_at(time).as_f64().unwrap_or(0.0) as f32
                };
                let sc_pct = if physics.enable_spring && pin.scale.is_animated() {
                    simulate_spring_scalar(&pin.scale, time, physics)
                } else {
                    pin.scale.eval_at(time).as_f64().unwrap_or(100.0) as f32
                };
                (rot_deg.to_radians(), (sc_pct * 0.01).clamp(0.01, 10.0))
            }
            _ => (0.0, 1.0),
        };

        out.push(EvalDeformPin {
            kind: pin.kind,
            rest,
            target,
            rotation_rad,
            scale,
        });
    }
    out
}

fn evaluate_starch_pins(pins: &[PuppetPin], time: f64) -> Vec<EvalStarchPin> {
    pins.iter()
        .filter(|p| p.kind == PuppetPinKind::Starch)
        .filter_map(|p| {
            let amount = p.starch_amount.eval_at(time).as_f64().unwrap_or(100.0) as f32;
            let extent = p.starch_extent.eval_at(time).as_f64().unwrap_or(50.0) as f32;
            let rigidity = (amount / 100.0).clamp(0.0, 1.0);
            if rigidity <= 1e-5 || extent <= 1e-3 {
                return None;
            }
            Some(EvalStarchPin {
                rest: [p.rest_position[0] as f32, p.rest_position[1] as f32],
                rigidity,
                extent,
            })
        })
        .collect()
}

fn evaluate_overlap_pins(pins: &[PuppetPin], time: f64) -> Vec<EvalOverlapPin> {
    pins.iter()
        .filter(|p| p.kind == PuppetPinKind::Overlap)
        .filter_map(|p| {
            let in_front = p.overlap_in_front.eval_at(time).as_f64().unwrap_or(50.0) as f32;
            let extent = p.overlap_extent.eval_at(time).as_f64().unwrap_or(50.0) as f32;
            if extent <= 1e-3 {
                return None;
            }
            Some(EvalOverlapPin {
                rest: [p.rest_position[0] as f32, p.rest_position[1] as f32],
                in_front,
                extent,
            })
        })
        .collect()
}

/// Integrates a damped harmonic spring oscillator for an animated pin's 2D position up to `time`.
fn simulate_spring_vec2(pin: &PuppetPin, time: f64, physics: &PuppetPhysicsConfig) -> [f32; 2] {
    let t_end = time.max(0.0);
    let t_start = (t_end - 3.0).max(0.0);
    let initial = pin
        .position
        .eval_at(t_start)
        .as_vec2()
        .unwrap_or(pin.rest_position);
    let mut pos = [initial[0] as f32, initial[1] as f32];
    if t_end <= t_start + 1e-6 {
        return pos;
    }

    let k = physics.stiffness.max(1.0);
    let c = physics.damping.max(0.1);
    let fps = physics.fps.clamp(1.0, 240.0);
    let substeps_per_frame = ((k.sqrt() as f64 / fps).ceil() as usize * 6).clamp(4, 64);
    let total_steps = (((t_end - t_start) * fps * substeps_per_frame as f64).ceil() as usize)
        .clamp(1, 20_000);
    let dt = ((t_end - t_start) / total_steps as f64) as f32;

    let mut vel = [0.0_f32; 2];
    for step in 1..=total_steps {
        let t = t_start + (t_end - t_start) * (step as f64 / total_steps as f64);
        let tgt = pin
            .position
            .eval_at(t)
            .as_vec2()
            .unwrap_or(pin.rest_position);
        let ax = k * (tgt[0] as f32 - pos[0]) - c * vel[0];
        let ay = k * (tgt[1] as f32 - pos[1]) - c * vel[1];
        vel[0] += ax * dt;
        vel[1] += ay * dt;
        pos[0] += vel[0] * dt;
        pos[1] += vel[1] * dt;
    }
    pos
}

/// Integrates a damped harmonic spring oscillator for a scalar animated property up to `time`.
fn simulate_spring_scalar(
    prop: &crate::model::Property,
    time: f64,
    physics: &PuppetPhysicsConfig,
) -> f32 {
    let t_end = time.max(0.0);
    let t_start = (t_end - 3.0).max(0.0);
    let mut pos = prop.eval_at(t_start).as_f64().unwrap_or(0.0) as f32;
    if t_end <= t_start + 1e-6 {
        return pos;
    }

    let k = physics.stiffness.max(1.0);
    let c = physics.damping.max(0.1);
    let fps = physics.fps.clamp(1.0, 240.0);
    let substeps_per_frame = ((k.sqrt() as f64 / fps).ceil() as usize * 6).clamp(4, 64);
    let total_steps = (((t_end - t_start) * fps * substeps_per_frame as f64).ceil() as usize)
        .clamp(1, 20_000);
    let dt = ((t_end - t_start) / total_steps as f64) as f32;

    let mut vel = 0.0_f32;
    for step in 1..=total_steps {
        let t = t_start + (t_end - t_start) * (step as f64 / total_steps as f64);
        let tgt = prop.eval_at(t).as_f64().unwrap_or(0.0) as f32;
        let a = k * (tgt - pos) - c * vel;
        vel += a * dt;
        pos += vel * dt;
    }
    pos
}

// ---------------------------------------------------------------------------
// MLS + Advanced/Bend Deformation, Gravity Sag, Starch Rigidity, Overlap Depth
// ---------------------------------------------------------------------------

fn deform_vertex(v: [f32; 2], pins: &[EvalDeformPin]) -> [f32; 2] {
    if pins.is_empty() {
        return v;
    }

    // 1. Compute base Moving Least Squares (Similarity MLS) deformation from pin positions.
    let mut v_mls = if pins.len() == 1 {
        let p = &pins[0];
        [v[0] + (p.target[0] - p.rest[0]), v[1] + (p.target[1] - p.rest[1])]
    } else {
        similarity_mls(v, pins)
    };

    // 2. Blend local rotation + scale deltas from `Advanced` and `Bend` pins.
    let has_rot_scale = pins.iter().any(|p| {
        matches!(p.kind, PuppetPinKind::Advanced | PuppetPinKind::Bend)
            && (p.rotation_rad.abs() > 1e-5 || (p.scale - 1.0).abs() > 1e-5)
    });

    if has_rot_scale {
        let mut weights = Vec::with_capacity(pins.len());
        let mut w_sum = 0.0_f32;
        let eps_sq = 1.0_f32;
        for p in pins {
            let dx = v[0] - p.rest[0];
            let dy = v[1] - p.rest[1];
            let w = 1.0 / (dx * dx + dy * dy + eps_sq);
            weights.push(w);
            w_sum += w;
        }
        if w_sum > 1e-12 {
            let mut delta = [0.0_f32; 2];
            for (p, &w) in pins.iter().zip(weights.iter()) {
                if !matches!(p.kind, PuppetPinKind::Advanced | PuppetPinKind::Bend) {
                    continue;
                }
                if p.rotation_rad.abs() <= 1e-5 && (p.scale - 1.0).abs() <= 1e-5 {
                    continue;
                }
                let wn = w / w_sum;
                let rx = v_mls[0] - p.target[0];
                let ry = v_mls[1] - p.target[1];
                let (sr, cr) = p.rotation_rad.sin_cos();
                let tx = p.scale * (cr * rx - sr * ry);
                let ty = p.scale * (sr * rx + cr * ry);
                delta[0] += wn * (tx - rx);
                delta[1] += wn * (ty - ry);
            }
            v_mls[0] += delta[0];
            v_mls[1] += delta[1];
        }
    }

    v_mls
}

/// Closed-form 2D Similarity Moving Least Squares (Schaefer et al. 2006).
fn similarity_mls(v: [f32; 2], pins: &[EvalDeformPin]) -> [f32; 2] {
    let mut w_sum = 0.0_f32;
    let mut p_star = [0.0_f32; 2];
    let mut q_star = [0.0_f32; 2];
    let mut weights = Vec::with_capacity(pins.len());

    for pin in pins {
        let dx = v[0] - pin.rest[0];
        let dy = v[1] - pin.rest[1];
        let dist_sq = dx * dx + dy * dy;
        if dist_sq < 1e-6 {
            return pin.target;
        }
        let w = 1.0 / dist_sq;
        weights.push(w);
        w_sum += w;
        p_star[0] += w * pin.rest[0];
        p_star[1] += w * pin.rest[1];
        q_star[0] += w * pin.target[0];
        q_star[1] += w * pin.target[1];
    }

    if w_sum <= 1e-12 {
        return v;
    }
    p_star[0] /= w_sum;
    p_star[1] /= w_sum;
    q_star[0] /= w_sum;
    q_star[1] /= w_sum;

    let mut mu_s = 0.0_f32;
    let mut a = 0.0_f32;
    let mut b = 0.0_f32;

    for (pin, &w) in pins.iter().zip(weights.iter()) {
        let phx = pin.rest[0] - p_star[0];
        let phy = pin.rest[1] - p_star[1];
        let qhx = pin.target[0] - q_star[0];
        let qhy = pin.target[1] - q_star[1];

        mu_s += w * (phx * phx + phy * phy);
        a += w * (phx * qhx + phy * qhy);
        b += w * (phx * qhy - phy * qhx);
    }

    let vx = v[0] - p_star[0];
    let vy = v[1] - p_star[1];

    if mu_s <= 1e-6 {
        return [q_star[0] + vx, q_star[1] + vy];
    }

    let inv_mu = 1.0 / mu_s;
    let ma = a * inv_mu;
    let mb = b * inv_mu;
    [
        q_star[0] + (ma * vx - mb * vy),
        q_star[1] + (mb * vx + ma * vy),
    ]
}

fn apply_gravity_sag(
    rest_verts: &[[f32; 2]],
    deformed_verts: &mut [[f32; 2]],
    deform_pins: &[EvalDeformPin],
    starch_pins: &[EvalStarchPin],
    physics: &PuppetPhysicsConfig,
) {
    let k = physics.stiffness.max(1.0);
    let base_sag = physics.gravity_y / k;
    let pin_radius_sq = 32.0_f32 * 32.0_f32;

    for (rv, dv) in rest_verts.iter().zip(deformed_verts.iter_mut()) {
        // Vertices close to deform pins are anchored; distant vertices sag smoothly.
        let min_pin_d2 = deform_pins
            .iter()
            .map(|p| {
                let dx = rv[0] - p.rest[0];
                let dy = rv[1] - p.rest[1];
                dx * dx + dy * dy
            })
            .fold(f32::INFINITY, f32::min);

        let anchor_factor = if min_pin_d2.is_finite() {
            (min_pin_d2 / (min_pin_d2 + pin_radius_sq)).clamp(0.0, 1.0)
        } else {
            1.0
        };

        // Starch pins resist gravity sag.
        let mut stiff = 0.0_f32;
        for sp in starch_pins {
            let dx = rv[0] - sp.rest[0];
            let dy = rv[1] - sp.rest[1];
            let d = (dx * dx + dy * dy).sqrt();
            if d < sp.extent {
                let t = 1.0 - (d / sp.extent);
                let falloff = t * t * (3.0 - 2.0 * t);
                stiff = stiff.max(sp.rigidity * falloff);
            }
        }

        dv[1] += base_sag * anchor_factor * (1.0 - stiff);
    }
}

/// Applies local 2D rigid Kabsch/Procrustes projection around every `Starch` pin so starched
/// regions resist stretching and bending proportional to `starch_amount` within `starch_extent`.
fn apply_starch_rigidity(
    rest_verts: &[[f32; 2]],
    deformed_verts: &mut [[f32; 2]],
    starch_pins: &[EvalStarchPin],
) {
    for sp in starch_pins {
        let mut w_sum = 0.0_f32;
        let mut c_rest = [0.0_f32; 2];
        let mut c_def = [0.0_f32; 2];

        let mut influence: Vec<(usize, f32)> = Vec::new();
        for (i, &rv) in rest_verts.iter().enumerate() {
            let dx = rv[0] - sp.rest[0];
            let dy = rv[1] - sp.rest[1];
            let d = (dx * dx + dy * dy).sqrt();
            if d < sp.extent {
                let u = d / sp.extent;
                let falloff = (1.0 - u * u).powi(2);
                if falloff > 1e-5 {
                    influence.push((i, falloff));
                    w_sum += falloff;
                    c_rest[0] += falloff * rv[0];
                    c_rest[1] += falloff * rv[1];
                    c_def[0] += falloff * deformed_verts[i][0];
                    c_def[1] += falloff * deformed_verts[i][1];
                }
            }
        }

        if influence.len() < 2 || w_sum <= 1e-6 {
            continue;
        }
        c_rest[0] /= w_sum;
        c_rest[1] /= w_sum;
        c_def[0] /= w_sum;
        c_def[1] /= w_sum;

        // Solve best-fit pure 2D rotation angle minimizing weighted squared error.
        let mut dot_acc = 0.0_f32;
        let mut cross_acc = 0.0_f32;
        for &(i, f) in &influence {
            let rx = rest_verts[i][0] - c_rest[0];
            let ry = rest_verts[i][1] - c_rest[1];
            let dx = deformed_verts[i][0] - c_def[0];
            let dy = deformed_verts[i][1] - c_def[1];
            dot_acc += f * (rx * dx + ry * dy);
            cross_acc += f * (rx * dy - ry * dx);
        }

        let norm = (dot_acc * dot_acc + cross_acc * cross_acc).sqrt();
        let (cos_t, sin_t) = if norm > 1e-6 {
            (dot_acc / norm, cross_acc / norm)
        } else {
            (1.0, 0.0)
        };

        for &(i, f) in &influence {
            let rx = rest_verts[i][0] - c_rest[0];
            let ry = rest_verts[i][1] - c_rest[1];
            let rigid_x = c_def[0] + (cos_t * rx - sin_t * ry);
            let rigid_y = c_def[1] + (sin_t * rx + cos_t * ry);
            let blend = (sp.rigidity * f).clamp(0.0, 1.0);
            deformed_verts[i][0] += (rigid_x - deformed_verts[i][0]) * blend;
            deformed_verts[i][1] += (rigid_y - deformed_verts[i][1]) * blend;
        }
    }
}

fn compute_overlap_depths(rest_verts: &[[f32; 2]], overlap_pins: &[EvalOverlapPin]) -> Vec<f32> {
    let mut z = vec![0.0_f32; rest_verts.len()];
    if overlap_pins.is_empty() {
        return z;
    }
    for (zi, rv) in z.iter_mut().zip(rest_verts.iter()) {
        let mut depth = 0.0_f32;
        for op in overlap_pins {
            let dx = rv[0] - op.rest[0];
            let dy = rv[1] - op.rest[1];
            let d = (dx * dx + dy * dy).sqrt();
            if d < op.extent {
                let t = 1.0 - d / op.extent;
                let falloff = t * t * (3.0 - 2.0 * t);
                depth += op.in_front * falloff;
            }
        }
        *zi = depth;
    }
    z
}

// ---------------------------------------------------------------------------
// Painter-Sorted Affine Textured Triangle Rasterizer (Bilinear Sampling)
// ---------------------------------------------------------------------------

#[inline]
fn edge_fn(a: [f32; 2], b: [f32; 2], p: [f32; 2]) -> f32 {
    (p[0] - a[0]) * (b[1] - a[1]) - (p[1] - a[1]) * (b[0] - a[0])
}

#[inline]
fn is_top_left_edge(a: [f32; 2], b: [f32; 2]) -> bool {
    let dy = b[1] - a[1];
    let dx = b[0] - a[0];
    dy > 0.0 || (dy == 0.0 && dx < 0.0)
}

fn rasterize_deformed_mesh(
    src: &ImageF32,
    rest_verts: &[[f32; 2]],
    deformed_verts: &[[f32; 2]],
    tris: &[[u32; 3]],
    sorted_tris: &[(usize, f32)],
) -> ImageF32 {
    let w = src.width as usize;
    let h = src.height as usize;
    let mut out = ImageF32::new(src.width, src.height);
    let mut written = vec![false; w * h];

    for &(ti, _z) in sorted_tris {
        let [i0, i1, i2] = tris[ti];
        let d0 = deformed_verts[i0 as usize];
        let mut d1 = deformed_verts[i1 as usize];
        let mut d2 = deformed_verts[i2 as usize];
        let u0 = rest_verts[i0 as usize];
        let mut u1 = rest_verts[i1 as usize];
        let mut u2 = rest_verts[i2 as usize];

        let mut area = edge_fn(d0, d1, d2);
        if area.abs() < 1e-5 {
            continue;
        }
        if area < 0.0 {
            std::mem::swap(&mut d1, &mut d2);
            std::mem::swap(&mut u1, &mut u2);
            area = -area;
        }

        let inv_area = 1.0 / area;

        let min_x = d0[0].min(d1[0]).min(d2[0]).floor().max(0.0) as isize;
        let min_y = d0[1].min(d1[1]).min(d2[1]).floor().max(0.0) as isize;
        let max_x = d0[0].max(d1[0]).max(d2[0]).ceil().min((w - 1) as f32) as isize;
        let max_y = d0[1].max(d1[1]).max(d2[1]).ceil().min((h - 1) as f32) as isize;

        if min_x > max_x || min_y > max_y {
            continue;
        }

        let tl0 = is_top_left_edge(d1, d2);
        let tl1 = is_top_left_edge(d2, d0);
        let tl2 = is_top_left_edge(d0, d1);
        let eps = 1e-4_f32 * area.max(1.0);

        for py in min_y..=max_y {
            let fy = py as f32;
            for px in min_x..=max_x {
                let p = [px as f32, fy];
                let w0 = edge_fn(d1, d2, p);
                let w1 = edge_fn(d2, d0, p);
                let w2 = edge_fn(d0, d1, p);

                if w0 < -eps || w1 < -eps || w2 < -eps {
                    continue;
                }

                let idx = (py as usize) * w + (px as usize);
                let strictly_inside = w0 > eps && w1 > eps && w2 > eps;
                if !strictly_inside {
                    let owns_edge = (w0 > eps || (w0 >= -eps && tl0))
                        && (w1 > eps || (w1 >= -eps && tl1))
                        && (w2 > eps || (w2 >= -eps && tl2));
                    if !owns_edge && written[idx] {
                        continue;
                    }
                }

                let b0 = (w0 * inv_area).clamp(0.0, 1.0);
                let b1 = (w1 * inv_area).clamp(0.0, 1.0);
                let b2 = (w2 * inv_area).clamp(0.0, 1.0);
                let b_sum = b0 + b1 + b2;
                let (b0, b1, b2) = if b_sum > 1e-6 {
                    (b0 / b_sum, b1 / b_sum, b2 / b_sum)
                } else {
                    (1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0)
                };

                let sx = b0 * u0[0] + b1 * u1[0] + b2 * u2[0];
                let sy = b0 * u0[1] + b1 * u1[1] + b2 * u2[1];

                let sample = src.sample_bilinear(sx, sy);
                let sa = sample[3].clamp(0.0, 1.0);
                if sa <= 1e-6 {
                    continue;
                }

                written[idx] = true;
                let off = idx * 4;
                let da = out.data[off + 3].clamp(0.0, 1.0);
                if da <= 1e-6 {
                    out.data[off] = sample[0];
                    out.data[off + 1] = sample[1];
                    out.data[off + 2] = sample[2];
                    out.data[off + 3] = sa;
                } else {
                    let out_a = (sa + da * (1.0 - sa)).clamp(0.0, 1.0);
                    let inv_a = 1.0 / out_a;
                    let dw = da * (1.0 - sa);
                    out.data[off] = (sample[0] * sa + out.data[off] * dw) * inv_a;
                    out.data[off + 1] = (sample[1] * sa + out.data[off + 1] * dw) * inv_a;
                    out.data[off + 2] = (sample[2] * sa + out.data[off + 2] * dw) * inv_a;
                    out.data[off + 3] = out_a;
                }
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{PropValue, Property};

    fn make_bar_image(w: u32, h: u32) -> ImageF32 {
        let mut img = ImageF32::new(w, h);
        // Horizontal colored bar: left half red, right half blue.
        for y in 24..40 {
            for x in 10..90 {
                let color = if x < 50 {
                    [1.0, 0.0, 0.0, 1.0]
                } else {
                    [0.0, 0.0, 1.0, 1.0]
                };
                img.set_pixel(x, y, color);
            }
        }
        img
    }

    fn centroid_of_alpha(img: &ImageF32) -> [f32; 2] {
        let mut sx = 0.0_f64;
        let mut sy = 0.0_f64;
        let mut sum = 0.0_f64;
        for y in 0..img.height {
            for x in 0..img.width {
                let a = img.get_pixel(x as i32, y as i32)[3] as f64;
                if a > 0.05 {
                    sx += x as f64 * a;
                    sy += y as f64 * a;
                    sum += a;
                }
            }
        }
        if sum <= 0.0 {
            [0.0, 0.0]
        } else {
            [(sx / sum) as f32, (sy / sum) as f32]
        }
    }

    #[test]
    fn generates_silhouette_mesh_and_preserves_identity() {
        let img = make_bar_image(100, 64);
        let (verts, tris) = generate_mesh_from_image(&img, 12, 2.0);
        assert!(!verts.is_empty());
        assert!(!tris.is_empty());

        let mut mesh = PuppetMesh {
            enabled: true,
            expansion: 2.0,
            density: 12,
            vertices: verts,
            triangles: tris,
            pins: vec![PuppetPin::new(1, "Pin 1", PuppetPinKind::Position, [50.0, 32.0])],
        };

        let ident = deform_image_with_puppet(&img, &mesh, 0.0);
        let p_left = ident.get_pixel(25, 32);
        let p_right = ident.get_pixel(75, 32);
        assert!(p_left[0] > 0.9 && p_left[3] > 0.9);
        assert!(p_right[2] > 0.9 && p_right[3] > 0.9);

        // Position pin moves bar downward by +12px.
        mesh.pins[0].position = Property::new(2, "Position", "", PropValue::Vec2([50.0, 44.0]));
        let moved = deform_image_with_puppet(&img, &mesh, 0.0);
        let c_orig = centroid_of_alpha(&img);
        let c_moved = centroid_of_alpha(&moved);
        assert!((c_moved[1] - c_orig[1] - 12.0).abs() < 1.5);
    }

    #[test]
    fn advanced_and_bend_pins_rotate_and_scale() {
        let img = make_bar_image(100, 100);
        let (verts, tris) = generate_mesh_from_image(&img, 12, 2.0);

        // Bend pin rotates horizontal bar by 90 degrees around its center (50, 32).
        let mut bend_pin = PuppetPin::new(10, "Bend", PuppetPinKind::Bend, [50.0, 32.0]);
        bend_pin.rotation = Property::new(11, "Rotation", "", PropValue::Scalar(90.0));
        let mesh_bend = PuppetMesh {
            enabled: true,
            expansion: 2.0,
            density: 12,
            vertices: verts.clone(),
            triangles: tris.clone(),
            pins: vec![bend_pin],
        };
        let bent = deform_image_with_puppet(&img, &mesh_bend, 0.0);
        // After 90 deg rotation, right half (blue, x=75, y=32 -> dx=+25, dy=0) rotates to (50, 57).
        let rot_blue = bent.get_pixel(50, 57);
        assert!(rot_blue[2] > 0.7 && rot_blue[3] > 0.7, "expected rotated blue at (50,57), got {rot_blue:?}");

        // Advanced pin translates + scales up.
        let mut adv_pin = PuppetPin::new(20, "Adv", PuppetPinKind::Advanced, [50.0, 32.0]);
        adv_pin.position = Property::new(21, "Position", "", PropValue::Vec2([50.0, 52.0]));
        adv_pin.scale = Property::new(22, "Scale", "", PropValue::Scalar(120.0));
        let mesh_adv = PuppetMesh {
            enabled: true,
            expansion: 2.0,
            density: 12,
            vertices: verts,
            triangles: tris,
            pins: vec![adv_pin],
        };
        let adv = deform_image_with_puppet(&img, &mesh_adv, 0.0);
        let c_adv = centroid_of_alpha(&adv);
        assert!((c_adv[1] - 52.0).abs() < 2.0);
    }

    #[test]
    fn starch_pin_increases_local_rigidity() {
        let img = make_bar_image(120, 64);
        let (verts, tris) = generate_mesh_from_image(&img, 16, 2.0);

        let p_left = PuppetPin::new(1, "Left", PuppetPinKind::Position, [15.0, 32.0]);
        let mut p_right = PuppetPin::new(2, "Right", PuppetPinKind::Position, [85.0, 32.0]);
        // Stretch right pin outward by +30px.
        p_right.position = Property::new(3, "Position", "", PropValue::Vec2([115.0, 32.0]));

        let pins_no_starch = vec![p_left.clone(), p_right.clone()];
        let deform_pins = evaluate_deform_pins(&pins_no_starch, 0.0, &PuppetPhysicsConfig::default());
        let no_starch_verts: Vec<[f32; 2]> = verts
            .iter()
            .map(|&v| deform_vertex(v, &deform_pins))
            .collect();

        let mut starch = PuppetPin::new(4, "Starch", PuppetPinKind::Starch, [50.0, 32.0]);
        starch.starch_amount = Property::new(5, "Amount", "", PropValue::Scalar(100.0));
        starch.starch_extent = Property::new(6, "Extent", "", PropValue::Scalar(20.0));
        let mut with_starch_verts = no_starch_verts.clone();
        let starch_eval = evaluate_starch_pins(&[starch], 0.0);
        apply_starch_rigidity(&verts, &mut with_starch_verts, &starch_eval);

        // Pick two vertices near the starch pin (around x=45 and x=55) and verify less stretching!
        let idx_a = verts
            .iter()
            .enumerate()
            .min_by(|a, b| {
                let da = (a.1[0] - 45.0).hypot(a.1[1] - 32.0);
                let db = (b.1[0] - 45.0).hypot(b.1[1] - 32.0);
                da.total_cmp(&db)
            })
            .unwrap()
            .0;
        let idx_b = verts
            .iter()
            .enumerate()
            .min_by(|a, b| {
                let da = (a.1[0] - 55.0).hypot(a.1[1] - 32.0);
                let db = (b.1[0] - 55.0).hypot(b.1[1] - 32.0);
                da.total_cmp(&db)
            })
            .unwrap()
            .0;

        let rest_dist = (verts[idx_b][0] - verts[idx_a][0]).hypot(verts[idx_b][1] - verts[idx_a][1]);
        let stretch_free = (no_starch_verts[idx_b][0] - no_starch_verts[idx_a][0])
            .hypot(no_starch_verts[idx_b][1] - no_starch_verts[idx_a][1]);
        let stretch_starched = (with_starch_verts[idx_b][0] - with_starch_verts[idx_a][0])
            .hypot(with_starch_verts[idx_b][1] - with_starch_verts[idx_a][1]);

        assert!(
            (stretch_starched - rest_dist).abs() < (stretch_free - rest_dist).abs(),
            "starch should suppress local stretching: rest={rest_dist}, free={stretch_free}, starched={stretch_starched}"
        );
        let _ = tris;
    }

    #[test]
    fn overlap_pin_controls_front_to_back_painter_order() {
        // Horizontal bar: left half red (x=10..50), right half blue (x=50..90).
        // Fold the right (blue) forearm 180 degrees around the elbow (50, 32) onto the left (red) arm (22, 32).
        let img = make_bar_image(100, 64);
        let (verts, tris) = generate_mesh_from_image(&img, 16, 1.0);

        let p_shoulder = PuppetPin::new(1, "Shoulder", PuppetPinKind::Position, [22.0, 32.0]);
        let p_elbow = PuppetPin::new(2, "Elbow", PuppetPinKind::Position, [50.0, 32.0]);
        let mut p_hand = PuppetPin::new(3, "Hand", PuppetPinKind::Position, [78.0, 32.0]);
        p_hand.position = Property::new(4, "Pos", "", PropValue::Vec2([22.0, 32.0]));

        // Case 1: Red upper arm in front (+100), Blue forearm behind (-100).
        let mut ov_red = PuppetPin::new(5, "OvRed", PuppetPinKind::Overlap, [22.0, 32.0]);
        ov_red.overlap_in_front = Property::new(6, "InFront", "", PropValue::Scalar(100.0));
        ov_red.overlap_extent = Property::new(7, "Extent", "", PropValue::Scalar(24.0));
        let mut ov_blue = PuppetPin::new(8, "OvBlue", PuppetPinKind::Overlap, [78.0, 32.0]);
        ov_blue.overlap_in_front = Property::new(9, "InFront", "", PropValue::Scalar(-100.0));
        ov_blue.overlap_extent = Property::new(10, "Extent", "", PropValue::Scalar(24.0));

        let mesh_red_front = PuppetMesh {
            enabled: true,
            expansion: 1.0,
            density: 16,
            vertices: verts.clone(),
            triangles: tris.clone(),
            pins: vec![
                p_shoulder.clone(),
                p_elbow.clone(),
                p_hand.clone(),
                ov_red.clone(),
                ov_blue.clone(),
            ],
        };
        let out1 = deform_image_with_puppet(&img, &mesh_red_front, 0.0);
        let c1 = out1.get_pixel(22, 32);
        assert!(c1[0] > 0.8 && c1[2] < 0.2, "expected red on top at (22,32), got {c1:?}");

        // Case 2: Swap overlap depths so Blue forearm is in front (+100) and Red behind (-100).
        ov_red.overlap_in_front = Property::new(11, "InFront", "", PropValue::Scalar(-100.0));
        ov_blue.overlap_in_front = Property::new(12, "InFront", "", PropValue::Scalar(100.0));
        let mesh_blue_front = PuppetMesh {
            enabled: true,
            expansion: 1.0,
            density: 16,
            vertices: verts,
            triangles: tris,
            pins: vec![p_shoulder, p_elbow, p_hand, ov_red, ov_blue],
        };
        let out2 = deform_image_with_puppet(&img, &mesh_blue_front, 0.0);
        let c2 = out2.get_pixel(22, 32);
        assert!(c2[2] > 0.8 && c2[0] < 0.2, "expected blue on top at (22,32), got {c2:?}");
    }

    #[test]
    fn spring_physics_produces_follow_through_lag_and_gravity_sag() {
        let img = make_bar_image(100, 80);
        let (verts, tris) = generate_mesh_from_image(&img, 10, 2.0);

        let mut pin = PuppetPin::new(1, "Pin", PuppetPinKind::Position, [50.0, 32.0]);
        pin.position.add_keyframe(0.0, PropValue::Vec2([50.0, 32.0]));
        pin.position.add_keyframe(0.1, PropValue::Vec2([50.0, 56.0]));

        let mesh = PuppetMesh {
            enabled: true,
            expansion: 2.0,
            density: 10,
            vertices: verts,
            triangles: tris,
            pins: vec![pin],
        };

        let no_spring = deform_image_with_puppet(&img, &mesh, 0.1);
        let spring_cfg = PuppetPhysicsConfig {
            enable_spring: true,
            stiffness: 80.0,
            damping: 8.0,
            gravity_y: 0.0,
            fps: 30.0,
        };
        let with_spring = deform_image_with_puppet_physics(&img, &mesh, 0.1, &spring_cfg);

        let cy_exact = centroid_of_alpha(&no_spring)[1];
        let cy_spring = centroid_of_alpha(&with_spring)[1];
        assert!(
            cy_spring < cy_exact - 1.0,
            "spring should lag behind rapid pin motion at t=0.1: exact={cy_exact}, spring={cy_spring}"
        );

        // Gravity sags unpinned ends downward while leaving auto-mesh working when vertices are empty.
        let static_pin = PuppetPin::new(2, "Anchor", PuppetPinKind::Position, [20.0, 32.0]);
        let auto_mesh = PuppetMesh {
            enabled: true,
            expansion: 2.0,
            density: 12,
            vertices: Vec::new(),
            triangles: Vec::new(),
            pins: vec![static_pin],
        };
        let grav_cfg = PuppetPhysicsConfig {
            enable_spring: true,
            stiffness: 50.0,
            damping: 10.0,
            gravity_y: 500.0,
            fps: 30.0,
        };
        let sagged = deform_image_with_puppet_physics(&img, &auto_mesh, 0.0, &grav_cfg);
        let c_orig = centroid_of_alpha(&img);
        let c_sag = centroid_of_alpha(&sagged);
        assert!(
            c_sag[1] > c_orig[1] + 2.0,
            "gravity_y should sag unpinned vertices downward: orig={}, sag={}",
            c_orig[1],
            c_sag[1]
        );
    }
}

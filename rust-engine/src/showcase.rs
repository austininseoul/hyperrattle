//! Flagship built-in showcase projects for RattleFX UI demos, CLI renders, and automated tests.
//!
//! Provides 4 rich multi-layer animated compositions exercising every subsystem:
//! - [`ShowcaseKind::AnimatedTitle`]: Kinetic "RATTLEFX" title with Text Animator, HDR Glow, Drop Shadow,
//!   animated accent shapes, and Gradient Ramp backdrop.
//! - [`ShowcaseKind::ParticleBurst`]: 3D Particle Emitter (`ec.sim.ccparticleworld`) + Radial Light Burst +
//!   HDR Glow + animated core halo.
//! - [`ShowcaseKind::Scene3DShadows`]: Intersecting 3D cards cast onto a 3D floor by a soft-shadow Spot Light
//!   with Two-Node Camera animation.
//! - [`ShowcaseKind::LottieBadge`]: Pure-vector Shape Layer badge with Trim Paths, Repeater, Easy Ease
//!   keyframes, and Bezier mask ready for bidirectional Lottie JSON/dotLottie export.

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

use crate::effects::instantiate_effect;
use crate::model::{
    BezierPath, BlendMode, CameraKind, FrameRate, Layer, LightKind, LineCap, LineJoin, Marker, Mask,
    PolystarKind, Project, PropValue, Property, RangeSelectorShape, RepeaterComposite, ShapeItem,
    ShapeTransform, TextAlign, TextAnimator, TrimMultipleShapes,
};

/// Built-in flagship showcase project presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ShowcaseKind {
    AnimatedTitle,
    ParticleBurst,
    Scene3DShadows,
    LottieBadge,
}

impl ShowcaseKind {
    pub const ALL: [Self; 4] = [
        Self::AnimatedTitle,
        Self::ParticleBurst,
        Self::Scene3DShadows,
        Self::LottieBadge,
    ];

    /// Parses a showcase kind from CLI/UI/MCP names.
    pub fn from_name(name: &str) -> Option<Self> {
        let key: String = name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        match key.as_str() {
            "title" | "animatedtitle" | "main" => Some(Self::AnimatedTitle),
            "particles" | "particle" | "particleburst" => Some(Self::ParticleBurst),
            "3d" | "scene3d" | "scene3dshadows" | "shadows" => Some(Self::Scene3DShadows),
            "lottie" | "badge" | "lottiebadge" => Some(Self::LottieBadge),
            _ => None,
        }
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::AnimatedTitle => "title",
            Self::ParticleBurst => "particles",
            Self::Scene3DShadows => "3d",
            Self::LottieBadge => "lottie",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::AnimatedTitle => "Animated Title",
            Self::ParticleBurst => "Particle Burst",
            Self::Scene3DShadows => "3D Scene & Soft Shadows",
            Self::LottieBadge => "Lottie Vector Badge",
        }
    }

    /// Hero frame time (in seconds) showcasing peak visual motion and effects.
    pub const fn default_preview_time(self) -> f64 {
        match self {
            Self::AnimatedTitle => 1.35,
            Self::ParticleBurst => 1.5,
            Self::Scene3DShadows => 1.2,
            Self::LottieBadge => 1.2,
        }
    }
}

/// Builds a complete editable [`Project`] for the requested [`ShowcaseKind`].
pub fn build_showcase(kind: ShowcaseKind) -> Project {
    match kind {
        ShowcaseKind::AnimatedTitle => build_animated_title(),
        ShowcaseKind::ParticleBurst => build_particle_burst(),
        ShowcaseKind::Scene3DShadows => build_scene_3d_shadows(),
        ShowcaseKind::LottieBadge => build_lottie_badge(),
    }
}

fn set_effect_param(eff: &mut crate::model::EffectInstance, param_name: &str, val: PropValue) {
    if let Some(p) = eff.param_by_name_mut(param_name) {
        p.value = val;
    }
}

fn add_effect_with_params(
    proj: &mut Project,
    layer: &mut Layer,
    effect_id: &str,
    overrides: &[(&str, PropValue)],
) {
    let uid = proj.alloc_uid();
    let mut next_p = proj.next_uid;
    if let Some(mut eff) = instantiate_effect(uid, &mut next_p, effect_id) {
        proj.next_uid = next_p;
        for (name, val) in overrides {
            set_effect_param(&mut eff, name, val.clone());
        }
        layer.effects.push(eff);
    }
}

fn build_animated_title() -> Project {
    let mut proj = Project::new("RattleFX — Animated Title");
    proj.bits_per_channel = 32;
    let duration = 6.0;
    let comp_id = proj.create_comp("Animated Title", 1920, 1080, FrameRate::FPS_30, duration);

    // Layer 5 (bottom): Deep gradient backdrop
    let mut bg = Layer::new_solid(
        proj.alloc_uid(),
        "Cosmic Backdrop",
        1920,
        1080,
        [0.04, 0.05, 0.11, 1.0],
        duration,
    );
    bg.label = 9;
    add_effect_with_params(
        &mut proj,
        &mut bg,
        "ec.generate.gradientramp",
        &[
            ("start_of_ramp", PropValue::Vec2([0.5, 0.35])),
            ("start_color", PropValue::Color([0.14, 0.09, 0.28, 1.0])),
            ("end_of_ramp", PropValue::Vec2([0.5, 1.0])),
            ("end_color", PropValue::Color([0.02, 0.03, 0.08, 1.0])),
            ("ramp_shape", PropValue::Enum(1)), // Radial Ramp
        ],
    );

    // Layer 4: Concentric animated accent rings
    let mut rings = Layer::new_shape(proj.alloc_uid(), "Accent Rings", 1920, 1080, duration);
    rings.label = 8;
    rings.transform.position.value = PropValue::Vec3([960.0, 520.0, 0.0]);
    rings.transform.opacity.value = PropValue::Scalar(55.0);
    let mut trim_end = Property::new(proj.alloc_uid(), "End", "ADBE Vector Trim End", PropValue::Scalar(100.0));
    trim_end.add_keyframe(0.1, PropValue::Scalar(0.0));
    trim_end.add_keyframe(1.4, PropValue::Scalar(100.0));
    trim_end.easy_ease(0);
    trim_end.easy_ease(1);
    let mut trim_offset = Property::new(proj.alloc_uid(), "Offset", "ADBE Vector Trim Offset", PropValue::Scalar(0.0));
    trim_offset.add_keyframe(0.0, PropValue::Scalar(-90.0));
    trim_offset.add_keyframe(4.0, PropValue::Scalar(180.0));
    trim_offset.easy_ease(0);
    trim_offset.easy_ease(1);

    let ring_group = ShapeItem::Group {
        uid: proj.alloc_uid(),
        name: "Outer Halo Ring".to_string(),
        enabled: true,
        blend_mode: BlendMode::Normal,
        items: vec![
            ShapeItem::Ellipse {
                uid: proj.alloc_uid(),
                name: "Ring Path".to_string(),
                enabled: true,
                size: Property::new(proj.alloc_uid(), "Size", "ADBE Vector Ellipse Size", PropValue::Vec2([760.0, 760.0])),
                position: Property::new(proj.alloc_uid(), "Position", "ADBE Vector Ellipse Position", PropValue::Vec2([0.0, 0.0])),
                reversed: false,
            },
            ShapeItem::TrimPaths {
                uid: proj.alloc_uid(),
                name: "Trim Paths 1".to_string(),
                enabled: true,
                start: Property::new(proj.alloc_uid(), "Start", "ADBE Vector Trim Start", PropValue::Scalar(0.0)),
                end: trim_end,
                offset: trim_offset,
                mode: TrimMultipleShapes::Simultaneously,
            },
            ShapeItem::Stroke {
                uid: proj.alloc_uid(),
                name: "Cyan Stroke".to_string(),
                enabled: true,
                blend_mode: BlendMode::Normal,
                color: Property::new(proj.alloc_uid(), "Color", "ADBE Vector Stroke Color", PropValue::Color([0.22, 0.82, 1.0, 1.0])),
                opacity: Property::new(proj.alloc_uid(), "Opacity", "ADBE Vector Stroke Opacity", PropValue::Scalar(90.0)),
                width: Property::new(proj.alloc_uid(), "Stroke Width", "ADBE Vector Stroke Width", PropValue::Scalar(5.0)),
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                miter_limit: Property::new(proj.alloc_uid(), "Miter Limit", "ADBE Vector Stroke Miter Limit", PropValue::Scalar(4.0)),
                dashes: Vec::new(),
                dash_offset: Property::new(proj.alloc_uid(), "Dash Offset", "ADBE Vector Stroke Dash Offset", PropValue::Scalar(0.0)),
            },
        ],
        transform: ShapeTransform::default(),
    };
    rings.shapes.push(ring_group);
    add_effect_with_params(
        &mut proj,
        &mut rings,
        "ec.stylize.glow",
        &[
            ("glow_threshold", PropValue::Scalar(30.0)),
            ("glow_radius", PropValue::Scalar(22.0)),
            ("glow_intensity", PropValue::Scalar(1.3)),
        ],
    );

    // Layer 3: Animated Accent Shape Bar beneath hero title
    let mut bar = Layer::new_shape(proj.alloc_uid(), "Accent Bar", 1920, 1080, duration);
    bar.label = 11;
    bar.transform.position.value = PropValue::Vec3([960.0, 608.0, 0.0]);
    bar.transform.scale.add_keyframe(0.25, PropValue::Vec3([0.0, 100.0, 100.0]));
    bar.transform.scale.add_keyframe(1.15, PropValue::Vec3([100.0, 100.0, 100.0]));
    bar.transform.scale.easy_ease(0);
    bar.transform.scale.easy_ease(1);
    let bar_group = ShapeItem::Group {
        uid: proj.alloc_uid(),
        name: "Bar Group".to_string(),
        enabled: true,
        blend_mode: BlendMode::Normal,
        items: vec![
            ShapeItem::Rect {
                uid: proj.alloc_uid(),
                name: "Rectangle 1".to_string(),
                enabled: true,
                size: Property::new(proj.alloc_uid(), "Size", "ADBE Vector Rect Size", PropValue::Vec2([680.0, 10.0])),
                position: Property::new(proj.alloc_uid(), "Position", "ADBE Vector Rect Position", PropValue::Vec2([0.0, 0.0])),
                roundness: Property::new(proj.alloc_uid(), "Roundness", "ADBE Vector Rect Roundness", PropValue::Scalar(5.0)),
                reversed: false,
            },
            ShapeItem::Fill {
                uid: proj.alloc_uid(),
                name: "Amber Fill".to_string(),
                enabled: true,
                blend_mode: BlendMode::Normal,
                color: Property::new(proj.alloc_uid(), "Color", "ADBE Vector Fill Color", PropValue::Color([1.0, 0.62, 0.18, 1.0])),
                opacity: Property::new(proj.alloc_uid(), "Opacity", "ADBE Vector Fill Opacity", PropValue::Scalar(100.0)),
                fill_rule: crate::model::FillRule::NonZero,
            },
        ],
        transform: ShapeTransform::default(),
    };
    bar.shapes.push(bar_group);
    add_effect_with_params(
        &mut proj,
        &mut bar,
        "ec.stylize.glow",
        &[
            ("glow_threshold", PropValue::Scalar(25.0)),
            ("glow_radius", PropValue::Scalar(18.0)),
            ("glow_intensity", PropValue::Scalar(1.4)),
        ],
    );

    // Layer 2: Subtitle Text Layer
    let mut sub = Layer::new_text(
        proj.alloc_uid(),
        "Subtitle",
        "32-BIT HDR MOTION GRAPHICS ENGINE",
        1920,
        1080,
        duration,
    );
    sub.label = 14;
    sub.transform.position.add_keyframe(0.55, PropValue::Vec3([960.0, 705.0, 0.0]));
    sub.transform.position.add_keyframe(1.35, PropValue::Vec3([960.0, 675.0, 0.0]));
    sub.transform.position.easy_ease(0);
    sub.transform.position.easy_ease(1);
    sub.transform.opacity.add_keyframe(0.55, PropValue::Scalar(0.0));
    sub.transform.opacity.add_keyframe(1.25, PropValue::Scalar(100.0));
    sub.transform.opacity.easy_ease(0);
    sub.transform.opacity.easy_ease(1);
    if let Some(ref mut doc) = sub.text {
        doc.font_size = 34.0;
        doc.tracking = 12.0;
        doc.fill_color = [0.76, 0.88, 1.0, 1.0];
        doc.align = TextAlign::Center;
    }

    // Layer 1 (top): Hero "RATTLEFX" Text with Range Selector Animator + Glow + Drop Shadow
    let mut title = Layer::new_text(proj.alloc_uid(), "RATTLEFX Title", "RATTLEFX", 1920, 1080, duration);
    title.label = 1;
    title.transform.position.value = PropValue::Vec3([960.0, 520.0, 0.0]);
    title.transform.scale.add_keyframe(0.0, PropValue::Vec3([92.0, 92.0, 100.0]));
    title.transform.scale.add_keyframe(1.6, PropValue::Vec3([100.0, 100.0, 100.0]));
    title.transform.scale.easy_ease(0);
    title.transform.scale.easy_ease(1);
    if let Some(ref mut doc) = title.text {
        doc.font_size = 152.0;
        doc.tracking = 16.0;
        doc.faux_bold = true;
        doc.fill_color = [1.0, 0.98, 0.94, 1.0];
        doc.align = TextAlign::Center;

        let mut anim = TextAnimator::new(proj.alloc_uid(), "Kinetic Rise In");
        if let Some(sel) = anim.selectors.first_mut() {
            sel.shape = RangeSelectorShape::RampUp;
            sel.start.add_keyframe(0.0, PropValue::Scalar(0.0));
            sel.start.add_keyframe(1.2, PropValue::Scalar(100.0));
            sel.start.easy_ease(0);
            sel.start.easy_ease(1);
            sel.ease_high.value = PropValue::Scalar(55.0);
        }
        anim.position = Some(Property::new(
            proj.alloc_uid(),
            "Position",
            "ADBE Text Position 3D",
            PropValue::Vec3([0.0, -56.0, 0.0]),
        ));
        anim.opacity = Some(Property::new(
            proj.alloc_uid(),
            "Opacity",
            "ADBE Text Opacity",
            PropValue::Scalar(0.0),
        ));
        anim.scale = Some(Property::new(
            proj.alloc_uid(),
            "Scale",
            "ADBE Text Scale 3D",
            PropValue::Vec3([118.0, 118.0, 100.0]),
        ));
        doc.animators.push(anim);
    }
    add_effect_with_params(
        &mut proj,
        &mut title,
        "ec.perspective.dropshadow",
        &[
            ("shadow_color", PropValue::Color([0.02, 0.01, 0.06, 1.0])),
            ("opacity", PropValue::Scalar(72.0)),
            ("direction", PropValue::Scalar(135.0)),
            ("distance", PropValue::Scalar(14.0)),
            ("softness", PropValue::Scalar(22.0)),
        ],
    );
    add_effect_with_params(
        &mut proj,
        &mut title,
        "ec.stylize.glow",
        &[
            ("glow_threshold", PropValue::Scalar(48.0)),
            ("glow_radius", PropValue::Scalar(26.0)),
            ("glow_intensity", PropValue::Scalar(1.25)),
            ("glow_colors", PropValue::Enum(1)), // A & B Colors
            ("color_a", PropValue::Color([1.0, 0.72, 0.28, 1.0])),
            ("color_b", PropValue::Color([0.24, 0.78, 1.0, 1.0])),
        ],
    );

    if let Some(comp) = proj.comp_by_id_mut(comp_id) {
        comp.bg_color = [0.03, 0.04, 0.09, 1.0];
        comp.markers.push(Marker::new(0.0, "Intro"));
        comp.markers.push(Marker::new(1.35, "Hero Frame"));
        comp.markers.push(Marker::new(4.5, "Outro"));
        // Stack top-to-bottom (index 0 is frontmost)
        comp.layers = vec![title, sub, bar, rings, bg];
    }

    proj
}

fn build_particle_burst() -> Project {
    let mut proj = Project::new("RattleFX — Particle Burst");
    proj.bits_per_channel = 32;
    let duration = 6.0;
    let comp_id = proj.create_comp("Particle Burst", 1920, 1080, FrameRate::FPS_30, duration);

    // Layer 4: Dark nebula radial backdrop
    let mut bg = Layer::new_solid(
        proj.alloc_uid(),
        "Nebula Backdrop",
        1920,
        1080,
        [0.02, 0.02, 0.05, 1.0],
        duration,
    );
    bg.label = 9;
    add_effect_with_params(
        &mut proj,
        &mut bg,
        "ec.generate.gradientramp",
        &[
            ("start_of_ramp", PropValue::Vec2([0.5, 0.48])),
            ("start_color", PropValue::Color([0.11, 0.04, 0.19, 1.0])),
            ("end_of_ramp", PropValue::Vec2([0.5, 1.05])),
            ("end_color", PropValue::Color([0.01, 0.01, 0.03, 1.0])),
            ("ramp_shape", PropValue::Enum(1)),
        ],
    );

    // Layer 3: Glowing core energy halo
    let mut core = Layer::new_shape(proj.alloc_uid(), "Energy Core", 1920, 1080, duration);
    core.label = 2;
    core.blend_mode = BlendMode::Add;
    core.transform.position.value = PropValue::Vec3([960.0, 500.0, 0.0]);
    core.transform.scale.add_keyframe(0.0, PropValue::Vec3([65.0, 65.0, 100.0]));
    core.transform.scale.add_keyframe(1.5, PropValue::Vec3([115.0, 115.0, 100.0]));
    core.transform.scale.add_keyframe(3.0, PropValue::Vec3([85.0, 85.0, 100.0]));
    core.transform.scale.easy_ease(0);
    core.transform.scale.easy_ease(1);
    core.transform.scale.easy_ease(2);
    core.shapes.push(ShapeItem::Group {
        uid: proj.alloc_uid(),
        name: "Core Disc".to_string(),
        enabled: true,
        blend_mode: BlendMode::Normal,
        items: vec![
            ShapeItem::Ellipse {
                uid: proj.alloc_uid(),
                name: "Disc".to_string(),
                enabled: true,
                size: Property::new(proj.alloc_uid(), "Size", "ADBE Vector Ellipse Size", PropValue::Vec2([170.0, 170.0])),
                position: Property::new(proj.alloc_uid(), "Position", "ADBE Vector Ellipse Position", PropValue::Vec2([0.0, 0.0])),
                reversed: false,
            },
            ShapeItem::Fill {
                uid: proj.alloc_uid(),
                name: "Core Fill".to_string(),
                enabled: true,
                blend_mode: BlendMode::Normal,
                color: Property::new(proj.alloc_uid(), "Color", "ADBE Vector Fill Color", PropValue::Color([1.2, 0.65, 0.25, 0.85])),
                opacity: Property::new(proj.alloc_uid(), "Opacity", "ADBE Vector Fill Opacity", PropValue::Scalar(85.0)),
                fill_rule: crate::model::FillRule::NonZero,
            },
        ],
        transform: ShapeTransform::default(),
    });
    add_effect_with_params(
        &mut proj,
        &mut core,
        "ec.stylize.glow",
        &[
            ("glow_threshold", PropValue::Scalar(15.0)),
            ("glow_radius", PropValue::Scalar(48.0)),
            ("glow_intensity", PropValue::Scalar(1.8)),
        ],
    );

    // Layer 2: 3D Particle Emitter + Radial Light Burst + HDR Glow
    let mut particles = Layer::new_solid(
        proj.alloc_uid(),
        "3D Particle Burst",
        1920,
        1080,
        [0.0, 0.0, 0.0, 0.0],
        duration,
    );
    particles.label = 11;
    particles.blend_mode = BlendMode::Add;
    add_effect_with_params(
        &mut proj,
        &mut particles,
        "ec.sim.ccparticleworld",
        &[
            ("birth_rate", PropValue::Scalar(150.0)),
            ("longevity", PropValue::Scalar(2.6)),
            ("position_x", PropValue::Scalar(0.0)),
            ("position_y", PropValue::Scalar(-0.04)),
            ("radius_x", PropValue::Scalar(0.08)),
            ("radius_y", PropValue::Scalar(0.08)),
            ("radius_z", PropValue::Scalar(0.08)),
            ("animation", PropValue::Enum(0)), // Explosive
            ("velocity", PropValue::Scalar(1.35)),
            ("gravity", PropValue::Scalar(0.24)),
            ("resistance", PropValue::Scalar(0.12)),
            ("floor_y", PropValue::Scalar(0.75)),
            ("floor_action", PropValue::Enum(1)), // Bounce
            ("particle_type", PropValue::Enum(0)), // Faded Sphere
            ("birth_size", PropValue::Scalar(18.0)),
            ("death_size", PropValue::Scalar(4.0)),
            ("birth_color", PropValue::Color([2.4, 1.55, 0.35, 1.0])),
            ("death_color", PropValue::Color([1.5, 0.16, 0.82, 0.0])),
            ("composite_on_original", PropValue::Bool(false)),
        ],
    );
    add_effect_with_params(
        &mut proj,
        &mut particles,
        "ec.generate.cclightburst",
        &[
            ("center", PropValue::Vec2([0.5, 0.46])),
            ("ray_length", PropValue::Scalar(62.0)),
            ("intensity", PropValue::Scalar(130.0)),
        ],
    );
    add_effect_with_params(
        &mut proj,
        &mut particles,
        "ec.stylize.glow",
        &[
            ("glow_threshold", PropValue::Scalar(40.0)),
            ("glow_radius", PropValue::Scalar(26.0)),
            ("glow_intensity", PropValue::Scalar(1.5)),
        ],
    );

    // Layer 1: Title caption in lower third
    let mut title = Layer::new_text(proj.alloc_uid(), "Burst Title", "PARTICLE BURST", 1920, 1080, duration);
    title.label = 1;
    title.transform.position.value = PropValue::Vec3([960.0, 910.0, 0.0]);
    title.transform.opacity.add_keyframe(0.2, PropValue::Scalar(0.0));
    title.transform.opacity.add_keyframe(1.0, PropValue::Scalar(100.0));
    title.transform.opacity.easy_ease(0);
    title.transform.opacity.easy_ease(1);
    if let Some(ref mut doc) = title.text {
        doc.font_size = 86.0;
        doc.tracking = 18.0;
        doc.faux_bold = true;
        doc.fill_color = [1.0, 0.96, 0.9, 1.0];
        doc.align = TextAlign::Center;
    }
    add_effect_with_params(
        &mut proj,
        &mut title,
        "ec.perspective.dropshadow",
        &[
            ("opacity", PropValue::Scalar(80.0)),
            ("distance", PropValue::Scalar(10.0)),
            ("softness", PropValue::Scalar(18.0)),
        ],
    );

    if let Some(comp) = proj.comp_by_id_mut(comp_id) {
        comp.bg_color = [0.01, 0.01, 0.03, 1.0];
        comp.markers.push(Marker::new(1.5, "Peak Burst"));
        comp.layers = vec![title, particles, core, bg];
    }

    proj
}

fn build_scene_3d_shadows() -> Project {
    let mut proj = Project::new("RattleFX — 3D Soft Shadows");
    proj.bits_per_channel = 32;
    let duration = 6.0;
    let comp_id = proj.create_comp("3D Shadows", 1920, 1080, FrameRate::FPS_30, duration);

    // Camera (Two-Node with smooth orbital pan)
    let mut cam = Layer::new_camera(proj.alloc_uid(), "Hero 3D Camera", 1920, 1080, duration);
    cam.transform.position.add_keyframe(0.0, PropValue::Vec3([740.0, 380.0, -1180.0]));
    cam.transform.position.add_keyframe(3.0, PropValue::Vec3([1180.0, 420.0, -1080.0]));
    cam.transform.position.add_keyframe(6.0, PropValue::Vec3([740.0, 380.0, -1180.0]));
    cam.transform.position.easy_ease(0);
    cam.transform.position.easy_ease(1);
    cam.transform.position.easy_ease(2);
    if let Some(ref mut c) = cam.camera {
        c.kind = CameraKind::TwoNode;
        c.point_of_interest.value = PropValue::Vec3([960.0, 560.0, 80.0]);
        c.zoom.value = PropValue::Scalar(1550.0);
    }

    // Key Spot Light with soft ray-traced shadows
    let mut spot = Layer::new_light(proj.alloc_uid(), "Key Spot Light", LightKind::Spot, 1920, 1080, duration);
    spot.transform.position.value = PropValue::Vec3([540.0, 100.0, -540.0]);
    if let Some(ref mut l) = spot.light {
        l.point_of_interest.value = PropValue::Vec3([960.0, 620.0, 80.0]);
        l.color.value = PropValue::Color([1.0, 0.96, 0.90, 1.0]);
        l.intensity.value = PropValue::Scalar(145.0);
        l.cone_angle.value = PropValue::Scalar(82.0);
        l.cone_feather.value = PropValue::Scalar(45.0);
        l.casts_shadows.value = PropValue::Bool(true);
        l.shadow_darkness.value = PropValue::Scalar(82.0);
        l.shadow_diffusion.value = PropValue::Scalar(16.0);
    }

    // Soft cool fill ambient light
    let mut fill = Layer::new_light(proj.alloc_uid(), "Studio Fill Ambient", LightKind::Ambient, 1920, 1080, duration);
    if let Some(ref mut l) = fill.light {
        l.color.value = PropValue::Color([0.74, 0.84, 1.0, 1.0]);
        l.intensity.value = PropValue::Scalar(34.0);
    }

    // Intersecting 3D Cards
    let mut card_gold = Layer::new_solid(proj.alloc_uid(), "Gold Accent Card", 280, 280, [0.98, 0.74, 0.18, 1.0], duration);
    card_gold.is_3d = true;
    card_gold.label = 2;
    card_gold.transform.position.value = PropValue::Vec3([960.0, 440.0, -60.0]);
    card_gold.transform.y_rotation.add_keyframe(0.0, PropValue::Scalar(-18.0));
    card_gold.transform.y_rotation.add_keyframe(3.0, PropValue::Scalar(24.0));
    card_gold.transform.y_rotation.easy_ease(0);
    card_gold.transform.y_rotation.easy_ease(1);
    card_gold.transform.z_rotation.value = PropValue::Scalar(12.0);
    card_gold.material.casts_shadows.value = PropValue::Enum(1);
    card_gold.material.accepts_shadows.value = PropValue::Bool(true);
    card_gold.material.specular_intensity.value = PropValue::Scalar(65.0);

    let mut card_cyan = Layer::new_solid(proj.alloc_uid(), "Cyan Intersect Card", 460, 320, [0.14, 0.78, 0.94, 1.0], duration);
    card_cyan.is_3d = true;
    card_cyan.label = 8;
    card_cyan.transform.position.value = PropValue::Vec3([1040.0, 520.0, 50.0]);
    card_cyan.transform.y_rotation.add_keyframe(0.0, PropValue::Scalar(38.0));
    card_cyan.transform.y_rotation.add_keyframe(3.0, PropValue::Scalar(-22.0));
    card_cyan.transform.y_rotation.easy_ease(0);
    card_cyan.transform.y_rotation.easy_ease(1);
    card_cyan.transform.x_rotation.value = PropValue::Scalar(-8.0);
    card_cyan.material.casts_shadows.value = PropValue::Enum(1);
    card_cyan.material.accepts_shadows.value = PropValue::Bool(true);

    let mut card_coral = Layer::new_solid(proj.alloc_uid(), "Coral Hero Card", 480, 340, [0.96, 0.34, 0.24, 1.0], duration);
    card_coral.is_3d = true;
    card_coral.label = 1;
    card_coral.transform.position.value = PropValue::Vec3([850.0, 530.0, 75.0]);
    card_coral.transform.y_rotation.add_keyframe(0.0, PropValue::Scalar(-34.0));
    card_coral.transform.y_rotation.add_keyframe(3.0, PropValue::Scalar(20.0));
    card_coral.transform.y_rotation.easy_ease(0);
    card_coral.transform.y_rotation.easy_ease(1);
    card_coral.material.casts_shadows.value = PropValue::Enum(1);
    card_coral.material.accepts_shadows.value = PropValue::Bool(true);

    // 3D Floor receiving soft ray-traced shadows
    let mut floor = Layer::new_solid(proj.alloc_uid(), "Shadow Floor", 1800, 1800, [0.46, 0.50, 0.58, 1.0], duration);
    floor.is_3d = true;
    floor.label = 9;
    floor.transform.position.value = PropValue::Vec3([960.0, 730.0, 180.0]);
    floor.transform.x_rotation.value = PropValue::Scalar(90.0);
    floor.material.casts_shadows.value = PropValue::Enum(0);
    floor.material.accepts_shadows.value = PropValue::Bool(true);
    floor.material.accepts_lights.value = PropValue::Bool(true);
    floor.material.diffuse.value = PropValue::Scalar(82.0);
    floor.material.ambient.value = PropValue::Scalar(32.0);

    // 2D Studio Backdrop underneath 3D bin
    let mut bg = Layer::new_solid(proj.alloc_uid(), "Studio Backdrop", 1920, 1080, [0.05, 0.06, 0.10, 1.0], duration);
    bg.label = 15;
    add_effect_with_params(
        &mut proj,
        &mut bg,
        "ec.generate.gradientramp",
        &[
            ("start_of_ramp", PropValue::Vec2([0.5, 0.0])),
            ("start_color", PropValue::Color([0.09, 0.11, 0.17, 1.0])),
            ("end_of_ramp", PropValue::Vec2([0.5, 1.0])),
            ("end_color", PropValue::Color([0.02, 0.03, 0.05, 1.0])),
        ],
    );

    if let Some(comp) = proj.comp_by_id_mut(comp_id) {
        comp.bg_color = [0.03, 0.04, 0.07, 1.0];
        comp.markers.push(Marker::new(1.2, "Shadow Hero View"));
        comp.layers = vec![cam, spot, fill, card_gold, card_cyan, card_coral, floor, bg];
    }

    proj
}

fn build_lottie_badge() -> Project {
    let mut proj = Project::new("RattleFX — Lottie Vector Badge");
    proj.bits_per_channel = 8;
    let duration = 4.0;
    let comp_id = proj.create_comp("Lottie Badge", 1080, 1080, FrameRate::FPS_30, duration);

    // Layer 4: Clean dark badge background solid
    let bg = Layer::new_solid(proj.alloc_uid(), "Badge Backdrop", 1080, 1080, [0.07, 0.08, 0.13, 1.0], duration);

    // Layer 3: Radial Petals with Repeater (pure vector Lottie-compatible!)
    let mut petals = Layer::new_shape(proj.alloc_uid(), "Radial Petals", 1080, 1080, duration);
    petals.label = 8;
    petals.transform.position.value = PropValue::Vec3([540.0, 490.0, 0.0]);
    petals.transform.z_rotation.add_keyframe(0.0, PropValue::Scalar(0.0));
    petals.transform.z_rotation.add_keyframe(4.0, PropValue::Scalar(90.0));
    petals.transform.z_rotation.easy_ease(0);
    petals.transform.z_rotation.easy_ease(1);
    let mut rep_tr = ShapeTransform::default();
    rep_tr.rotation.value = PropValue::Scalar(45.0);
    let petals_group = ShapeItem::Group {
        uid: proj.alloc_uid(),
        name: "Petal Group".to_string(),
        enabled: true,
        blend_mode: BlendMode::Normal,
        items: vec![
            ShapeItem::Ellipse {
                uid: proj.alloc_uid(),
                name: "Petal".to_string(),
                enabled: true,
                size: Property::new(proj.alloc_uid(), "Size", "ADBE Vector Ellipse Size", PropValue::Vec2([76.0, 190.0])),
                position: Property::new(proj.alloc_uid(), "Position", "ADBE Vector Ellipse Position", PropValue::Vec2([0.0, -180.0])),
                reversed: false,
            },
            ShapeItem::Fill {
                uid: proj.alloc_uid(),
                name: "Petal Fill".to_string(),
                enabled: true,
                blend_mode: BlendMode::Normal,
                color: Property::new(proj.alloc_uid(), "Color", "ADBE Vector Fill Color", PropValue::Color([0.24, 0.56, 0.98, 1.0])),
                opacity: Property::new(proj.alloc_uid(), "Opacity", "ADBE Vector Fill Opacity", PropValue::Scalar(82.0)),
                fill_rule: crate::model::FillRule::NonZero,
            },
            ShapeItem::Repeater {
                uid: proj.alloc_uid(),
                name: "Repeater 1".to_string(),
                enabled: true,
                copies: Property::new(proj.alloc_uid(), "Copies", "ADBE Vector Repeater Copies", PropValue::Scalar(8.0)),
                offset: Property::new(proj.alloc_uid(), "Offset", "ADBE Vector Repeater Offset", PropValue::Scalar(0.0)),
                composite: RepeaterComposite::Below,
                transform: rep_tr,
                start_opacity: Property::new(proj.alloc_uid(), "Start Opacity", "ADBE Vector Repeater Start Opacity", PropValue::Scalar(100.0)),
                end_opacity: Property::new(proj.alloc_uid(), "End Opacity", "ADBE Vector Repeater End Opacity", PropValue::Scalar(65.0)),
            },
        ],
        transform: ShapeTransform::default(),
    };
    petals.shapes.push(petals_group);

    // Layer 2: Animated Trim Paths Ring
    let mut ring = Layer::new_shape(proj.alloc_uid(), "Animated Ring", 1080, 1080, duration);
    ring.label = 11;
    ring.transform.position.value = PropValue::Vec3([540.0, 490.0, 0.0]);
    let mut trim_end = Property::new(proj.alloc_uid(), "End", "ADBE Vector Trim End", PropValue::Scalar(100.0));
    trim_end.add_keyframe(0.0, PropValue::Scalar(10.0));
    trim_end.add_keyframe(1.4, PropValue::Scalar(100.0));
    trim_end.easy_ease(0);
    trim_end.easy_ease(1);
    let mut trim_off = Property::new(proj.alloc_uid(), "Offset", "ADBE Vector Trim Offset", PropValue::Scalar(0.0));
    trim_off.add_keyframe(0.0, PropValue::Scalar(0.0));
    trim_off.add_keyframe(4.0, PropValue::Scalar(360.0));
    ring.shapes.push(ShapeItem::Group {
        uid: proj.alloc_uid(),
        name: "Ring Group".to_string(),
        enabled: true,
        blend_mode: BlendMode::Normal,
        items: vec![
            ShapeItem::Ellipse {
                uid: proj.alloc_uid(),
                name: "Outer Circle".to_string(),
                enabled: true,
                size: Property::new(proj.alloc_uid(), "Size", "ADBE Vector Ellipse Size", PropValue::Vec2([640.0, 640.0])),
                position: Property::new(proj.alloc_uid(), "Position", "ADBE Vector Ellipse Position", PropValue::Vec2([0.0, 0.0])),
                reversed: false,
            },
            ShapeItem::TrimPaths {
                uid: proj.alloc_uid(),
                name: "Trim Paths 1".to_string(),
                enabled: true,
                start: Property::new(proj.alloc_uid(), "Start", "ADBE Vector Trim Start", PropValue::Scalar(0.0)),
                end: trim_end,
                offset: trim_off,
                mode: TrimMultipleShapes::Simultaneously,
            },
            ShapeItem::Stroke {
                uid: proj.alloc_uid(),
                name: "Ring Stroke".to_string(),
                enabled: true,
                blend_mode: BlendMode::Normal,
                color: Property::new(proj.alloc_uid(), "Color", "ADBE Vector Stroke Color", PropValue::Color([0.16, 0.92, 0.84, 1.0])),
                opacity: Property::new(proj.alloc_uid(), "Opacity", "ADBE Vector Stroke Opacity", PropValue::Scalar(100.0)),
                width: Property::new(proj.alloc_uid(), "Stroke Width", "ADBE Vector Stroke Width", PropValue::Scalar(24.0)),
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                miter_limit: Property::new(proj.alloc_uid(), "Miter Limit", "ADBE Vector Stroke Miter Limit", PropValue::Scalar(4.0)),
                dashes: Vec::new(),
                dash_offset: Property::new(proj.alloc_uid(), "Dash Offset", "ADBE Vector Stroke Dash Offset", PropValue::Scalar(0.0)),
            },
        ],
        transform: ShapeTransform::default(),
    });

    // Layer 1: Center Star Emblem with Easy Ease scale pop and circular Mask
    let mut emblem = Layer::new_shape(proj.alloc_uid(), "Center Emblem", 1080, 1080, duration);
    emblem.label = 2;
    emblem.transform.position.value = PropValue::Vec3([540.0, 490.0, 0.0]);
    emblem.transform.scale.add_keyframe(0.0, PropValue::Vec3([40.0, 40.0, 100.0]));
    emblem.transform.scale.add_keyframe(0.9, PropValue::Vec3([108.0, 108.0, 100.0]));
    emblem.transform.scale.add_keyframe(1.4, PropValue::Vec3([100.0, 100.0, 100.0]));
    emblem.transform.scale.easy_ease(0);
    emblem.transform.scale.easy_ease(1);
    emblem.transform.scale.easy_ease(2);
    emblem.masks.push(Mask::new(
        proj.alloc_uid(),
        "Badge Mask",
        BezierPath::ellipse(540.0, 540.0, 260.0, 260.0),
    ));
    emblem.shapes.push(ShapeItem::Group {
        uid: proj.alloc_uid(),
        name: "Star Emblem".to_string(),
        enabled: true,
        blend_mode: BlendMode::Normal,
        items: vec![
            ShapeItem::Polystar {
                uid: proj.alloc_uid(),
                name: "Polystar 1".to_string(),
                enabled: true,
                kind: PolystarKind::Star,
                points: Property::new(proj.alloc_uid(), "Points", "ADBE Vector Star Points", PropValue::Scalar(5.0)),
                position: Property::new(proj.alloc_uid(), "Position", "ADBE Vector Star Position", PropValue::Vec2([0.0, 0.0])),
                rotation: Property::new(proj.alloc_uid(), "Rotation", "ADBE Vector Star Rotation", PropValue::Scalar(0.0)),
                inner_radius: Property::new(proj.alloc_uid(), "Inner Radius", "ADBE Vector Star Inner Radius", PropValue::Scalar(66.0)),
                outer_radius: Property::new(proj.alloc_uid(), "Outer Radius", "ADBE Vector Star Outer Radius", PropValue::Scalar(150.0)),
                inner_roundness: Property::new(proj.alloc_uid(), "Inner Roundness", "ADBE Vector Star Inner Round", PropValue::Scalar(12.0)),
                outer_roundness: Property::new(proj.alloc_uid(), "Outer Roundness", "ADBE Vector Star Outer Round", PropValue::Scalar(12.0)),
                reversed: false,
            },
            ShapeItem::Fill {
                uid: proj.alloc_uid(),
                name: "Star Fill".to_string(),
                enabled: true,
                blend_mode: BlendMode::Normal,
                color: Property::new(proj.alloc_uid(), "Color", "ADBE Vector Fill Color", PropValue::Color([0.99, 0.72, 0.20, 1.0])),
                opacity: Property::new(proj.alloc_uid(), "Opacity", "ADBE Vector Fill Opacity", PropValue::Scalar(100.0)),
                fill_rule: crate::model::FillRule::NonZero,
            },
            ShapeItem::Stroke {
                uid: proj.alloc_uid(),
                name: "Star Stroke".to_string(),
                enabled: true,
                blend_mode: BlendMode::Normal,
                color: Property::new(proj.alloc_uid(), "Color", "ADBE Vector Stroke Color", PropValue::Color([1.0, 1.0, 1.0, 1.0])),
                opacity: Property::new(proj.alloc_uid(), "Opacity", "ADBE Vector Stroke Opacity", PropValue::Scalar(100.0)),
                width: Property::new(proj.alloc_uid(), "Stroke Width", "ADBE Vector Stroke Width", PropValue::Scalar(8.0)),
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                miter_limit: Property::new(proj.alloc_uid(), "Miter Limit", "ADBE Vector Stroke Miter Limit", PropValue::Scalar(4.0)),
                dashes: Vec::new(),
                dash_offset: Property::new(proj.alloc_uid(), "Dash Offset", "ADBE Vector Stroke Dash Offset", PropValue::Scalar(0.0)),
            },
        ],
        transform: ShapeTransform::default(),
    });

    // Layer 0: Text caption
    let mut label = Layer::new_text(proj.alloc_uid(), "Badge Label", "LOTTIE READY", 1080, 1080, duration);
    label.transform.position.value = PropValue::Vec3([540.0, 945.0, 0.0]);
    label.transform.opacity.add_keyframe(0.2, PropValue::Scalar(0.0));
    label.transform.opacity.add_keyframe(0.9, PropValue::Scalar(100.0));
    label.transform.opacity.easy_ease(0);
    label.transform.opacity.easy_ease(1);
    if let Some(ref mut doc) = label.text {
        doc.font_size = 58.0;
        doc.tracking = 14.0;
        doc.faux_bold = true;
        doc.fill_color = [0.96, 0.98, 1.0, 1.0];
        doc.align = TextAlign::Center;
    }

    if let Some(comp) = proj.comp_by_id_mut(comp_id) {
        comp.bg_color = [0.07, 0.08, 0.13, 1.0];
        comp.markers.push(Marker::new(1.2, "Badge Hero"));
        comp.layers = vec![label, emblem, ring, petals, bg];
    }

    proj
}

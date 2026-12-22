//! Live 64-bin RGB + Luminance vector histogram widget.

use rune::{El, LineCap, Shape, canvas, el};

use crate::state::HistogramBins;
use crate::ui::kit::{Ui, alpha};
use crate::ui::tokens::*;

/// Renders a crisp 64-bin RGB + Luma histogram inside a `w x h` box.
pub fn view(ui: &Ui<'_>, bins: &HistogramBins, w: f32, h: f32) -> El {
    let t = ui.t;
    let mut shape = Shape::new();

    // Subtle quarter gridlines
    for i in 1..4 {
        let x = w * (i as f32 / 4.0);
        shape = shape.line([x, 0.0], [x, h], 1.0, LineCap::Butt, alpha(t.line, 0.6));
    }

    let n = 64usize;
    let bar_w = (w / n as f32).max(1.0);
    for i in 0..n {
        let x = i as f32 * bar_w;
        let lum_h = (bins.luma[i].clamp(0.0, 1.0) * (h - 4.0)).max(0.0);
        if lum_h > 0.5 {
            shape = shape.rect([x, h - lum_h, (bar_w - 0.5).max(1.0), lum_h], alpha(t.text2, 0.28));
        }
    }

    let make_poly = |arr: &[f32; 64]| -> Vec<[f32; 2]> {
        (0..n)
            .map(|i| {
                let x = (i as f32 + 0.5) * bar_w;
                let y = h - arr[i].clamp(0.0, 1.0) * (h - 4.0) - 1.0;
                [x, y]
            })
            .collect()
    };

    shape = shape
        .stroke_with(make_poly(&bins.r), false, 1.2, LineCap::Round, alpha(AXIS_X, 0.85))
        .stroke_with(make_poly(&bins.g), false, 1.2, LineCap::Round, alpha(AXIS_Y, 0.85))
        .stroke_with(make_poly(&bins.b), false, 1.2, LineCap::Round, alpha(AXIS_Z, 0.85));

    el().key("widget.histogram")
        .w(w)
        .h(h)
        .radius(4.0)
        .fill(t.stage)
        .border(1.0, t.line)
        .child(canvas(shape))
}

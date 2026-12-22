//! Subtle, crisp interface motion curves respecting system reduced-motion preferences.

use rune::{Curve, Easing, El, Transition};

const OUT: Easing = Easing::cubic(0.23, 1.0, 0.32, 1.0);
const OPEN: Curve = Curve::tween(0.16, OUT);
const CLOSE: Curve = Curve::tween(0.11, OUT);

pub fn button(e: El) -> El {
    e.press_scale(0.97).hover_motion(Curve::tween(0.09, OUT), Curve::tween(0.14, OUT))
}

pub fn surface(e: El) -> El {
    e.transition(Transition::scale(0.97)).transition_motion(OPEN, CLOSE)
}

pub fn layer(e: El) -> El {
    e.transition(Transition::opacity()).transition_motion(OPEN, CLOSE)
}

pub fn toast(e: El) -> El {
    e.transition(Transition::offset(0.0, 14.0).combined(Transition::opacity())).transition_motion(OPEN, CLOSE)
}

pub fn still(e: El) -> El {
    e.transition(Transition::none())
}

pub fn fold(e: El, open: bool) -> El {
    e.animated_height_auto(open, OPEN)
}

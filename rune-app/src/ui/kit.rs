//! Reusable UI controls (`Ui<'a>`).
//! Every interactive control accepts an explicit automation `key` and invokes state-mutating closures.

use std::cell::RefCell;
use std::rc::Rc;

use rune::time::Instant;
use rune::{
    Color, Cursor, Drag, El, Icon, LineCap, Phase, Pixels, ScrollSpec, Shape, SurfaceFit, TextEdit,
    TextStyle, WheelEvent, canvas, col, el, icon, row, text,
};
use rune_kit::{Kit, TextInput};

use super::icons;
use super::measure;
use super::motion;
use super::number::{self, Num};
use super::tokens::*;
use crate::state::AppState;

/// Gesture phase reported by scrubbable fields and sliders so drags coalesce into one undo step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    Begin,
    Change,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    /// Main call-to-action button.
    Primary,
    Secondary,
    /// Transparent until hovered.
    Quiet,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Look {
    #[default]
    Idle,
    On,
    Disabled,
}

impl Look {
    pub fn on(on: bool) -> Self {
        if on { Look::On } else { Look::Idle }
    }

    pub fn enabled(enabled: bool) -> Self {
        if enabled { Look::Idle } else { Look::Disabled }
    }
}

/// Active inline numeric text edit.
pub struct Typing {
    pub key: String,
    commit: Rc<dyn Fn(&mut AppState, &str)>,
}

/// Ephemeral UI control state (scrubbing, inline typing, open dropdowns, tooltip).
#[derive(Default)]
pub struct ControlState {
    pub typing: Option<Typing>,
    pub typing_edit: TextEditBox,
    scrub: Option<Scrub>,
    last_press: Option<(String, Instant)>,
    /// Key of the currently open select dropdown / popover.
    pub open_select: Option<String>,
    /// Optional active tooltip text + anchor.
    pub tooltip: Option<(String, [f32; 2])>,
}

/// `TextEdit` wrapper with `Default`.
pub struct TextEditBox(pub TextEdit);

impl Default for TextEditBox {
    fn default() -> Self {
        Self(TextEdit::new(""))
    }
}

#[derive(Clone, Copy)]
struct Scrub {
    from: f32,
    start_x: f32,
    live: bool,
}

impl ControlState {
    pub fn is_double(&mut self, key: &str) -> bool {
        let now = Instant::now();
        let double = self.last_press.as_ref().is_some_and(|(k, t)| k == key && now.duration_since(*t).as_millis() < 400);
        self.last_press = (!double).then(|| (key.to_string(), now));
        double
    }
}

impl AppState {
    /// Switches a number field into an inline text editor.
    pub fn begin_typing(&mut self, key: &str, current: &str, commit: impl Fn(&mut AppState, &str) + 'static) {
        self.commit_typing();
        self.controls.typing_edit = TextEditBox(TextEdit::new(current.to_string()));
        self.controls.typing = Some(Typing { key: key.to_string(), commit: Rc::new(commit) });
    }

    /// Commits the active inline number edit if any.
    pub fn commit_typing(&mut self) {
        if let Some(t) = self.controls.typing.take() {
            let text = self.controls.typing_edit.0.text.clone();
            (t.commit)(self, &text);
        }
    }

    pub fn cancel_typing(&mut self) -> bool {
        self.controls.typing.take().is_some()
    }
}

/// View-building context passed to every shell region, panel, widget, and dialog.
pub struct Ui<'a> {
    pub s: &'a AppState,
    pub t: &'static Theme,
    pub kit: &'a Kit,
    pub win: [f32; 2],
    pub moves: bool,
    overlays: RefCell<Vec<El>>,
}

pub fn alpha(c: Color, a: f32) -> Color {
    Color { a: c.a * a, ..c }
}

pub fn scroll() -> ScrollSpec {
    ScrollSpec { stick_bottom: false }
}

impl<'a> Ui<'a> {
    pub fn new(s: &'a AppState, kit: &'a Kit, win: [f32; 2]) -> Self {
        Self { s, t: s.palette.theme(), kit, win, moves: false, overlays: RefCell::default() }
    }

    /// Appends an overlay (popover, dropdown, tooltip) drawn above all panels.
    pub fn overlay(&self, e: El) {
        self.overlays.borrow_mut().push(e);
    }

    pub fn take_overlays(&self) -> Vec<El> {
        self.overlays.take()
    }

    // ---- Text ----

    pub fn text(&self, s: impl Into<String>, style: TextStyle, color: Color) -> El {
        row().child(text(s.into()).font(style).color(color))
    }

    pub fn label(&self, s: impl Into<String>) -> El {
        self.text(s, TY, self.t.text)
    }

    pub fn label2(&self, s: impl Into<String>) -> El {
        self.text(s, TY, self.t.text2)
    }

    pub fn hint(&self, s: impl Into<String>) -> El {
        self.text(s, TY_SMALL, self.t.text3)
    }

    pub fn code(&self, s: impl Into<String>, color: Color) -> El {
        self.text(s, TY_CODE, color)
    }

    /// Wrapped paragraph text at exact width `w`.
    pub fn paragraph(&self, s: impl Into<String>, w: f32) -> El {
        let s = s.into();
        let mut out = col().w(w).gap(2.0);
        let mut line = String::new();
        for word in s.split_whitespace() {
            let next = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if measure::small(&next) > w && !line.is_empty() {
                out = out.child(self.hint(std::mem::take(&mut line)));
                line = word.to_string();
            } else {
                line = next;
            }
        }
        if !line.is_empty() {
            out = out.child(self.hint(line));
        }
        out
    }

    pub fn icon(&self, ic: &'static Icon, size: f32, color: Color) -> El {
        row().size(size, size).center().child(icon(ic, size).color(color))
    }

    // ---- Dividers & Spacers ----

    pub fn hr(&self) -> El {
        el().w_full().h(1.0).fill(self.t.line)
    }

    pub fn vr(&self) -> El {
        el().w(1.0).h(16.0).fill(self.t.line_strong)
    }

    pub fn spacer(&self) -> El {
        el().grow(1.0)
    }

    pub fn gap(&self, h: f32) -> El {
        el().w(1.0).h(h)
    }

    // ---- Buttons ----

    fn icon_btn_sized(&self, key: impl Into<String>, ic: &'static Icon, name: &str, look: Look, side: f32, glyph: f32) -> El {
        let t = self.t;
        let (fill, color) = match look {
            Look::Idle => (Color::TRANSPARENT, t.text2),
            Look::On => (t.selection, t.accent_text),
            Look::Disabled => (Color::TRANSPARENT, alpha(t.text3, 0.45)),
        };
        let b = row()
            .key(key.into())
            .role("button")
            .size(side, side)
            .radius(if side < 26.0 { size::R_FIELD } else { size::R_BUTTON })
            .center()
            .fill(fill)
            .help(name.to_string());
        let b = if look == Look::On {
            b.border(1.0, alpha(t.accent, 0.45))
        } else {
            b
        };
        let b = if look == Look::Disabled {
            b
        } else {
            motion::button(b.hover(if look == Look::On { t.selection } else { t.hover }).cursor(Cursor::Pointer).hit())
        };
        b.child(icon(ic, glyph).color(color))
    }

    /// 28x28 icon button.
    pub fn icon_btn(&self, key: impl Into<String>, ic: &'static Icon, name: &str, look: Look) -> El {
        self.icon_btn_sized(key, ic, name, look, 28.0, 16.0)
    }

    /// 22x22 dense icon button for panel headers and timeline switches.
    pub fn icon_btn_sm(&self, key: impl Into<String>, ic: &'static Icon, name: &str, look: Look) -> El {
        self.icon_btn_sized(key, ic, name, look, 22.0, 13.0)
    }

    pub fn btn(&self, key: impl Into<String>, label: &str, kind: Button) -> El {
        self.btn_look(key, label, kind, Look::Idle)
    }

    pub fn btn_look(&self, key: impl Into<String>, label: &str, kind: Button, look: Look) -> El {
        let t = self.t;
        let (fill, hover, color) = match kind {
            Button::Primary => (t.primary, t.primary_hover, t.on_primary),
            Button::Secondary => (t.control, t.control_hover, t.text),
            Button::Quiet => (Color::TRANSPARENT, t.hover, t.text2),
        };
        let b = row()
            .key(key.into())
            .role("button")
            .h(size::BUTTON_H)
            .w((measure::med(label) + 22.0).ceil())
            .radius(size::R_BUTTON)
            .center();
        let b = match look {
            Look::Disabled => b.fill(alpha(fill, 0.45)),
            Look::On => motion::button(b.fill(t.selection).hover(t.selection).border(1.0, alpha(t.accent, 0.45)).cursor(Cursor::Pointer).hit()),
            Look::Idle => motion::button(b.fill(fill).hover(hover).cursor(Cursor::Pointer).hit()),
        };
        let ink = match look {
            Look::Disabled => alpha(color, 0.5),
            Look::On => t.accent_text,
            Look::Idle => color,
        };
        b.child(text(label.to_string()).font(TY_MED).color(ink))
    }

    pub fn btn_w(label: &str) -> f32 {
        (measure::med(label) + 22.0).ceil()
    }

    pub fn action_btn(&self, key: impl Into<String>, ic: &'static Icon, label: &str) -> El {
        let t = self.t;
        let b = row()
            .key(key.into())
            .role("button")
            .h(size::BUTTON_H)
            .w((measure::ty(label) + 16.0 + 6.0 + 18.0).ceil())
            .radius(size::R_BUTTON)
            .gap(6.0)
            .center()
            .hover(t.hover)
            .cursor(Cursor::Pointer)
            .hit();
        motion::button(b).child(icon(ic, 15.0).color(t.text2)).child(text(label.to_string()).font(TY).color(t.text))
    }

    // ---- Switches, Badges, Tooltips ----

    pub fn switch(&self, on: bool) -> El {
        let t = self.t;
        el().size(28.0, 16.0)
            .radius(8.0)
            .fill(if on { t.accent } else { t.track })
            .hover(if on { t.accent_hover } else { t.track })
            .child(el().absolute(if on { 14.0 } else { 2.0 }, 2.0).size(12.0, 12.0).radius(6.0).fill(t.knob))
    }

    pub fn switch_row(&self, key: impl Into<String>, name: &str, on: bool, set: impl Fn(&mut AppState, bool) + 'static) -> El {
        row()
            .key(key.into())
            .role("switch")
            .w_full()
            .h(28.0)
            .items_center()
            .justify_between()
            .cursor(Cursor::Pointer)
            .hit()
            .on_press(move |st: &mut AppState| set(st, !on))
            .child(text(name.to_string()).font(TY).color(self.t.text2))
            .child(self.switch(on))
    }

    pub fn badge(&self, label: &str, fg: Color, bg: Color) -> El {
        row()
            .h(18.0)
            .px(6.0)
            .radius(4.0)
            .center()
            .fill(bg)
            .child(text(label.to_string()).font(TY_SMALL_MED).color(fg))
    }

    pub fn tooltip(&self, tip: &str, at: [f32; 2]) {
        let t = self.t;
        let w = (measure::small(tip) + 16.0).ceil();
        let h = 24.0;
        let x = at[0].clamp(8.0, (self.win[0] - w - 8.0).max(8.0));
        let y = at[1].clamp(8.0, (self.win[1] - h - 8.0).max(8.0));
        self.overlay(
            row()
                .absolute(x.round(), y.round())
                .size(w, h)
                .radius(5.0)
                .center()
                .fill(t.raised)
                .border(1.0, t.line_strong)
                .shadow(4.0, 12.0, t.shadow)
                .inert()
                .child(text(tip.to_string()).font(TY_SMALL).color(t.text)),
        );
    }

    pub fn segmented(&self, key: &str, options: &[&str], current: usize, w: f32, pick: impl Fn(&mut AppState, usize) + Clone + 'static) -> El {
        let t = self.t;
        let n = options.len().max(1) as f32;
        let part = (w - 4.0) / n;
        let mut out = row().key(key.to_string()).role("radiogroup").w(w).h(26.0).padding(2.0).radius(size::R_BUTTON).fill(t.control);
        for (i, name) in options.iter().enumerate() {
            let on = i == current;
            let pick = pick.clone();
            let mut b = row()
                .key(format!("{key}-{i}"))
                .role("radio")
                .w(part)
                .h(22.0)
                .radius(4.0)
                .center()
                .fill(if on { t.raised } else { Color::TRANSPARENT })
                .hover(if on { t.raised } else { t.hover })
                .cursor(Cursor::Pointer)
                .hit()
                .on_press(move |st: &mut AppState| pick(st, i))
                .child(text(measure::fit(name, part - 6.0, 11.0, 500.0)).font(TY_SMALL_MED).color(if on { t.text } else { t.text2 }));
            if on {
                b = b.border(1.0, t.line_strong);
            }
            out = out.child(b);
        }
        out
    }

    pub fn segmented_icons(
        &self,
        key: &str,
        options: &[(&'static Icon, &str)],
        current: usize,
        pick: impl Fn(&mut AppState, usize) + Clone + 'static,
    ) -> El {
        let mut out = row().key(key.to_string()).role("radiogroup").gap(2.0).items_center();
        for (i, (ic, name)) in options.iter().enumerate() {
            let pick = pick.clone();
            out = out.child(self.icon_btn(format!("{key}-{i}"), ic, name, Look::on(i == current)).on_press(move |st: &mut AppState| pick(st, i)));
        }
        out
    }

    // ---- Motion Graphics Specialized Controls ----

    /// Layer/item label color square (1..=16 AE label colors).
    pub fn label_dot(&self, label: u8, side: f32) -> El {
        el().size(side, side).radius(2.0).fill(label_color(label)).border(1.0, alpha(self.t.line_strong, 0.7))
    }

    /// Clickable stopwatch toggle for arming/disarming keyframe animation on a property.
    pub fn stopwatch_btn(
        &self,
        key: impl Into<String>,
        animated: bool,
        press: impl Fn(&mut AppState) + 'static,
    ) -> El {
        let t = self.t;
        let color = if animated { t.accent_text } else { t.text3 };
        row()
            .key(key.into())
            .role("button")
            .size(18.0, 18.0)
            .radius(3.0)
            .center()
            .fill(if animated { t.selection } else { Color::TRANSPARENT })
            .hover(t.hover)
            .cursor(Cursor::Pointer)
            .help(if animated { "Disable Keyframing" } else { "Toggle Animation (Stopwatch)" })
            .hit()
            .on_press(press)
            .child(icon(&icons::STOPWATCH, 12.0).color(color))
    }

    /// Clickable diamond keyframe indicator (empty = no key at CTI, filled/gold = key at CTI, blue = selected).
    pub fn keyframe_diamond(
        &self,
        key: impl Into<String>,
        at_key: bool,
        selected: bool,
        press: impl Fn(&mut AppState) + 'static,
    ) -> El {
        let t = self.t;
        let (ic, col_ink) = if selected {
            (&icons::DIAMOND_FILLED, t.accent_text)
        } else if at_key {
            (&icons::DIAMOND_FILLED, KEYFRAME_GOLD)
        } else {
            (&icons::DIAMOND, t.text3)
        };
        row()
            .key(key.into())
            .role("button")
            .size(16.0, 16.0)
            .radius(3.0)
            .center()
            .hover(t.hover)
            .cursor(Cursor::Pointer)
            .help("Add/Remove Keyframe at CTI")
            .hit()
            .on_press(press)
            .child(icon(ic, 11.0).color(col_ink))
    }

    /// Interactive circular angle dial + revolutions/degrees readout (like AE Rotation control).
    pub fn angle_dial(
        &self,
        key: &str,
        degrees: f32,
        set: impl Fn(&mut AppState, f32, Edit) + Clone + 'static,
    ) -> El {
        let t = self.t;
        let rad = (degrees - 90.0).to_radians();
        let r = 10.0_f32;
        let cx = 12.0_f32;
        let cy = 12.0_f32;
        let mut pts = Vec::with_capacity(25);
        for i in 0..=24 {
            let a = (i as f32 / 24.0) * std::f32::consts::TAU;
            pts.push([cx + a.cos() * r, cy + a.sin() * r]);
        }
        let shape = Shape::new()
            .stroke_with(pts, true, 1.2, LineCap::Round, t.line_strong)
            .line([cx, cy], [cx + rad.cos() * (r - 2.0), cy + rad.sin() * (r - 2.0)], 1.6, LineCap::Round, t.accent_text);
        let revs = (degrees / 360.0).trunc() as i32;
        let rem = degrees - (revs as f32 * 360.0);
        let dial_set = set.clone();
        row()
            .key(key.to_string())
            .gap(6.0)
            .items_center()
            .child(
                el().key(format!("{key}-dial"))
                    .size(24.0, 24.0)
                    .radius(12.0)
                    .fill(t.control)
                    .cursor(Cursor::Pointer)
                    .hit()
                    .on_drag(move |st: &mut AppState, d: &mut Drag, _| {
                        let angle = (d.y - cy).atan2(d.x - cx).to_degrees() + 90.0;
                        let deg = revs as f32 * 360.0 + angle;
                        match d.phase {
                            Phase::Down => {
                                dial_set(st, degrees, Edit::Begin);
                                dial_set(st, deg, Edit::Change);
                            }
                            Phase::Move => dial_set(st, deg, Edit::Change),
                            Phase::Up => dial_set(st, if d.cancelled() { degrees } else { deg }, Edit::End),
                        }
                    })
                    .child(canvas(shape)),
            )
            .child(self.num_field(
                &format!("{key}-num"),
                &format!("{revs}x"),
                Num::degrees(rem),
                74.0,
                move |st, v, ed| set(st, revs as f32 * 360.0 + v, ed),
            ))
    }

    /// Clickable color swatch with border and checkerboard transparency hint.
    pub fn color_swatch(&self, key: impl Into<String>, c: Color, w: f32, h: f32) -> El {
        el().key(key.into())
            .size(w, h)
            .radius(4.0)
            .fill(c)
            .border(1.0, self.t.line_strong)
            .cursor(Cursor::Pointer)
    }

    pub fn swatch(&self, key: impl Into<String>, c: Color, side: f32) -> El {
        self.color_swatch(key, c, side, side)
    }

    pub fn progress_bar(&self, fraction: f32, w: f32, h: f32) -> El {
        let f = fraction.clamp(0.0, 1.0);
        el().size(w, h)
            .radius(h * 0.5)
            .fill(self.t.track)
            .child(el().size((w * f).max(0.0), h).radius(h * 0.5).fill(self.t.accent))
    }

    // ---- Numeric & Text Fields ----

    fn typing_input(&self, w: f32) -> El {
        el().w(w).child(
            TextInput::new(&self.s.controls.typing_edit.0)
                .placeholder("")
                .on_edit(|st: &mut AppState| &mut st.controls.typing_edit.0)
                .build(self.kit)
                .key("typing-input")
                .w(w),
        )
    }

    pub fn is_typing(&self, key: &str) -> bool {
        self.s.controls.typing.as_ref().is_some_and(|t| t.key == key)
    }

    /// Scrubbable numeric field: drag horizontally to scrub, scroll wheel to nudge, click to type arithmetic.
    pub fn num_field(&self, key: &str, name: &str, n: Num, w: f32, set: impl Fn(&mut AppState, f32, Edit) + Clone + 'static) -> El {
        let t = self.t;
        if self.is_typing(key) {
            return self.typing_input(w);
        }
        let (drag_set, wheel_set, drag_key) = (set.clone(), set, key.to_string());
        let mut out = row()
            .key(key.to_string())
            .role("spinbutton")
            .w(w)
            .h(size::FIELD_H)
            .px(7.0)
            .gap(6.0)
            .radius(size::R_FIELD)
            .items_center()
            .justify_between()
            .fill(t.control)
            .hover(t.control_hover)
            .cursor(Cursor::Pointer)
            .hit()
            .on_drag(move |st: &mut AppState, d: &mut Drag, _| match d.phase {
                Phase::Down => st.controls.scrub = Some(Scrub { from: n.value, start_x: d.x, live: false }),
                Phase::Move => {
                    let Some(mut sc) = st.controls.scrub else { return };
                    let moved = d.x - sc.start_x;
                    if !sc.live {
                        if moved.abs() < 3.0 {
                            return;
                        }
                        sc.live = true;
                        st.controls.scrub = Some(sc);
                        drag_set(st, sc.from, Edit::Begin);
                    }
                    let base = Num { value: sc.from, ..n };
                    drag_set(st, base.scrubbed(moved), Edit::Change);
                }
                Phase::Up => {
                    let Some(sc) = st.controls.scrub.take() else { return };
                    if sc.live {
                        let base = Num { value: sc.from, ..n };
                        let v = if d.cancelled() { sc.from } else { base.scrubbed(d.x - sc.start_x) };
                        drag_set(st, v, Edit::End);
                    } else if !d.cancelled() {
                        let set = drag_set.clone();
                        st.begin_typing(&drag_key, &n.plain(), move |st, typed| {
                            if let Some(v) = number::parse(typed) {
                                apply_once(&set, st, n.value, n.clean(v));
                            }
                        });
                    }
                }
            })
            .on_wheel(move |st: &mut AppState, ev: WheelEvent, _| {
                let steps = if ev.precise {
                    return false;
                } else if ev.dy > 0.0 {
                    1.0
                } else if ev.dy < 0.0 {
                    -1.0
                } else {
                    return false;
                };
                apply_once(&wheel_set, st, n.value, n.nudged(steps));
                true
            });
        if !name.is_empty() {
            out = out.child(text(name.to_string()).font(TY_SMALL).color(t.text3));
        }
        out.child(text(n.label()).font(TY_CODE_SM).color(t.accent_text))
    }

    pub fn num_field_w(name: &str, widest: &str) -> f32 {
        let name_w = if name.is_empty() { 0.0 } else { measure::small(name) + 6.0 };
        (name_w + measure::ty(widest) + 16.0).ceil()
    }

    pub fn slider(&self, key: &str, name: &str, n: Num, default: f32, w: f32, set: impl Fn(&mut AppState, f32, Edit) + Clone + 'static) -> El {
        self.slider_with(key, name, n, default, w, None, set)
    }

    pub fn slider_on(
        &self,
        key: &str,
        name: &str,
        n: Num,
        default: f32,
        w: f32,
        strip: &Pixels,
        set: impl Fn(&mut AppState, f32, Edit) + Clone + 'static,
    ) -> El {
        self.slider_with(key, name, n, default, w, Some(strip), set)
    }

    #[allow(clippy::too_many_arguments)]
    fn slider_with(
        &self,
        key: &str,
        name: &str,
        n: Num,
        default: f32,
        w: f32,
        strip: Option<&Pixels>,
        set: impl Fn(&mut AppState, f32, Edit) + Clone + 'static,
    ) -> El {
        const KNOB: f32 = 10.0;
        let t = self.t;
        let travel = (w - KNOB).max(1.0);
        let x = |p: f32| KNOB * 0.5 + travel * p;
        let p = n.position();
        let track = match strip {
            Some(px) => el().w(w).h(KNOB).child(
                el().absolute(0.0, 2.0)
                    .size(w, 6.0)
                    .radius(3.0)
                    .clip_rounded(3.0)
                    .child(el().w_full().h_full().pixels_fit(px, SurfaceFit::Stretch)),
            ),
            None => {
                let (from, to) = if n.signed { (x(p.min(n.position_of(0.0))), x(p.max(n.position_of(0.0)))) } else { (0.0, x(p)) };
                el().w(w)
                    .h(KNOB)
                    .child(el().absolute(0.0, 3.5).size(w, 3.0).radius(1.5).fill(t.track))
                    .child(el().absolute(from, 3.5).size((to - from).max(0.0), 3.0).radius(1.5).fill(t.accent))
            }
        };
        let track = track.child(
            el().absolute(x(p) - KNOB * 0.5, 0.0)
                .size(KNOB, KNOB)
                .radius(KNOB * 0.5)
                .fill(t.knob)
                .border(1.0, rgba(0, 0, 0, 0.28))
                .shadow(1.0, 2.0, rgba(0, 0, 0, 0.35)),
        );

        let (drag_set, name_set, type_set) = (set.clone(), set.clone(), set);
        let (name_key, type_key) = (format!("{key}-name"), format!("{key}-value"));
        let value = if self.is_typing(&type_key) {
            self.typing_input(68.0)
        } else {
            let press_key = type_key.clone();
            row()
                .key(type_key)
                .h(16.0)
                .cursor(Cursor::Pointer)
                .hit()
                .on_press(move |st: &mut AppState| {
                    let set = type_set.clone();
                    st.begin_typing(&press_key, &n.plain(), move |st, typed| {
                        if let Some(v) = number::parse(typed) {
                            apply_once(&set, st, n.value, n.clean(v));
                        }
                    });
                })
                .child(text(n.label()).font(TY_CODE_SM).color(t.accent_text))
        };
        let press_name = name_key.clone();
        col()
            .key(key.to_string())
            .role("slider")
            .w(w)
            .h(size::ROW_H)
            .gap(4.0)
            .cursor(Cursor::Pointer)
            .hit()
            .on_drag(move |st: &mut AppState, d: &mut Drag, _| {
                let v = n.at((d.x - KNOB * 0.5) / travel);
                match d.phase {
                    Phase::Down => {
                        st.commit_typing();
                        st.controls.scrub = Some(Scrub { from: n.value, start_x: d.x, live: true });
                        drag_set(st, n.value, Edit::Begin);
                        drag_set(st, v, Edit::Change);
                    }
                    Phase::Move => drag_set(st, v, Edit::Change),
                    Phase::Up => {
                        let from = st.controls.scrub.take().map_or(n.value, |s| s.from);
                        drag_set(st, if d.cancelled() { from } else { v }, Edit::End);
                    }
                }
            })
            .child(
                row()
                    .w(w)
                    .h(18.0)
                    .items_center()
                    .justify_between()
                    .child(
                        row()
                            .key(name_key)
                            .h(16.0)
                            .hit()
                            .on_press(move |st: &mut AppState| {
                                if st.controls.is_double(&press_name) {
                                    apply_once(&name_set, st, n.value, n.clean(default));
                                }
                            })
                            .child(text(name.to_string()).font(TY).color(t.text2)),
                    )
                    .child(value),
            )
            .child(track)
    }

    pub fn prop_row(&self, name: &str, control: El) -> El {
        row()
            .w_full()
            .h(28.0)
            .items_center()
            .justify_between()
            .child(text(name.to_string()).font(TY).color(self.t.text2))
            .child(control)
    }

    pub fn select_field(&self, key: &str, value: &str, w: f32) -> El {
        let t = self.t;
        let toggle = key.to_string();
        let (shown, color) = if value.is_empty() { ("Select\u{2026}", t.text3) } else { (value, t.text) };
        row()
            .key(key.to_string())
            .role("combobox")
            .w(w)
            .h(size::FIELD_H)
            .px(8.0)
            .gap(4.0)
            .radius(size::R_FIELD)
            .items_center()
            .justify_between()
            .fill(t.control)
            .hover(t.control_hover)
            .cursor(Cursor::Pointer)
            .hit()
            .on_press(move |st: &mut AppState| {
                let open = st.controls.open_select.as_deref() == Some(toggle.as_str());
                st.controls.open_select = (!open).then(|| toggle.clone());
            })
            .child(text(measure::fit(shown, w - 30.0, 12.0, 450.0)).font(TY).color(color))
            .child(icon(&icons::CHEVRON_DOWN, 13.0).color(t.text3))
    }

    pub fn is_open(&self, key: &str) -> bool {
        self.s.controls.open_select.as_deref() == Some(key)
    }

    fn option_rows(
        &self,
        key: &str,
        options: &[String],
        current: Option<usize>,
        w: f32,
        pick: impl Fn(&mut AppState, usize) + Clone + 'static,
    ) -> El {
        let mut list = col().w(w);
        for (i, name) in options.iter().enumerate() {
            if name.is_empty() {
                list = list.child(el().w(w).h(9.0).child(el().absolute(4.0, 4.0).size(w - 8.0, 1.0).fill(self.t.line)));
                continue;
            }
            let pick = pick.clone();
            list = list.child(self.check_row(format!("{key}-opt-{i}"), name, current == Some(i), w).on_press(move |st: &mut AppState| {
                st.controls.open_select = None;
                pick(st, i);
            }));
        }
        list
    }

    pub fn check_row(&self, key: impl Into<String>, name: &str, on: bool, w: f32) -> El {
        let t = self.t;
        let mark = if on { self.icon(&icons::CHECK, 13.0, t.accent_text) } else { el().size(13.0, 13.0) };
        row()
            .key(key.into())
            .role("option")
            .w(w)
            .h(size::MENU_ROW_H)
            .px(8.0)
            .gap(8.0)
            .radius(size::R_FIELD)
            .items_center()
            .hover(t.press)
            .cursor(Cursor::Pointer)
            .hit()
            .child(mark)
            .child(text(measure::fit(name, w - 40.0, 12.0, 450.0)).font(TY).color(t.text))
    }

    pub fn select_at(
        &self,
        key: &str,
        options: &[String],
        current: Option<usize>,
        at: [f32; 2],
        w: f32,
        pick: impl Fn(&mut AppState, usize) + Clone + 'static,
    ) -> El {
        let value = current.and_then(|i| options.get(i)).map_or("", String::as_str);
        if self.is_open(key) {
            let list_w = options.iter().map(|o| measure::ty(o) + 52.0).fold(w, f32::max).min(320.0).ceil();
            let rows: f32 = options.iter().map(|o| if o.is_empty() { 9.0 } else { size::MENU_ROW_H }).sum();
            let h = (rows + 10.0).min(self.win[1] - 24.0);
            let y = (at[1] + size::FIELD_H + 4.0).min(self.win[1] - 12.0 - h).max(12.0);
            let x = at[0].min(self.win[0] - 12.0 - list_w).max(12.0);
            let list = self.option_rows(key, options, current, list_w - 10.0, pick);
            self.popover(&format!("{key}-list"), [x, y], [list_w, h], list, |st| st.controls.open_select = None);
        }
        self.select_field(key, value, w)
    }

    pub fn select_inline(
        &self,
        key: &str,
        options: &[String],
        current: Option<usize>,
        w: f32,
        pick: impl Fn(&mut AppState, usize) + Clone + 'static,
    ) -> El {
        let value = current.and_then(|i| options.get(i)).map_or("", String::as_str);
        let mut fold = motion::fold(col().key(format!("{key}-fold")).w(w), self.is_open(key));
        if self.is_open(key) {
            let h = (options.len() as f32 * size::MENU_ROW_H + 10.0).min(220.0);
            fold = fold.child(self.gap(4.0)).child(
                col()
                    .key(format!("{key}-list"))
                    .role("listbox")
                    .w(w)
                    .h(h)
                    .padding(5.0)
                    .radius(size::R_BUTTON)
                    .fill(self.t.control)
                    .scroll(scroll())
                    .child(self.option_rows(key, options, current, w - 10.0, pick)),
            );
        }
        col().w(w).child(self.select_field(key, value, w)).child(fold)
    }

    pub fn input(&self, key: &str, edit: &TextEdit, placeholder: &str, w: f32, get: impl Fn(&mut AppState) -> &mut TextEdit + 'static) -> El {
        el().w(w).child(TextInput::new(edit).placeholder(placeholder).on_edit(get).build(self.kit).key(key.to_string()).w(w))
    }

    // ---- Containers ----

    pub fn popover(&self, key: &str, at: [f32; 2], dim: [f32; 2], content: El, close: impl Fn(&mut AppState) + 'static) {
        self.overlay(
            motion::layer(el().key(format!("{key}-layer")).absolute(0.0, 0.0).size(self.win[0], self.win[1]).hit().on_press(close))
                .child(self.card(key, at, dim, 5.0, content)),
        );
    }

    pub fn card(&self, key: &str, at: [f32; 2], dim: [f32; 2], pad: f32, content: El) -> El {
        let t = self.t;
        motion::surface(col().key(key.to_string()).absolute(at[0].round(), at[1].round()).size(dim[0], dim[1]))
            .padding(pad)
            .radius(size::R_POPOVER)
            .fill(t.raised)
            .border(1.0, t.line_strong)
            .shadow(12.0, 32.0, t.shadow)
            .hit()
            .on_press(|_: &mut AppState| {})
            .scroll(scroll())
            .child(content)
    }

    pub fn panel_header(&self, name: &str, buttons: El) -> El {
        row()
            .w_full()
            .h(size::HEADER_H)
            .px(size::PAD)
            .items_center()
            .justify_between()
            .fill(self.t.chrome)
            .border_sides([0.0, 0.0, 1.0, 0.0], self.t.line)
            .child(text(name.to_string()).font(TY_SEMI).color(self.t.text))
            .child(buttons)
    }

    pub fn section(&self, name: &str) -> El {
        row()
            .w_full()
            .h(24.0)
            .items_center()
            .child(text(name.to_string()).font(TY_SMALL_MED).color(self.t.text3))
    }

    pub fn panel_body(&self, key: &str, content: El) -> El {
        col().key(key.to_string()).w_full().grow(1.0).scroll(scroll()).child(content)
    }

    pub fn empty(&self, title: &str, help: &str, action: Option<El>) -> El {
        let w = 208.0;
        let mut c = col()
            .w_full()
            .py(28.0)
            .gap(6.0)
            .items_center()
            .child(self.text(title, TY_MED, self.t.text))
            .child(self.paragraph(help, w));
        if let Some(a) = action {
            c = c.child(self.gap(6.0)).child(a);
        }
        c
    }

    pub fn thumb(&self, px: &Pixels, w: f32, h: f32) -> El {
        el().size(w, h)
            .radius(3.0)
            .clip_rounded(3.0)
            .border(1.0, self.t.line_strong)
            .child(el().w_full().h_full().pixels_fit(px, SurfaceFit::Fill))
    }
}

fn apply_once(set: &impl Fn(&mut AppState, f32, Edit), st: &mut AppState, from: f32, to: f32) {
    set(st, from, Edit::Begin);
    set(st, to, Edit::Change);
    set(st, to, Edit::End);
}

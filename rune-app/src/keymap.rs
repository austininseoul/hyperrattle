//! Full After Effects / EffectCraft keyboard shortcut map:
//! - Single & double-press property reveals (`A/AA`, `P/PP`, `S/SS`, `R/RR`, `T/TT`, `M/MM`, `F/FF`, `E/EE`, `L/LL`, `U/UU`)
//! - Additive reveals (`Shift+<key>`) and keyframing at CTI (`Alt+Shift+A/P/S/R/T`)
//! - Playback, stepping, keyframe navigation, work area (`Space`, `F9`, `PageUp`/`PageDown`, `J`/`K`, `B`/`N`, `Home`/`End`, `Tab`)
//! - Tools (`V`, `H`, `Z`, `W`, `C`, `Y`, `Q`, `G`, `Ctrl+T`, `Ctrl+B`, `Ctrl+P`)
//! - Edit/Comp/Render (`Ctrl+Z`, `Ctrl+Shift+Z`, `Ctrl+D`, `Ctrl+K`, `Ctrl+N`, `Ctrl+Y`, `Ctrl+M`, `Ctrl+\``)
//! - Arrow nudge (1px, `Shift` 10px).

use rune::{Key, KeyEvent, Tx};
use serde_json::json;

use crate::hyperframes::HfCommand;
use crate::state::{AppState, DialogKind, PanelId, RevealKind, ToolId};

/// Global keyboard dispatcher invoked by Rune when no text input has focus.
pub fn on_key(st: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let m = ev.mods;
    let cmd = m.cmd || m.ctrl;

    // Inline numeric edit commit/cancel takes priority.
    if st.controls.typing.is_some() {
        match ev.key {
            Key::Enter => {
                st.commit_typing();
                return true;
            }
            Key::Escape => {
                st.cancel_typing();
                return true;
            }
            _ => {}
        }
    }

    // Escape closes active menus, dropdowns, dialogs, or mini-flowchart.
    if ev.key == Key::Escape {
        if st.menus.is_open() {
            st.menus.close();
            return true;
        }
        if st.controls.open_select.take().is_some() {
            return true;
        }
        if st.dialog.is_some() {
            st.close_dialog();
            return true;
        }
        if st.mini_flowchart {
            st.mini_flowchart = false;
            return true;
        }
        return false;
    }

    // Command/Ctrl shortcuts (also handle Rune's Key::Command(char)).
    if let Key::Command(c) = ev.key {
        return handle_cmd_char(st, c.to_ascii_lowercase(), m.shift, m.alt, tx);
    }

    match &ev.key {
        Key::Function(9) => {
            if m.shift && m.ctrl {
                st.run_command("keyframe.easyEaseOut", json!({}));
            } else if m.shift {
                st.run_command("keyframe.easyEaseIn", json!({}));
            } else {
                st.run_command("keyframe.easyEase", json!({}));
            }
            return true;
        }
        Key::PageUp => {
            st.step_frames(if m.shift { -10 } else { -1 });
            return true;
        }
        Key::PageDown => {
            st.step_frames(if m.shift { 10 } else { 1 });
            return true;
        }
        Key::Home => {
            st.set_time(0.0);
            return true;
        }
        Key::End => {
            let dur = st.active_comp().map_or(10.0, |c| c.duration);
            st.set_time(dur);
            return true;
        }
        Key::Tab => {
            st.mini_flowchart = !st.mini_flowchart;
            st.notify(if st.mini_flowchart { "Mini-Flowchart: Open" } else { "Mini-Flowchart: Closed" });
            return true;
        }
        Key::Left => {
            let step = if m.shift { 10.0 } else { 1.0 };
            st.nudge_selected_layers(-step, 0.0);
            return true;
        }
        Key::Right => {
            let step = if m.shift { 10.0 } else { 1.0 };
            st.nudge_selected_layers(step, 0.0);
            return true;
        }
        Key::Up => {
            let step = if m.shift { 10.0 } else { 1.0 };
            st.nudge_selected_layers(0.0, -step);
            return true;
        }
        Key::Down => {
            let step = if m.shift { 10.0 } else { 1.0 };
            st.nudge_selected_layers(0.0, step);
            return true;
        }
        Key::Delete | Key::Backspace => {
            if !st.session.selected_layers.is_empty() {
                st.run_command("layer.delete", json!({}));
                return true;
            }
        }
        Key::Text(txt) => {
            if txt == " " && !cmd {
                st.toggle_play(Some(tx));
                return true;
            }
            let Some(ch) = txt.chars().next() else { return false };
            let lc = ch.to_ascii_lowercase();

            if cmd {
                return handle_cmd_char(st, lc, m.shift, m.alt, tx);
            }

            // Alt+Shift+A/P/S/R/T adds a keyframe at CTI for that transform property.
            if m.alt && m.shift {
                match lc {
                    'a' => { st.keyframe_transform_at_cti("anchor"); return true; }
                    'p' => { st.keyframe_transform_at_cti("position"); return true; }
                    's' => { st.keyframe_transform_at_cti("scale"); return true; }
                    'r' => { st.keyframe_transform_at_cti("rotation"); return true; }
                    't' => { st.keyframe_transform_at_cti("opacity"); return true; }
                    _ => {}
                }
            }

            // Detect double-press within 0.45s for AA, PP, SS, RR, TT, MM, FF, EE, LL, UU.
            let is_double = st.double_key.is_some_and(|(prev, ts)| prev == lc && (st.clock - ts) < 0.45);
            st.double_key = if is_double { None } else { Some((lc, st.clock)) };

            // Property reveal shortcuts (single, double-press, and Shift-additive).
            match lc {
                'a' => {
                    st.apply_reveal(if is_double { RevealKind::MaterialOptions } else { RevealKind::Anchor }, m.shift);
                    return true;
                }
                'p' => {
                    st.apply_reveal(RevealKind::Position, m.shift);
                    return true;
                }
                's' => {
                    st.apply_reveal(RevealKind::Scale, m.shift);
                    return true;
                }
                'r' => {
                    st.apply_reveal(RevealKind::Rotation, m.shift);
                    return true;
                }
                't' => {
                    st.apply_reveal(RevealKind::Opacity, m.shift);
                    return true;
                }
                'm' => {
                    st.apply_reveal(if is_double { RevealKind::MaskAll } else { RevealKind::MaskPath }, m.shift);
                    return true;
                }
                'f' => {
                    st.apply_reveal(RevealKind::MaskFeather, m.shift);
                    return true;
                }
                'e' => {
                    st.apply_reveal(if is_double { RevealKind::Expressions } else { RevealKind::Effects }, m.shift);
                    return true;
                }
                'l' => {
                    st.apply_reveal(if is_double { RevealKind::AudioWaveform } else { RevealKind::AudioLevels }, m.shift);
                    return true;
                }
                'u' => {
                    st.apply_reveal(if is_double { RevealKind::Modified } else { RevealKind::Animated }, m.shift);
                    return true;
                }
                // Keyframe & Work Area navigation
                'j' => {
                    st.jump_keyframe(false);
                    return true;
                }
                'k' => {
                    st.jump_keyframe(true);
                    return true;
                }
                'b' => {
                    let t = st.session.current_time;
                    if let Some(c) = st.active_comp_mut() {
                        let end = c.work_area_start + c.work_area_duration;
                        c.work_area_start = t.min(end);
                        c.work_area_duration = (end - c.work_area_start).max(0.1);
                    }
                    st.notify("Work Area Start set to CTI");
                    return true;
                }
                'n' => {
                    let t = st.session.current_time;
                    if let Some(c) = st.active_comp_mut() {
                        c.work_area_duration = (t - c.work_area_start).max(0.1);
                    }
                    st.notify("Work Area End set to CTI");
                    return true;
                }
                // Tools
                'v' => { st.tool = ToolId::Selection; return true; }
                'h' => { st.tool = ToolId::Hand; return true; }
                'z' => { st.tool = ToolId::Zoom; return true; }
                'w' => {
                    if m.alt {
                        st.tool = ToolId::RotoBrush;
                    } else {
                        st.tool = ToolId::Rotation;
                    }
                    return true;
                }
                'c' => {
                    if st.tool == ToolId::CameraOrbit {
                        st.tool_opts.camera_kind = st.tool_opts.camera_kind.next();
                    } else {
                        st.tool = ToolId::CameraOrbit;
                    }
                    return true;
                }
                'y' => { st.tool = ToolId::PanBehind; return true; }
                'q' => {
                    if st.tool == ToolId::Shape {
                        st.tool_opts.shape_kind = st.tool_opts.shape_kind.next();
                    } else {
                        st.tool = ToolId::Shape;
                    }
                    return true;
                }
                'g' => { st.tool = ToolId::Pen; return true; }
                '[' => {
                    st.run_command("layer.moveInToCti", json!({}));
                    return true;
                }
                ']' => {
                    st.run_command("layer.moveOutToCti", json!({}));
                    return true;
                }
                '+' | '=' => {
                    st.viewer.fit = false;
                    st.viewer.zoom = (st.viewer.zoom * 1.25).min(8.0);
                    return true;
                }
                '-' => {
                    st.viewer.fit = false;
                    st.viewer.zoom = (st.viewer.zoom / 1.25).max(0.125);
                    return true;
                }
                _ => {}
            }
        }
        _ => {}
    }

    false
}

fn handle_cmd_char(st: &mut AppState, ch: char, shift: bool, alt: bool, tx: &mut Tx) -> bool {
    match ch {
        'o' if shift => {
            st.run_hyperframes(HfCommand::Open, tx);
            true
        }
        'z' => {
            if shift {
                st.redo();
            } else {
                st.undo();
            }
            true
        }
        'd' => {
            st.run_command("layer.duplicate", json!({}));
            true
        }
        'k' => {
            if shift {
                st.open_dialog(DialogKind::CompSettings);
            } else {
                st.open_dialog(DialogKind::CommandPalette);
            }
            true
        }
        'n' => {
            st.open_dialog(DialogKind::NewComp);
            true
        }
        'y' => {
            st.open_dialog(DialogKind::SolidSettings);
            true
        }
        'm' => {
            st.run_command("renderQueue.addComp", json!({}));
            st.focus_panel(PanelId::RenderQueue);
            true
        }
        't' => {
            st.tool = ToolId::Type;
            true
        }
        'b' => {
            st.tool = ToolId::Brush;
            true
        }
        'p' => {
            st.tool = ToolId::PuppetPin;
            true
        }
        '`' => {
            // Ctrl+` twirls open/closed all selected layers.
            let selected = st.session.selected_layers.clone();
            let all_open = !selected.is_empty() && selected.iter().all(|id| st.timeline.open_layers.contains(id));
            for id in selected {
                if all_open {
                    st.timeline.open_layers.remove(&id);
                } else {
                    st.timeline.open_layers.insert(id);
                }
            }
            true
        }
        's' => {
            st.run_hyperframes(if shift { HfCommand::SaveAs } else { HfCommand::Save }, tx);
            true
        }
        'e' if alt => {
            st.open_dialog(DialogKind::Export);
            true
        }
        _ => false,
    }
}

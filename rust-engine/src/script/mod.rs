//! Pure-Rust ExtendScript (`.jsx`) Scripting & ScriptUI Engine for RattleFX.
//!
//! Provides an ExtendScript preprocessor (`#include`, `//@include`, `#includepath`, `#target`,
//! `#targetengine`, `#strict`), full ExtendScript Object Model over [`crate::model::Project`],
//! `$.evalFile`, `BridgeTalk`, `app.scheduleTask`/`cancelTask`, undo groups, `IoPolicy`-gated
//! `File`/`Folder` I/O, and a serializable ScriptUI window/control engine.

#![forbid(unsafe_code)]

pub mod runtime;
pub mod scriptui;

pub use runtime::{MAX_INCLUDE_DEPTH, MAX_SCHEDULED_TASKS, MIN_TASK_DELAY_MS, ScheduledTask, ScriptRunResult, run_script};
pub use scriptui::{ScriptUiBounds, ScriptUiKind, ScriptUiNode, ScriptUiOrientation, ScriptUiStore, ScriptUiWindowDescriptor};

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use crate::io_policy::IoPolicy;
    use crate::model::{LayerKind, Project, PropValue};

    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("rfx_script_{tag}_{}_{}", std::process::id(), TMP_SEQ.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir_all(&dir).unwrap();
        fs::canonicalize(dir).unwrap()
    }

    #[test]
    fn extendscript_comp_layers_effects_keyframes_and_render_queue() {
        let mut proj = Project::new("Script Test");
        let io = IoPolicy::unrestricted();
        let code = r#"
            #target aftereffects
            #targetengine "rattlefx"
            #strict on

            app.beginUndoGroup("Build Lower Third");
            var comp = app.project.items.addComp("Intro", 1920, 1080, 1.0, 5.0, 30);
            var bg = comp.layers.addSolid([0.1, 0.2, 0.4], "BG Solid", 1920, 1080, 1.0, 5.0);
            var txt = comp.layers.addText("Hello RattleFX");
            var ctrl = comp.layers.addNull(5.0);
            var shp = comp.layers.addShape();
            var cam = comp.layers.addCamera("Main Cam", [960, 540]);
            var lgt = comp.layers.addLight("Key Light", [960, 540]);

            // Callable layer/group access + addProperty + expression + keyframes
            var sliderEff = ctrl("Effects").addProperty("ADBE Slider Control");
            ctrl("Effects")(1)(1).setValue(75);
            txt.property("Transform").property("Position").setValueAtTime(0, [100, 540, 0]);
            txt.property("Transform").property("Position").setValueAtTime(1, [960, 540, 0]);
            txt.property("Transform").property("Opacity").expression = "wiggle(2, 10)";

            var dup = bg.duplicate();
            dup.name = "BG Copy";
            var removed = comp.layers.addNull(5.0);
            removed.remove();

            var rq = app.project.renderQueue.items.add(comp);
            rq.outputModule(1).file = new File("/tmp/intro_out.mp4");

            $.writeln("Built " + comp.name + " with " + comp.numLayers + " layers");
            app.endUndoGroup();
            comp.numLayers;
        "#;

        let res = run_script(code, &mut proj, &io, None).unwrap();
        assert_eq!(res.return_value, serde_json::json!(7.0));
        assert_eq!(res.undo_groups, vec!["Build Lower Third"]);
        assert_eq!(res.output, vec!["Built Intro with 7 layers"]);

        let comp = proj.comp_by_name("Intro").unwrap();
        assert_eq!(comp.layers.len(), 7);
        assert!(comp.layers.iter().any(|l| l.kind == LayerKind::Camera && l.name == "Main Cam"));
        assert!(comp.layers.iter().any(|l| l.kind == LayerKind::Light && l.name == "Key Light"));
        assert!(comp.layers.iter().any(|l| l.kind == LayerKind::Shape));
        assert!(comp.layers.iter().any(|l| l.name == "BG Copy"));

        let txt = comp.layer_by_name("Hello RattleFX").unwrap();
        assert_eq!(txt.transform.position.keyframes.len(), 2);
        assert_eq!(txt.transform.opacity.expression.as_deref(), Some("wiggle(2, 10)"));
        assert!(txt.transform.opacity.expression_enabled);

        let ctrl = comp.layers.iter().find(|l| l.kind == LayerKind::Null).unwrap();
        assert_eq!(ctrl.effects[0].params[0].value, PropValue::Scalar(75.0));

        assert_eq!(proj.render_queue.len(), 1);
        assert_eq!(proj.render_queue[0].output_modules[0].output_path.to_str(), Some("/tmp/intro_out.mp4"));
    }

    #[test]
    fn preprocessor_includes_evalfile_bridgetalk_and_io_confinement() {
        let base = temp_dir("inc");
        let allowed = base.join("allowed");
        let secret = base.join("secret");
        fs::create_dir_all(allowed.join("lib")).unwrap();
        fs::create_dir_all(&secret).unwrap();

        fs::write(allowed.join("lib/math_helpers.jsx"), "function doubleIt(x) { return x * 2; }\n").unwrap();
        fs::write(allowed.join("eval_target.jsx"), "var EVAL_VAL = doubleIt(21);\nEVAL_VAL;\n").unwrap();
        fs::write(secret.join("escape.jsx"), "var STOLEN = 1;\n").unwrap();

        let io = IoPolicy::confined(&allowed, &allowed).unwrap();
        let mut proj = Project::new("Confined");

        let code = r#"
            #includepath "lib"
            //@include "math_helpers.jsx"
            #include "math_helpers.jsx"
            var fromEval = $.evalFile("eval_target.jsx");
            var hostName = BridgeTalk.appName;
            var msgErr = "";
            try {
                var bt = new BridgeTalk();
                bt.target = "photoshop";
                bt.send();
            } catch (e) {
                msgErr = e.message;
            }
            JSON.stringify({ fromEval: fromEval, hostName: hostName, msgErr: msgErr });
        "#;

        let res = run_script(code, &mut proj, &io, Some(&allowed)).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(res.return_value.as_str().unwrap()).unwrap();
        assert_eq!(parsed["fromEval"], 42.0);
        assert_eq!(parsed["hostName"], "rattlefx");
        assert!(parsed["msgErr"].as_str().unwrap().contains("not supported"));
        assert_eq!(res.included_files.len(), 2);

        // Confined IoPolicy MUST block escaping #include and $.evalFile
        let escape_inc = format!("#include \"{}\"\n", secret.join("escape.jsx").display());
        assert!(run_script(&escape_inc, &mut proj, &io, Some(&allowed)).is_err());

        let escape_eval = format!("$.evalFile({});", serde_json::to_string(&secret.join("escape.jsx").to_string_lossy()).unwrap());
        assert!(run_script(&escape_eval, &mut proj, &io, Some(&allowed)).is_err());

        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn schedule_task_limits_and_min_delay() {
        let mut proj = Project::new("Tasks");
        let io = IoPolicy::unrestricted();

        let code = r#"
            var id1 = app.scheduleTask("$.writeln('tick')", 10, true);
            var id2 = app.scheduleTask("$.writeln('once')", 250, false);
            app.cancelTask(id2);
            [id1, id2];
        "#;
        let res = run_script(code, &mut proj, &io, None).unwrap();
        assert_eq!(res.scheduled_tasks.len(), 2);
        assert_eq!(res.scheduled_tasks[0].delay_ms, MIN_TASK_DELAY_MS);
        assert!(res.scheduled_tasks[0].repeat);
        assert!(!res.scheduled_tasks[0].cancelled);
        assert!(res.scheduled_tasks[1].cancelled);

        // Scheduling > 64 tasks must fail cleanly
        let too_many = "for (var i = 0; i < 65; i++) { app.scheduleTask('1+1', 100, false); }";
        assert!(run_script(too_many, &mut proj, &io, None).is_err());
    }

    #[test]
    fn scriptui_builder_resource_strings_and_callbacks() {
        let mut proj = Project::new("UI");
        let io = IoPolicy::unrestricted();

        let code = r#"
            var win = new Window("palette", "RattleFX Rig Tool", undefined, { resizeable: true });
            win.orientation = "column";
            var pnl = win.add("panel", undefined, "Controls");
            var grp = pnl.add("group");
            grp.add("statictext", undefined, "Scale:");
            var edit = grp.add("edittext", undefined, "100");
            var sld = pnl.add("slider", undefined, 50, 0, 100);
            var chk = pnl.add("checkbox", undefined, "Enable Wiggle");
            chk.value = true;
            var dd = pnl.add("dropdownlist", undefined, ["Cycle", "PingPong", "Offset"]);
            var btn = win.add("button", undefined, "Apply");

            var clicked = 0;
            btn.onClick = function() {
                clicked += 1;
                $.writeln("Clicked with slider=" + sld.value + " text=" + edit.text);
            };
            sld.onChange = function() {
                edit.text = String(sld.value);
            };
            win.onResize = function() {
                $.writeln("Resized");
            };

            win.center();
            win.show();
            sld.value = 80;
            sld.notify("onChange");
            btn.notify("onClick");
            win.layout.resize();

            // Also test Adobe ScriptUI Resource String parser!
            var resWin = new Window("dialog { text: 'Quick Dialog', orientation: 'column', row: Group { orientation: 'row', lbl: StaticText { text: 'Name:' }, okBtn: Button { text: 'OK' } } }");
            var okLabel = resWin.row.okBtn.text;
            resWin.show();

            JSON.stringify({ clicked: clicked, editText: edit.text, okLabel: okLabel });
        "#;

        let res = run_script(code, &mut proj, &io, None).unwrap();
        let val: serde_json::Value = serde_json::from_str(res.return_value.as_str().unwrap()).unwrap();
        assert_eq!(val["clicked"], 1.0);
        assert_eq!(val["editText"], "80");
        assert_eq!(val["okLabel"], "OK");
        assert_eq!(res.output, vec!["Clicked with slider=80 text=80", "Resized"]);
        assert_eq!(res.windows.len(), 2);
        assert_eq!(res.windows[0].title, "RattleFX Rig Tool");
        assert!(res.windows[0].shown);
        assert!(res.windows[0].centered);
        assert!(res.windows[0].resizeable);
        assert!(res.windows[0].root.has_on_resize);
        // Verify JSON serialization works cleanly for Rune UI & control channel
        let serialized = serde_json::to_string(&res.windows).unwrap();
        assert!(serialized.contains("Quick Dialog"));
        assert!(serialized.contains("Enable Wiggle"));
    }

    #[test]
    fn include_depth_limit_file_io_confinement_shapes_and_settings() {
        let base = temp_dir("depth_io");
        let rdir = base.join("read");
        let wdir = base.join("write");
        fs::create_dir_all(&rdir).unwrap();
        fs::create_dir_all(&wdir).unwrap();

        // Build a 35-deep include chain -> must fail at MAX_INCLUDE_DEPTH (32)
        for i in 0..35 {
            let content = if i + 1 < 35 { format!("#include \"inc_{}.jsx\"\n", i + 1) } else { "var bottom = 1;\n".to_string() };
            fs::write(rdir.join(format!("inc_{i}.jsx")), content).unwrap();
        }

        let io = IoPolicy::confined(&rdir, &wdir).unwrap();
        let mut proj = Project::new("IO & Shapes");
        let depth_err = run_script("#include \"inc_0.jsx\"\n", &mut proj, &io, Some(&rdir)).unwrap_err();
        assert!(depth_err.contains("nesting depth"), "got: {depth_err}");

        // File I/O inside allowed roots + shapes (Offset Paths & Zig Zag) + settings + easing + Essential Graphics
        let out_file = wdir.join("log.txt");
        let code = format!(
            r#"
            app.settings.saveSetting("RattleFX", "theme", "dark");
            var hasT = app.settings.haveSetting("RattleFX", "theme");
            var valT = app.settings.getSetting("RattleFX", "theme");

            var f = new File({});
            f.open("w");
            f.writeln("hello_rattlefx");
            f.close();

            var comp = app.project.items.addComp("ShapeComp", 1280, 720, 1.0, 4.0, 24);
            var shp = comp.layers.addShape();
            shp.property("ADBE Root Vectors Group").addProperty("ADBE Vector Shape - Rect");
            shp.property("ADBE Root Vectors Group").addProperty("ADBE Vector Filter - Offset");
            shp.property("ADBE Root Vectors Group").addProperty("ADBE Vector Filter - Zigzag");
            var op = shp.property("Transform").property("Opacity");
            op.setValueAtTime(0, 0);
            op.setValueAtTime(1, 100);
            op.setTemporalEaseAtKey(1, [new KeyframeEase(0, 50)], [new KeyframeEase(0, 50)]);
            op.addToMotionGraphicsTemplateAs(comp, "Master Opacity");

            JSON.stringify({{ hasT: hasT, valT: valT, numShapes: shp.property("Contents").numProperties }});
            "#,
            serde_json::to_string(&out_file.to_string_lossy()).unwrap()
        );
        let res = run_script(&code, &mut proj, &io, Some(&rdir)).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(res.return_value.as_str().unwrap()).unwrap();
        assert_eq!(parsed["hasT"], true);
        assert_eq!(parsed["valT"], "dark");
        assert_eq!(parsed["numShapes"], 3.0);
        assert_eq!(fs::read_to_string(&out_file).unwrap().trim(), "hello_rattlefx");
        assert_eq!(res.essential_graphics.len(), 1);

        // Attempting to write outside write_root must fail cleanly!
        let bad_write = format!(r#"var f = new File({}); f.open("w");"#, serde_json::to_string(&rdir.join("evil.txt").to_string_lossy()).unwrap());
        assert!(run_script(&bad_write, &mut proj, &io, Some(&rdir)).is_err());

        fs::remove_dir_all(&base).unwrap();
    }
}

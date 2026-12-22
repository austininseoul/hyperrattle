//! Complete 24x24 vector SVG icon library for RattleFX:
//! - All 16 After Effects / EffectCraft motion graphics tools
//! - All Timeline switches & layer flags
//! - Transport & RAM Preview controls
//! - Graph Editor interpolation & mode icons
//! - Panel, item, viewer, and UI chrome icons.
//!
//! Uses only `<path>`, `<circle>`, `<rect>` primitives supported by both Rune and `tools/ui-harness`.

use rune::Icon;

macro_rules! p {
    ($d:literal) => {
        concat!(
            "<path d=\"",
            $d,
            "\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>"
        )
    };
}
macro_rules! dashed {
    ($d:literal, $a:literal) => {
        concat!(
            "<path d=\"",
            $d,
            "\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\" stroke-linecap=\"round\" stroke-dasharray=\"",
            $a,
            "\"/>"
        )
    };
}
macro_rules! solid {
    ($d:literal) => {
        concat!("<path d=\"", $d, "\" fill=\"currentColor\"/>")
    };
}
macro_rules! circle {
    ($x:literal, $y:literal, $r:literal) => {
        concat!("<circle cx=\"", $x, "\" cy=\"", $y, "\" r=\"", $r, "\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\"/>")
    };
}
macro_rules! dot {
    ($x:literal, $y:literal, $r:literal) => {
        concat!("<circle cx=\"", $x, "\" cy=\"", $y, "\" r=\"", $r, "\" fill=\"currentColor\"/>")
    };
}
macro_rules! rect {
    ($x:literal, $y:literal, $w:literal, $h:literal, $r:literal) => {
        concat!(
            "<rect x=\"",
            $x,
            "\" y=\"",
            $y,
            "\" width=\"",
            $w,
            "\" height=\"",
            $h,
            "\" rx=\"",
            $r,
            "\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\"/>"
        )
    };
}
macro_rules! icons {
    ($($id:ident $name:literal [$($body:tt)+])+) => {
        $(pub static $id: Icon = Icon { name: concat!("rfx-", $name), view: 24.0, body: concat!($($body)+) };)+

        #[cfg(test)]
        pub const ALL: &[&Icon] = &[$(&$id),+];
    };
}

icons! {
    // ---- Motion Graphics Tools (all 16 AE tool groups) ----
    SELECT "select" [p!("M6 3.5v14.8l3.8-3.6 2.5 5.8 2.4-1-2.5-5.8h5.3L6 3.5Z")]
    HAND "hand" [p!("M8 12V6a1.5 1.5 0 0 1 3 0v5M11 10.5V4.8a1.5 1.5 0 0 1 3 0V11M14 10.5V6a1.5 1.5 0 0 1 3 0v6.5M17 11.5v-3a1.5 1.5 0 0 1 3 0V15a6 6 0 0 1-6 6h-2.5a5.5 5.5 0 0 1-4.8-2.9L4.5 14a1.5 1.5 0 0 1 2.4-1.8L8 13.5")]
    ZOOM "zoom" [circle!("10.5", "10.5", "6.5"), p!("M15.4 15.4 20.5 20.5M8 10.5h5M10.5 8v5")]
    ROTATE "rotate" [p!("M20 12a8 8 0 1 1-2.3-5.7M20 4.5v4.5h-4.5"), dot!("12", "12", "1.5")]
    CAMERA_ORBIT "camera-orbit" [p!("M3.5 8.5A2 2 0 0 1 5.5 6.5h9A2 2 0 0 1 16.5 8.5v7a2 2 0 0 1-2 2h-9a2 2 0 0 1-2-2v-7ZM16.5 10.5l4-2.5v8l-4-2.5")]
    CAMERA_PAN "camera-pan" [p!("M12 3v18M3 12h18M9.5 5.5 12 3l2.5 2.5M9.5 18.5 12 21l2.5-2.5M5.5 9.5 3 12l2.5 2.5M18.5 9.5 21 12l-2.5 2.5")]
    CAMERA_DOLLY "camera-dolly" [circle!("12", "12", "8"), circle!("12", "12", "3"), p!("M12 4v3M12 17v3M4 12h3M17 12h3")]
    PAN_BEHIND "pan-behind" [dashed!("M5 5h14v14H5Z", "2.5 2.5"), p!("M12 8.5v7M8.5 12h7"), circle!("12", "12", "2.2")]
    RECT "rect" [rect!("4", "5.5", "16", "13", "1.5")]
    ROUND_RECT "round-rect" [rect!("4", "5.5", "16", "13", "4.5")]
    ELLIPSE "ellipse" [circle!("12", "12", "8")]
    POLYGON "polygon" [p!("M12 3.5 20.5 9.8l-3.2 10H6.7l-3.2-10L12 3.5Z")]
    STAR "star" [p!("m12 3.5 2.6 5.4 5.9.8-4.3 4.1 1 5.9L12 16.9l-5.2 2.8 1-5.9-4.3-4.1 5.9-.8L12 3.5Z")]
    PEN "pen" [p!("m4 20 1.6-7.2L13 5.5l5.5 5.5-7.3 7.4L4 20ZM4 20l5.8-5.8M13 5.5l1.7-1.7a1.5 1.5 0 0 1 2.1 0l3.4 3.4a1.5 1.5 0 0 1 0 2.1L18.5 11"), circle!("11", "13", "1.3")]
    TYPE "type" [p!("M5 7V4.5h14V7M12 4.5v15M9 19.5h6")]
    BRUSH "brush" [p!("M20.5 3.5c-4 2-8 5.5-10.5 9l2 2c3.5-2.5 6.9-7 8.5-11ZM9.5 14C7.5 14 6 15.5 6 17.5c0 1.5-1 2-2.5 2.2C5 21.2 7 21.6 8.5 21.1c2-.6 3.3-2.5 2.8-4.7")]
    CLONE "clone" [p!("M5 21h14M6 17.5h12V15a2 2 0 0 0-2-2h-2.3l.8-5a2.5 2.5 0 1 0-5 0l.8 5H8a2 2 0 0 0-2 2v2.5Z")]
    ERASER "eraser" [p!("m8 20-4.3-4.3a2 2 0 0 1 0-2.8l9.2-9.2a2 2 0 0 1 2.8 0l4.6 4.6a2 2 0 0 1 0 2.8L11.5 20H8ZM20.5 20h-9M8.3 8.3l7.4 7.4")]
    ROTO_BRUSH "roto-brush" [p!("M14 4.5c2 0 3.5 1.5 3.5 3.5 0 2.5-3.5 5-3.5 5s-3.5-2.5-3.5-5c0-2 1.5-3.5 3.5-3.5ZM4.5 19.5c2.2-1 4-2.5 5.5-4.5"), circle!("14", "8", "1.2"), p!("M18.5 14.5 20.5 16.5M17.5 19.5l2-2")]
    PUPPET_PIN "puppet-pin" [p!("m14.5 3.5 6 6-3 1.5-3.5 3.5-1 3.5-1.5-1.5-4.5 4.5-1.5-1.5 4.5-4.5-1.5-1.5 3.5-1 3.5-3.5 1.5-3Z")]
    REFINE_EDGE "refine-edge" [dashed!("M5 5h14v14H5Z", "2.4 2.4"), p!("M9 15 15 9M12 9h3v3")]
    TRACK_POINTS "track-points" [rect!("5", "5", "14", "14", "1.5"), p!("M12 2v4M12 18v4M2 12h4M18 12h4"), dot!("12", "12", "1.6")]

    // ---- Timeline Layer Switches ----
    EYE "eye" [p!("M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12Z"), circle!("12", "12", "2.8")]
    EYE_OFF "eye-off" [p!("M4 4l16 16M9.9 9.9a3 3 0 0 0 4.2 4.2M6.2 6.5C4 8.2 2.5 12 2.5 12s3.5 6.5 9.5 6.5c1.9 0 3.6-.6 5-1.5M10.5 5.7c.5-.1 1-.2 1.5-.2 6 0 9.5 6.5 9.5 6.5a17 17 0 0 1-2.2 3.1")]
    SPEAKER "speaker" [p!("M4.5 9.5h3.5l4.5-4v13l-4.5-4H4.5v-5ZM16 8.5a5 5 0 0 1 0 7M18.5 6a8.5 8.5 0 0 1 0 12")]
    SPEAKER_OFF "speaker-off" [p!("M4.5 9.5h3.5l4.5-4v13l-4.5-4H4.5v-5ZM16 9l5 6M21 9l-5 6")]
    SOLO "solo" [circle!("12", "12", "7"), dot!("12", "12", "2.5")]
    LOCK "lock" [rect!("5.5", "11", "13", "9", "2"), p!("M8.5 11V7.5a3.5 3.5 0 0 1 7 0V11")]
    SHY "shy" [p!("M4 18h16M7 18v-5a5 5 0 0 1 10 0v5M9.5 13h.01M14.5 13h.01")]
    COLLAPSE "collapse" [p!("M12 3v3M12 18v3M3 12h3M18 12h3M5.6 5.6l2.2 2.2M16.2 16.2l2.2 2.2M18.4 5.6l-2.2 2.2M7.8 16.2l-2.2 2.2"), circle!("12", "12", "3.2")]
    QUALITY_BEST "quality-best" [p!("M5 19 19 5")]
    QUALITY_DRAFT "quality-draft" [p!("M5 19v-4h4v-4h4V7h6")]
    FX "fx" [p!("M5 18V7.5A2 2 0 0 1 7 5.5h3M5 11.5h4.5M13 11l6 7M19 11l-6 7")]
    FRAME_BLEND "frame-blend" [p!("M4 6h10v12H4V6ZM14 8h6v8h-6M8 10h2v4H8")]
    MOTION_BLUR "motion-blur" [circle!("15.5", "12", "4.5"), p!("M10 8.5a4.5 4.5 0 0 0 0 7M6 9.5a3.5 3.5 0 0 0 0 5")]
    ADJUSTMENT "adjustment" [circle!("12", "12", "7.5"), solid!("M12 4.5a7.5 7.5 0 0 1 0 15Z")]
    CUBE_3D "cube-3d" [p!("M12 3 20 7.5v9L12 21l-8-4.5v-9L12 3ZM12 12l8-4.5M12 12v9M12 12 4 7.5")]
    PICK_WHIP "pick-whip" [p!("M12 12c0-1.5 1.2-2.5 2.5-2.5s2.5 1.3 2.5 3c0 2.5-2.2 4.5-5 4.5-3.3 0-6-2.5-6-6 0-4 3.2-7 7.2-7 3.5 0 6.3 2.3 6.8 5.5")]

    // ---- Keyframes, Stopwatch & Graph Editor ----
    STOPWATCH "stopwatch" [circle!("12", "13.5", "7"), p!("M10 3.5h4M12 3.5v3M12 13.5l3-2.5M17.2 8.2l1.3-1.3")]
    DIAMOND "diamond" [p!("M12 5 19 12l-7 7-7-7 7-7Z")]
    DIAMOND_FILLED "diamond-filled" [solid!("M12 5 19 12l-7 7-7-7 7-7Z")]
    KEY_HOLD "key-hold" [p!("M4 17h8V7h8"), dot!("12", "17", "1.6"), dot!("12", "7", "1.6")]
    KEY_LINEAR "key-linear" [p!("M4 18 12 12l8-6"), dot!("4", "18", "1.6"), dot!("12", "12", "1.6"), dot!("20", "6", "1.6")]
    KEY_AUTO "key-auto" [p!("M4 17c3 0 5-10 8-10s5 10 8 10"), dot!("12", "7", "1.7")]
    KEY_EASE "key-ease" [p!("M4 18c5 0 5-12 8-12s3 12 8 12"), p!("M8 6h8"), dot!("12", "6", "1.5")]
    KEY_EASE_IN "key-ease-in" [p!("M4 18c7 0 11-4 16-12"), p!("M14 6h6"), dot!("20", "6", "1.5")]
    KEY_EASE_OUT "key-ease-out" [p!("M4 18c5-8 9-12 16-12"), p!("M4 18h6"), dot!("4", "18", "1.5")]
    GRAPH_EDITOR "graph-editor" [p!("M4 19.5h16M4.5 19.5V4.5M5 17c3.5 0 4.5-10 7.5-10s4 8 7.5 8"), dot!("12.5", "7", "1.6")]
    VALUE_GRAPH "value-graph" [p!("M4 18c3-10 6-12 8-12s5 2 8 12M4 12h16")]
    SPEED_GRAPH "speed-graph" [p!("M4 18h2c2 0 3.5-12 6-12s4 12 6 12h2M4 18h16")]
    SEPARATE_DIMS "separate-dims" [p!("M4 7h16M4 12h16M4 17h16M15 4l3 3-3 3M15 14l3 3-3 3")]
    AUTO_ZOOM "auto-zoom" [p!("M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5"), circle!("12", "12", "2.2")]
    SNAP "snap" [p!("M6 4v7a6 6 0 0 0 12 0V4h-3.5v7a2.5 2.5 0 0 1-5 0V4H6ZM6 8h3.5M14.5 8H18")]

    // ---- Transport & Preview ----
    PLAY "play" [solid!("M7 5.5 19 12 7 18.5Z")]
    PAUSE "pause" [solid!("M6.5 5h4v14h-4Z"), solid!("M13.5 5h4v14h-4Z")]
    STOP "stop" [solid!("M6 6h12v12H6Z")]
    FIRST_FRAME "first-frame" [p!("M6 5.5v13"), solid!("M18 5.5 9 12l9 6.5Z")]
    PREV_FRAME "prev-frame" [p!("M7 6v12"), p!("M16.5 6 10 12l6.5 6")]
    NEXT_FRAME "next-frame" [p!("M17 6v12"), p!("M7.5 6 14 12l-6.5 6")]
    LAST_FRAME "last-frame" [p!("M18 5.5v13"), solid!("M6 5.5 15 12 6 18.5Z")]
    LOOP "loop" [p!("M17 4.5 20 7.5 17 10.5M4 12V9.5a2 2 0 0 1 2-2h14M7 19.5 4 16.5 7 13.5M20 12v2.5a2 2 0 0 1-2 2H4")]
    RAM_PREVIEW "ram-preview" [p!("M4 6h16v12H4V6Z"), solid!("M10 9l6 3-6 3Z")]

    // ---- Panels & Project Items ----
    PROJECT "project" [p!("M3.5 6.5A2 2 0 0 1 5.5 4.5h4.2l2 2H18.5a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2v-11Z")]
    COMP "comp" [rect!("3.5", "5", "17", "14", "2"), p!("M8 5v14M16 5v14M3.5 9.5H8M16 9.5h4.5M3.5 14.5H8M16 14.5h4.5")]
    TIMELINE "timeline" [p!("M3.5 6h17M3.5 12h17M3.5 18h17M10 3.5v17"), solid!("M8 3.5h4l-2 3Z")]
    EFFECTS "effects" [p!("M12 3v3M12 18v3M3 12h3M18 12h3M5.6 5.6l2.1 2.1M16.3 16.3l2.1 2.1M18.4 5.6l-2.1 2.1M7.7 16.3l-2.1 2.1"), circle!("12", "12", "2.5")]
    RENDER_QUEUE "render-queue" [p!("M4 6h16M4 12h11M4 18h9M16 14l4 3-4 3v-6Z")]
    AUDIO "audio" [p!("M4 13v-2M7.5 16V8M11 19V5M14.5 15V9M18 17V7M21 13v-2")]
    INFO "info" [circle!("12", "12", "8.5"), p!("M12 11v5"), dot!("12", "8", "1.0")]
    CHARACTER "character" [p!("M5.5 19 12 4.5 18.5 19M7.8 14.5h8.4")]
    PARAGRAPH "paragraph" [p!("M4 6h16M4 10h12M4 14h16M4 18h10")]
    ALIGN "align" [p!("M4 4v16M8 7h10v3.5H8V7ZM8 13.5h6V17H8v-3.5Z")]
    FLOWCHART "flowchart" [rect!("3.5", "4", "6.5", "5", "1"), rect!("14", "4", "6.5", "5", "1"), rect!("8.8", "15", "6.5", "5", "1"), p!("M6.8 9v3h10.4V9M12 12v3")]
    CONSOLE "console" [rect!("3.5", "4.5", "17", "15", "2"), p!("M7.5 9.5 10.5 12 7.5 14.5M12.5 14.5h4")]
    LAYERS "layers" [p!("M12 4 3.5 8.5 12 13l8.5-4.5L12 4ZM3.5 12.5 12 17l8.5-4.5M3.5 16.5 12 21l8.5-4.5")]
    LIGHT "light" [circle!("12", "10", "4.5"), p!("M10 17h4M10.5 20h3M12 2.5v1.5M4.5 10H3M21 10h-1.5M6.5 4.5l1 1M17.5 4.5l-1 1")]
    NULL_OBJ "null-obj" [dashed!("M5 5h14v14H5Z", "2.6 2.6"), p!("M9 9h6v6H9Z")]
    SOLID_LAYER "solid-layer" [rect!("4.5", "4.5", "15", "15", "2"), solid!("M7.5 7.5h9v9h-9Z")]

    // ---- Viewer & UI Chrome ----
    CHEVRON_DOWN "chevron-down" [p!("m6.5 9.5 5.5 5.5 5.5-5.5")]
    CHEVRON_RIGHT "chevron-right" [p!("m9.5 6.5 5.5 5.5-5.5 5.5")]
    CHEVRON_LEFT "chevron-left" [p!("m14.5 6.5-5.5 5.5 5.5 5.5")]
    CHECK "check" [p!("m5 12.5 4.5 4.5L19 7.5")]
    CLOSE "close" [p!("M6 6l12 12M18 6 6 18")]
    PLUS "plus" [p!("M12 5v14M5 12h14")]
    MINUS "minus" [p!("M5 12h14")]
    TRASH "trash" [p!("M4.5 7h15M9 7V5a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2M7 7l1 12.5a1.5 1.5 0 0 0 1.5 1.5h5a1.5 1.5 0 0 0 1.5-1.5L17 7M10 11v6M14 11v6")]
    SEARCH "search" [circle!("10.5", "10.5", "6.5"), p!("M15.4 15.4 20.5 20.5")]
    MORE "more" [dot!("6", "12", "1.4"), dot!("12", "12", "1.4"), dot!("18", "12", "1.4")]
    UNDO "undo" [p!("M7 7H4v3M4 10a8 8 0 1 1 2.3 5.7")]
    REDO "redo" [p!("M17 7h3v3M20 10a8 8 0 1 0-2.3 5.7")]
    SETTINGS "settings" [circle!("12", "12", "3"), p!("M12 3.5v2M12 18.5v2M3.5 12h2M18.5 12h2M6 6l1.5 1.5M16.5 16.5 18 18M18 6l-1.5 1.5M7.5 16.5 6 18")]
    GRID "grid" [rect!("4", "4", "16", "16", "1.5"), p!("M4 9.3h16M4 14.7h16M9.3 4v16M14.7 4v16")]
    RULER "ruler" [p!("M15.5 3 21 8.5 8.5 21 3 15.5 15.5 3ZM12.7 5.8l2 2M9.9 8.6l2.7 2.7M7.1 11.4l2 2")]
    SAFE_MARGINS "safe-margins" [rect!("3.5", "5", "17", "14", "1"), rect!("6.5", "7.5", "11", "9", "0.5")]
    CHECKERBOARD "checkerboard" [rect!("4", "4", "16", "16", "1.5"), solid!("M4 4h8v8H4Z"), solid!("M12 12h8v8h-8Z")]
    ROI "roi" [dashed!("M5 6h14v12H5Z", "2.5 2.5"), p!("M3 8V4h4M21 8V4h-4M3 16v4h4M21 16v4h-4")]
    SNAPSHOT "snapshot" [rect!("3.5", "6.5", "17", "12.5", "2"), circle!("12", "12.5", "3.2"), p!("M8.5 6.5 10 4.5h4l1.5 2")]
    CHANNELS "channels" [circle!("9.5", "10", "4.5"), circle!("14.5", "10", "4.5"), circle!("12", "14.5", "4.5")]
    EXPOSURE "exposure" [circle!("12", "12", "8"), p!("M8.5 8.5h3M10 7v3M12.5 15.5h3M7 17 17 7")]
    WIREFRAME "wireframe" [p!("M4 6h16v12H4V6ZM4 6l16 12M20 6 4 18")]
    SUN "sun" [circle!("12", "12", "4"), p!("M12 3v2M12 19v2M3 12h2M19 12h2M5.6 5.6l1.4 1.4M17 17l1.4 1.4M18.4 5.6 17 7M7 17l-1.4 1.4")]
    MOON "moon" [p!("M19 14.5A7.5 7.5 0 0 1 9.5 5a7.5 7.5 0 1 0 9.5 9.5Z")]
    HOME "home" [p!("M4 11.5 12 4.5l8 7M6.5 10v9.5h11V10")]
    OPEN "open" [p!("M3.5 7.5A2 2 0 0 1 5.5 5.5h4l2 2h7a2 2 0 0 1 2 2v1H6l-2.5 8v-11ZM6 10.5h15l-2.2 8H4l2-8Z")]
    SAVE "save" [p!("M5 4h11l3 3v12a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V4ZM8 4v5h7V4M8 20v-6h8v6")]
    EXPORT "export" [p!("M12 15V4M8 8l4-4 4 4M5 14v4.5A1.5 1.5 0 0 0 6.5 20h11a1.5 1.5 0 0 0 1.5-1.5V14")]
    COMMAND "command" [p!("M7 7a2.5 2.5 0 1 1 2.5 2.5H7V7ZM17 7a2.5 2.5 0 1 0-2.5 2.5H17V7ZM7 17a2.5 2.5 0 1 0 2.5-2.5H7V17ZM17 17a2.5 2.5 0 1 1-2.5-2.5H17V17ZM9.5 9.5h5v5h-5v-5Z")]
    LINK "link" [p!("M9.5 14.5 14.5 9.5M7 12l-1.5 1.5a3.5 3.5 0 0 0 5 5L12 17M17 12l1.5-1.5a3.5 3.5 0 0 0-5-5L12 7")]
    RESET "reset" [p!("M4 12a8 8 0 1 0 2.4-5.7L4 8.7M4 4.2v4.5h4.5")]
    SPARKLES "sparkles" [p!("M12 3l1.6 4.8L18.5 9.5l-4.9 1.7L12 16l-1.6-4.8-4.9-1.7 4.9-1.7L12 3ZM18.5 15l.7 2.1 2.1.7-2.1.7-.7 2.1-.7-2.1-2.1-.7 2.1-.7.7-2.1Z")]
    WARN "warn" [p!("M12 4 20.5 19h-17L12 4ZM12 10v4"), dot!("12", "16.5", "0.9")]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_icons_have_unique_names_and_valid_bodies() {
        let mut names = std::collections::HashSet::new();
        for ic in ALL {
            assert!(names.insert(ic.name), "duplicate icon name: {}", ic.name);
            assert!(!ic.body.is_empty(), "empty icon: {}", ic.name);
            assert!(ic.body.contains('<'), "invalid svg in {}", ic.name);
        }
    }
}

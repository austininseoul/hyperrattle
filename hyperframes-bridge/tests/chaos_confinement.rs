use hyperframes_bridge::parse_html_with_io;
use rattlefx_engine::io_policy::IoPolicy;

#[test]
fn confined_parse_blocks_external_subcomp_and_file_uri() {
    let tmp = std::env::temp_dir().join(format!("hr_bridge_confine_{}", std::process::id()));
    let root_dir = tmp.join("root");
    let outside_dir = tmp.join("outside");
    std::fs::create_dir_all(&root_dir).unwrap();
    std::fs::create_dir_all(&outside_dir).unwrap();

    let secret = outside_dir.join("secret.html");
    std::fs::write(&secret, r#"<div id="root" data-composition-id="s" data-width="64" data-height="64" data-fps="30" data-duration="1"></div>"#).unwrap();

    let io = IoPolicy::confined(&root_dir, &root_dir).unwrap();

    // 1. data-composition-src pointing outside root_dir must fail cleanly
    let html_sub = format!(
        r#"<div id="root" data-composition-id="main" data-width="64" data-height="64" data-fps="30" data-duration="1">
            <div data-composition-src="{}"></div>
        </div>"#,
        secret.display()
    );
    let res = parse_html_with_io(&html_sub, Some(&root_dir), &io);
    assert!(res.is_err(), "external data-composition-src must be rejected under confined IoPolicy");

    // 2. data: URI image must NOT create files in /tmp/hyperframes-bridge
    let png_1x1 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
    let html_data = format!(
        r#"<div id="root" data-composition-id="main" data-width="64" data-height="64" data-fps="30" data-duration="1">
            <img src="data:image/png;base64,{png_1x1}" style="width:64px;height:64px">
        </div>"#
    );
    let tmp_dir = std::env::temp_dir().join("hyperframes-bridge");
    let before = std::fs::read_dir(&tmp_dir).map(|d| d.count()).unwrap_or(0);
    let doc = parse_html_with_io(&html_data, Some(&root_dir), &io).expect("inline data URI must parse");
    assert_eq!(doc.composition_id, "main");
    let after = std::fs::read_dir(&tmp_dir).map(|d| d.count()).unwrap_or(0);
    assert_eq!(before, after, "data: URI must decode in memory without writing to /tmp/hyperframes-bridge");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[cfg(unix)]
#[test]
fn confined_parse_blocks_symlinked_frame_md_when_design_md_exists() {
    let tmp = std::env::temp_dir().join(format!("hr_framemd_sym_{}", std::process::id()));
    let root_dir = tmp.join("root");
    let outside_dir = tmp.join("outside");
    std::fs::create_dir_all(&root_dir).unwrap();
    std::fs::create_dir_all(&outside_dir).unwrap();

    let secret = outside_dir.join("secret.md");
    std::fs::write(&secret, "---\ncolors:\n  leaked: \"#123456\"\n---\n").unwrap();
    std::fs::write(root_dir.join("DESIGN.md"), "---\ncolors:\n  safe: \"#abcdef\"\n---\n").unwrap();
    let _ = std::fs::remove_file(root_dir.join("frame.md"));
    std::os::unix::fs::symlink(&secret, root_dir.join("frame.md")).unwrap();

    let io = IoPolicy::confined(&root_dir, &root_dir).unwrap();
    let html = r#"<div id="root" data-composition-id="main" data-width="64" data-height="64" data-fps="30" data-duration="1"></div>"#;
    let doc = parse_html_with_io(html, Some(&root_dir), &io).expect("parse should succeed without reading symlink");
    assert!(
        !doc.frame_tokens.values().any(|v| v.contains("123456")),
        "symlinked frame.md outside read_root must NOT leak tokens: {:?}",
        doc.frame_tokens
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

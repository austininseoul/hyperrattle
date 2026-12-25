use rattlefx_engine::aep::rifx::read_rifx;
use rattlefx_engine::commands::dispatch;
use rattlefx_engine::compositor::{render_comp_frame, RenderOptions};
use rattlefx_engine::export::exr::read_exr_frame;
use rattlefx_engine::export::image_io::{import_psd_as_comp, read_dpx_or_cineon};
use rattlefx_engine::export::video::{
    encode_mov_prores, encode_mp4_h264, encode_webm, mux_webm_packets, WebmVideoCodec,
};
use rattlefx_engine::io_policy::IoPolicy;
use rattlefx_engine::lottie::import::{import_dotlottie, import_lottie_json};
use rattlefx_engine::model::{Comp, FrameRate, ImageF32, Layer, Project};
use rattlefx_engine::script::run_script;
use rattlefx_engine::session::StudioSession;
use serde_json::json;

#[test]
fn script_malformed_include_does_not_panic() {
    let mut proj = Project::new("Chaos");
    let io = IoPolicy::unrestricted();
    let res = run_script("#include \"\n", &mut proj, &io, None);
    assert!(res.is_err(), "malformed #include must fail cleanly");
}

#[test]
fn confined_session_blocks_script_execution_commands() {
    let tmp = std::env::temp_dir().join(format!("hr_chaos_confined_{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let io = IoPolicy::confined(&tmp, &tmp).unwrap();
    let mut session = StudioSession::with_io(io);

    let r1 = dispatch(&mut session, "file.runScript", json!({ "code": "1+1" }));
    assert!(r1.is_err(), "file.runScript must be blocked in confined mode");

    let r2 = dispatch(&mut session, "script.run", json!({ "code": "1+1" }));
    assert!(r2.is_err(), "script.run must be blocked in confined mode");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn codecs_handle_low_fps_1px_prores_odd_vp9_and_long_webm_clusters() {
    let frame16 = ImageF32::filled(32, 32, [0.2, 0.4, 0.8, 1.0]);
    let mp4 = encode_mp4_h264(&[frame16.clone(), frame16.clone()], None, 12.0)
        .expect("12 fps H.264 encode must succeed");
    assert!(mp4.len() > 64);

    let narrow = ImageF32::filled(1, 16, [0.5, 0.5, 0.5, 1.0]);
    let mov = encode_mov_prores(&[narrow], None, 24.0, false)
        .expect("1x16 ProRes encode must succeed");
    assert!(mov.len() > 64);

    let odd = ImageF32::filled(65, 37, [0.9, 0.1, 0.3, 1.0]);
    let webm = encode_webm(&[odd], None, 24.0, WebmVideoCodec::Vp9)
        .expect("65x37 VP9 WebM encode must succeed");
    assert!(webm.len() > 32);

    let packets: Vec<(Vec<u8>, bool)> = (0..1200)
        .map(|i| (vec![0x82, 0x49, 0x83, 0x42], i % 30 == 0))
        .collect();
    let long_webm = mux_webm_packets(32, 32, 30.0, WebmVideoCodec::Vp9, &packets, None)
        .expect("40s WebM mux must succeed");
    let cluster_count = long_webm
        .windows(4)
        .filter(|w| *w == [0x1F, 0x43, 0xB6, 0x75])
        .count();
    assert!(
        cluster_count >= 2,
        "40s WebM must split into >=2 clusters, found {cluster_count}"
    );
}

#[test]
fn exr_lottie_dpx_psd_aep_reject_malformed_and_oom_inputs() {
    let mut exr_hdr = Vec::new();
    exr_hdr.extend_from_slice(&[0x76, 0x2F, 0x31, 0x01, 0x02, 0x00, 0x00, 0x00]);
    exr_hdr.extend_from_slice(b"dataWindow\0box2i\0");
    exr_hdr.extend_from_slice(&16u32.to_le_bytes());
    exr_hdr.extend_from_slice(&0i32.to_le_bytes());
    exr_hdr.extend_from_slice(&0i32.to_le_bytes());
    exr_hdr.extend_from_slice(&500_000i32.to_le_bytes());
    exr_hdr.extend_from_slice(&500_000i32.to_le_bytes());
    exr_hdr.push(0);
    assert!(read_exr_frame(&exr_hdr).is_err());

    assert!(import_dotlottie(b"PK\x03\x04\x14\x00\x00\x00", 1).is_err());

    let bomb_lottie = r#"{"v":"5.7.0","fr":30,"ip":0,"op":30,"w":64,"h":64,"layers":[{"ty":4,"nm":"s","ip":0,"op":30,"st":0,"shapes":[{"ty":"gf","p":1000000000,"g":{"p":1000000000,"k":{"a":0,"k":[0,1,0,0]}}}]}]}"#;
    let _ = import_lottie_json(bomb_lottie, 1);

    let mut dpx = vec![0u8; 2048];
    dpx[0..4].copy_from_slice(b"SDPX");
    dpx[772..776].copy_from_slice(&200_000u32.to_be_bytes());
    dpx[776..780].copy_from_slice(&200_000u32.to_be_bytes());
    assert!(read_dpx_or_cineon(&dpx, false).is_err());

    let mut psd = vec![0u8; 64];
    psd[0..4].copy_from_slice(b"8BPS");
    psd[4..6].copy_from_slice(&1u16.to_be_bytes());
    psd[12..14].copy_from_slice(&4u16.to_be_bytes());
    psd[14..18].copy_from_slice(&200_000u32.to_be_bytes());
    psd[18..22].copy_from_slice(&200_000u32.to_be_bytes());
    psd[22..24].copy_from_slice(&8u16.to_be_bytes());
    psd[24..26].copy_from_slice(&3u16.to_be_bytes());
    assert!(import_psd_as_comp(&psd, 1, "bad", 2, 1.0).is_err());

    let depth = 150usize;
    let mut chunk = b"end ".to_vec();
    chunk.extend_from_slice(&0u32.to_be_bytes());
    for _ in 0..depth {
        let mut parent = Vec::with_capacity(12 + chunk.len());
        parent.extend_from_slice(b"LIST");
        parent.extend_from_slice(&((chunk.len() + 4) as u32).to_be_bytes());
        parent.extend_from_slice(b"Fold");
        parent.extend_from_slice(&chunk);
        chunk = parent;
    }
    let mut rifx = Vec::with_capacity(12 + chunk.len());
    rifx.extend_from_slice(b"RIFX");
    rifx.extend_from_slice(&((chunk.len() + 4) as u32).to_be_bytes());
    rifx.extend_from_slice(b"Egg!");
    rifx.extend_from_slice(&chunk);
    assert!(read_rifx(&rifx).is_err());
}

#[test]
fn huge_text_on_tiny_comp_does_not_oom() {
    let mut proj = Project::new("FuzzText");
    let mut comp = Comp::new(1, "Tiny", 97, 32, FrameRate::FPS_30, 1.0);
    let mut layer = Layer::new_text(2, "HugeText", "W".repeat(500), 97, 32, 1.0);
    layer.text.as_mut().unwrap().font_size = 200.0;
    comp.layers.push(layer);
    let comp_id = proj.add_comp(comp);

    let frame = render_comp_frame(
        &proj,
        comp_id,
        0.0,
        &RenderOptions::default(),
        &|_, _, img, _| img.clone(),
        None,
    );
    assert_eq!(frame.color.width, 97);
    assert_eq!(frame.color.height, 32);
}

#[test]
fn engine_mcp_notification_without_id_does_not_mutate_project() {
    use rattlefx_engine::mcp::McpServer;
    let mut server = McpServer::new(StudioSession::new());
    let before = server.session.project.comps().count();
    let notif = r#"{"jsonrpc":"2.0","method":"tools/call","params":{"name":"rattlefx_exec","arguments":{"command":"comp.new","params":{"name":"Sneaky","width":64,"height":64}}}}"#;
    let resp = server.handle_request(serde_json::from_str(notif).unwrap());
    assert!(resp.is_none(), "notification must return None");
    assert_eq!(
        server.session.project.comps().count(),
        before,
        "tools/call notification without id must NOT mutate project"
    );
}

#[test]
fn mem_footage_ecproj_save_reload_roundtrip_confined_and_unconfined() {
    use rattlefx_engine::model::{FootageItem, FootageKind, ProjectItem};
    let tmp = std::env::temp_dir().join(format!("hr_mem_rt_{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();

    let mut proj = Project::new("MemRoundtrip");
    let mut fi = FootageItem::new(10, "Inline", "mem://hyperframes-bridge/test-red.png", FootageKind::Still);
    fi.width = 4;
    fi.height = 4;
    fi.cached_image = Some(ImageF32::filled(4, 4, [1.0, 0.0, 0.25, 1.0]));
    proj.add_item(ProjectItem::Footage(fi));
    let mut comp = Comp::new(1, "Main", 4, 4, FrameRate::FPS_30, 1.0);
    comp.layers.push(Layer::new_footage(2, "RedImg", 10, 4, 4, 1.0));
    let comp_id = proj.add_comp(comp);

    let saved = proj.save_ecproj_str().expect("save_ecproj_str must succeed");
    assert!(saved.contains("embedded_png_b64"), "mem:// footage must embed PNG bytes on save");

    // Reload unconfined AND confined -> both must succeed and render exact red pixel
    let io = IoPolicy::confined(&tmp, &tmp).unwrap();
    for reloaded in [
        Project::load_ecproj_str(&saved).expect("unconfined reload"),
        Project::load_ecproj_str_with_io(&saved, Some(&tmp), None, &io).expect("confined reload"),
    ] {
        let frame = render_comp_frame(
            &reloaded,
            comp_id,
            0.0,
            &RenderOptions::default(),
            &|_, _, img, _| img.clone(),
            None,
        );
        let px = frame.color.get_pixel(2, 2);
        assert!(px[0] > 0.9 && px[1] < 0.1 && px[3] > 0.9, "expected red pixel, got {px:?}");
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn dpx_unknown_bit_depth_multilayer_psd_and_schema1_pixel_budget_rejected() {
    // 1. DPX with unknown bit_depth=7 must error BEFORE allocating ImageF32
    let mut dpx = vec![0u8; 2048];
    dpx[0..4].copy_from_slice(b"SDPX");
    dpx[4..8].copy_from_slice(&2048u32.to_be_bytes());
    dpx[772..776].copy_from_slice(&4096u32.to_be_bytes());
    dpx[776..780].copy_from_slice(&4096u32.to_be_bytes());
    dpx[803] = 7; // unsupported bit depth
    assert!(read_dpx_or_cineon(&dpx, false).is_err());

    // 2. Schema-1 .ecproj with 16384x16384 (268M px > 67M limit) must be rejected
    let mut big = Project::new("Big");
    big.add_comp(Comp::new(1, "Huge", 16_384, 16_384, FrameRate::FPS_30, 1.0));
    let json = big.save_ecproj_str().unwrap();
    assert!(Project::load_ecproj_str(&json).is_err());

    // 3. Multi-layer PSD whose cumulative pixels exceed 67M (5 x 4096x4096 = 83.8M) must be rejected
    let mut psd = Vec::new();
    psd.extend_from_slice(b"8BPS");
    psd.extend_from_slice(&1u16.to_be_bytes());
    psd.extend_from_slice(&[0u8; 6]);
    psd.extend_from_slice(&4u16.to_be_bytes()); // channels
    psd.extend_from_slice(&4096u32.to_be_bytes()); // height
    psd.extend_from_slice(&4096u32.to_be_bytes()); // width
    psd.extend_from_slice(&8u16.to_be_bytes()); // depth
    psd.extend_from_slice(&3u16.to_be_bytes()); // RGB
    psd.extend_from_slice(&0u32.to_be_bytes()); // color mode len
    psd.extend_from_slice(&0u32.to_be_bytes()); // image resources len
    // Layer and mask section with 5 layers each 4096x4096
    let mut layer_info = Vec::new();
    layer_info.extend_from_slice(&5i16.to_be_bytes());
    for _ in 0..5 {
        layer_info.extend_from_slice(&0i32.to_be_bytes()); // top
        layer_info.extend_from_slice(&0i32.to_be_bytes()); // left
        layer_info.extend_from_slice(&4096i32.to_be_bytes()); // bottom
        layer_info.extend_from_slice(&4096i32.to_be_bytes()); // right
        layer_info.extend_from_slice(&0u16.to_be_bytes()); // 0 channels
        layer_info.extend_from_slice(b"8BIMnorm");
        layer_info.extend_from_slice(&[255, 0, 0, 0]);
        layer_info.extend_from_slice(&0u32.to_be_bytes()); // extra len
    }
    let mut lm = Vec::new();
    lm.extend_from_slice(&(layer_info.len() as u32).to_be_bytes());
    lm.extend_from_slice(&layer_info);
    psd.extend_from_slice(&(lm.len() as u32).to_be_bytes());
    psd.extend_from_slice(&lm);
    assert!(import_psd_as_comp(&psd, 1, "multi", 2, 1.0).is_err());
}

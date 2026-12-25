//! Pure-Rust Media, Image, Audio, OpenEXR, LUT, SVG, PSD, and Video Codec Export/Import Engine.

#![forbid(unsafe_code)]

pub mod audio_io;
pub mod craft_codecs;
pub mod exr;
pub mod gif;
pub mod h264_cavlc;
pub mod image_io;
pub mod lut;
pub mod video;
pub mod webm_decode;

pub use audio_io::{WavSampleFormat, read_aiff, read_wav, write_aiff, write_wav};
pub use exr::{
    DecodedExr, EXR_MAGIC, ExrChannelDesc, ExrChromaticities, ExrCompression, ExrHeader, ExrPixelType, ExrWriteOptions,
    f16_to_f32, f32_to_f16, read_exr_frame, read_exr_image, write_exr_frame, write_exr_image,
};
pub use gif::{GifOptions, GifPalette, decode_gif, encode_gif, encode_gif_indexed};
pub use image_io::{
    DecodedDpx, PsdImportResult, cineon_log_to_linear, decode_image_bytes, decode_image_with_ext, encode_bmp,
    encode_jpeg, encode_png, encode_radiance_hdr, encode_still_for_format, encode_tga, encode_tiff,
    import_psd_as_comp, import_svg_as_shape_layer, parse_svg_path_d, read_dpx_or_cineon,
};
pub use lut::ColorLut;
pub use craft_codecs::{EncodePreset, VideoEncodeConfig};
pub use webm_decode::decode_webm_media_native;
pub use video::{
    WebmVideoCodec, encode_mov_prores, encode_mov_uncompressed, encode_mp4_av1, encode_mp4_h264, mux_mp4_h264_samples, encode_mp4_hevc,
    encode_video, encode_webm, mux_webm_packets,
};

pub const LEGACY_WHISPER_ID: &str = "berth/whisper-base-legacy";
pub const LEGACY_WHISPER_FILE: &str = "ggml-base.bin";
pub const LEGACY_WHISPER_SIZE: u64 = 147_951_465;
pub const LEGACY_WHISPER_SHA256: &str =
    "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe";

pub fn model_for_dictation<'a>(
    requested: &'a str,
    default: &str,
    allow_fallback: bool,
    new_model_is_ready: impl FnOnce() -> bool,
    legacy_model_is_ready: impl FnOnce() -> bool,
) -> &'a str {
    if allow_fallback && requested == default && !new_model_is_ready() && legacy_model_is_ready() {
        LEGACY_WHISPER_ID
    } else {
        requested
    }
}

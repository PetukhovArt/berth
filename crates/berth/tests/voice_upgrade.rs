#[path = "../../../apps/desktop/src-tauri/src/voice/native/upgrade.rs"]
mod upgrade;

use upgrade::*;

const DEFAULT: &str = "parakeet";
#[test]
fn only_a_missing_default_can_use_the_offline_model() {
    assert_eq!(
        model_for_dictation(DEFAULT, DEFAULT, true, || false, || true),
        LEGACY_WHISPER_ID
    );
    assert_eq!(
        model_for_dictation(
            DEFAULT,
            DEFAULT,
            true,
            || true,
            || panic!("skip legacy check")
        ),
        DEFAULT
    );
    assert_eq!(
        model_for_dictation(DEFAULT, DEFAULT, true, || false, || false),
        DEFAULT
    );
    assert_eq!(
        model_for_dictation(
            "other",
            DEFAULT,
            true,
            || panic!("skip check"),
            || panic!("skip check")
        ),
        "other"
    );
    assert_eq!(
        model_for_dictation(
            DEFAULT,
            DEFAULT,
            false,
            || panic!("skip check"),
            || panic!("skip check")
        ),
        DEFAULT
    );
}

#[test]
fn legacy_model_matches_the_previous_desktop_release() {
    assert_eq!(LEGACY_WHISPER_FILE, "ggml-base.bin");
    assert_eq!(LEGACY_WHISPER_SIZE, 147_951_465);
    assert_eq!(
        LEGACY_WHISPER_SHA256,
        "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe"
    );
}

#![cfg(target_os = "linux")]

use superiorteams_media_platform::hardware_codec_test_support;

#[test]
fn parses_vaapi_h264_encode_and_decode_entrypoints() {
    let output = "\
VAProfileH264ConstrainedBaseline : VAEntrypointVLD
VAProfileH264ConstrainedBaseline : VAEntrypointEncSlice
VAProfileH264Main                 : VAEntrypointVLD
VAProfileJPEGBaseline             : VAEntrypointEncPicture
";

    let (encode, decode) = hardware_codec_test_support::vaapi_h264_profiles(output);

    assert_eq!(encode, ["VAProfileH264ConstrainedBaseline"]);
    assert_eq!(
        decode,
        ["VAProfileH264ConstrainedBaseline", "VAProfileH264Main"]
    );
}

#[test]
fn ignores_vaapi_profiles_for_other_codecs() {
    let (encode, decode) = hardware_codec_test_support::vaapi_h264_profiles(
        "VAProfileMPEG2Main : VAEntrypointVLD\nVAProfileJPEGBaseline : VAEntrypointEncPicture\n",
    );

    assert!(encode.is_empty());
    assert!(decode.is_empty());
}

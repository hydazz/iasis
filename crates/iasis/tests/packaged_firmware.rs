#[test]
#[ignore = "requires IASIS_OS_UF2 and IASIS_OS_VERSION"]
fn bundled_image_matches_the_firmware_release() {
    let release = iasis::update::bundled_release().expect("missing or incompatible IasisOS image");
    let [major, minor, patch] = release.version;
    assert_eq!(release.hardware, iasis_firmware::hardware::SUPPORTED_MASK);
    let expected = std::env::var("IASIS_OS_VERSION").expect("expected IasisOS version");
    assert_eq!(format!("{major}.{minor}.{patch}"), expected);
}

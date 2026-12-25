use super::*;

const WEB_WIDEVINE: &str = "https://example.test/license/v1/license/widevine?specconform=true";
const WEB_PLAYREADY: &str = "https://example.test/license/v1/license/playReady?persistent=false";

fn endpoint(system: DrmSystem, name: &str, url: &str) -> Result<String, Error> {
    let playback = StreamDrm {
        name: name.to_string(),
        drm_url: url.to_string(),
    };
    license_endpoint(system, None, &playback)
}

#[test]
fn advertised_endpoint_is_used_unchanged() {
    assert_eq!(
        endpoint(DrmSystem::Widevine, "widevine", WEB_WIDEVINE).unwrap(),
        WEB_WIDEVINE
    );
    assert_eq!(
        endpoint(DrmSystem::PlayReady, "playready", WEB_PLAYREADY).unwrap(),
        WEB_PLAYREADY
    );
}

#[test]
fn switching_systems_replaces_the_name_and_drops_the_query() {
    let playready = "https://example.test/license/v1/license/playReady";
    let widevine = "https://example.test/license/v1/license/widevine";
    for url in [widevine, WEB_WIDEVINE] {
        assert_eq!(
            endpoint(DrmSystem::PlayReady, "widevine", url).unwrap(),
            playready
        );
    }
    for url in [playready, WEB_PLAYREADY] {
        assert_eq!(
            endpoint(DrmSystem::Widevine, "playready", url).unwrap(),
            widevine
        );
    }
}

#[test]
fn unrecognized_endpoints_are_reported() {
    for (name, url) in [
        ("widevine", ""),
        ("widevine", "https://example.test/license/other"),
        ("", "https://example.test/license/widevine"),
    ] {
        let error = endpoint(DrmSystem::PlayReady, name, url).unwrap_err();
        assert_eq!(
            error.to_string(),
            "license error: DRM license transport failed: unrecognized license endpoint"
        );
    }
}

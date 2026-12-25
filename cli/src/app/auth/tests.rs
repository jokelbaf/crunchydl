use super::{load_metadata, login_metadata, normalize_token, save_metadata};
use crate::error::Error;
use crate::paths::AppPaths;

struct TestPaths(AppPaths);

impl TestPaths {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("crunchydl-auth-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        Self(AppPaths {
            config: root.join("config.toml"),
            session: root.join("session.json"),
            archive: root.join("archive.json"),
            queue: root.join("queue.json"),
            thumbnail_cache: root.join("thumbnails"),
        })
    }

    fn with_session(document: &str) -> Self {
        let paths = Self::new();
        std::fs::write(&paths.0.session, document).unwrap();
        paths
    }
}

impl Drop for TestPaths {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.0.session.parent().unwrap());
    }
}

#[test]
fn session_round_trips_and_keeps_its_device_between_logins() {
    let paths = TestPaths::new();
    let first = login_metadata(&paths.0);
    save_metadata(&paths.0, &first).unwrap();
    let loaded = load_metadata(&paths.0).unwrap().unwrap();
    assert_eq!(loaded.device_id, first.device_id);
    assert_eq!(login_metadata(&paths.0).device_id, first.device_id);
}

#[test]
fn missing_session_is_not_an_error() {
    let paths = TestPaths::new();
    assert!(load_metadata(&paths.0).unwrap().is_none());
}

#[test]
fn password_login_sessions_require_a_new_login() {
    let paths = TestPaths::with_session(
        r#"{"schema_version":1,"device_id":"old","device_type":"ANDROIDTV","device_name":null}"#,
    );
    assert!(matches!(
        load_metadata(&paths.0),
        Err(Error::SessionExpired)
    ));
}

#[test]
fn newer_and_malformed_sessions_are_reported() {
    for document in [r#"{"schema_version":99}"#, r#"{"schema_version":2}"#, "{"] {
        let paths = TestPaths::with_session(document);
        assert!(matches!(
            load_metadata(&paths.0),
            Err(Error::InvalidConfig { .. })
        ));
    }
}

#[test]
fn unreadable_previous_sessions_never_block_a_new_login() {
    for document in [r#"{"schema_version":1}"#, r#"{"schema_version":99}"#, "{"] {
        let paths = TestPaths::with_session(document);
        save_metadata(&paths.0, &login_metadata(&paths.0)).unwrap();
        assert!(load_metadata(&paths.0).unwrap().is_some());
    }
}

#[test]
fn copied_tokens_are_normalized() {
    for input in [
        "a1b2-c3",
        "  a1b2-c3\n",
        "etp_rt=a1b2-c3",
        "etp_rt=a1b2-c3;",
        "\"a1b2-c3\"",
    ] {
        assert_eq!(normalize_token(input), Some("a1b2-c3"), "{input:?}");
    }
}

#[test]
fn tokens_that_would_corrupt_the_cookie_header_are_rejected() {
    for input in ["", " ", "etp_rt=", "a b", "a;b=c", "a\nb", "tökén"] {
        assert_eq!(normalize_token(input), None, "{input:?}");
    }
}

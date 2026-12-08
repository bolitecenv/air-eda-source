use crate::settings::{KicadSettingsFile, DEFAULT_KICAD_ROOT_PATH};

#[test]
fn empty_settings_use_default_and_configured_paths_are_preserved() {
    let empty: KicadSettingsFile = serde_json::from_str("{}").unwrap();
    assert_eq!(empty.root_path, DEFAULT_KICAD_ROOT_PATH);
    let configured: KicadSettingsFile =
        serde_json::from_str(r#"{"root_path":"/custom/kicad"}"#).unwrap();
    assert_eq!(configured.root_path, "/custom/kicad");
    assert!(serde_json::from_str::<KicadSettingsFile>(r#"{"root_path":42}"#).is_err());
    assert!(serde_json::from_str::<KicadSettingsFile>("{").is_err());
}

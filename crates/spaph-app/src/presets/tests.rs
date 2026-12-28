use super::dirs::identity::{candidate_plugin_ids, path_key_variants, same_plugin_path};
use super::dirs::names::{extension, folder_name};
use super::*;
use crate::web_plugin_id;

#[test]
fn folder_name_is_readable_and_unique() {
    assert_eq!(
        folder_name("Dexed", "a1b2c3d4e5f60708"),
        "dexed-a1b2c3d4e5f60708"
    );
    assert_eq!(folder_name("My Plug-in 2", "ffff"), "my-plug-in-2-ffff");
    assert_eq!(folder_name("???", "abcd"), "plugin-abcd");
}

#[test]
fn candidate_ids_cover_other_load_path_spellings() {
    // Catalog load (backslash path, stored id) must still find presets
    // captured from a session/tool load (forward-slash path).
    let catalog_path = "C:\\Program Files\\VSTPlugins\\Pianoteq 8.dll";
    let catalog_id = web_plugin_id(catalog_path, None);
    let ids = candidate_plugin_ids(
        &catalog_id,
        catalog_path,
        None,
        std::slice::from_ref(&catalog_id),
    );
    assert!(ids.contains(&web_plugin_id(
        "C:/Program Files/VSTPlugins/Pianoteq 8.dll",
        None
    )));
    assert_eq!(ids[0], catalog_id);
    // Lowercase-drive tool path (no class) is found from a catalog load
    // with a class id.
    let ids = candidate_plugin_ids(
        "catalogid",
        "C:\\Program Files\\Common Files\\VST3\\sforzando.vst3",
        Some("class-1"),
        &[],
    );
    assert!(ids.contains(&web_plugin_id(
        "c:/Program Files/Common Files/VST3/sforzando.vst3",
        None
    )));
    // Unix paths get no case folding.
    assert_eq!(
        path_key_variants("/opt/VST/Foo.dll"),
        vec!["/opt/VST/Foo.dll".to_string()]
    );
    assert!(same_plugin_path(
        "C:\\Program Files\\X.dll",
        "c:/program files/x.dll"
    ));
    assert!(!same_plugin_path("/opt/A.dll", "/opt/a.dll"));
}

#[test]
fn extension_depends_on_format() {
    assert_eq!(extension("Vst2"), Some("fxp"));
    assert_eq!(extension("VST3"), Some("vstpreset"));
    assert_eq!(extension("lv2"), None);
}

#[test]
fn preset_names_are_validated() {
    assert!(validate_preset_name("Bass - Deep").is_ok());
    assert!(validate_preset_name("  Pad  ").is_ok());
    for bad in [
        "",
        "   ",
        ".",
        "..",
        "a/b",
        "a\\b",
        "a:b",
        "a?b",
        "trailing.",
        "CON",
        "aux.fxp",
    ] {
        assert!(
            validate_preset_name(bad).is_err(),
            "{:?} should be rejected",
            bad
        );
    }
}

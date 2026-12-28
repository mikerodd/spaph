use super::*;
use spaph_plugin::{ParamInfo, PluginInfo as PI, PluginInstance};
use spaph_types::{PluginFormat, Result};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

struct MockPlugin {
    info: PI,
}
impl PluginInstance for MockPlugin {
    fn info(&self) -> &PI {
        &self.info
    }
    fn set_sample_rate(&mut self, _sr: f64) {}
    fn activate(&mut self) -> Result<()> {
        Ok(())
    }
    fn deactivate(&mut self) {}
    fn process(&mut self, _i: &[&[f32]], _o: &mut [&mut [f32]], _n: usize) {}
    fn get_param(&self, _index: u32) -> f64 {
        0.0
    }
    fn set_param(&mut self, _index: u32, _value: f64) {}
    fn save_state(&self) -> Result<Vec<u8>> {
        Ok(vec![])
    }
    fn load_state(&mut self, _data: &[u8]) -> Result<()> {
        Ok(())
    }
}

fn mock_info() -> PI {
    PI {
        name: "Mock".into(),
        vendor: "Test".into(),
        version: "1".into(),
        format: PluginFormat::Vst3,
        num_inputs: 2,
        num_outputs: 2,
        params: vec![ParamInfo {
            index: 0,
            name: "p".into(),
            default_value: 0.5,
            min: 0.0,
            max: 1.0,
        }],
        presets: vec!["Preset A".into(), "Preset B".into(), "Preset C".into()],
    }
}

// Helper to insert a mock directly
fn insert_mock(mgr: &mut PluginManager) -> u32 {
    let id = mgr.next_id.fetch_add(1, Ordering::SeqCst);
    mgr.plugins.push(LoadedPlugin {
        id,
        alias: None,
        class_id: None,
        input_from: None,
        path: PathBuf::from("/mock"),
        info: mock_info(),
        instance: std::sync::Arc::new(std::sync::Mutex::new(Box::new(MockPlugin {
            info: mock_info(),
        }))),
        midi_queue: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
        gain: std::sync::Arc::new(std::sync::Mutex::new(1.0)),
        armed: true,
    });
    id
}

#[test]
fn ready_moves_plugin_to_pool() {
    let mut mgr = PluginManager::new();
    let id = insert_mock(&mut mgr);
    assert!(mgr.ready(id).is_ok());
    let p = mgr.list().into_iter().find(|p| p.id == id).unwrap();
    assert!(!p.armed);
    assert_eq!(
        mgr.pool_count(&PluginIdentity {
            path: PathBuf::from("/mock"),
            class_id: None,
        }),
        1
    );
}

#[test]
fn arm_plugin_sets_armed() {
    let mut mgr = PluginManager::new();
    let id = insert_mock(&mut mgr);
    mgr.ready(id).unwrap();
    assert!(mgr.arm(id, Some("synth")).is_ok());
    let p = mgr.list().into_iter().find(|p| p.id == id).unwrap();
    assert!(p.armed);
    assert_eq!(p.alias.as_deref(), Some("synth"));
    assert_eq!(
        mgr.pool_count(&PluginIdentity {
            path: PathBuf::from("/mock"),
            class_id: None,
        }),
        0
    );
}

#[test]
fn pop_pool_returns_instance() {
    let mut mgr = PluginManager::new();
    let id = insert_mock(&mut mgr);
    mgr.ready(id).unwrap();
    let ident = PluginIdentity {
        path: PathBuf::from("/mock"),
        class_id: None,
    };
    assert_eq!(mgr.pop_pool(&ident), Some(id));
    assert_eq!(mgr.pop_pool(&ident), None);
}

#[test]
fn empty_manager() {
    let mgr = PluginManager::new();
    assert!(mgr.list().is_empty());
    assert_eq!(mgr.count(), 0);
}

#[test]
fn insert_and_list() {
    let mut mgr = PluginManager::new();
    let id = insert_mock(&mut mgr);
    assert_eq!(id, 1);
    let list = mgr.list();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].id, 1);
    assert_eq!(list[0].name, "Mock");
    assert_eq!(list[0].num_params, 1);
}

#[test]
fn multiple_instances_get_distinct_ids() {
    let mut mgr = PluginManager::new();
    let a = insert_mock(&mut mgr);
    let b = insert_mock(&mut mgr);
    assert_ne!(a, b);
    assert_eq!(mgr.count(), 2);
}

#[test]
fn reset_next_id_only_when_empty() {
    let mut mgr = PluginManager::new();
    let a = insert_mock(&mut mgr);
    assert_eq!(a, 1);
    // not empty: no reset
    mgr.reset_next_id();
    let b = insert_mock(&mut mgr);
    assert_eq!(b, 2);
    // unload all
    let all = mgr.take_all();
    drop(all);
    mgr.reset_next_id();
    let c = insert_mock(&mut mgr);
    assert_eq!(c, 1);
}

#[test]
fn unload_removes() {
    let mut mgr = PluginManager::new();
    let id = insert_mock(&mut mgr);
    assert!(mgr.unload(id).is_ok());
    assert!(mgr.list().is_empty());
}

#[test]
fn unload_unknown_errors() {
    let mut mgr = PluginManager::new();
    assert!(mgr.unload(999).is_err());
}

#[test]
fn alias_resolves_to_id() {
    let mut mgr = PluginManager::new();
    let id = insert_mock(&mut mgr);
    mgr.plugins[0].alias = Some("synth".into());
    assert_eq!(mgr.resolve("synth"), Some(id));
}

#[test]
fn numeric_token_resolves_to_id_even_if_unknown() {
    let mgr = PluginManager::new();
    assert_eq!(mgr.resolve("7"), Some(7));
}

#[test]
fn unknown_alias_does_not_resolve() {
    let mut mgr = PluginManager::new();
    insert_mock(&mut mgr);
    assert_eq!(mgr.resolve("nosuch"), None);
}

#[test]
fn alias_is_case_sensitive() {
    let mut mgr = PluginManager::new();
    let id = insert_mock(&mut mgr);
    mgr.plugins[0].alias = Some("Synth".into());
    assert_eq!(mgr.resolve("Synth"), Some(id));
    assert_eq!(mgr.resolve("synth"), None);
}

#[test]
fn validate_alias_accepts_plain_words() {
    for a in ["amsynth", "synth_1", "a-b", "_x", "Pad2"] {
        assert!(validate_alias(a).is_ok(), "{a}");
    }
}

#[test]
fn validate_alias_rejects_bad_names() {
    for a in ["", "1synth", "-x", "all", "my synth", "a/b", "é", "a.b"] {
        assert!(validate_alias(a).is_err(), "{a:?} should be rejected");
    }
}

#[test]
fn auto_alias_sanitizes_plugin_names() {
    let mgr = PluginManager::new();
    assert_eq!(mgr.unique_alias("Surge XT"), "Surge-XT");
    assert_eq!(mgr.unique_alias("A/B Tester x2 Mono"), "A-B-Tester-x2-Mono");
    assert_eq!(mgr.unique_alias("3BandSplitter"), "p-3BandSplitter");
    assert_eq!(mgr.unique_alias("all"), "all-plugin");
    assert_eq!(mgr.unique_alias("é"), "plugin");
    assert_eq!(mgr.unique_alias("TAL-U-NO-LX"), "TAL-U-NO-LX");
    for name in ["Surge XT", "3BandSplitter", "all", "é"] {
        assert!(validate_alias(&mgr.unique_alias(name)).is_ok(), "{name}");
    }
}

#[test]
fn normalize_aliases_replaces_legacy_positional_names() {
    let mut mgr = PluginManager::new();
    let a = insert_mock(&mut mgr);
    let b = insert_mock(&mut mgr);
    let c = insert_mock(&mut mgr);
    mgr.plugins[0].alias = Some("p1".into());
    mgr.plugins[1].alias = Some("lead".into());
    mgr.plugins[2].alias = Some("p3".into());
    assert_eq!(mgr.normalize_aliases(), 2);
    let alias = |id| {
        mgr.list()
            .into_iter()
            .find(|p| p.id == id)
            .unwrap()
            .alias
            .unwrap()
    };
    assert_eq!(alias(a), "Mock");
    assert_eq!(alias(b), "lead");
    assert_eq!(alias(c), "Mock-2");
}

#[test]
fn auto_alias_suffixes_duplicates() {
    let mut mgr = PluginManager::new();
    let a = insert_mock(&mut mgr);
    let b = insert_mock(&mut mgr);

    let first = mgr.unique_alias("Mock");
    assert_eq!(first, "Mock");
    mgr.plugins[0].alias = Some(first);

    // Case-insensitive uniqueness: `mock` blocks `Mock` too.
    mgr.plugins[0].alias = Some("mock".into());
    assert_eq!(mgr.unique_alias("Mock"), "Mock-2");

    // Arming unnamed plugins hands out the same names.
    mgr.plugins[0].alias = None;
    mgr.arm(a, None).unwrap();
    mgr.arm(b, None).unwrap();
    let aliases: Vec<String> = mgr
        .list()
        .into_iter()
        .filter(|p| p.id == a || p.id == b)
        .filter_map(|p| p.alias)
        .collect();
    assert_eq!(aliases, ["Mock", "Mock-2"]);
}

#[test]
fn alias_released_after_unload() {
    let mut mgr = PluginManager::new();
    let id = insert_mock(&mut mgr);
    mgr.plugins[0].alias = Some("synth".into());
    mgr.unload(id).unwrap();
    assert_eq!(mgr.resolve("synth"), None);
    // The name is free again (a later load would not be a duplicate).
    assert!(
        mgr.plugins
            .iter()
            .all(|p| p.alias.as_deref() != Some("synth"))
    );
}

#[test]
fn load_as_rejects_invalid_alias_before_loading() {
    let mut mgr = PluginManager::new();
    let err = mgr
        .load_as(Path::new("/no/such.vst3"), Some("1bad"))
        .unwrap_err();
    assert!(err.to_string().contains("invalid alias"), "{err}");
}

#[test]
fn load_as_rejects_duplicate_alias_before_loading() {
    let mut mgr = PluginManager::new();
    let id = insert_mock(&mut mgr);
    mgr.plugins[0].alias = Some("synth".into());
    let err = mgr
        .load_as(Path::new("/no/such.vst3"), Some("synth"))
        .unwrap_err();
    assert!(err.to_string().contains("already in use"), "{err}");
    assert_eq!(mgr.resolve("synth"), Some(id));
}

mod links;

//! Link/connect tests for the plugin manager.

use super::*;

fn insert_mock_inputs(mgr: &mut PluginManager, inputs: u32) -> u32 {
    let id = insert_mock(mgr);
    mgr.plugins.last_mut().unwrap().info.num_inputs = inputs;
    id
}

#[test]
fn connect_sets_input_source() {
    let mut mgr = PluginManager::new();
    let a = insert_mock(&mut mgr);
    let b = insert_mock(&mut mgr);
    mgr.connect(a, b).unwrap();
    assert_eq!(mgr.input_source(b), Some(a));
    assert_eq!(mgr.links(), vec![(b, a)]);
}

#[test]
fn connect_rejects_self_link() {
    let mut mgr = PluginManager::new();
    let a = insert_mock(&mut mgr);
    assert!(mgr.connect(a, a).is_err());
    assert!(mgr.links().is_empty());
}

#[test]
fn connect_rejects_unknown_plugins() {
    let mut mgr = PluginManager::new();
    let a = insert_mock(&mut mgr);
    assert!(
        mgr.connect(999, a)
            .unwrap_err()
            .to_string()
            .contains("no plugin with id 999")
    );
    assert!(mgr.connect(a, 999).is_err());
    assert!(mgr.links().is_empty());
}

#[test]
fn connect_rejects_target_without_audio_inputs() {
    let mut mgr = PluginManager::new();
    let synth = insert_mock(&mut mgr);
    let instrument = insert_mock_inputs(&mut mgr, 0);
    let err = mgr.connect(synth, instrument).unwrap_err().to_string();
    assert!(err.contains("has no audio inputs"), "{err}");
    assert!(mgr.links().is_empty());
}

#[test]
fn connect_rejects_cycle_without_changing_state() {
    let mut mgr = PluginManager::new();
    let a = insert_mock(&mut mgr);
    let b = insert_mock(&mut mgr);
    let c = insert_mock(&mut mgr);
    mgr.connect(a, b).unwrap();
    mgr.connect(b, c).unwrap();
    let err = mgr.connect(c, a).unwrap_err().to_string();
    assert!(err.contains("would create a cycle"), "{err}");
    assert_eq!(mgr.links(), vec![(b, a), (c, b)]);
}

#[test]
fn fan_out_is_allowed() {
    let mut mgr = PluginManager::new();
    let a = insert_mock(&mut mgr);
    let b = insert_mock(&mut mgr);
    let c = insert_mock(&mut mgr);
    mgr.connect(a, b).unwrap();
    mgr.connect(a, c).unwrap();
    assert_eq!(mgr.input_source(b), Some(a));
    assert_eq!(mgr.input_source(c), Some(a));
}

#[test]
fn connect_replaces_existing_source() {
    let mut mgr = PluginManager::new();
    let a = insert_mock(&mut mgr);
    let b = insert_mock(&mut mgr);
    let c = insert_mock(&mut mgr);
    mgr.connect(a, b).unwrap();
    mgr.connect(c, b).unwrap();
    assert_eq!(mgr.input_source(b), Some(c));
    assert_eq!(mgr.links(), vec![(b, c)]);
}

#[test]
fn disconnect_removes_link() {
    let mut mgr = PluginManager::new();
    let a = insert_mock(&mut mgr);
    let b = insert_mock(&mut mgr);
    mgr.connect(a, b).unwrap();
    mgr.disconnect(b).unwrap();
    assert_eq!(mgr.input_source(b), None);
    assert!(mgr.links().is_empty());
}

#[test]
fn disconnect_unlinked_plugin_errors() {
    let mut mgr = PluginManager::new();
    let b = insert_mock(&mut mgr);
    let err = mgr.disconnect(b).unwrap_err().to_string();
    assert!(err.contains("has no input connection"), "{err}");
}

#[test]
fn disconnect_unknown_plugin_errors() {
    let mut mgr = PluginManager::new();
    assert!(mgr.disconnect(999).is_err());
}

#[test]
fn unload_of_source_clears_downstream_link() {
    let mut mgr = PluginManager::new();
    let a = insert_mock(&mut mgr);
    let b = insert_mock(&mut mgr);
    mgr.connect(a, b).unwrap();
    mgr.unload(a).unwrap();
    assert_eq!(mgr.input_source(b), None);
    assert!(mgr.links().is_empty());
}

#[test]
fn unload_of_target_removes_its_link() {
    let mut mgr = PluginManager::new();
    let a = insert_mock(&mut mgr);
    let b = insert_mock(&mut mgr);
    mgr.connect(a, b).unwrap();
    mgr.unload(b).unwrap();
    assert!(mgr.links().is_empty());
}

#[test]
fn ready_clears_links_even_for_an_unarmed_plugin() {
    let mut mgr = PluginManager::new();
    let a = insert_mock(&mut mgr);
    let b = insert_mock(&mut mgr);
    mgr.arm(b, None).unwrap();
    mgr.connect(a, b).unwrap();
    assert_eq!(mgr.input_source(b), Some(a));
    // b is armed, a is not: moving a to the pool still drops the link.
    mgr.ready(a).unwrap();
    assert_eq!(mgr.input_source(b), None);
    assert!(mgr.links().is_empty());
}

#[test]
fn link_listener_sees_every_link_change() {
    type SeenLinks = std::sync::Arc<std::sync::Mutex<Vec<Vec<(u32, u32)>>>>;
    let mut mgr = PluginManager::new();
    let seen: SeenLinks = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen_clone = seen.clone();
    mgr.set_link_listener(move |links| seen_clone.lock().unwrap().push(links.to_vec()));
    let a = insert_mock(&mut mgr);
    let b = insert_mock(&mut mgr);
    mgr.connect(a, b).unwrap();
    mgr.disconnect(b).unwrap();
    mgr.connect(a, b).unwrap();
    mgr.ready(a).unwrap();
    mgr.connect(a, b).unwrap();
    mgr.unload(a).unwrap();
    assert_eq!(
        *seen.lock().unwrap(),
        vec![
            vec![(b, a)],
            vec![],
            vec![(b, a)],
            vec![],
            vec![(b, a)],
            vec![],
        ]
    );
}

#[test]
fn list_reports_input_source() {
    let mut mgr = PluginManager::new();
    let a = insert_mock(&mut mgr);
    let b = insert_mock(&mut mgr);
    mgr.connect(a, b).unwrap();
    let list = mgr.list();
    assert_eq!(list[0].input_from, None);
    assert_eq!(list[1].input_from, Some(a));
}

#[test]
fn list_presets_returns_names() {
    let mut mgr = PluginManager::new();
    let id = insert_mock(&mut mgr);
    let ps = mgr.list_presets(id).unwrap();
    assert_eq!(ps.len(), 3);
    assert_eq!(ps[0], "Preset A");
}

#[test]
fn list_presets_unknown_errors() {
    let mgr = PluginManager::new();
    assert!(mgr.list_presets(999).is_err());
}

#[test]
fn select_preset_valid() {
    let mut mgr = PluginManager::new();
    let id = insert_mock(&mut mgr);
    assert!(mgr.select_preset(id, 0).is_ok());
}

#[test]
fn select_preset_out_of_range() {
    let mut mgr = PluginManager::new();
    let id = insert_mock(&mut mgr);
    assert!(mgr.select_preset(id, 3).is_err());
}

#[test]
fn select_preset_unknown_errors() {
    let mut mgr = PluginManager::new();
    assert!(mgr.select_preset(999, 0).is_err());
}

#[test]
fn gain_defaults_to_one() {
    let mut mgr = PluginManager::new();
    let id = insert_mock(&mut mgr);
    assert_eq!(mgr.get_gain(id).unwrap(), 1.0);
}

#[test]
fn set_gain_roundtrip() {
    let mut mgr = PluginManager::new();
    let id = insert_mock(&mut mgr);
    mgr.set_gain(id, 0.42).unwrap();
    assert!((mgr.get_gain(id).unwrap() - 0.42).abs() < 1e-6);
}

#[test]
fn take_all_empties_manager() {
    let mut mgr = PluginManager::new();
    insert_mock(&mut mgr);
    insert_mock(&mut mgr);
    let taken = mgr.take_all();
    assert_eq!(taken.len(), 2);
    assert_eq!(mgr.count(), 0);
    assert!(mgr.list().is_empty());
}

#[test]
fn run_with_timeout_finishes_in_time() {
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let d = done.clone();
    let ok = run_with_timeout(
        move || d.store(true, std::sync::atomic::Ordering::SeqCst),
        std::time::Duration::from_secs(5),
    );
    assert!(ok);
    assert!(done.load(std::sync::atomic::Ordering::SeqCst));
}

#[test]
fn run_with_timeout_gives_up_on_hang() {
    let start = std::time::Instant::now();
    let ok = run_with_timeout(
        || std::thread::sleep(std::time::Duration::from_secs(30)),
        std::time::Duration::from_millis(200),
    );
    assert!(!ok);
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
}

#[test]
fn gain_unknown_errors() {
    let mgr = PluginManager::new();
    assert!(mgr.get_gain(999).is_err());
    assert!(mgr.set_gain(999, 1.0).is_err());
}

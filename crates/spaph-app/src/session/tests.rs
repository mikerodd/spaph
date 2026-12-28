use super::*;

fn temp_script(name: &str, text: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "spaph_session_parse_{}_{}",
        name,
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("session.spaph");
    std::fs::write(&script, text).unwrap();
    script
}

#[test]
fn session_presets_read_comments_and_fall_back_to_file_stem() {
    let script = temp_script(
        "comments",
        "# spaph: kind=session\n\
             # spaph: name=Gig\n\
             plugin load \"x.so\" as \"lead\"\n\
             plugin load \"y.so\" as \"pad\"\n\
             # preset: Bass - Deep\n\
             plugin preset load \"lead\" \"plugin_1.fxp\"\n\
             plugin preset load \"pad\" \"snapshots/plugin_2.vstpreset\"\n",
    );
    let entries = session_preset_entries(&script);
    let base = script.parent().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(
        entries[0],
        SessionPresetEntry {
            alias: "lead".into(),
            name: "Bass - Deep".into(),
            path: base.join("plugin_1.fxp"),
        }
    );
    assert_eq!(
        entries[1],
        SessionPresetEntry {
            alias: "pad".into(),
            name: "plugin_2".into(),
            path: base.join("snapshots/plugin_2.vstpreset"),
        }
    );
    let _ = std::fs::remove_dir_all(script.parent().unwrap());
}

#[test]
fn session_preset_comment_only_applies_to_the_next_command() {
    let script = temp_script(
        "stale",
        "# preset: Stale\n\
             plugin gain \"lead\" 0.5\n\
             plugin preset load \"lead\" \"plugin_1.fxp\"\n",
    );
    let entries = session_preset_entries(&script);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "plugin_1");
    let _ = std::fs::remove_dir_all(script.parent().unwrap());
}

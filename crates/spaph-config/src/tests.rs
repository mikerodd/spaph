use super::*;
use crate::paths::expand_home_with;

fn origin() -> PathBuf {
    PathBuf::from("spaph.json")
}

fn tmp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("spaph_cfg_{}_{}", name, std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn parses_full_config() {
    let text = r#"{
            "audio": { "sample_rate": 48000, "buffer_size": 256, "device_index": 1 },
            "osc": { "port": 9100 },
            "log_level": "debug",
            "script": "startup.spaph"
        }"#;
    let cfg = parse_config(text, &origin()).unwrap();
    assert_eq!(cfg.audio.sample_rate, Some(48000));
    assert_eq!(cfg.audio.buffer_size, Some(256));
    assert_eq!(cfg.audio.device_index, Some(1));
    assert_eq!(cfg.osc.port, Some(9100));
    assert_eq!(cfg.log_level.as_deref(), Some("debug"));
    assert_eq!(cfg.script, Some(PathBuf::from("startup.spaph")));
}

#[test]
fn partial_config_leaves_other_fields_unset() {
    let cfg = parse_config(r#"{ "osc": { "port": 9001 } }"#, &origin()).unwrap();
    assert_eq!(cfg.osc.port, Some(9001));
    assert_eq!(cfg.audio, AudioSettings::default());
    assert_eq!(cfg.log_level, None);
    assert_eq!(cfg.script, None);
}

#[test]
fn empty_object_is_valid() {
    assert_eq!(parse_config("{}", &origin()).unwrap(), Config::default());
}

#[test]
fn unknown_key_is_rejected() {
    let err = parse_config(r#"{ "audio": { "sample_rat": 48000 } }"#, &origin()).unwrap_err();
    assert!(err.to_string().contains("unknown field"), "{err}");
}

#[test]
fn invalid_json_reports_position() {
    let err = parse_config("{\n  \"osc\": ,\n}", &origin()).unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("spaph.json"), "{msg}");
    assert!(msg.contains("line 2"), "{msg}");
}

#[test]
fn invalid_log_level_is_rejected() {
    let err = parse_config(r#"{ "log_level": "verbose" }"#, &origin()).unwrap_err();
    assert!(err.to_string().contains("verbose"), "{err}");
}

#[test]
fn missing_file_error_names_the_path() {
    let err = load_config(Path::new("/definitely/not/here/spaph.json")).unwrap_err();
    assert!(
        err.to_string().contains("/definitely/not/here/spaph.json"),
        "{err}"
    );
}

#[test]
fn script_cli_overrides_file() {
    let mut cfg = parse_config(r#"{ "script": "config.spaph" }"#, &origin()).unwrap();
    let o = Overrides {
        script: Some(PathBuf::from("gig.spaph")),
        ..Default::default()
    };
    apply_overrides(&mut cfg, &o).unwrap();
    assert_eq!(cfg.script, Some(PathBuf::from("gig.spaph")));
}

#[test]
fn audio_backend_is_read_from_file() {
    let cfg = parse_config(r#"{ "audio": { "backend": "asio" } }"#, &origin()).unwrap();
    assert_eq!(cfg.audio.backend.as_deref(), Some("asio"));
}

#[test]
fn audio_backend_cli_overrides_file() {
    let mut cfg = parse_config(r#"{ "audio": { "backend": "wasapi" } }"#, &origin()).unwrap();
    let o = Overrides {
        backend: Some("asio".into()),
        ..Default::default()
    };
    apply_overrides(&mut cfg, &o).unwrap();
    assert_eq!(cfg.audio.backend.as_deref(), Some("asio"));
}

#[test]
fn audio_backend_unset_stays_none() {
    let cfg = parse_config("{}", &origin()).unwrap();
    assert_eq!(cfg.audio.backend, None);
}

#[test]
fn midi_virtual_count_is_read_from_file() {
    let cfg = parse_config(r#"{ "midi": { "virtual_count": 3 } }"#, &origin()).unwrap();
    assert_eq!(cfg.midi.virtual_count, Some(3));
    assert_eq!(virtual_midi_count(&cfg), 3);
}

#[test]
fn midi_virtual_count_defaults_to_one() {
    let cfg = parse_config("{}", &origin()).unwrap();
    assert_eq!(cfg.midi.virtual_count, None);
    assert_eq!(virtual_midi_count(&cfg), DEFAULT_VIRTUAL_MIDI_COUNT);
    assert_eq!(DEFAULT_VIRTUAL_MIDI_COUNT, 1);
}

#[test]
fn midi_virtual_count_cli_overrides_file() {
    let mut cfg = parse_config(r#"{ "midi": { "virtual_count": 3 } }"#, &origin()).unwrap();
    let o = Overrides {
        midi_virtual_count: Some(2),
        ..Default::default()
    };
    apply_overrides(&mut cfg, &o).unwrap();
    assert_eq!(virtual_midi_count(&cfg), 2);
}

#[test]
fn midi_virtual_count_zero_is_kept() {
    let cfg = parse_config(r#"{ "midi": { "virtual_count": 0 } }"#, &origin()).unwrap();
    assert_eq!(virtual_midi_count(&cfg), 0);
}

#[test]
fn midi_unknown_key_is_rejected() {
    let err = parse_config(r#"{ "midi": { "virtual_counts": 3 } }"#, &origin()).unwrap_err();
    assert!(err.to_string().contains("unknown field"), "{err}");
}

#[test]
fn cli_overrides_win_over_file() {
    let mut cfg = parse_config(
            r#"{ "audio": { "sample_rate": 44100, "buffer_size": 512 }, "osc": { "port": 9000 }, "log_level": "info" }"#,
            &origin(),
        )
        .unwrap();
    let o = Overrides {
        sample_rate: Some(48000),
        osc_port: Some(9500),
        log_level: Some("trace".into()),
        ..Default::default()
    };
    apply_overrides(&mut cfg, &o).unwrap();
    assert_eq!(cfg.audio.sample_rate, Some(48000)); // overridden
    assert_eq!(cfg.audio.buffer_size, Some(512)); // kept from file
    assert_eq!(cfg.osc.port, Some(9500));
    assert_eq!(cfg.log_level.as_deref(), Some("trace"));
}

#[test]
fn no_overrides_keeps_file_values() {
    let mut cfg = parse_config(r#"{ "osc": { "port": 9100 } }"#, &origin()).unwrap();
    let before = cfg.clone();
    apply_overrides(&mut cfg, &Overrides::default()).unwrap();
    assert_eq!(cfg, before);
}

#[test]
fn invalid_override_log_level_is_rejected() {
    let mut cfg = Config::default();
    let o = Overrides {
        log_level: Some("loud".into()),
        ..Default::default()
    };
    assert!(apply_overrides(&mut cfg, &o).is_err());
}

#[test]
fn script_path_relative_to_working_dir() {
    let cfg = Config {
        script: Some(PathBuf::from("startup.spaph")),
        ..Default::default()
    };
    let dir = PathBuf::from("/home/u/rig");
    assert_eq!(
        resolve_script(&cfg, Some(&dir)),
        Some(PathBuf::from("/home/u/rig/startup.spaph"))
    );
}

#[test]
fn script_absolute_path_unchanged() {
    let cfg = Config {
        script: Some(PathBuf::from("/etc/spaph/s.spaph")),
        ..Default::default()
    };
    assert_eq!(
        resolve_script(&cfg, Some(Path::new("/home/u/rig"))),
        Some(PathBuf::from("/etc/spaph/s.spaph"))
    );
}

#[test]
fn leading_tilde_expands_to_home() {
    let home = PathBuf::from("/home/u");
    assert_eq!(expand_home_with(Path::new("~"), Some(home.clone())), home);
    assert_eq!(
        expand_home_with(Path::new("~/.vst3"), Some(home.clone())),
        home.join(".vst3")
    );
}

#[test]
fn home_expansion_leaves_other_paths_unchanged() {
    let home = Some(PathBuf::from("/home/u"));
    assert_eq!(
        expand_home_with(Path::new("/usr/lib/vst3"), home.clone()),
        PathBuf::from("/usr/lib/vst3")
    );
    assert_eq!(
        expand_home_with(Path::new("~other/.vst3"), home.clone()),
        PathBuf::from("~other/.vst3")
    );
    assert_eq!(
        expand_home_with(Path::new("~/.vst3"), None),
        PathBuf::from("~/.vst3")
    );
}

#[test]
fn no_script_configured() {
    assert_eq!(resolve_script(&Config::default(), None), None);
}

#[test]
fn backing_dir_relative_to_working_dir() {
    let cfg = Config {
        backing_dir: Some(PathBuf::from("playalong")),
        ..Default::default()
    };
    let dir = PathBuf::from("/home/u/rig");
    assert_eq!(
        resolve_backing_dir(&cfg, Some(&dir)),
        Some(PathBuf::from("/home/u/rig/playalong"))
    );
    // Without a working dir, the relative path is left as-is.
    assert_eq!(
        resolve_backing_dir(&cfg, None),
        Some(PathBuf::from("playalong"))
    );
}

#[test]
fn backing_dir_absolute_path_unchanged_and_none() {
    let cfg = Config {
        backing_dir: Some(PathBuf::from("/music/playalong")),
        ..Default::default()
    };
    assert_eq!(
        resolve_backing_dir(&cfg, Some(Path::new("/home/u/rig"))),
        Some(PathBuf::from("/music/playalong"))
    );
    assert_eq!(resolve_backing_dir(&Config::default(), None), None);
}

#[test]
fn default_config_found_only_when_present() {
    let dir = tmp_dir("found");
    let config_dir = dir.join(CONFIG_DIR_NAME);
    let config_path = config_dir.join(DEFAULT_CONFIG_NAME);
    let _ = std::fs::remove_dir_all(&config_dir);
    assert_eq!(find_default_config(&dir), None);
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::write(&config_path, "{}").unwrap();
    assert_eq!(find_default_config(&dir), Some(config_path));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn load_config_reads_file() {
    let dir = tmp_dir("load");
    let path = dir.join("c.json");
    std::fs::write(&path, r#"{ "osc": { "port": 9200 } }"#).unwrap();
    assert_eq!(load_config(&path).unwrap().osc.port, Some(9200));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn script_and_scene_dirs_roundtrip() {
    let dir = tmp_dir("content_dirs");
    let path = dir.join("c.json");
    std::fs::write(
            &path,
            r#"{ "script_dirs": ["scripts", "scenes"], "scene_dirs": ["scenes"], "preset_dirs": ["presets"] }"#,
        )
        .unwrap();
    let cfg = load_config(&path).unwrap();
    assert_eq!(
        cfg.script_dirs,
        vec![PathBuf::from("scripts"), PathBuf::from("scenes")]
    );
    assert_eq!(cfg.scene_dirs, vec![PathBuf::from("scenes")]);
    assert_eq!(cfg.preset_dirs, vec![PathBuf::from("presets")]);
}

#[test]
fn vnc_port_defaults_and_parses() {
    let dir = tmp_dir("vnc_port");
    let path = dir.join("c.json");
    std::fs::write(&path, r#"{}"#).unwrap();
    let cfg = load_config(&path).unwrap();
    assert_eq!(cfg.vnc_port, None);
    assert_eq!(vnc_port(&cfg), DEFAULT_VNC_PORT);
    assert_eq!(DEFAULT_VNC_PORT, 5900);

    std::fs::write(&path, r#"{ "vnc_port": 5910 }"#).unwrap();
    let cfg = load_config(&path).unwrap();
    assert_eq!(cfg.vnc_port, Some(5910));
    assert_eq!(vnc_port(&cfg), 5910);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn plugin_dirs_roundtrip() {
    let dir = tmp_dir("plugin_dirs");
    let path = dir.join("c.json");
    std::fs::write(
        &path,
        r#"{ "plugin_dirs": ["/usr/lib/vst3", "/opt/plugins"] }"#,
    )
    .unwrap();
    let cfg = load_config(&path).unwrap();
    assert_eq!(
        cfg.plugin_dirs,
        vec![
            PathBuf::from("/usr/lib/vst3"),
            PathBuf::from("/opt/plugins")
        ]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn web_dir_roundtrip() {
    let dir = tmp_dir("web_dir");
    let path = dir.join("c.json");
    std::fs::write(&path, r#"{ "web_dir": "../web" }"#).unwrap();
    let cfg = load_config(&path).unwrap();
    assert_eq!(cfg.web_dir, Some(PathBuf::from("../web")));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn split_simple() {
    assert_eq!(split_args("help"), vec!["help".to_string()]);
}
#[test]
fn split_quoted_path_with_spaces() {
    assert_eq!(
        split_args("plugin load \"/usr/lib/vst3/Surge XT.vst3\""),
        vec![
            "plugin".to_string(),
            "load".to_string(),
            "/usr/lib/vst3/Surge XT.vst3".to_string()
        ]
    );
}
#[test]
fn split_single_quoted_path_with_spaces() {
    assert_eq!(
        split_args("plugin load '/usr/lib/vst3/Surge XT.vst3'"),
        vec![
            "plugin".to_string(),
            "load".to_string(),
            "/usr/lib/vst3/Surge XT.vst3".to_string()
        ]
    );
}
#[test]
fn split_apostrophe_inside_double_quotes() {
    assert_eq!(
        split_args("plugin load \"it's here\""),
        vec![
            "plugin".to_string(),
            "load".to_string(),
            "it's here".to_string()
        ]
    );
}
#[test]
fn split_empty() {
    assert!(split_args("   ").is_empty());
}

#[test]
fn metadata_reads_kind_name_and_description() {
    let meta = parse_script_meta(
        "# spaph: kind=rig\n# spaph: name=Home\n# spaph: description=Studio keyboards\n",
    )
    .unwrap();
    assert_eq!(meta.kind, Some(ScriptKind::Rig));
    assert_eq!(meta.name.as_deref(), Some("Home"));
    assert_eq!(meta.description.as_deref(), Some("Studio keyboards"));
    assert!(meta.params.is_empty());
}

#[test]
fn metadata_kind_is_open_ended() {
    let meta = parse_script_meta("# spaph: kind=lighting\n").unwrap();
    assert_eq!(meta.kind, Some(ScriptKind::Other("lighting".into())));
    assert_eq!(meta.kind.unwrap().as_str(), "lighting");
}

#[test]
fn metadata_unknown_key_is_rejected() {
    let err = parse_script_meta("# spaph: colour=red\n").unwrap_err();
    assert!(err.contains("unknown script metadata 'colour'"), "{err}");
}

#[test]
fn metadata_duplicate_keys_are_rejected() {
    let err = parse_script_meta("# spaph: kind=rig\n# spaph: kind=session\n").unwrap_err();
    assert!(err.contains("kind declared twice"), "{err}");
    let err = parse_script_meta("# spaph: name=A\n# spaph: name=B\n").unwrap_err();
    assert!(err.contains("name declared twice"), "{err}");
}

#[test]
fn metadata_needs_a_key_and_values() {
    assert!(
        parse_script_meta("# spaph:\n")
            .unwrap_err()
            .contains("needs a key")
    );
    assert!(
        parse_script_meta("# spaph: kind\n")
            .unwrap_err()
            .contains("needs a value")
    );
    assert!(
        parse_script_meta("# spaph: kind=\n")
            .unwrap_err()
            .contains("needs a value")
    );
}

#[test]
fn old_param_header_is_ignored() {
    assert!(parse_script_meta("# param a\n").unwrap().params.is_empty());
}

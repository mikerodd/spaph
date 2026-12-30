//! End-to-end tests of the startup configuration and script behaviour.
//! They run the real binary; no plugin or audio device is needed.

use std::path::PathBuf;
use std::process::{Command, Stdio};

fn spaph() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_spaph"));
    c.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    c
}

/// Fresh scratch directory per test, so tests can run in parallel.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("spaph_it_{}_{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn failing_script_line_exits_nonzero_with_location() {
    let dir = scratch("fail");
    std::fs::write(
        dir.join("s.spaph"),
        "# comment\nplugin load /no/such/plugin.so\nplugin list\n",
    )
    .unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("line 2"), "{err}");
    assert!(err.contains("load /no/such/plugin.so"), "{err}");
    assert!(err.contains("stopping"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unknown_command_in_script_stops_the_program() {
    let dir = scratch("unknown");
    std::fs::write(dir.join("s.spaph"), "frobnicate now\n").unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(1));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn quit_in_script_ends_script_but_not_program() {
    let dir = scratch("quit");
    // The second line must never run; the program still reaches the prompt and exits
    // normally when stdin reaches end-of-file.
    std::fs::write(dir.join("s.spaph"), "quit\nfrobnicate now\n").unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(0));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        !err.contains("frobnicate"),
        "second script line must not run: {err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn midi_listen_in_script_is_skipped_with_warning() {
    let dir = scratch("midi");
    std::fs::write(dir.join("s.spaph"), "midi listen midi1\n").unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(0));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("interactive only"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn invalid_config_exits_with_message() {
    let dir = scratch("badcfg");
    std::fs::write(dir.join("c.json"), r#"{ "osc": { "prot": 1 } }"#).unwrap();

    let out = spaph()
        .args(["--config", dir.join("c.json").to_str().unwrap()])
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("unknown field"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn missing_explicit_config_exits_with_message() {
    let out = spaph()
        .args(["--config", "/definitely/not/here.json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("/definitely/not/here.json"));
}

#[test]
fn connect_audio_with_unknown_plugin_id_reports_error_without_panic() {
    // Regression: `connect audio 0 1` (id 0 does not exist) used to panic.
    let dir = scratch("badid");
    std::fs::write(dir.join("s.spaph"), "audio connect 0\n").unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();

    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("panicked"), "must not panic: {err}");
    assert_eq!(out.status.code(), Some(1));
    assert!(err.contains("plugin 0 not found"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn midi_disconnect_targeted_unknown_reports_error() {
    let dir = scratch("mdis");
    std::fs::write(dir.join("s.spaph"), "midi disconnect midi1 1\n").unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("no matching MIDI connection"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn audio_disconnect_unknown_reports_error() {
    let dir = scratch("adis");
    std::fs::write(dir.join("s.spaph"), "audio disconnect 999\n").unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("not connected to audio"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn midi_disconnect_all_in_script_ok() {
    let dir = scratch("mdisall");
    std::fs::write(dir.join("s.spaph"), "midi disconnect\n").unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(0));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn plugin_show_unknown_id_reports_error_without_panic() {
    // `plugin show` works for VST2 and VST3; an unknown id must report an error, not panic.
    let dir = scratch("pshow");
    std::fs::write(dir.join("s.spaph"), "plugin show 99\n").unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();

    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("panicked"), "must not panic: {err}");
    assert_eq!(out.status.code(), Some(1));
    assert!(err.contains("plugin 99 not found"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn plugin_show_without_id_prints_usage() {
    let dir = scratch("pshowu");
    std::fs::write(dir.join("s.spaph"), "plugin show\n").unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();

    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("panicked"), "must not panic: {err}");
    assert!(err.contains("usage: plugin show <plugin_id>"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn plugin_preset_save_unknown_id_reports_error_without_panic() {
    let dir = scratch("psave");
    std::fs::write(dir.join("s.spaph"), "plugin preset save 99 out.fxp\n").unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();

    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("panicked"), "must not panic: {err}");
    assert_eq!(out.status.code(), Some(1));
    assert!(err.contains("plugin 99 not found"), "{err}");
    assert!(!dir.join("out.fxp").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unknown_audio_backend_in_config_exits_with_message() {
    let dir = scratch("badbackend");
    std::fs::write(
        dir.join("c.json"),
        r#"{ "audio": { "backend": "no-such-backend" } }"#,
    )
    .unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();

    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("panicked"), "must not panic: {err}");
    assert_eq!(out.status.code(), Some(1));
    assert!(
        err.contains("unknown audio backend 'no-such-backend'"),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn plugin_hide_unknown_id_reports_error_without_panic() {
    let dir = scratch("phide");
    std::fs::write(dir.join("s.spaph"), "plugin hide 99\n").unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();

    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("panicked"), "must not panic: {err}");
    assert_eq!(out.status.code(), Some(1));
    assert!(err.contains("plugin 99 not found"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn plugin_unload_all_with_no_plugins_succeeds() {
    let dir = scratch("unloadall");
    std::fs::write(dir.join("s.spaph"), "plugin unload all\n").unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();

    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("panicked"), "must not panic: {err}");
    assert_eq!(out.status.code(), Some(0), "{err}");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("no plugins to unload"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn plugin_unload_without_id_prints_usage() {
    let dir = scratch("unloadu");
    std::fs::write(dir.join("s.spaph"), "plugin unload\n").unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("usage: plugin unload <plugin_id|all>"),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn load_runs_nested_script() {
    let dir = scratch("load");
    std::fs::write(dir.join("child.spaph"), "audio master 0.5\n").unwrap();
    std::fs::write(dir.join("s.spaph"), "exec child.spaph\n").unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();

    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("master volume set to 0.5"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn load_resolves_path_from_config_dir_not_working_dir() {
    let dir = scratch("loadcwd");
    let elsewhere = dir.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(dir.join("child.spaph"), "audio master 0.6\n").unwrap();
    std::fs::write(dir.join("s.spaph"), "exec child.spaph\n").unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .current_dir(&elsewhere)
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();

    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("master volume set to 0.6"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn load_failing_line_stops_parent_script() {
    let dir = scratch("loadfail");
    std::fs::write(dir.join("child.spaph"), "frobnicate now\n").unwrap();
    std::fs::write(dir.join("s.spaph"), "exec child.spaph\naudio master 0.9\n").unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("unknown command: frobnicate"), "{err}");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        !text.contains("master volume set to 0.9"),
        "parent must stop: {text}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn load_missing_file_reports_error_without_panic() {
    let dir = scratch("loadmissing");
    std::fs::write(dir.join("s.spaph"), "exec nope.spaph\n").unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();

    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("panicked"), "must not panic: {err}");
    assert_eq!(out.status.code(), Some(1));
    assert!(err.contains("cannot read script"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn load_without_path_prints_usage() {
    let dir = scratch("loadu");
    std::fs::write(dir.join("s.spaph"), "exec\n").unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("usage: exec <script>"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn load_recursion_is_limited_to_a_fixed_depth() {
    // A script that loads itself must stop with an error, not overflow the stack.
    let dir = scratch("loadrec");
    std::fs::write(dir.join("self.spaph"), "exec self.spaph\n").unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "self.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(1), "must exit cleanly, not crash");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("nested too deep"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn quit_in_loaded_script_ends_only_that_script() {
    let dir = scratch("loadquit");
    std::fs::write(dir.join("child.spaph"), "quit\naudio master 0.3\n").unwrap();
    std::fs::write(dir.join("s.spaph"), "exec child.spaph\naudio master 0.2\n").unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();

    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(!text.contains("0.3"), "child must stop at quit: {text}");
    assert!(
        text.contains("master volume set to 0.2"),
        "parent must continue: {text}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn script_flag_is_restored_after_load() {
    // After a nested script returns, the outer script is still non-interactive,
    // so `midi listen` must still be skipped rather than blocking.
    let dir = scratch("loadflag");
    std::fs::write(dir.join("child.spaph"), "audio master 0.2\n").unwrap();
    std::fs::write(dir.join("s.spaph"), "exec child.spaph\nmidi listen midi1\n").unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();

    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("interactive only"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Run a parent script that calls `child.spaph` with `call`, and return the outcome.
fn run_load_with_params(name: &str, child: &str, call: &str) -> (Option<i32>, String, String) {
    let dir = scratch(name);
    std::fs::write(dir.join("child.spaph"), child).unwrap();
    std::fs::write(dir.join("s.spaph"), format!("exec child.spaph {}\n", call)).unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();
    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn load_passes_parameter_to_script() {
    let (code, text, err) = run_load_with_params(
        "parampass",
        "# spaph: param level\naudio master $level\n",
        "level=0.4",
    );
    assert_eq!(code, Some(0), "{err}");
    assert!(text.contains("master volume set to 0.4"), "{text}");
}

#[test]
fn load_quoted_parameter_stays_one_argument() {
    // split_args removes the quotes; the value keeps its space, so the alias check sees it whole.
    let (code, _, err) = run_load_with_params(
        "paramquote",
        "# spaph: param name\nplugin load /no/such.so as $name\n",
        "name='a b'",
    );
    assert_eq!(code, Some(1));
    assert!(err.contains("invalid alias 'a b'"), "{err}");
}

#[test]
fn load_missing_required_parameter_stops_before_running() {
    let (code, text, err) = run_load_with_params(
        "parammiss",
        "audio master 0.9\n# spaph: param level\naudio master $level\n",
        "",
    );
    assert_eq!(code, Some(1));
    assert!(err.contains("missing required parameter 'level'"), "{err}");
    assert!(
        !text.contains("0.9"),
        "no command may run when binding fails: {text}"
    );
}

#[test]
fn load_undeclared_parameter_is_rejected() {
    let (code, _, err) = run_load_with_params(
        "paramtypo",
        "# spaph: param level\naudio master $level\n",
        "level=0.4 lvl=1",
    );
    assert_eq!(code, Some(1));
    assert!(err.contains("unknown parameter 'lvl'"), "{err}");
}

#[test]
fn load_undeclared_reference_in_script_is_rejected_at_load() {
    let (code, text, err) = run_load_with_params(
        "paramref",
        "# spaph: param level\naudio master $level\naudio master $lvl\n",
        "level=0.4",
    );
    assert_eq!(code, Some(1));
    assert!(
        err.contains("line 3") && err.contains("unknown parameter '$lvl'"),
        "{err}"
    );
    assert!(
        !text.contains("master volume set to 0.4"),
        "no command may run: {text}"
    );
}

#[test]
fn load_parameters_to_script_without_headers_is_rejected() {
    let (code, _, err) = run_load_with_params("paramnone", "audio master 0.2\n", "level=0.4");
    assert_eq!(code, Some(1));
    assert!(err.contains("takes no parameters"), "{err}");
}

#[test]
fn load_duplicate_parameter_is_rejected() {
    let (code, _, err) = run_load_with_params(
        "paramdup",
        "# spaph: param level\naudio master $level\n",
        "level=0.1 level=0.2",
    );
    assert_eq!(code, Some(1));
    assert!(err.contains("given twice"), "{err}");
}

#[test]
fn load_optional_parameter_takes_its_default() {
    let (code, text, err) = run_load_with_params(
        "paramdef",
        "# spaph: param level=0.3\naudio master $level\n",
        "",
    );
    assert_eq!(code, Some(0), "{err}");
    assert!(text.contains("master volume set to 0.3"), "{text}");
}

#[test]
fn two_instances_of_one_script_get_their_own_alias() {
    let plugin = "/usr/lib/vst/amsynth_vst.so";
    if !std::path::Path::new(plugin).exists() {
        eprintln!("skipped: {plugin} not installed");
        return;
    }
    let dir = scratch("twoinst");
    std::fs::write(
        dir.join("synth.spaph"),
        format!("# spaph: param alias\n# spaph: param midi=\nplugin load {plugin} as $alias\nplugin list\n"),
    )
    .unwrap();
    std::fs::write(
        dir.join("s.spaph"),
        "exec synth.spaph alias=synth1\nexec synth.spaph alias=synth2\n",
    )
    .unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();
    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{err}");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("as synth1"), "{text}");
    assert!(text.contains("as synth2"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn session_save_creates_directory_and_script() {
    let plugin = "/usr/lib/vst/amsynth_vst.so";
    if !std::path::Path::new(plugin).exists() {
        eprintln!("skipped: {plugin} not installed");
        return;
    }
    let dir = scratch("sesscreate");
    let outdir = dir.join("outsession");
    std::fs::write(
        dir.join("s.spaph"),
        format!("plugin load {plugin}\nsession save {}\n", outdir.display()),
    )
    .unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{err}");
    assert!(
        outdir.join("session.spaph").is_file(),
        "session.spaph missing"
    );
    assert!(
        outdir.join("plugin_1.fxp").is_file(),
        "plugin_1.fxp missing"
    );
    let text = std::fs::read_to_string(outdir.join("session.spaph")).unwrap();
    assert!(text.contains("plugin unload all"), "{text}");
    assert!(
        text.contains("plugin preset load \"amsynth\" \"plugin_1.fxp\""),
        "{text}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn session_save_relative_name_uses_first_script_dir() {
    let dir = scratch("sessscriptdir");
    std::fs::write(
        dir.join("s.spaph"),
        "session save relative\nsession load relative\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("c.json"),
        r#"{ "script_dirs": ["scripts"], "script": "s.spaph" }"#,
    )
    .unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{err}");
    let saved = dir.join("scripts").join("relative").join("session.spaph");
    assert!(saved.is_file(), "session not saved under script_dirs[0]");
    assert!(
        !dir.join("relative").exists(),
        "session must not be saved directly in working_dir"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn session_save_suffixes_duplicate_plugin_names() {
    let plugin = "/usr/lib/vst/amsynth_vst.so";
    if !std::path::Path::new(plugin).exists() {
        eprintln!("skipped: {plugin} not installed");
        return;
    }
    let dir = scratch("sessdupalias");
    let outdir = dir.join("outsession");
    std::fs::write(
        dir.join("s.spaph"),
        format!(
            "plugin load {plugin}\nplugin load {plugin}\nsession save {}\n",
            outdir.display()
        ),
    )
    .unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{err}");

    let text = std::fs::read_to_string(outdir.join("session.spaph")).unwrap();
    assert!(text.contains("as \"amsynth\""), "{text}");
    assert!(text.contains("as \"amsynth-2\""), "{text}");
    assert!(
        text.contains("plugin preset load \"amsynth\" \"plugin_1.fxp\"")
            && text.contains("plugin preset load \"amsynth-2\" \"plugin_2.fxp\""),
        "{text}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn session_load_replaces_legacy_positional_aliases() {
    let plugin = "/usr/lib/vst/amsynth_vst.so";
    if !std::path::Path::new(plugin).exists() {
        eprintln!("skipped: {plugin} not installed");
        return;
    }
    let dir = scratch("sesslegacy");
    let old = dir.join("old-session");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(
        old.join("session.spaph"),
        format!(
            "# spaph: kind=session\n# spaph: name=old\nplugin unload all\n\nplugin load \"{plugin}\" as \"p1\"\nplugin load \"{plugin}\" as \"p2\"\n"
        ),
    )
    .unwrap();
    let new = dir.join("new-session");
    std::fs::write(
        dir.join("s.spaph"),
        format!(
            "session load {}\nsession save {}\n",
            old.display(),
            new.display()
        ),
    )
    .unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{err}");

    let text = std::fs::read_to_string(new.join("session.spaph")).unwrap();
    assert!(text.contains("as \"amsynth\""), "{text}");
    assert!(text.contains("as \"amsynth-2\""), "{text}");
    assert!(!text.contains("\"p1\""), "{text}");
    assert!(!text.contains("\"p2\""), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn session_save_emits_plugin_gain_not_volume() {
    let plugin = "/usr/lib/vst/amsynth_vst.so";
    if !std::path::Path::new(plugin).exists() {
        eprintln!("skipped: {plugin} not installed");
        return;
    }
    let dir = scratch("sessgain");
    let outdir = dir.join("outsession");
    std::fs::write(
        dir.join("s.spaph"),
        format!(
            "plugin load {plugin}\nplugin gain 1 0.5\nsession save {}\n",
            outdir.display()
        ),
    )
    .unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{err}");

    let text = std::fs::read_to_string(outdir.join("session.spaph")).unwrap();
    assert!(
        text.contains("plugin gain \"amsynth\" 0.5"),
        "expected plugin gain command, got:\n{text}"
    );
    assert!(
        !text.contains("\nvolume "),
        "session.spaph must not contain removed volume command:\n{text}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn session_round_trip_restores_plugin() {
    let plugin = "/usr/lib/vst/amsynth_vst.so";
    if !std::path::Path::new(plugin).exists() {
        eprintln!("skipped: {plugin} not installed");
        return;
    }
    let dir = scratch("sessrt");
    let outdir = dir.join("outsession");
    std::fs::write(
        dir.join("s.spaph"),
        format!("plugin load {plugin}\nsession save {}\n", outdir.display()),
    )
    .unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{err}");

    // Second invocation loads the saved session.
    std::fs::write(
        dir.join("c2.json"),
        format!(
            r#"{{ "script": "{}" }}"#,
            outdir.join("session.spaph").display()
        ),
    )
    .unwrap();
    let out2 = spaph()
        .args([
            "--config",
            dir.join("c2.json").to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let err2 = String::from_utf8_lossy(&out2.stderr);
    let text2 = String::from_utf8_lossy(&out2.stdout);
    assert_eq!(out2.status.code(), Some(0), "{err2}");
    assert!(text2.contains("amsynth"), "{text2}");
    assert!(text2.contains("loaded preset"), "{text2}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn midi_transpose_command_updates_and_resets() {
    let dir = scratch("transpose");
    std::fs::write(
        dir.join("s.spaph"),
        "midi transpose +2\nmidi transpose\nmidi transpose 0\nmidi transpose\n",
    )
    .unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{err}\n{text}");
    assert!(text.contains("midi transpose set to 2"), "{text}");
    assert!(text.contains("midi transpose: 2"), "{text}");
    assert!(text.contains("midi transpose set to 0"), "{text}");
    assert!(text.contains("midi transpose: 0"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn scene_start_and_end_reset_midi_transpose() {
    let dir = scratch("scenetranspose");
    let sess_dir = dir.join("sess");
    std::fs::create_dir_all(&sess_dir).unwrap();
    std::fs::write(sess_dir.join("session.spaph"), "# no plugins\n").unwrap();
    let manifest = dir.join("scene.json");
    std::fs::write(&manifest, r#"{"name":"test","entries":["sess"]}"#).unwrap();
    std::fs::write(
        dir.join("s.spaph"),
        format!(
            "midi transpose +5\nscene start {}\nmidi transpose\nmidi transpose +4\nscene end\nmidi transpose\n",
            manifest.display()
        ),
    )
    .unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{err}");
    assert!(text.contains("midi transpose set to 5"), "{text}");
    assert!(text.contains("midi transpose set to 4"), "{text}");
    assert_eq!(
        text.matches("midi transpose: 0").count(),
        2,
        "scene start and scene end must each reset transpose: {text}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn scene_start_unloads_plugins_left_by_session_load() {
    let plugin = "/usr/lib/vst/amsynth_vst.so";
    if !std::path::Path::new(plugin).exists() {
        eprintln!("skipped: {plugin} not installed");
        return;
    }
    let dir = scratch("scenecleanplugins");
    let sess_dir = dir.join("sess");
    std::fs::create_dir_all(&sess_dir).unwrap();
    std::fs::write(
        sess_dir.join("session.spaph"),
        format!("plugin unload all\nplugin load \"{plugin}\" as old\n"),
    )
    .unwrap();
    let manifest = dir.join("scene.json");
    std::fs::write(&manifest, r#"{"name":"test","entries":["sess"]}"#).unwrap();
    std::fs::write(
        dir.join("s.spaph"),
        format!(
            "session load {}\nmidi transpose +5\nscene start {}\nplugin list\nplugin list all\nmidi transpose\nscene end\nplugin list all\nmidi transpose\n",
            sess_dir.display(),
            manifest.display()
        ),
    )
    .unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{err}");
    assert!(
        text.contains("(no armed plugins)"),
        "plugins from session load must be unloaded before the scene pool: {text}"
    );
    assert!(
        text.contains("(pool)"),
        "scene start must preload its pool: {text}"
    );
    assert!(
        !text.contains("(armed)"),
        "no plugin should remain armed after scene start: {text}"
    );
    assert!(
        text.contains("(no plugins loaded)"),
        "scene end must unload the pool: {text}"
    );
    assert_eq!(
        text.matches("midi transpose: 0").count(),
        2,
        "scene start and scene end must reset transpose: {text}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn scene_mode_unload_parks_and_session_load_reopens_editor() {
    let plugin = "/usr/lib/vst/amsynth_vst.so";
    if !std::path::Path::new(plugin).exists() {
        eprintln!("skipped: {plugin} not installed");
        return;
    }
    let dir = scratch("sceneunloadpark");
    let sess_dir = dir.join("sess");
    std::fs::create_dir_all(&sess_dir).unwrap();
    std::fs::write(
        sess_dir.join("session.spaph"),
        format!("plugin unload all\nplugin load \"{plugin}\" as tone\n"),
    )
    .unwrap();
    let manifest = dir.join("scene.json");
    std::fs::write(&manifest, r#"{"name":"test","entries":["sess"]}"#).unwrap();
    std::fs::write(
        dir.join("s.spaph"),
        format!(
            "scene start {}\nsession load {}\nplugin unload tone\nsession load {}\nscene end\n",
            manifest.display(),
            sess_dir.display(),
            sess_dir.display()
        ),
    )
    .unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    let text = String::from_utf8_lossy(&out.stdout);
    let combined = format!("{text}\n{err}");
    assert_eq!(out.status.code(), Some(0), "{combined}");
    // Single unload in scene mode parks the instance instead of destroying it.
    assert!(
        text.contains("to pool"),
        "unload must park in scene mode: {combined}"
    );
    assert!(
        !combined.contains("no pooled plugin"),
        "reload after unload must pop the parked instance: {combined}"
    );
    // Each pop now attempts to open the editor (opened, or a warning when
    // headless) — twice: first load and the reload after parking.
    let attempts = combined.matches("editor opened for plugin").count()
        + combined.matches("could not open editor").count();
    assert!(
        attempts >= 2,
        "pool pops in scene mode must attempt editor open: {combined}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn session_save_emits_midi_transpose() {
    let dir = scratch("sesstranspose");
    let outdir = dir.join("outsession");
    std::fs::write(
        dir.join("s.spaph"),
        format!("midi transpose +3\nsession save {}\n", outdir.display()),
    )
    .unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{err}");

    let text = std::fs::read_to_string(outdir.join("session.spaph")).unwrap();
    assert!(
        text.contains("midi transpose 3"),
        "expected midi transpose command, got:\n{text}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn session_round_trip_restores_gain() {
    let plugin = "/usr/lib/vst/amsynth_vst.so";
    if !std::path::Path::new(plugin).exists() {
        eprintln!("skipped: {plugin} not installed");
        return;
    }
    let dir = scratch("sessgastrt");
    let outdir = dir.join("outsession");
    std::fs::write(
        dir.join("s.spaph"),
        format!(
            "plugin load {plugin}\nplugin gain 1 0.5\nsession save {}\n",
            outdir.display()
        ),
    )
    .unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{err}");

    std::fs::write(
        dir.join("c2.json"),
        format!(
            r#"{{ "script": "{}" }}"#,
            outdir.join("session.spaph").display()
        ),
    )
    .unwrap();
    let out2 = spaph()
        .args([
            "--config",
            dir.join("c2.json").to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let err2 = String::from_utf8_lossy(&out2.stderr);
    let text2 = String::from_utf8_lossy(&out2.stdout);
    assert_eq!(out2.status.code(), Some(0), "{err2}\n{text2}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn session_dir_is_portable() {
    let plugin = "/usr/lib/vst/amsynth_vst.so";
    if !std::path::Path::new(plugin).exists() {
        eprintln!("skipped: {plugin} not installed");
        return;
    }
    let dir = scratch("sessport");
    let outdir = dir.join("outsession");
    let moved = dir.join("movedsession");
    std::fs::write(
        dir.join("s.spaph"),
        format!("plugin load {plugin}\nsession save {}\n", outdir.display()),
    )
    .unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{err}");
    std::fs::rename(&outdir, &moved).unwrap();

    std::fs::write(
        dir.join("c2.json"),
        format!(
            r#"{{ "script": "{}" }}"#,
            moved.join("session.spaph").display()
        ),
    )
    .unwrap();
    let out2 = spaph()
        .args([
            "--config",
            dir.join("c2.json").to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let err2 = String::from_utf8_lossy(&out2.stderr);
    let text2 = String::from_utf8_lossy(&out2.stdout);
    assert_eq!(out2.status.code(), Some(0), "{err2}");
    assert!(text2.contains("amsynth"), "{text2}");
    assert!(text2.contains("loaded preset"), "{text2}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn load_directory_resolves_session_spaph() {
    let plugin = "/usr/lib/vst/amsynth_vst.so";
    if !std::path::Path::new(plugin).exists() {
        eprintln!("skipped: {plugin} not installed");
        return;
    }
    let dir = scratch("sessdir");
    let outdir = dir.join("outsession");
    std::fs::write(
        dir.join("s.spaph"),
        format!("plugin load {plugin}\nsession save {}\n", outdir.display()),
    )
    .unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{err}");

    // Load the directory itself (not session.spaph) via session load.
    std::fs::write(
        dir.join("s2.spaph"),
        format!("session load {}\n", outdir.display()),
    )
    .unwrap();
    std::fs::write(dir.join("c2.json"), r#"{ "script": "s2.spaph" }"#).unwrap();
    let out2 = spaph()
        .args([
            "--config",
            dir.join("c2.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let err2 = String::from_utf8_lossy(&out2.stderr);
    let text2 = String::from_utf8_lossy(&out2.stdout);
    assert_eq!(out2.status.code(), Some(0), "{err2}");
    assert!(text2.contains("amsynth"), "{text2}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn script_relative_session_load_prefers_script_dir() {
    // A script in a subdirectory loads the session next to it, not the
    // same-named one at the working root (per-operation script anchor).
    let dir = scratch("scriptanchor");
    let decoy = dir.join("mysess");
    std::fs::create_dir_all(&decoy).unwrap();
    std::fs::write(
        decoy.join("session.spaph"),
        "# spaph: kind=session\n# spaph: name=Working\naudio master 0.3\n",
    )
    .unwrap();
    let real = dir.join("sub").join("mysess");
    std::fs::create_dir_all(&real).unwrap();
    std::fs::write(
        real.join("session.spaph"),
        "# spaph: kind=session\n# spaph: name=ScriptLocal\naudio master 0.6\n",
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("sub").join("start.spaph"), "session load mysess\n").unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "sub/start.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(text.contains("master volume set to 0.6"), "{text}");
    assert!(!text.contains("master volume set to 0.3"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn session_save_zip() {
    let plugin = "/usr/lib/vst/amsynth_vst.so";
    if !std::path::Path::new(plugin).exists() {
        eprintln!("skipped: {plugin} not installed");
        return;
    }
    let dir = scratch("sesszip");
    let outdir = dir.join("outsession");
    std::fs::write(
        dir.join("s.spaph"),
        format!(
            "plugin load {plugin}\nsession save {}.zip\n",
            outdir.display()
        ),
    )
    .unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{err}");
    // zip-only: no directory created, just the archive.
    assert!(!outdir.exists(), "directory should not be created for .zip");
    assert!(dir.join("outsession.zip").is_file(), "zip missing");
    // validate zip
    let status = std::process::Command::new("unzip")
        .args(["-t", dir.join("outsession.zip").to_str().unwrap()])
        .status();
    if let Ok(s) = status {
        assert!(s.success());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn midi_connect_filter_usage_errors() {
    // Missing range after `only`.
    let (code, _, err) = run_script_text("mcf1", "midi connect midi1 1 only\n");
    assert_eq!(code, Some(1));
    assert!(err.contains("usage: midi connect"), "{err}");

    // Bad note range.
    let (code, _, err) = run_script_text("mcf2", "midi connect midi1 1 only XYZ\n");
    assert_eq!(code, Some(1));
    assert!(err.contains("usage: midi connect"), "{err}");

    // Unknown flag.
    let (code, _, err) = run_script_text("mcf3", "midi connect midi1 1 FOO\n");
    assert_eq!(code, Some(1));
    assert!(err.contains("usage: midi connect"), "{err}");
}

#[test]
fn midi_connect_filter_accepts_new_syntax() {
    let plugin = "/usr/lib/vst/amsynth_vst.so";
    if !std::path::Path::new(plugin).exists() {
        eprintln!("skipped: {plugin} not installed");
        return;
    }
    // midi1 is not bound to a device in this test, so the connect reports that and
    // the script stops; we just check the filter syntax is accepted (no usage
    // error) and nothing panics.
    let dir = scratch("mcfok");
    std::fs::write(
        dir.join("s.spaph"),
        format!("plugin load {plugin}\nmidi connect midi1 1 only C4-C5 10 NOCC\n"),
    )
    .unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();
    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("panicked"), "must not panic: {err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn midi_connect_transpose_accepts_new_syntax() {
    let plugin = "/usr/lib/vst/amsynth_vst.so";
    if !std::path::Path::new(plugin).exists() {
        eprintln!("skipped: {plugin} not installed");
        return;
    }
    let dir = scratch("mctok");
    std::fs::write(
        dir.join("s.spaph"),
        format!("plugin load {plugin}\nmidi connect midi1 1 transpose -5\n"),
    )
    .unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();
    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("panicked"), "must not panic: {err}");
    assert!(
        !err.contains("usage: midi connect"),
        "must accept transpose syntax: {err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Run a script with a custom config file plus extra CLI flags; return (code, stdout, stderr).
fn run_script_with_config(
    name: &str,
    config: &str,
    script: &str,
    extra_args: &[&str],
) -> (Option<i32>, String, String) {
    let dir = scratch(name);
    std::fs::write(dir.join("s.spaph"), script).unwrap();
    std::fs::write(dir.join("c.json"), config).unwrap();
    let mut cmd = spaph();
    cmd.args([
        "--config",
        dir.join("c.json").to_str().unwrap(),
        "--working-dir",
        dir.to_str().unwrap(),
        "--osc-port",
        "0",
    ])
    .args(extra_args);
    let out = cmd.output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn script_flag_overrides_config_script() {
    let dir = scratch("scriptflag");
    // The config points at a script that would fail if it ran; --script must win.
    std::fs::write(dir.join("cfg.spaph"), "frobnicate\n").unwrap();
    std::fs::write(dir.join("gig.spaph"), "midi device\n").unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "cfg.spaph" }"#).unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--script",
            "gig.spaph",
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);

    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8_lossy(&out.stdout);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("frobnicate"), "{err}");
    assert!(text.contains("virtual midi devices:"), "{text}");
}

#[test]
fn midi_device_lists_default_bus_unbound() {
    // No count configured anywhere: the default is one bus, `midi1`, unbound.
    let (code, text, err) = run_script_text("vmididefault", "midi device\n");
    assert_eq!(code, Some(0), "{err}");
    assert!(text.contains("virtual midi devices:"), "{text}");
    assert!(text.contains("[midi1] (not connected)"), "{text}");
    assert!(!text.contains("[midi2]"), "{text}");
}

#[test]
fn midi_device_unknown_bus_is_error() {
    let (code, _, err) = run_script_text("vmidiunknownbus", "midi device midi2 \"X\"\n");
    assert_eq!(code, Some(1));
    assert!(err.contains("unknown virtual midi device 'midi2'"), "{err}");
    assert!(err.contains("only 'midi1' is configured"), "{err}");

    // The same validation applies to `midi disconnect`.
    let (code, _, err) = run_script_text("vmididisconnectunknown", "midi disconnect midi9 1\n");
    assert_eq!(code, Some(1));
    assert!(err.contains("unknown virtual midi device 'midi9'"), "{err}");
}

#[test]
fn midi_device_unknown_real_device_is_error() {
    let (code, _, err) = run_script_text(
        "vmidiunknowndev",
        "midi device midi1 \"No Such Device XYZ\"\n",
    );
    assert_eq!(code, Some(1));
    // With a working MIDI stack this is the no-match error; without one it is the
    // underlying port-listing error. Either way the script must fail.
    assert!(
        err.contains("no midi input port matches") || err.contains("error:"),
        "{err}"
    );
}

#[test]
fn midi_device_unbind_when_unbound_is_ok() {
    let (code, text, err) = run_script_text("vmidiunbindidle", "midi device midi1\n");
    assert_eq!(code, Some(0), "{err}");
    assert!(
        text.contains("virtual midi device midi1 is not connected to a device"),
        "{text}"
    );
}

#[test]
fn midi_virtual_count_from_config() {
    let (code, text, err) = run_script_with_config(
        "vmidicountcfg",
        r#"{ "script": "s.spaph", "midi": { "virtual_count": 3 } }"#,
        "midi device\n",
        &[],
    );
    assert_eq!(code, Some(0), "{err}");
    for bus in ["[midi1]", "[midi2]", "[midi3]"] {
        assert!(text.contains(bus), "{text}");
    }
}

#[test]
fn midi_virtual_count_flag_overrides_default() {
    let (code, text, err) = run_script_with_config(
        "vmidicountflag",
        r#"{ "script": "s.spaph" }"#,
        "midi device\n",
        &["--midi-virtual-count", "2"],
    );
    assert_eq!(code, Some(0), "{err}");
    assert!(text.contains("[midi2]"), "{text}");
    assert!(!text.contains("[midi3]"), "{text}");
}

#[test]
fn midi_connect_to_unbound_virtual_bus_is_error() {
    let plugin = "/usr/lib/vst/amsynth_vst.so";
    if !std::path::Path::new(plugin).exists() {
        eprintln!("skipped: {plugin} not installed");
        return;
    }
    let text = format!("plugin load {plugin}\nmidi connect midi1 1\n");
    let (code, _, err) = run_script_text("vmidiunbound", &text);
    assert_eq!(code, Some(1));
    assert!(
        err.contains("virtual midi device 'midi1' is not connected to a device"),
        "{err}"
    );
}

#[test]
fn midi_connect_to_unknown_virtual_bus_is_error() {
    let plugin = "/usr/lib/vst/amsynth_vst.so";
    if !std::path::Path::new(plugin).exists() {
        eprintln!("skipped: {plugin} not installed");
        return;
    }
    let text = format!("plugin load {plugin}\nmidi connect midi9 1\n");
    let (code, _, err) = run_script_text("vmidiunknown", &text);
    assert_eq!(code, Some(1));
    assert!(err.contains("unknown virtual midi device 'midi9'"), "{err}");
}

#[test]
fn scene_end_unloads_backing_playalong() {
    // A playalong started inside a scene must not keep playing (unreachable
    // from the UI) after the scene ends.
    let dir = scratch("sceneendbacking");
    let sess_dir = dir.join("sess");
    std::fs::create_dir_all(&sess_dir).unwrap();
    std::fs::write(sess_dir.join("session.spaph"), "# no plugins\n").unwrap();
    let manifest = dir.join("scene.json");
    std::fs::write(&manifest, r#"{"name":"test","entries":["sess"]}"#).unwrap();
    // Five seconds of stereo silence at 44.1 kHz.
    let backing_dir = dir.join("backing");
    std::fs::create_dir_all(&backing_dir).unwrap();
    let data_len = 44100 * 5 * 4;
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&44100u32.to_le_bytes());
    wav.extend_from_slice(&(44100u32 * 4).to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data_len as u32).to_le_bytes());
    wav.resize(wav.len() + data_len, 0);
    std::fs::write(backing_dir.join("track.wav"), wav).unwrap();
    std::fs::write(
        dir.join("s.spaph"),
        format!(
            "scene start {}\nbacking load track.wav\nbacking play\nbacking\nscene end\nbacking\n",
            manifest.display()
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("c.json"),
        r#"{ "script": "s.spaph", "backing_dir": "backing" }"#,
    )
    .unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{err}");
    let playing = text
        .find("track.wav | Playing")
        .unwrap_or_else(|| panic!("playalong must be playing before scene end: {text}"));
    let stopped = text
        .find("backing: (none) | Stopped")
        .unwrap_or_else(|| panic!("scene end must unload the playalong: {text}"));
    assert!(playing < stopped, "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

fn write_silent_wav(path: &std::path::Path, secs: u32) {
    let data_len = 44100 * 4 * secs;
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&44100u32.to_le_bytes());
    wav.extend_from_slice(&(44100u32 * 4).to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.resize(wav.len() + data_len as usize, 0);
    std::fs::write(path, wav).unwrap();
}

#[test]
fn session_load_unloads_backing_playalong() {
    // Loading another session stops the outgoing session's playalong, even
    // when the new session has no playalong of its own.
    let dir = scratch("sessionloadbacking");
    let sess_dir = dir.join("sess");
    std::fs::create_dir_all(&sess_dir).unwrap();
    std::fs::write(sess_dir.join("session.spaph"), "# no plugins\n").unwrap();
    let backing_dir = dir.join("backing");
    std::fs::create_dir_all(&backing_dir).unwrap();
    write_silent_wav(&backing_dir.join("track.wav"), 5);
    std::fs::write(
        dir.join("s.spaph"),
        format!(
            "backing load track.wav\nbacking play\nbacking\nsession load {}\nbacking\n",
            sess_dir.display()
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("c.json"),
        r#"{ "script": "s.spaph", "backing_dir": "backing" }"#,
    )
    .unwrap();

    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{err}");
    let playing = text
        .find("track.wav | Playing")
        .unwrap_or_else(|| panic!("playalong must be playing before session load: {text}"));
    let stopped = text
        .find("backing: (none) | Stopped")
        .unwrap_or_else(|| panic!("session load must unload the playalong: {text}"));
    assert!(playing < stopped, "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn backing_usage_error_wording_is_unchanged() {
    let (code, _, err) = run_script_text("backingusage", "backing nonsense\n");
    assert_eq!(code, Some(1));
    assert!(
        err.contains("backing: audio error: usage: backing [load <name> | play | pause | stop | begin | unload | seek <s> | gain <dB>]"),
        "{err}"
    );
}

#[test]
fn backing_seek_and_gain_reject_non_numbers() {
    let (code, _, err) = run_script_text("backingnumbers", "backing seek nope\n");
    assert_eq!(code, Some(1));
    assert!(
        err.contains("backing: audio error: seek: not a number: nope"),
        "{err}"
    );

    let (code, _, err) = run_script_text("backinggain", "backing gain nope\n");
    assert_eq!(code, Some(1));
    assert!(
        err.contains("backing: audio error: gain: not a number: nope"),
        "{err}"
    );
}

#[test]
fn transport_usage_error_for_unknown_verb() {
    let (code, _, err) = run_script_text("transportusage", "transport bogus\n");
    assert_eq!(code, Some(1));
    assert!(
        err.contains("usage: transport [play | pause | stop | bpm <bpm> | time <n>/<d>]"),
        "{err}"
    );
}

#[test]
fn transport_play_pause_stop_and_bpm() {
    let (code, out, err) = run_script_text(
        "transportseq",
        "transport bpm 140\ntransport play\ntransport pause\ntransport stop\ntransport\n",
    );
    assert_eq!(code, Some(0), "{err}");
    assert!(
        out.contains("transport: Stopped | 140 bpm | 4/4 | beat 0.000"),
        "{out}"
    );
    assert!(out.contains("transport: Playing | 140 bpm"), "{out}");
    assert!(out.contains("transport: Paused | 140 bpm"), "{out}");
}

#[test]
fn transport_bpm_rejects_out_of_range_and_non_numbers() {
    let (code, _, err) = run_script_text("transportbpm0", "transport bpm 0\n");
    assert_eq!(code, Some(1));
    assert!(err.contains("bpm must be between 20 and 300"), "{err}");

    let (code, _, err) = run_script_text("transportbpmx", "transport bpm fast\n");
    assert_eq!(code, Some(1));
    assert!(err.contains("not a number: fast"), "{err}");
}

#[test]
fn transport_time_sets_signature_and_reports_it() {
    let (code, out, err) = run_script_text(
        "transporttime",
        "transport time 3/4\ntransport time 6/8\ntransport\n",
    );
    assert_eq!(code, Some(0), "{err}");
    assert!(out.contains("| 3/4 |"), "{out}");
    assert!(out.contains("| 6/8 |"), "{out}");
    // The bare status command keeps reporting the signature that was set.
    assert!(
        out.contains("transport: Stopped | 120 bpm | 6/8 | beat 0.000"),
        "{out}"
    );
}

#[test]
fn transport_time_rejects_bad_signatures() {
    for (name, script, needle) in [
        (
            "transporttime0",
            "transport time 0/4\n",
            "numerator must be positive",
        ),
        (
            "transporttime3",
            "transport time 4/3\n",
            "denominator must be one of 1, 2, 4, 8, 16, 32",
        ),
        (
            "transporttimex",
            "transport time fast\n",
            "expected <numerator>/<denominator>: fast",
        ),
        (
            "transporttime1",
            "transport time 4\n",
            "expected <numerator>/<denominator>: 4",
        ),
    ] {
        let (code, _, err) = run_script_text(name, script);
        assert_eq!(code, Some(1), "{script}");
        assert!(err.contains(needle), "{script}: {err}");
    }
}

fn run_script_text(name: &str, text: &str) -> (Option<i32>, String, String) {
    let dir = scratch(name);
    std::fs::write(dir.join("s.spaph"), text).unwrap();
    std::fs::write(dir.join("c.json"), r#"{ "script": "s.spaph" }"#).unwrap();
    let out = spaph()
        .args([
            "--config",
            dir.join("c.json").to_str().unwrap(),
            "--working-dir",
            dir.to_str().unwrap(),
            "--osc-port",
            "0",
        ])
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn plugin_load_alias_with_digit_start_is_rejected_before_loading() {
    let (code, _, err) = run_script_text("alias1", "plugin load /no/such.so as 1synth\n");
    assert_eq!(code, Some(1));
    assert!(!err.contains("panicked"), "{err}");
    assert!(err.contains("invalid alias '1synth'"), "{err}");
}

#[test]
fn plugin_load_alias_all_is_reserved() {
    let (code, _, err) = run_script_text("alias2", "plugin load /no/such.so as all\n");
    assert_eq!(code, Some(1));
    assert!(err.contains("alias 'all' is reserved"), "{err}");
}

#[test]
fn plugin_load_as_without_name_prints_usage() {
    let (code, _, err) = run_script_text("alias3", "plugin load /no/such.so as\n");
    assert_eq!(code, Some(1));
    assert!(
        err.contains("usage: plugin load <path>[,<class>] [as <name>]"),
        "{err}"
    );
}

#[test]
fn plugin_show_unknown_alias_reports_error_without_panic() {
    let (code, _, err) = run_script_text("alias4", "plugin show nosuch\n");
    assert_eq!(code, Some(1));
    assert!(!err.contains("panicked"), "{err}");
    assert!(err.contains("invalid plugin id or alias"), "{err}");
}

#[test]
fn midi_connect_unknown_alias_reports_error() {
    let (code, _, err) = run_script_text("alias5", "midi connect midi1 nosuch\n");
    assert_eq!(code, Some(1));
    assert!(err.contains("invalid plugin id or alias"), "{err}");
}

#[test]
fn numeric_id_still_reports_not_found_not_alias_error() {
    // Existing scripts use numeric ids; those keep their original error text.
    let (code, _, err) = run_script_text("alias6", "plugin hide 99\n");
    assert_eq!(code, Some(1));
    assert!(err.contains("plugin 99 not found"), "{err}");
}

#[test]
fn plugin_connect_without_both_ids_prints_usage() {
    let (code, _, err) = run_script_text("connu", "plugin connect 1\n");
    assert_eq!(code, Some(1));
    assert!(
        err.contains("usage: plugin connect <source> <target>"),
        "{err}"
    );
}

#[test]
fn plugin_connect_unknown_numeric_ids_report_not_found() {
    let (code, _, err) = run_script_text("connnf", "plugin connect 1 2\n");
    assert_eq!(code, Some(1));
    assert!(!err.contains("panicked"), "{err}");
    assert!(err.contains("no plugin with id 1"), "{err}");
}

#[test]
fn plugin_connect_unknown_alias_reports_invalid() {
    let (code, _, err) = run_script_text("connal", "plugin connect nosuch other\n");
    assert_eq!(code, Some(1));
    assert!(err.contains("invalid plugin id or alias"), "{err}");
}

#[test]
fn plugin_disconnect_unknown_reports_not_found() {
    let (code, _, err) = run_script_text("discnf", "plugin disconnect 99\n");
    assert_eq!(code, Some(1));
    assert!(!err.contains("panicked"), "{err}");
    assert!(err.contains("no plugin with id 99"), "{err}");
}

#[test]
fn plugin_disconnect_without_id_prints_usage() {
    let (code, _, err) = run_script_text("discu", "plugin disconnect\n");
    assert_eq!(code, Some(1));
    assert!(err.contains("usage: plugin disconnect <target>"), "{err}");
}

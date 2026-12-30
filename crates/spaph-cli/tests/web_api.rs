#![cfg(feature = "web")]
// The serial test lock is intentionally held across awaits, and child processes are
// reaped by ChildGuard on drop.
#![allow(clippy::await_holding_lock, clippy::zombie_processes)]

use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

fn test_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn setup_temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("spaph_web_{}_{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_config(dir: &Path) {
    let cfg = json!({
        "plugin_dirs": [],
        "script_dirs": [dir.join("scripts").display().to_string()],
        "scene_dirs": [dir.join("scenes").display().to_string()],
        "preset_dirs": [dir.join("presets").display().to_string()],
        "defaults": {"audio_output": null}
    });
    let config_dir = dir.join("config");
    fs::create_dir_all(&config_dir).unwrap();
    fs::write(
        config_dir.join("settings.json"),
        serde_json::to_string_pretty(&cfg).unwrap(),
    )
    .unwrap();
}

fn write_index(dir: &Path) {
    let idx = json!({
        "version": 1,
        "entries": [
            {"web_id": "1111111111111111", "name": "ZamComp", "format": "VST3", "path": "/usr/lib/vst3/ZamComp.vst3", "bundle_name": "ZamComp"},
            {"web_id": "2222222222222222", "name": "Dexed", "format": "VST3", "path": "/usr/lib/vst3/Dexed.vst3", "class_id": "abc", "bundle_name": "Dexed"}
        ]
    });
    let state_dir = dir.join("state");
    fs::create_dir_all(&state_dir).unwrap();
    fs::write(
        state_dir.join("plugin-index.json"),
        serde_json::to_string_pretty(&idx).unwrap(),
    )
    .unwrap();
}

struct ChildGuard(std::process::Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn authed_client(dir: &Path) -> reqwest::Client {
    let token = fs::read_to_string(dir.join("state").join("web-session-token")).unwrap();
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::AUTHORIZATION,
        format!("Bearer {}", token.trim()).parse().unwrap(),
    );
    reqwest::Client::builder()
        .default_headers(headers)
        .build()
        .unwrap()
}

fn web_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../spaph-web/assets")
}

async fn spawn_web(dir: &PathBuf, port: u16) -> ChildGuard {
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_spaph"));
    cmd.current_dir(dir)
        .arg("--config")
        .arg(dir.join("config").join("settings.json"))
        .arg("--working-dir")
        .arg(dir)
        .arg("--web")
        .arg("--web-port")
        .arg(port.to_string())
        .arg("--osc-port")
        .arg((port + 1000).to_string())
        .env("SPAPH_WEB_DIR", web_dir())
        .env_remove("SPAPH_SUPERVISED")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let child = cmd.spawn().unwrap();
    // The server starts after audio initialization, which can take longer on some hosts.
    for _ in 0..100 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return ChildGuard(child);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("web server did not start on port {}", port);
}

/// Start the web server with stderr captured, and return the pairing code it prints.
async fn spawn_web_pairing(dir: &PathBuf, port: u16) -> (ChildGuard, String) {
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_spaph"));
    cmd.current_dir(dir)
        .arg("--config")
        .arg(dir.join("config").join("settings.json"))
        .arg("--working-dir")
        .arg(dir)
        .arg("--web")
        .arg("--web-port")
        .arg(port.to_string())
        .arg("--osc-port")
        .arg((port + 1000).to_string())
        .env("SPAPH_WEB_DIR", web_dir())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    let stderr = child.stderr.take().unwrap();
    let (code_tx, code_rx) = std::sync::mpsc::channel();
    // Keep draining stderr for the child's lifetime: closing the pipe would make
    // its later console writes fail.
    std::thread::spawn(move || {
        use std::io::BufRead;
        let reader = std::io::BufReader::new(stderr);
        for line in reader.lines().map_while(std::result::Result::ok) {
            if let Some(pos) = line.find("pairing code: ") {
                let _ = code_tx.send(line[pos + "pairing code: ".len()..].trim().to_string());
            }
        }
    });
    let code =
        tokio::task::spawn_blocking(move || code_rx.recv().expect("pairing code not printed"))
            .await
            .unwrap();
    for _ in 0..100 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return (ChildGuard(child), code);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("web server did not start on port {}", port);
}

#[tokio::test]
async fn scripts_and_scenes_catalog_contract() {
    let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());
    let dir = setup_temp("catalog");
    write_config(&dir);
    write_index(&dir);
    std::fs::create_dir_all(dir.join("scripts")).unwrap();
    std::fs::write(
        dir.join("scripts").join("home.spaph"),
        "# spaph: kind=rig\n# spaph: name=Home\n",
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("scenes").join("sessions")).unwrap();
    std::fs::write(
        dir.join("scenes").join("sessions").join("warmup.spaph"),
        "# spaph: kind=session\n# spaph: name=Warmup\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("scenes").join("rehearsal.scene.json"),
        r#"{"name":"Rehearsal","entries":["sessions/warmup.spaph"]}"#,
    )
    .unwrap();
    let _child = spawn_web(&dir, 18194).await;
    let client = authed_client(&dir);

    let v: Value = client
        .get("http://127.0.0.1:18194/api/v1/kinds")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true);
    let rig = v["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["id"] == "rig")
        .unwrap();
    assert_eq!(rig["label"], "Rigs");
    assert_eq!(rig["count"], 1);

    let v: Value = client
        .get("http://127.0.0.1:18194/api/v1/scripts?kind=rig")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["data"].as_array().unwrap().len(), 1);
    assert_eq!(v["data"][0]["name"], "Home");
    assert_eq!(v["data"][0]["kind"], "rig");
    let rig_id = v["data"][0]["id"].as_str().unwrap().to_string();

    let v: Value = client
        .get("http://127.0.0.1:18194/api/v1/scenes")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["data"].as_array().unwrap().len(), 1);
    assert_eq!(v["data"][0]["name"], "Rehearsal");
    assert_eq!(v["data"][0]["entries"][0]["name"], "Warmup");
    assert_eq!(v["data"][0]["entries"][0]["session_exists"], true);
    let scene_id = v["data"][0]["id"].as_str().unwrap().to_string();

    let v: Value = client
        .get(format!("http://127.0.0.1:18194/api/v1/scenes/{}", scene_id))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["data"]["name"], "Rehearsal");

    let v: Value = client
        .get("http://127.0.0.1:18194/api/v1/sessions")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let warmup = v["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "Warmup")
        .unwrap();
    assert_eq!(warmup["scenes"], json!(["Rehearsal"]));
    assert_eq!(warmup["loadable"], true);
    let session_id = warmup["id"].as_str().unwrap().to_string();

    let v: Value = client
        .post(format!(
            "http://127.0.0.1:18194/api/v1/sessions/{}/load",
            session_id
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["data"]["session"]["name"], "Warmup");

    let v: Value = client
        .post(format!(
            "http://127.0.0.1:18194/api/v1/rigs/{}/apply",
            rig_id
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["data"]["rig"]["name"], "Home");

    let v: Value = client
        .get("http://127.0.0.1:18194/api/v1/status")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["data"]["rig"]["name"], "Home");
    assert_eq!(v["data"]["session"]["name"], "Warmup");
    assert!(v["data"]["scene"].is_null());
    assert!(!v["data"]["midi_bindings"].as_array().unwrap().is_empty());

    let v: Value = client
        .post(format!(
            "http://127.0.0.1:18194/api/v1/scenes/{}/start",
            scene_id
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["data"]["scene"]["name"], "Rehearsal");
    assert!(v["data"]["session"].is_null());

    let v: Value = client
        .post("http://127.0.0.1:18194/api/v1/scenes/end")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true);
    assert!(v["data"]["scene"].is_null());
}

#[tokio::test]
async fn audio_midi_and_rig_endpoints_contract() {
    let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());
    let dir = setup_temp("settings");
    write_config(&dir);
    write_index(&dir);
    std::fs::create_dir_all(dir.join("scripts")).unwrap();
    std::fs::write(
        dir.join("scripts").join("home.spaph"),
        "# spaph: kind=rig\n# spaph: name=Home\n",
    )
    .unwrap();
    let _child = spawn_web(&dir, 18195).await;
    let client = authed_client(&dir);
    let base = "http://127.0.0.1:18195/api/v1";

    let v: Value = client
        .get(format!("{}/audio/backends", base))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true);
    assert!(!v["data"]["backends"].as_array().unwrap().is_empty());
    assert!(v["data"]["sample_rate"].as_u64().unwrap() > 0);
    assert!(v["data"]["buffer_size"].as_u64().unwrap() > 0);

    let v: Value = client
        .get(format!("{}/midi/bindings", base))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["data"][0]["bus"], "midi1");

    let v: Value = client
        .put(format!("{}/midi/bindings/midi99", base))
        .json(&json!({"device": "nope"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], false, "unknown bus is rejected");

    let v: Value = client
        .delete(format!("{}/midi/bindings/midi1", base))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true);

    let v: Value = client
        .get(format!("{}/rigs", base))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["data"].as_array().unwrap().len(), 1);
    assert_eq!(v["data"][0]["name"], "Home");

    let v: Value = client
        .post(format!("{}/rigs", base))
        .json(&json!({"name": "Gig"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["data"]["rig"]["name"], "Gig");
    let saved = dir.join("scripts").join("gig.spaph");
    let text = std::fs::read_to_string(saved).unwrap();
    assert!(text.contains("# spaph: kind=rig"));
    assert!(text.contains("# spaph: name=Gig"));

    // A second rig with the same name (case-insensitive) is refused.
    let v: Value = client
        .post(format!("{}/rigs", base))
        .json(&json!({"name": "gig"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], false);
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("already exists")
    );
    let v: Value = client
        .get(format!("{}/rigs", base))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["data"].as_array().unwrap().len(), 2);

    let v: Value = client
        .post(format!("{}/sessions/save", base))
        .json(&json!({"name": "bad:name"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], false, "invalid session name is rejected");
}

#[tokio::test]
async fn preset_file_endpoints_contract() {
    let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());
    let dir = setup_temp("presets");
    write_config(&dir);
    write_index(&dir);
    let _child = spawn_web(&dir, 18196).await;
    let client = authed_client(&dir);
    let base = "http://127.0.0.1:18196/api/v1";

    let res = client
        .get(format!("{}/plugins/999/preset-files", base))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), reqwest::StatusCode::NOT_FOUND);

    let res = client
        .post(format!("{}/plugins/999/preset-files", base))
        .json(&json!({"name": "../bad"}))
        .send()
        .await
        .unwrap();
    assert_eq!(
        res.status(),
        reqwest::StatusCode::BAD_REQUEST,
        "invalid names are rejected before the plugin lookup"
    );

    let res = client
        .post(format!("{}/plugins/999/preset-files", base))
        .json(&json!({"name": "Bass"}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), reqwest::StatusCode::NOT_FOUND);

    let res = client
        .post(format!("{}/plugins/999/preset-files/load", base))
        .json(&json!({"preset_id": "nope"}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), reqwest::StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn audio_and_midi_routing_endpoints_contract() {
    let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());
    let dir = setup_temp("routing");
    write_config(&dir);
    write_index(&dir);
    let _child = spawn_web(&dir, 18197).await;
    let client = authed_client(&dir);
    let base = "http://127.0.0.1:18197/api/v1";

    for (method, path) in [
        ("PUT", format!("{}/plugins/999/audio/output", base)),
        ("DELETE", format!("{}/plugins/999/audio/output", base)),
        ("DELETE", format!("{}/audio/links/999", base)),
    ] {
        let req = match method {
            "PUT" => client.put(path),
            _ => client.delete(path),
        };
        let res = req.send().await.unwrap();
        assert!(
            res.status().is_client_error(),
            "{} {}",
            method,
            res.status()
        );
    }

    let res = client
        .post(format!("{}/audio/links", base))
        .json(&json!({"source": 999, "target": 998}))
        .send()
        .await
        .unwrap();
    assert!(res.status().is_client_error());

    let res = client
        .get(format!("{}/plugins/999/midi", base))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), reqwest::StatusCode::NOT_FOUND);

    for body in [
        json!({"channel": 17}),
        json!({"note_min": 64, "note_max": 32}),
        json!({"event_filter": "sysex"}),
        json!({"channel": 1}),
    ] {
        let res = client
            .put(format!("{}/plugins/999/midi/midi1", base))
            .json(&body)
            .send()
            .await
            .unwrap();
        assert!(
            res.status().is_client_error(),
            "{} should be rejected ({})",
            body,
            res.status()
        );
    }

    let res = client
        .delete(format!("{}/plugins/999/midi/midi1", base))
        .send()
        .await
        .unwrap();
    assert!(res.status().is_client_error());
}

#[tokio::test]
async fn midi_route_note_range_is_applied() {
    let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());
    let plugin = "/usr/lib/vst/amsynth_vst.so";
    if !std::path::Path::new(plugin).exists() {
        eprintln!("skipped: {plugin} not installed");
        return;
    }
    let dir = setup_temp("midi_range");
    write_config(&dir);
    let state_dir = dir.join("state");
    fs::create_dir_all(&state_dir).unwrap();
    let idx = json!({
        "version": 1,
        "entries": [
            {"web_id": "3333333333333333", "name": "amsynth", "format": "VST2", "path": plugin, "bundle_name": "amsynth"}
        ]
    });
    fs::write(
        state_dir.join("plugin-index.json"),
        serde_json::to_string_pretty(&idx).unwrap(),
    )
    .unwrap();
    let _child = spawn_web(&dir, 18198).await;
    let client = authed_client(&dir);
    let base = "http://127.0.0.1:18198/api/v1";

    let inputs: Value = client
        .get(format!("{}/midi/inputs", base))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let Some(device) = inputs["data"]
        .as_array()
        .and_then(|ports| ports.first())
        .and_then(|p| p.as_str())
        .map(str::to_string)
    else {
        eprintln!("skipped: no MIDI input port");
        return;
    };

    let v: Value = client
        .put(format!("{}/midi/bindings/midi1", base))
        .json(&json!({"device": device}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true, "{}", v);

    let v: Value = client
        .post(format!("{}/plugins/load", base))
        .json(&json!({"plugin_id": "3333333333333333"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true, "{}", v);
    let id = v["data"]["plugin"]["id"].as_u64().unwrap();

    let v: Value = client
        .put(format!("{}/plugins/{}/midi/midi1", base, id))
        .json(&json!({"note_min": 48, "note_max": 72}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true, "{}", v);

    let v: Value = client
        .get(format!("{}/plugins/{}/midi", base, id))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let route = &v["data"][0];
    assert_eq!(route["bus"], "midi1");
    assert_eq!(route["note_min"], 48);
    assert_eq!(route["note_max"], 72);

    let _ = client
        .delete(format!("{}/plugins/{}", base, id))
        .send()
        .await;
}

#[tokio::test]
async fn session_presets_embed_provenance_and_reload() {
    let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());
    let plugin = "/usr/lib/vst/amsynth_vst.so";
    if !std::path::Path::new(plugin).exists() {
        eprintln!("skipped: {plugin} not installed");
        return;
    }
    let dir = setup_temp("session_presets");
    write_config(&dir);
    fs::create_dir_all(dir.join("scripts")).unwrap();
    let state_dir = dir.join("state");
    fs::create_dir_all(&state_dir).unwrap();
    let idx = json!({
        "version": 1,
        "entries": [
            {"web_id": "4444444444444444", "name": "amsynth", "format": "VST2", "path": plugin, "bundle_name": "amsynth"}
        ]
    });
    fs::write(
        state_dir.join("plugin-index.json"),
        serde_json::to_string_pretty(&idx).unwrap(),
    )
    .unwrap();
    let _child = spawn_web(&dir, 18199).await;
    let client = authed_client(&dir);
    let base = "http://127.0.0.1:18199/api/v1";

    let v: Value = client
        .post(format!("{}/plugins/load", base))
        .json(&json!({"plugin_id": "4444444444444444", "alias": "lead"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true, "{}", v);
    let id = v["data"]["plugin"]["id"].as_u64().unwrap();

    let v: Value = client
        .put(format!("{}/plugins/{}/gain", base, id))
        .json(&json!({"gain": 0.5}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true, "{}", v);
    assert_eq!(v["data"]["gain"], 0.5);

    let v: Value = client
        .put(format!("{}/plugins/{}/gain", base, id))
        .json(&json!({"gain": -1.0}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], false, "negative gain is rejected");

    let v: Value = client
        .put(format!("{}/plugins/999999/gain", base))
        .json(&json!({"gain": 0.5}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], false, "unknown plugin is rejected");

    let v: Value = client
        .post(format!("{}/plugins/{}/preset-files", base, id))
        .json(&json!({"name": "Bass - Deep"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true, "{}", v);

    let v: Value = client
        .get(format!("{}/plugins/{}/preset-files", base, id))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true, "{}", v);
    assert!(v["data"]["session"].is_null());
    assert_eq!(v["data"]["library"].as_array().unwrap().len(), 1);
    assert_eq!(v["data"]["library"][0]["name"], "Bass - Deep");
    let library_id = v["data"]["library"][0]["id"].as_str().unwrap().to_string();

    let v: Value = client
        .post(format!("{}/plugins/{}/preset-files/load", base, id))
        .json(&json!({"preset_id": library_id}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true, "{}", v);
    assert_eq!(v["data"]["source"], "library");
    assert_eq!(v["data"]["loaded"]["name"], "Bass - Deep");

    let session_dir = dir.join("scripts").join("gig-set");
    let v: Value = client
        .post(format!("{}/sessions/save", base))
        .json(&json!({"name": "gig-set"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true, "{}", v);
    assert_eq!(v["data"]["saved"], session_dir.display().to_string());

    let script_path = session_dir.join("session.spaph");
    let script = fs::read_to_string(&script_path).unwrap();
    assert!(script.contains("# spaph: kind=session"), "{script}");
    assert!(script.contains("# spaph: name=gig-set"), "{script}");
    assert!(
        script.contains("plugin load \"") && script.contains(" as \"lead\""),
        "{script}"
    );
    assert!(script.contains("# preset: Bass - Deep"), "{script}");
    assert!(
        script.contains("plugin preset load \"lead\" \"plugin_1.fxp\""),
        "{script}"
    );
    assert!(!script.contains("plugin preset load \"p1\""), "{script}");

    let v: Value = client
        .get(format!("{}/sessions", base))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let session_id = v["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "gig-set")
        .and_then(|s| s["id"].as_str())
        .expect("saved session appears in the catalog with kind=session")
        .to_string();

    let v: Value = client
        .post(format!("{}/sessions/{}/load", base, session_id))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true, "{}", v);
    assert_eq!(v["data"]["session"]["name"], "gig-set");

    let v: Value = client
        .get(format!("{}/plugins/loaded", base))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let loaded = v["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["alias"] == "lead")
        .expect("session restored the aliased plugin");
    let id = loaded["id"].as_u64().unwrap();

    let v: Value = client
        .get(format!("{}/plugins/{}/preset-files", base, id))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true, "{}", v);
    assert_eq!(v["data"]["session"]["name"], "Bass - Deep");
    assert_eq!(v["data"]["library"][0]["name"], "Bass - Deep");
    let session_preset_id = v["data"]["session"]["id"].as_str().unwrap().to_string();
    let library_id = v["data"]["library"][0]["id"].as_str().unwrap().to_string();
    assert_ne!(session_preset_id, library_id);

    let v: Value = client
        .post(format!("{}/plugins/{}/preset-files/load", base, id))
        .json(&json!({"preset_id": library_id}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true, "{}", v);
    assert_eq!(v["data"]["source"], "library");

    let v: Value = client
        .post(format!("{}/plugins/{}/preset-files/load", base, id))
        .json(&json!({"preset_id": session_preset_id}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true, "{}", v);
    assert_eq!(v["data"]["source"], "session");
    assert_eq!(v["data"]["loaded"]["name"], "Bass - Deep");

    // A session without the provenance comment displays the snapshot file stem.
    let legacy = script.replace("# preset: Bass - Deep\n", "");
    assert_ne!(legacy, script);
    fs::write(&script_path, legacy).unwrap();

    let v: Value = client
        .post(format!("{}/sessions/{}/load", base, session_id))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true, "{}", v);
    let v: Value = client
        .get(format!("{}/plugins/loaded", base))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = v["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["alias"] == "lead")
        .unwrap()["id"]
        .as_u64()
        .unwrap();

    let v: Value = client
        .get(format!("{}/plugins/{}/preset-files", base, id))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["data"]["session"]["name"], "plugin_1");

    let _ = client
        .delete(format!("{}/plugins/{}", base, id))
        .send()
        .await;
}

#[tokio::test]
async fn pairing_sets_a_working_session_cookie() {
    let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());
    let dir = setup_temp("pairing");
    write_config(&dir);
    write_index(&dir);
    let (_child, code) = spawn_web_pairing(&dir, 18193).await;
    let client = reqwest::Client::new();

    let bad = client
        .post("http://127.0.0.1:18193/api/v1/pair")
        .json(&json!({"code": "000000"}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), reqwest::StatusCode::UNAUTHORIZED);

    let response = client
        .post("http://127.0.0.1:18193/api/v1/pair")
        .json(&json!({"code": code}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let cookie = response
        .headers()
        .get(reqwest::header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    assert!(cookie.starts_with("spaph_session="));

    let v: Value = client
        .get("http://127.0.0.1:18193/api/v1/defaults")
        .header(reqwest::header::COOKIE, cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true);
}

#[tokio::test]
async fn restart_requires_auth_and_supervisor() {
    let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());
    let dir = setup_temp("restart");
    write_config(&dir);
    write_index(&dir);
    let _child = spawn_web(&dir, 18295).await;

    // Unauthenticated: refused before anything else.
    let anon = reqwest::Client::new();
    let response = anon
        .post("http://127.0.0.1:18295/api/v1/system/restart")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::UNAUTHORIZED);

    // The test binary is spawned without SPAPH_SUPERVISED: no launcher would
    // relaunch spaph, so /status reports supervised:false and restart is
    // refused even for an authenticated client.
    let client = authed_client(&dir);
    let v: Value = client
        .get("http://127.0.0.1:18295/api/v1/status")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["data"]["supervised"], false);

    let res = client
        .post("http://127.0.0.1:18295/api/v1/system/restart")
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), reqwest::StatusCode::CONFLICT);
    let v: Value = res.json().await.unwrap();
    assert_eq!(v["ok"], false);
    assert_eq!(v["error"]["code"], "CONFLICT");
}

#[tokio::test]
async fn defaults_and_available_contract() {
    let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());
    let dir = setup_temp("defaults");
    write_config(&dir);
    write_index(&dir);
    let _child = spawn_web(&dir, 18190).await;
    let anon = reqwest::Client::new();
    let response = anon
        .get("http://127.0.0.1:18190/api/v1/defaults")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::UNAUTHORIZED);
    let client = authed_client(&dir);

    let v: Value = client
        .get("http://127.0.0.1:18190/api/v1/defaults")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true);
    assert!(v["data"].get("midi_input").is_none());
    assert!(v["data"]["audio_output"].is_null());

    let res = client
        .put("http://127.0.0.1:18190/api/v1/defaults")
        .json(&json!({"midi_input":"M1"}))
        .send()
        .await
        .unwrap();
    assert!(
        res.status().is_client_error(),
        "midi_input was removed from the API"
    );

    let v: Value = client
        .get("http://127.0.0.1:18190/api/v1/plugins/available")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true);
    let arr = v["data"].as_array().unwrap();
    assert_eq!(arr.len(), 2);
    assert!(arr[0].get("path").is_none());
    assert_eq!(arr[0]["plugin_id"], "1111111111111111");
    assert_eq!(arr[0]["favorite"], false);
}

#[tokio::test]
async fn favorites_by_plugin_id_contract() {
    let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());
    let dir = setup_temp("favs");
    write_config(&dir);
    write_index(&dir);
    let _child = spawn_web(&dir, 18191).await;
    let client = authed_client(&dir);

    let v: Value = client
        .post("http://127.0.0.1:18191/api/v1/favorites")
        .json(&json!({"plugin_id":"1111111111111111"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["data"]["favorite"]["plugin_id"], "1111111111111111");

    let v: Value = client
        .get("http://127.0.0.1:18191/api/v1/plugins/available?favorite=1")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let arr = v["data"].as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["plugin_id"], "1111111111111111");
    assert_eq!(arr[0]["favorite"], true);

    let v: Value = client
        .delete("http://127.0.0.1:18191/api/v1/favorites/1111111111111111")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["data"]["removed"], true);
}

#[tokio::test]
async fn serves_web_client_static_files() {
    let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());
    let dir = setup_temp("static");
    write_config(&dir);
    write_index(&dir);
    let _child = spawn_web(&dir, 18192).await;
    let client = reqwest::Client::new();

    let html_resp = client.get("http://127.0.0.1:18192/").send().await.unwrap();
    // Entry documents revalidate so tablet/shortcut caches cannot pin a
    // stale shell across updates.
    let html_cache = html_resp
        .headers()
        .get("cache-control")
        .map(|v| v.to_str().unwrap_or_default().to_string())
        .unwrap_or_default();
    assert!(html_cache.contains("no-cache"), "{html_cache}");
    let html = html_resp.text().await.unwrap();
    assert!(html.contains("<title>spaph</title>"));
    assert!(html.contains("alpine.min.js"));

    let js = client
        .get("http://127.0.0.1:18192/app.js")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(js.contains("spaphApp"));

    let css = client
        .get("http://127.0.0.1:18192/style.css")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(css.contains(".panel"));

    let demo = client
        .get("http://127.0.0.1:18192/aux-demo.html")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(demo.contains("aux-valueknob"));
    assert!(demo.contains("aux-levelmeter"));

    let aux = client
        .get("http://127.0.0.1:18192/vendor/aux-widgets/src/index.sideeffects.js")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(aux.contains("components.registration"));

    let shell_resp = client
        .get("http://127.0.0.1:18192/shell.js")
        .send()
        .await
        .unwrap();
    let shell_cache = shell_resp
        .headers()
        .get("cache-control")
        .map(|v| v.to_str().unwrap_or_default().to_string())
        .unwrap_or_default();
    assert!(shell_cache.contains("no-cache"), "{shell_cache}");
    let shell = shell_resp.text().await.unwrap();
    assert!(shell.contains("function shellApp"));
    assert!(shell.contains("/api/v1/status"));
    assert!(shell.contains("/api/v1/transport"));
    assert!(html.contains("transportPost('play')"));
    // Device names can repeat ("unknown" twice under PipeWire): keying the
    // x-for by name breaks Alpine rendering and empties the select.
    assert!(html.contains("x-for=\"(d, i) in audioOutputs\" :key=\"i\""));
    assert!(html.contains(">Parameters<"));
    assert!(html.contains(">Session<"));
    assert!(html.contains(">Scene<"));
    assert!(html.contains("aria-label=\"Messages\""));
    assert!(html.contains("Host management"));
    assert!(html.contains("aria-label=\"View\""));
    assert!(html.contains(">Engines<"));
    assert!(shell.contains("/api/v1/vnc/ws"));

    // The vendored noVNC client module is served for the Engines view.
    let rfb = client
        .get("http://127.0.0.1:18192/vendor/novnc/core/rfb.js")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(rfb.contains("class RFB"));
    // Transitive imports of rfb.js (pako inflate/deflate) must be served
    // too, or the dynamic import fails in the browser.
    let pako = client
        .get("http://127.0.0.1:18192/vendor/novnc/vendor/pako/lib/zlib/zstream.js")
        .send()
        .await
        .unwrap();
    assert_eq!(pako.status(), 200);
}

#[tokio::test]
async fn gig_open_entry_loads_session_and_renders_sheet() {
    let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());
    let dir = setup_temp("gigopen");
    write_config(&dir);
    write_index(&dir);
    std::fs::create_dir_all(dir.join("scenes").join("sessions")).unwrap();
    std::fs::create_dir_all(dir.join("scenes").join("tracks")).unwrap();
    std::fs::write(
        dir.join("scenes").join("sessions").join("dummy.spaph"),
        "# spaph: kind=session\n# spaph: name=Dummy\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("scenes").join("tracks").join("song.json"),
        r#"{"display":["leadsheet","split","structure"],
            "leadsheet":[{"label":"Intro","chords":"|< A | % >|","voltas":"1.,_","beat":"4/4,_"}],
            "structure":{"headers":["Intro"],"rows":[{"cells":["x"]}]}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("scenes").join("gigtest.scene.json"),
        r#"{"name":"GigTest","entries":[
            {"session":"sessions/dummy.spaph","sheet":"tracks/song.json",
             "notes":"Artist | 100 BPM","status":"Rehearsed"},
            {"sheet":"tracks/song.json","name":"Chart only"}
        ]}"#,
    )
    .unwrap();
    let _child = spawn_web(&dir, 18231).await;
    let client = authed_client(&dir);
    let base = "http://127.0.0.1:18231/api/v1";

    let v: Value = client
        .get(format!("{base}/scenes"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let scene = &v["data"][0];
    assert_eq!(scene["name"], "GigTest");
    assert_eq!(scene["entries"].as_array().unwrap().len(), 2);
    assert_eq!(scene["entries"][0]["name"], "Dummy");
    assert_eq!(scene["entries"][0]["status"], "Rehearsed");
    assert_eq!(scene["entries"][0]["sheet"], true);
    assert_eq!(scene["entries"][0]["session_exists"], true);
    assert_eq!(scene["entries"][1]["name"], "Chart only");
    assert!(scene["entries"][1]["session_id"].is_null());
    let scene_id = scene["id"].as_str().unwrap().to_string();

    // Out-of-range entry and unknown scene are 404s.
    let res = client
        .post(format!("{base}/scenes/{scene_id}/entries/9/open"))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 404);
    let res = client
        .post(format!("{base}/scenes/nope/entries/0/open"))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 404);

    // Start the scene (preloads nothing: the dummy session has no plugins).
    let v: Value = client
        .post(format!("{base}/scenes/{scene_id}/start"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["data"]["scene"]["name"], "GigTest");

    // Entry 0: session loads and the sheet renders (split -> warning).
    let v: Value = client
        .post(format!("{base}/scenes/{scene_id}/entries/0/open"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true, "{v}");
    assert!(v["data"]["session_error"].is_null(), "{v}");
    assert!(v["data"]["sheet_error"].is_null(), "{v}");
    let html = v["data"]["sheet"]["html"].as_str().unwrap();
    assert!(html.contains("ls-line"), "{html}");
    assert!(html.contains("ls-section-label"), "{html}");
    assert!(html.contains("track-table"), "{html}");
    assert!(
        v["data"]["sheet"]["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("split block is not supported"))
    );
    assert_eq!(v["data"]["status"]["session"]["name"], "Dummy");

    // Entry 1: sheet-only; no session touched, still renders.
    let v: Value = client
        .post(format!("{base}/scenes/{scene_id}/entries/1/open"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true, "{v}");
    assert!(v["data"]["session_error"].is_null());
    assert!(
        v["data"]["sheet"]["html"]
            .as_str()
            .unwrap()
            .contains("ls-line")
    );
}

/// Regression test: relative `scene_dirs` (the usual Windows config shape)
/// must keep resolving after a scene has started. Catalog scans anchor to
/// the startup working directory, never the process CWD, which a loaded
/// plugin may have changed — with CWD-relative scans the scene list came
/// back empty after start and entry opens failed with "unknown scene id".
#[tokio::test]
async fn gig_relative_scene_dirs_keep_working_after_start() {
    let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());
    let dir = setup_temp("gigrel");
    write_index(&dir);
    let cfg = json!({
        "plugin_dirs": [],
        "script_dirs": ["scripts"],
        "scene_dirs": ["scenes"],
        "preset_dirs": [],
        "defaults": {"audio_output": null}
    });
    std::fs::create_dir_all(dir.join("config")).unwrap();
    std::fs::write(
        dir.join("config").join("settings.json"),
        serde_json::to_string_pretty(&cfg).unwrap(),
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("scenes").join("sessions")).unwrap();
    std::fs::create_dir_all(dir.join("scenes").join("tracks")).unwrap();
    std::fs::write(
        dir.join("scenes").join("sessions").join("dummy.spaph"),
        "# spaph: kind=session\n# spaph: name=Dummy\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("scenes").join("tracks").join("song.json"),
        r#"{"display":["leadsheet"],"leadsheet":[{"label":"Intro","chords":"| A |"}]}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("scenes").join("gigtest.scene.json"),
        r#"{"name":"GigRel","entries":[
            {"session":"sessions/dummy.spaph","sheet":"tracks/song.json"}
        ]}"#,
    )
    .unwrap();

    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_spaph"));
    cmd.current_dir(&dir)
        .arg("--config")
        .arg(dir.join("config").join("settings.json"))
        .arg("--working-dir")
        .arg(&dir)
        .arg("--web")
        .arg("--web-port")
        .arg("18247")
        .arg("--osc-port")
        .arg("19247")
        .env("SPAPH_WEB_DIR", web_dir())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let _child = ChildGuard(cmd.spawn().unwrap());
    let mut up = false;
    for _ in 0..100 {
        if std::net::TcpStream::connect(("127.0.0.1", 18247)).is_ok() {
            up = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(up, "web server did not start on port 18247");
    let client = authed_client(&dir);
    let base = "http://127.0.0.1:18247/api/v1";

    let v: Value = client
        .get(format!("{base}/scenes"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["data"].as_array().unwrap().len(), 1, "{v}");
    let scene_id = v["data"][0]["id"].as_str().unwrap().to_string();

    let v: Value = client
        .post(format!("{base}/scenes/{scene_id}/start"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true, "{v}");

    // The scene must still be listed (same id) after starting.
    let v: Value = client
        .get(format!("{base}/scenes"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["data"].as_array().unwrap().len(), 1, "{v}");
    assert_eq!(v["data"][0]["id"], scene_id, "{v}");

    // And opening its entry must still resolve it.
    let v: Value = client
        .post(format!("{base}/scenes/{scene_id}/entries/0/open"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true, "{v}");
    assert!(v["data"]["session_error"].is_null(), "{v}");
    assert!(
        v["data"]["sheet"]["html"]
            .as_str()
            .unwrap()
            .contains("ls-line")
    );
}

/// Engines view: the VNC WebSocket must relay binary frames to the TCP
/// server at the configured loopback port, and the editor endpoint must
/// 404 for unknown plugins.
#[tokio::test]
async fn vnc_proxy_relays_binary_to_loopback() {
    use futures_util::{SinkExt, StreamExt};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());
    let dir = setup_temp("vncproxy");
    write_index(&dir);

    // Stand-in VNC server: echo everything back.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let echo_port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                loop {
                    match stream.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if stream.write_all(&buf[..n]).await.is_err() {
                                break;
                            }
                        }
                    }
                }
            });
        }
    });

    let cfg = json!({
        "plugin_dirs": [],
        "script_dirs": ["scripts"],
        "scene_dirs": ["scenes"],
        "preset_dirs": [],
        "vnc_port": echo_port,
        "defaults": {"audio_output": null}
    });
    std::fs::create_dir_all(dir.join("config")).unwrap();
    std::fs::write(
        dir.join("config").join("settings.json"),
        serde_json::to_string_pretty(&cfg).unwrap(),
    )
    .unwrap();

    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_spaph"));
    cmd.current_dir(&dir)
        .arg("--config")
        .arg(dir.join("config").join("settings.json"))
        .arg("--working-dir")
        .arg(&dir)
        .arg("--web")
        .arg("--web-port")
        .arg("18261")
        .arg("--osc-port")
        .arg("19261")
        .env("SPAPH_WEB_DIR", web_dir())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let _child = ChildGuard(cmd.spawn().unwrap());
    let mut up = false;
    for _ in 0..100 {
        if std::net::TcpStream::connect(("127.0.0.1", 18261)).is_ok() {
            up = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(up, "web server did not start on port 18261");
    let client = authed_client(&dir);
    let base = "http://127.0.0.1:18261/api/v1";

    // Editor endpoint: unknown plugin is a 404.
    let res = client
        .post(format!("{base}/plugins/999999/editor"))
        .json(&json!({ "open": true }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 404);

    // VNC relay: binary round-trips through the loopback echo server.
    let token = fs::read_to_string(dir.join("state").join("web-session-token")).unwrap();
    let request = tokio_tungstenite::tungstenite::client::ClientRequestBuilder::new(
        "ws://127.0.0.1:18261/api/v1/vnc/ws".parse().unwrap(),
    )
    .with_header("Authorization", format!("Bearer {}", token.trim()));
    let (mut ws, _resp) = tokio_tungstenite::connect_async(request).await.unwrap();
    ws.send(tokio_tungstenite::tungstenite::Message::Binary(
        b"hello-vnc".to_vec().into(),
    ))
    .await
    .unwrap();
    let echoed = tokio::time::timeout(Duration::from_secs(5), ws.next())
        .await
        .expect("echo timed out")
        .expect("stream ended")
        .unwrap();
    assert_eq!(
        echoed,
        tokio_tungstenite::tungstenite::Message::Binary(b"hello-vnc".to_vec().into())
    );
}

/// The relay must survive a framebuffer-style flood: a bulk server-side
/// blast (like TightVNC's first full update) followed by echo traffic,
/// with bytes intact in both directions.
#[tokio::test]
async fn vnc_proxy_survives_bulk_flood() {
    use futures_util::{SinkExt, StreamExt};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());
    let dir = setup_temp("vncflood");
    write_index(&dir);

    let pattern: Vec<u8> = (0..(512 * 1024) as u32).map(|i| (i % 251) as u8).collect();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server_pattern = pattern.clone();
    tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            if stream.write_all(&server_pattern).await.is_err() {
                return;
            }
            let mut buf = vec![0u8; 4096];
            loop {
                match stream.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if stream.write_all(&buf[..n]).await.is_err() {
                            break;
                        }
                    }
                }
            }
        }
    });

    let cfg = json!({
        "plugin_dirs": [],
        "script_dirs": ["scripts"],
        "scene_dirs": ["scenes"],
        "preset_dirs": [],
        "vnc_port": port,
        "defaults": {"audio_output": null}
    });
    std::fs::create_dir_all(dir.join("config")).unwrap();
    std::fs::write(
        dir.join("config").join("settings.json"),
        serde_json::to_string_pretty(&cfg).unwrap(),
    )
    .unwrap();

    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_spaph"));
    cmd.current_dir(&dir)
        .arg("--config")
        .arg(dir.join("config").join("settings.json"))
        .arg("--working-dir")
        .arg(&dir)
        .arg("--web")
        .arg("--web-port")
        .arg("18271")
        .arg("--osc-port")
        .arg("19271")
        .env("SPAPH_WEB_DIR", web_dir())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let _child = ChildGuard(cmd.spawn().unwrap());
    let mut up = false;
    for _ in 0..100 {
        if std::net::TcpStream::connect(("127.0.0.1", 18271)).is_ok() {
            up = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(up, "web server did not start on port 18271");

    let token = fs::read_to_string(dir.join("state").join("web-session-token")).unwrap();
    let request = tokio_tungstenite::tungstenite::client::ClientRequestBuilder::new(
        "ws://127.0.0.1:18271/api/v1/vnc/ws".parse().unwrap(),
    )
    .with_header("Authorization", format!("Bearer {}", token.trim()));
    let (mut ws, _resp) = tokio_tungstenite::connect_async(request).await.unwrap();

    let mut received: Vec<u8> = Vec::new();
    let collect = async {
        while received.len() < pattern.len() {
            match ws.next().await {
                Some(Ok(tokio_tungstenite::tungstenite::Message::Binary(data))) => {
                    received.extend_from_slice(&data)
                }
                Some(Ok(_)) => {}
                other => panic!("stream ended early at {} bytes: {other:?}", received.len()),
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(15), collect)
        .await
        .expect("bulk flood timed out");
    assert_eq!(received, pattern, "bulk bytes corrupted in relay");

    // Client->server still works after the flood.
    ws.send(tokio_tungstenite::tungstenite::Message::Binary(
        b"after-flood".to_vec().into(),
    ))
    .await
    .unwrap();
    let echoed = tokio::time::timeout(Duration::from_secs(5), ws.next())
        .await
        .expect("echo timed out")
        .expect("stream ended")
        .unwrap();
    assert_eq!(
        echoed,
        tokio_tungstenite::tungstenite::Message::Binary(b"after-flood".to_vec().into())
    );
}

/// In scene mode, DELETE /plugins/{id} parks the instance in the pool
/// (like console `plugin unload`), so the session can load it again.
#[tokio::test]
async fn web_unload_parks_in_scene_mode() {
    let plugin = "/usr/lib/vst/amsynth_vst.so";
    if !std::path::Path::new(plugin).exists() {
        eprintln!("skipped: {plugin} not installed");
        return;
    }
    let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());
    let dir = setup_temp("scenepark");
    write_config(&dir);
    write_index(&dir);
    std::fs::create_dir_all(dir.join("scenes").join("sessions").join("s1")).unwrap();
    std::fs::write(
        dir.join("scenes")
            .join("sessions")
            .join("s1")
            .join("session.spaph"),
        format!("plugin unload all\nplugin load \"{plugin}\" as tone\n"),
    )
    .unwrap();
    std::fs::write(
        dir.join("scenes").join("test.scene.json"),
        r#"{"name":"ParkTest","entries":["sessions/s1"]}"#,
    )
    .unwrap();
    let _child = spawn_web(&dir, 18281).await;
    let client = authed_client(&dir);
    let base = "http://127.0.0.1:18281/api/v1";

    let v: Value = client
        .get(format!("{base}/scenes"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let scene_id = v["data"][0]["id"].as_str().unwrap().to_string();
    let v: Value = client
        .post(format!("{base}/scenes/{scene_id}/start"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true, "{v}");

    let v: Value = client
        .get(format!("{base}/sessions"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let session = v["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["scenes"] == json!(["ParkTest"]))
        .expect("scene session listed");
    let session_id = session["id"].as_str().unwrap().to_string();

    let v: Value = client
        .post(format!("{base}/sessions/{session_id}/load"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true, "{v}");

    let v: Value = client
        .get(format!("{base}/plugins/loaded"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let tone = v["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["alias"] == "tone")
        .expect("tone loaded");
    let tone_id = tone["id"].as_u64().unwrap();

    // Unload in scene mode parks instead of destroying.
    let v: Value = client
        .delete(format!("{base}/plugins/{tone_id}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["data"]["pooled"], true, "{v}");

    // The parked instance can be loaded again by the same session.
    let v: Value = client
        .post(format!("{base}/sessions/{session_id}/load"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true, "{v}");
}

/// A relative SPAPH_WEB_DIR anchors to the working dir, like every other
/// config-declared path (not to the config folder or the process CWD).
#[tokio::test]
async fn relative_web_dir_env_resolves_from_working_dir() {
    let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());
    let dir = setup_temp("webrel");
    std::fs::create_dir_all(dir.join("config")).unwrap();
    std::fs::write(
        dir.join("config").join("settings.json"),
        r#"{ "defaults": { "audio_output": null } }"#,
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("web")).unwrap();
    std::fs::write(dir.join("web").join("index.html"), "relative-web-ok").unwrap();

    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_spaph"));
    cmd.current_dir(&dir)
        .arg("--config")
        .arg(dir.join("config").join("settings.json"))
        .arg("--working-dir")
        .arg(&dir)
        .arg("--web")
        .arg("--web-port")
        .arg("18283")
        .arg("--osc-port")
        .arg("19283")
        .env("SPAPH_WEB_DIR", "web")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let _child = ChildGuard(cmd.spawn().unwrap());
    let mut up = false;
    for _ in 0..100 {
        if std::net::TcpStream::connect(("127.0.0.1", 18283)).is_ok() {
            up = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(up, "web server did not start on port 18283");
    let body = reqwest::get("http://127.0.0.1:18283/")
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(body.contains("relative-web-ok"), "{body}");
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn backing_tracks_and_transport_contract() {
    let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());
    let dir = setup_temp("backing");
    let backing_dir = dir.join("backing");
    fs::create_dir_all(&backing_dir).unwrap();
    // One second of stereo silence at 44.1 kHz.
    let frames: u32 = 44100;
    let data_len = frames * 4;
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&44100u32.to_le_bytes());
    wav.extend_from_slice(&176400u32.to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.resize(wav.len() + data_len as usize, 0);
    fs::write(backing_dir.join("test-track.wav"), &wav).unwrap();

    let cfg = json!({
        "plugin_dirs": [],
        "script_dirs": [dir.join("scripts").display().to_string()],
        "scene_dirs": [dir.join("scenes").display().to_string()],
        "preset_dirs": [dir.join("presets").display().to_string()],
        // Relative on purpose: must anchor to the working dir (spawn_web passes --working-dir).
        "backing_dir": "backing",
        "defaults": {"audio_output": null}
    });
    let config_dir = dir.join("config");
    fs::create_dir_all(&config_dir).unwrap();
    fs::write(
        config_dir.join("settings.json"),
        serde_json::to_string_pretty(&cfg).unwrap(),
    )
    .unwrap();
    write_index(&dir);
    fs::create_dir_all(dir.join("scenes")).unwrap();
    fs::write(
        dir.join("scenes").join("band.scene.json"),
        r#"{"name":"Band","entries":[{"session":"sessions/warmup.spaph",
            "play_along":["test-track.wav","missing-track.wav"]}]}"#,
    )
    .unwrap();

    let _child = spawn_web(&dir, 18282).await;
    let client = authed_client(&dir);
    let base = "http://127.0.0.1:18282/api/v1";

    // The scene entry exposes its playalong versions with existence flags.
    let v: Value = client
        .get(format!("{base}/scenes"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let play_along = &v["data"][0]["entries"][0]["play_along"];
    assert_eq!(play_along[0]["file"], "test-track.wav");
    assert_eq!(play_along[0]["exists"], true);
    assert_eq!(play_along[1]["file"], "missing-track.wav");
    assert_eq!(play_along[1]["exists"], false);

    let v: Value = client
        .get(format!("{base}/backing/tracks"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["data"].as_array().unwrap().len(), 1);
    assert_eq!(v["data"][0]["file"], "test-track.wav");
    let probed = v["data"][0]["duration_secs"].as_f64().unwrap();
    assert!((probed - 1.0).abs() < 0.01, "probed duration {probed}");

    let v: Value = client
        .get(format!("{base}/backing"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["data"]["dir_configured"], true);
    assert!(v["data"]["file"].is_null());
    assert_eq!(v["data"]["state"], "Stopped");

    let post = |path: &str, body: Value| {
        let client = client.clone();
        let base = base.to_string();
        let path = path.to_string();
        async move {
            client
                .post(format!("{base}/{path}"))
                .json(&body)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap()
        }
    };

    let v: Value = post("backing/load", json!({ "file": "test-track.wav" })).await;
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["data"]["file"], "test-track.wav");
    assert_eq!(v["data"]["state"], "Stopped");
    let loaded = v["data"]["duration_secs"].as_f64().unwrap();
    assert!((loaded - 1.0).abs() < 0.01, "loaded duration {loaded}");

    let v: Value = post("backing/play", json!({})).await;
    assert_eq!(v["data"]["state"], "Playing", "{v}");

    let v: Value = post("backing/gain", json!({ "db": -6.0 })).await;
    assert_eq!(v["ok"], true, "{v}");
    assert!((v["data"]["volume_db"].as_f64().unwrap() + 6.0).abs() < 0.001);

    let v: Value = post("backing/seek", json!({ "position_secs": 0.5 })).await;
    assert_eq!(v["ok"], true, "{v}");

    let v: Value = post("backing/pause", json!({})).await;
    assert_eq!(v["data"]["state"], "Paused", "{v}");

    let v: Value = post("backing/stop", json!({})).await;
    assert_eq!(v["data"]["state"], "Stopped", "{v}");

    // Names escaping the backing folder are rejected.
    let v: Value = post("backing/load", json!({ "file": "../escape.wav" })).await;
    assert_eq!(v["ok"], false, "{v}");

    let v: Value = post("backing/unload", json!({})).await;
    assert_eq!(v["ok"], true, "{v}");
    assert!(v["data"]["file"].is_null());
}

#[tokio::test]
async fn transport_endpoints_contract() {
    let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());
    let dir = setup_temp("transport");
    write_config(&dir);
    write_index(&dir);
    let _child = spawn_web(&dir, 18286).await;
    let client = authed_client(&dir);
    let base = "http://127.0.0.1:18286/api/v1";

    let v: Value = client
        .get(format!("{base}/transport"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["data"]["state"], "Stopped", "{v}");
    assert_eq!(v["data"]["bpm"].as_f64(), Some(120.0), "{v}");
    assert_eq!(v["data"]["time_signature_numerator"], 4, "{v}");
    assert_eq!(v["data"]["time_signature_denominator"], 4, "{v}");
    assert_eq!(v["data"]["position_beats"].as_f64(), Some(0.0), "{v}");

    let post = |path: &'static str| {
        let client = client.clone();
        let base = base.to_string();
        async move {
            client
                .post(format!("{base}/{path}"))
                .send()
                .await
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        }
    };

    let v: Value = post("transport/play").await;
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["data"]["state"], "Playing", "{v}");

    let v: Value = post("transport/pause").await;
    assert_eq!(v["data"]["state"], "Paused", "{v}");

    let v: Value = post("transport/stop").await;
    assert_eq!(v["data"]["state"], "Stopped", "{v}");
    assert_eq!(v["data"]["position_beats"].as_f64(), Some(0.0), "{v}");

    // Tempo and time-signature setters (the web UI slider/combos).
    let post_json = |path: &'static str, body: Value| {
        let client = client.clone();
        let base = base.to_string();
        async move {
            client
                .post(format!("{base}/{path}"))
                .json(&body)
                .send()
                .await
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        }
    };

    let v: Value = post_json("transport/bpm", json!({ "bpm": 140 })).await;
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["data"]["bpm"].as_f64(), Some(140.0), "{v}");

    let v: Value = post_json(
        "transport/time",
        json!({ "numerator": 3, "denominator": 4 }),
    )
    .await;
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["data"]["time_signature_numerator"], 3, "{v}");
    assert_eq!(v["data"]["time_signature_denominator"], 4, "{v}");

    // Both setters are reflected by GET (same state the UI reloads).
    let v: Value = client
        .get(format!("{base}/transport"))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(v["data"]["bpm"].as_f64(), Some(140.0), "{v}");
    assert_eq!(v["data"]["time_signature_numerator"], 3, "{v}");

    // Out-of-range values are rejected and leave the state unchanged.
    let v: Value = post_json("transport/bpm", json!({ "bpm": 0 })).await;
    assert_eq!(v["ok"], false, "{v}");

    let v: Value = post_json(
        "transport/time",
        json!({ "numerator": 4, "denominator": 3 }),
    )
    .await;
    assert_eq!(v["ok"], false, "{v}");

    // The rejected setters left the previously applied state unchanged.
    let v: Value = client
        .get(format!("{base}/transport"))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(v["data"]["bpm"].as_f64(), Some(140.0), "{v}");
    assert_eq!(v["data"]["time_signature_numerator"], 3, "{v}");
    assert_eq!(v["data"]["time_signature_denominator"], 4, "{v}");
}

/// Wait for a `backing.changed` WS event whose `data.file` equals `want`.
async fn wait_backing_file(
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<Value>,
    want: Option<&str>,
) -> Value {
    let collect = async {
        loop {
            let msg = rx.recv().await.expect("event channel closed");
            if msg["type"] == "backing.changed" && msg["data"]["file"] == json!(want) {
                return msg;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(10), collect)
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for backing.changed file={want:?}"))
}

/// Regression test: stopping the playalong and then ending the scene
/// unloads the track server-side (Stopped -> Stopped, so no playback
/// transition fires). Clients must still be told — via a
/// `backing.changed` event with `file: null` — or their cached status
/// keeps claiming the track is loaded and the next session load skips
/// reloading it, failing with "no backing track loaded".
#[tokio::test]
async fn scene_end_after_stop_emits_backing_changed_with_no_file() {
    use futures_util::StreamExt;

    let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());
    let dir = setup_temp("backingunload");
    let backing_dir = dir.join("backing");
    fs::create_dir_all(&backing_dir).unwrap();
    // One second of stereo silence at 44.1 kHz.
    let data_len: u32 = 44100 * 4;
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&44100u32.to_le_bytes());
    wav.extend_from_slice(&176400u32.to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.resize(wav.len() + data_len as usize, 0);
    fs::write(backing_dir.join("test-track.wav"), &wav).unwrap();

    let cfg = json!({
        "plugin_dirs": [],
        "script_dirs": [dir.join("scripts").display().to_string()],
        "scene_dirs": [dir.join("scenes").display().to_string()],
        "preset_dirs": [dir.join("presets").display().to_string()],
        "backing_dir": "backing",
        "defaults": {"audio_output": null}
    });
    let config_dir = dir.join("config");
    fs::create_dir_all(&config_dir).unwrap();
    fs::write(
        config_dir.join("settings.json"),
        serde_json::to_string_pretty(&cfg).unwrap(),
    )
    .unwrap();
    write_index(&dir);
    fs::create_dir_all(dir.join("scenes").join("sessions")).unwrap();
    fs::write(
        dir.join("scenes").join("sessions").join("warmup.spaph"),
        "# spaph: kind=session\n# spaph: name=Warmup\n",
    )
    .unwrap();
    fs::write(
        dir.join("scenes").join("band.scene.json"),
        r#"{"name":"Band","entries":[{"session":"sessions/warmup.spaph",
            "play_along":["test-track.wav"]}]}"#,
    )
    .unwrap();

    let _child = spawn_web(&dir, 18284).await;
    let client = authed_client(&dir);
    let base = "http://127.0.0.1:18284/api/v1";

    let v: Value = client
        .get(format!("{base}/scenes"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let scene_id = v["data"][0]["id"].as_str().unwrap().to_string();

    // Subscribe to the event stream so backing.changed pushes are visible.
    let token = fs::read_to_string(dir.join("state").join("web-session-token")).unwrap();
    let request = tokio_tungstenite::tungstenite::client::ClientRequestBuilder::new(
        "ws://127.0.0.1:18284/api/v1/events".parse().unwrap(),
    )
    .with_header("Authorization", format!("Bearer {}", token.trim()));
    let (ws, _resp) = tokio_tungstenite::connect_async(request).await.unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
    tokio::spawn(async move {
        let mut ws = ws;
        while let Some(Ok(msg)) = ws.next().await {
            if let tokio_tungstenite::tungstenite::Message::Text(t) = msg
                && let Ok(v) = serde_json::from_str::<Value>(&t)
            {
                let _ = tx.send(v);
            }
        }
    });

    let post = |path: &str, body: Value| {
        let client = client.clone();
        let base = base.to_string();
        let path = path.to_string();
        async move {
            client
                .post(format!("{base}/{path}"))
                .json(&body)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap()
        }
    };

    let v: Value = post(&format!("scenes/{scene_id}/start"), json!({})).await;
    assert_eq!(v["ok"], true, "{v}");
    let v: Value = post(&format!("scenes/{scene_id}/entries/0/open"), json!({})).await;
    assert_eq!(v["ok"], true, "{v}");
    assert!(v["data"]["session_error"].is_null(), "{v}");

    // Load the playalong track and stop it: file stays loaded, Stopped.
    let v: Value = post("backing/load", json!({ "file": "test-track.wav" })).await;
    assert_eq!(v["ok"], true, "{v}");
    let v: Value = post("backing/stop", json!({})).await;
    assert_eq!(v["data"]["state"], "Stopped", "{v}");
    assert_eq!(v["data"]["file"], "test-track.wav", "{v}");
    wait_backing_file(&mut rx, Some("test-track.wav")).await;

    // Ending the scene unloads the track server-side; clients must be told.
    let v: Value = post("scenes/end", json!({})).await;
    assert_eq!(v["ok"], true, "{v}");
    let msg = wait_backing_file(&mut rx, None).await;
    assert_eq!(msg["data"]["state"], "Stopped", "{msg}");
}

/// `POST /plugins/scan` rebuilds the plugin index from `plugin_dirs`
/// (the web counterpart of CLI `plugin scan`) and the available list
/// reflects the rescanned entries.
#[tokio::test]
async fn plugin_scan_endpoint_rebuilds_index() {
    let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());
    let dir = setup_temp("pluginscan");
    let plugins = dir.join("plugins");
    fs::create_dir_all(plugins.join("FakeSynth.vst3")).unwrap();
    fs::write(plugins.join("legacy.so"), b"not a real plugin").unwrap();

    let cfg = json!({
        "plugin_dirs": [plugins.display().to_string()],
        "script_dirs": [],
        "scene_dirs": [],
        "preset_dirs": [],
        "defaults": {"audio_output": null}
    });
    let config_dir = dir.join("config");
    fs::create_dir_all(&config_dir).unwrap();
    fs::write(
        config_dir.join("settings.json"),
        serde_json::to_string_pretty(&cfg).unwrap(),
    )
    .unwrap();
    // Seed a stale index; the scan must replace it wholesale.
    write_index(&dir);

    let _child = spawn_web(&dir, 18285).await;
    let client = authed_client(&dir);
    let base = "http://127.0.0.1:18285/api/v1";

    let v: Value = client
        .get(format!("{base}/plugins/available"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let names: Vec<&str> = v["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"ZamComp"), "seeded index: {names:?}");

    let v: Value = client
        .post(format!("{base}/plugins/scan"))
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["data"]["count"], 2, "{v}");
    assert!(v["data"]["warning"].is_null(), "{v}");

    let v: Value = client
        .get(format!("{base}/plugins/available"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let names: Vec<&str> = v["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"FakeSynth"), "{names:?}");
    assert!(names.contains(&"legacy"), "{names:?}");
    assert!(!names.contains(&"ZamComp"), "{names:?}");
}

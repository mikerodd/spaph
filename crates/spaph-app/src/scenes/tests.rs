use super::*;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("spaph_scenes_{}_{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn scan_reads_names_and_entries() {
    let dir = temp_dir("scan");
    std::fs::create_dir_all(dir.join("sessions")).unwrap();
    std::fs::create_dir_all(dir.join("tracks")).unwrap();
    std::fs::write(
        dir.join("sessions").join("warmup.spaph"),
        "# spaph: kind=session\n# spaph: name=Warmup\n",
    )
    .unwrap();
    std::fs::write(dir.join("tracks").join("warmup.json"), "{}").unwrap();
    std::fs::write(
        dir.join("the-spokes.scene.json"),
        r#"{"name":"The Spokes","description":"Rehearsal","entries":[
                "sessions/warmup.spaph",
                {"session":"sessions/missing.spaph","sheet":"tracks/warmup.json",
                 "name":"Warmup (take 2)","notes":"Artist | 120 BPM","status":"Rehearsed"},
                {"sheet":"tracks/gone.json"}
            ]}"#,
    )
    .unwrap();
    std::fs::write(dir.join("not-a-scene.json"), "{}").unwrap();

    let scenes = scan_scenes(&[dir.clone(), dir.clone()]);
    assert_eq!(scenes.len(), 1, "only *.scene.json, deduplicated");
    let scene = &scenes[0];
    assert_eq!(scene.name, "The Spokes");
    assert_eq!(scene.description.as_deref(), Some("Rehearsal"));
    assert!(scene.error.is_none());
    assert_eq!(scene.entries.len(), 3);
    // String shorthand: session only.
    let first = &scene.entries[0];
    assert_eq!(first.session.as_ref().unwrap().name, "Warmup");
    assert!(first.session.as_ref().unwrap().exists);
    assert!(first.sheet.is_none());
    assert_eq!(first.display_name(), "Warmup");
    // Full object entry.
    let second = &scene.entries[1];
    let session = second.session.as_ref().unwrap();
    assert!(!session.exists);
    assert!(second.sheet.as_ref().unwrap().exists);
    assert_eq!(second.notes.as_deref(), Some("Artist | 120 BPM"));
    assert_eq!(second.status.as_deref(), Some("Rehearsed"));
    assert_eq!(second.display_name(), "Warmup (take 2)");
    // Sheet-only entry with a missing file.
    let third = &scene.entries[2];
    assert!(third.session.is_none());
    assert!(!third.sheet.as_ref().unwrap().exists);
    assert_eq!(third.display_name(), "gone");
    // Derived session list skips the sheet-only entry.
    let sessions = scene.sessions();
    assert_eq!(sessions.len(), 2);
    assert_eq!(sessions[0].name, "Warmup");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn play_along_entries_keep_manifest_order() {
    let dir = temp_dir("playalong");
    std::fs::write(
        dir.join("band.scene.json"),
        r#"{"name":"Band","entries":[
                {"session":"sessions/x.spaph",
                 "play_along":["Song - Original.flac","Song - Rehearsal.flac"]},
                {"play_along":["Backing Only.flac"]},
                {"session":"sessions/x.spaph","play_along":"Song.flac"},
                {"session":"sessions/x.spaph","play_along":["Ok.flac",42]}
            ]}"#,
    )
    .unwrap();
    let scenes = scan_scenes(std::slice::from_ref(&dir));
    let scene = &scenes[0];
    assert_eq!(scene.entries.len(), 4);
    assert_eq!(
        scene.entries[0].play_along,
        ["Song - Original.flac", "Song - Rehearsal.flac"]
    );
    assert!(scene.entries[0].error.is_none());
    // A playalong-only entry is valid on its own.
    assert_eq!(scene.entries[1].play_along, ["Backing Only.flac"]);
    assert!(scene.entries[1].error.is_none());
    assert_eq!(scene.entries[1].display_name(), "Backing Only");
    // A bare string is a one-track list.
    assert_eq!(scene.entries[2].play_along, ["Song.flac"]);
    assert!(scene.entries[2].error.is_none());
    // Bad items are reported but good ones are kept.
    assert_eq!(scene.entries[3].play_along, ["Ok.flac"]);
    assert!(scene.entries[3].error.is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn malformed_entries_are_listed_with_errors() {
    let dir = temp_dir("entries");
    std::fs::write(
        dir.join("bad.scene.json"),
        r#"{"name":"Bad","entries":[{"notes":"no session or sheet"},42]}"#,
    )
    .unwrap();
    let scenes = scan_scenes(std::slice::from_ref(&dir));
    assert_eq!(scenes.len(), 1);
    let scene = &scenes[0];
    assert_eq!(scene.entries.len(), 2, "entries are never dropped");
    assert!(scene.entries.iter().all(|e| e.error.is_some()));
    assert!(scene.error.is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn invalid_manifests_are_listed_with_an_error() {
    let dir = temp_dir("invalid");
    std::fs::write(dir.join("broken.scene.json"), "{not json").unwrap();
    std::fs::write(dir.join("nosessions.scene.json"), "{}").unwrap();
    let scenes = scan_scenes(std::slice::from_ref(&dir));
    assert_eq!(scenes.len(), 2);
    assert!(scenes.iter().all(|s| s.error.is_some()));
    let _ = std::fs::remove_dir_all(&dir);
}

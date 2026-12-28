use super::format::*;
use super::parse::*;
use super::*;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("spaph_gig_{}_{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn base64_padding() {
    assert_eq!(base64_encode(b""), "");
    assert_eq!(base64_encode(b"f"), "Zg==");
    assert_eq!(base64_encode(b"fo"), "Zm8=");
    assert_eq!(base64_encode(b"foo"), "Zm9v");
    assert_eq!(base64_encode(b"foob"), "Zm9vYg==");
}

#[test]
fn scanner_preserves_empty_measures() {
    let line = parse_line(&serde_json::json!({
        "label": "Intro", "chords": "| A || || B |"
    }));
    assert_eq!(line.measures.len(), 3);
    assert_eq!(line.measures[0].beats, ["A"]);
    assert!(line.measures[1].beats.is_empty());
    assert_eq!(line.measures[2].beats, ["B"]);
    assert_eq!(line.measures[0].end_bar, BarKind::Double);
}

#[test]
fn scanner_repeat_bars_and_annotations() {
    let line = parse_line(&serde_json::json!({
        "label": "<Verse$>", "chords": "|< NC >| A | % | G |",
        "voltas": "1.,_,2.,_", "beat": "4/4,_,2/4,_"
    }));
    assert_eq!(line.label, "Verse");
    assert_eq!(line.start_bar, BarKind::StartRepeat);
    assert_eq!(line.measures.len(), 4);
    assert_eq!(line.measures[0].end_bar, BarKind::End);
    assert_eq!(line.measures[0].beats, ["NC"]);
    assert_eq!(line.measures[0].volta, "1.");
    assert_eq!(line.measures[0].beat_label, "4/4");
    assert_eq!(line.measures[1].volta, "");
    assert_eq!(line.measures[2].volta, "2.");
    assert_eq!(line.measures[2].beat_label, "2/4");
}

#[test]
fn chord_formatting() {
    assert_eq!(format_chord("A"), "A");
    assert_eq!(format_chord("F#-7"), "F<sup>#-7</sup>");
    assert_eq!(format_chord("Db/Eb"), "D<sup>b</sup>/E<sup>b</sup>");
    assert_eq!(format_chord("NC"), "NC");
}

#[test]
fn render_follows_display_order_and_warns_on_split() {
    let dir = temp_dir("order");
    let sheet = dir.join("song.json");
    std::fs::write(
        &sheet,
        r#"{"display":["structure","split","leadsheet"],
                "structure":{"headers":["A"],"rows":[{"cells":[1]}]},
                "leadsheet":[{"label":"Intro","chords":"| A | B |"}]}"#,
    )
    .unwrap();
    let rendered = render_sheet(&sheet).unwrap();
    assert!(
        rendered.html.find("track-table").unwrap() < rendered.html.find("ls-line").unwrap(),
        "structure must come before leadsheet: {}",
        rendered.html
    );
    assert!(
        rendered
            .warnings
            .iter()
            .any(|w| w.contains("split block is not supported"))
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn render_beats_are_proportional_and_annotated() {
    let dir = temp_dir("beats");
    let sheet = dir.join("song.json");
    std::fs::write(
        &sheet,
        r#"{"display":["leadsheet"],"leadsheet":[
                {"label":"Verse","chords":"| A B C D | E |","voltas":"1.,_","beat":"4/4,_"}]}"#,
    )
    .unwrap();
    let html = render_sheet(&sheet).unwrap().html;
    assert!(html.contains("flex-grow:4"), "{html}");
    assert!(html.contains("flex-grow:1"), "{html}");
    assert!(html.contains("ls-volta"), "{html}");
    assert!(html.contains("ls-time-num"), "{html}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn render_start_bar_repeat_dots_and_time_position() {
    let dir = temp_dir("startbar");
    let sheet = dir.join("song.json");
    std::fs::write(
        &sheet,
        r#"{"display":["leadsheet"],"leadsheet":[
                {"label":"Intro","chords":"|< NC >| A |","voltas":"1.,_","beat":"4/4,_"},
                {"label":"Verse","chords":"| A | B |"}]}"#,
    )
    .unwrap();
    let html = render_sheet(&sheet).unwrap().html;
    // Repeat start is a single bar + start dots, not a double bar.
    assert!(html.contains("start-start-repeat"), "{html}");
    assert!(html.contains("ls-dots-start"), "{html}");
    assert!(!html.contains("bar-start-repeat"), "{html}");
    // Every line gets an opening bar, even a plain single one.
    assert!(html.contains("start-single"), "{html}");
    // The time signature sits left of the barline (`4/4 |:`), before
    // the bordered body; the volta row is inside the body, above the
    // beats, with a matching spacer row below them.
    let time_pos = html.find("ls-time\"").unwrap();
    let body_pos = html.find("ls-body").unwrap();
    let volta_pos = html.find("ls-volta").unwrap();
    assert!(time_pos < body_pos && body_pos < volta_pos, "{html}");
    assert!(html.contains("ls-annot-bottom"), "{html}");

    // Mid-line time change: `… A 2/4 | B …` — the time signature sits
    // after the previous beats but before the shared barline, which is
    // the following body's left border; only the last body draws a
    // right border.
    let sheet2 = dir.join("song2.json");
    std::fs::write(
        &sheet2,
        r#"{"display":["leadsheet"],"leadsheet":[
                {"label":"Solo","chords":"| NC | A |","beat":"2/4,4/4"}]}"#,
    )
    .unwrap();
    let html = render_sheet(&sheet2).unwrap().html;
    let first_beat = html.find("ls-beat").unwrap();
    let first_time = html.find("ls-time\"").unwrap();
    let second_time = html[first_time + 1..].find("ls-time\"").unwrap() + first_time + 1;
    let shared_bar = html[second_time..].find("start-single").unwrap() + second_time;
    assert!(
        first_beat < second_time && second_time < shared_bar,
        "{html}"
    );
    assert_eq!(html.matches("bar-single").count(), 1, "{html}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn inherit_merges_one_level_and_refuses_escape() {
    let dir = temp_dir("inherit");
    std::fs::write(
        dir.join("parent.json"),
        r#"{"display":["structure"],"structure":{"headers":["P"],"rows":[{"cells":["x"]}]}}"#,
    )
    .unwrap();
    let child = dir.join("child.json");
    std::fs::write(
        &child,
        r#"{"inherit":"parent.json","display":["leadsheet"],
                "leadsheet":[{"label":"L","chords":"| A |"}]}"#,
    )
    .unwrap();
    let rendered = render_sheet(&child).unwrap();
    assert!(rendered.html.contains("ls-line"));
    assert!(!rendered.html.contains("track-table"));

    let esc = dir.join("esc.json");
    std::fs::write(&esc, r#"{"inherit":"../secret.json","display":["leadsheet"],"leadsheet":[{"label":"L","chords":"| A |"}]}"#).unwrap();
    let rendered = render_sheet(&esc).unwrap();
    assert!(rendered.html.contains("ls-line"));
    assert!(rendered.warnings.iter().any(|w| w.contains("inherit")));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn images_embedded_and_unsafe_skipped() {
    let dir = temp_dir("images");
    std::fs::create_dir_all(dir.join("imgs")).unwrap();
    std::fs::write(dir.join("imgs").join("riff.svg"), "<svg/>").unwrap();
    std::fs::write(dir.join("imgs").join("notes.txt"), "x").unwrap();
    let sheet = dir.join("song.json");
    std::fs::write(
        &sheet,
        r#"{"display":["images"],"images":[
                {"caption":"riff1","source":"imgs/riff.svg"},
                "../outside.svg","imgs/notes.txt"]}"#,
    )
    .unwrap();
    let rendered = render_sheet(&sheet).unwrap();
    assert!(rendered.html.contains("data:image/svg+xml;base64,"));
    assert!(rendered.html.contains("riff1"));
    assert_eq!(rendered.html.matches("track-image\"").count(), 1);
    assert_eq!(rendered.warnings.len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn invalid_json_is_an_error_with_position() {
    let dir = temp_dir("broken");
    let sheet = dir.join("song.json");
    std::fs::write(&sheet, r#"{"display": ["#).unwrap();
    let err = render_sheet(&sheet).err().unwrap();
    assert!(err.contains("invalid sheet JSON"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

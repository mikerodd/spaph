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
fn render_beats_natural_width_and_annotated() {
    let dir = temp_dir("beats");
    let sheet = dir.join("song.json");
    std::fs::write(
        &sheet,
        r#"{"display":["leadsheet"],"leadsheet":[
                {"label":"Verse","chords":"| A B C D | E |","voltas":"1.,_","beat":"4/4,_"}]}"#,
    )
    .unwrap();
    let html = render_sheet(&sheet).unwrap().html;
    // No justification: measures take their natural width, separated by
    // standalone barline elements (start, between, and end = 3 here).
    assert!(!html.contains("flex-grow"), "{html}");
    assert_eq!(html.matches("ls-barline").count(), 3, "{html}");
    assert!(html.contains("ls-bar-stroke"), "{html}");
    assert!(html.contains("ls-volta"), "{html}");
    assert!(html.contains("ls-beat-time"), "{html}");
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
    // Repeat start is a single stroke followed by its dots; every line
    // gets an opening barline element, even a plain single one.
    let barline = &html[html.find("ls-barline").unwrap()..];
    let stroke = barline.find("ls-bar-stroke").unwrap();
    let dots = barline.find("ls-bar-dots").unwrap();
    assert!(stroke < dots, "{html}");
    assert!(!html.contains("ls-body"), "{html}");
    assert!(!html.contains("ls-annot"), "{html}");
    // The time signature sits left of the barline (`4/4 |:`); the volta
    // sits inline after that barline, before the first chord.
    let time_pos = html.find("ls-beat-time").unwrap();
    let bar_pos = html.find("ls-barline").unwrap();
    let volta_pos = html.find("ls-volta").unwrap();
    let beat_pos = html.find("class=\"ls-beat\"").unwrap();
    assert!(
        time_pos < bar_pos && bar_pos < volta_pos && volta_pos < beat_pos,
        "{html}"
    );

    // Mid-line time change: `… A 2/4 | B …` — the time signature sits
    // after the previous beats but before the shared barline element.
    // Barlines are standalone: start + one per measure end.
    let sheet2 = dir.join("song2.json");
    std::fs::write(
        &sheet2,
        r#"{"display":["leadsheet"],"leadsheet":[
                {"label":"Solo","chords":"| NC | A |","beat":"2/4,4/4"}]}"#,
    )
    .unwrap();
    let html = render_sheet(&sheet2).unwrap().html;
    let times: Vec<usize> = html.match_indices("ls-beat-time").map(|(i, _)| i).collect();
    assert_eq!(times.len(), 2, "{html}");
    let first_beat = html.find(">NC<").unwrap();
    let shared_bar = html[times[1]..].find("ls-barline").unwrap() + times[1];
    assert!(first_beat < times[1] && times[1] < shared_bar, "{html}");
    assert_eq!(html.matches("ls-barline").count(), 3, "{html}");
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

//! Chord formatting and HTML escaping for sheet music.

pub(super) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

pub(super) fn format_note_root(note: &str) -> String {
    // `Db` -> `D<sup>b</sup>`, `F#` -> `F<sup>#</sup>`, plain otherwise.
    let mut chars = note.chars();
    let Some(root) = chars.next().filter(|c| ('A'..='G').contains(c)) else {
        return escape(note);
    };
    let rest: String = chars.collect();
    let (accidental, ext) = match rest.strip_prefix('#') {
        Some(tail) => ("#", tail),
        None => match rest.strip_prefix('b') {
            Some(tail) => ("b", tail),
            None => ("", rest.as_str()),
        },
    };
    if accidental.is_empty() && ext.is_empty() {
        escape(&root.to_string())
    } else {
        format!(
            "{}<sup>{}{}</sup>",
            escape(&root.to_string()),
            escape(accidental),
            escape(ext)
        )
    }
}

pub(super) fn format_chord(chord: &str) -> String {
    let (main, bass) = match chord.split_once('/') {
        Some((main, bass)) => (main, Some(bass)),
        None => (chord, None),
    };
    let formatted = format_note_root(main);
    match bass {
        Some(bass) => format!("{}/{}", formatted, format_note_root(bass)),
        None => formatted,
    }
}

pub(super) fn beat_html(beat: &str) -> String {
    if beat.is_empty() {
        "<div class=\"ls-beat empty\">-</div>".to_string()
    } else if beat == "/" {
        "<div class=\"ls-beat slash\">/</div>".to_string()
    } else {
        format!("<div class=\"ls-beat\">{}</div>", format_chord(beat))
    }
}

pub(super) fn time_fraction_html(label: &str) -> String {
    match label.split_once('/') {
        Some((num, den)) if !num.is_empty() && !den.is_empty() => format!(
            "<div class=\"ls-beat-time\"><span class=\"num\">{}</span><div class=\"bar\"></div><span class=\"num\">{}</span></div>",
            escape(num.trim()),
            escape(den.trim())
        ),
        _ => format!("<div class=\"ls-beat-time\">{}</div>", escape(label)),
    }
}

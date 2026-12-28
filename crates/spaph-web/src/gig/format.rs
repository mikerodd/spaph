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
        "<span class=\"ls-beat ls-empty\">&nbsp;</span>".to_string()
    } else if beat == "/" {
        "<span class=\"ls-beat ls-slash\">/</span>".to_string()
    } else {
        format!("<span class=\"ls-beat\">{}</span>", format_chord(beat))
    }
}

pub(super) fn time_fraction_html(label: &str) -> String {
    match label.split_once('/') {
        Some((num, den)) if !num.is_empty() && !den.is_empty() => format!(
            "<span class=\"ls-time\"><span class=\"ls-time-num\">{}</span><span class=\"ls-time-bar\"></span><span class=\"ls-time-num\">{}</span></span>",
            escape(num.trim()),
            escape(den.trim())
        ),
        _ => format!("<span class=\"ls-time\">{}</span>", escape(label)),
    }
}

//! `spaph --preset-save <jobs.json>`: interactive Zynthian preset migration.
//!
//! Loads each engine once, opens its editor, and saves library masters
//! (`capture_plugin_preset`) as the user selects the equivalent preset in
//! the plugin UI. Resumable: jobs whose master already exists are skipped.
//! `--preset-distribute` copies masters into session slot files and
//! uncomments their load lines; `--preset-dry-run` only lists the jobs.
//! All relative paths anchor to the startup working directory, never the
//! live CWD (plugins may mutate it).

use crate::*;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

/// Sessions migrated by hand (presets already saved there). Distribution
/// must never write into these directories.
pub(crate) const EXCLUDED_SESSIONS: &[&str] = &[
    "addicted-to-love-the-spokes",
    "apparently-nothing",
    "back-on-the-chain-gang-the-spokes",
    "bad-woman-blues",
    "bohemian-like-you",
];

#[derive(Debug, Clone, serde::Deserialize)]
pub(crate) struct PresetSlot {
    pub(crate) session: String,
    pub(crate) alias: String,
    pub(crate) file: String,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub(crate) struct PresetJob {
    pub(crate) kind: String,
    pub(crate) plugin: String,
    pub(crate) preset: String,
    #[serde(default)]
    pub(crate) preset_original: Option<String>,
    #[serde(default)]
    pub(crate) bank: Option<String>,
    pub(crate) capture_name: String,
    #[serde(default)]
    pub(crate) slots: Vec<PresetSlot>,
    #[serde(default)]
    pub(crate) syx_file: Option<String>,
    #[serde(default)]
    pub(crate) syx_slot: Option<u32>,
    #[serde(default)]
    pub(crate) voice_name: Option<String>,
    #[serde(default)]
    pub(crate) sfz_bank_dir: Option<String>,
    #[serde(default)]
    pub(crate) sfz_file: Option<String>,
    #[serde(default)]
    pub(crate) source_file: Option<String>,
    #[serde(default)]
    pub(crate) blocked: Option<String>,
}

fn default_scenes_dir() -> String {
    "scenes".to_string()
}

#[derive(Debug, Clone, serde::Deserialize)]
pub(crate) struct JobsFile {
    #[serde(default)]
    pub(crate) version: u32,
    #[serde(default = "default_scenes_dir")]
    pub(crate) scenes_dir: String,
    pub(crate) jobs: Vec<PresetJob>,
}

fn resolve(rel: &str) -> PathBuf {
    let p = Path::new(rel);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        working_dir().join(p)
    }
}

fn scenes_root(jobs: &JobsFile) -> PathBuf {
    resolve(&jobs.scenes_dir)
}

fn session_slug(slot: &PresetSlot) -> String {
    Path::new(&slot.session)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| slot.session.clone())
}

/// Jobs grouped by plugin path (first-appearance order), each group sorted
/// by bank then preset (Dexed cartridge jobs by slot number).
fn group_jobs(jobs: &[PresetJob]) -> Vec<(String, Vec<&PresetJob>)> {
    let mut groups: Vec<(String, Vec<&PresetJob>)> = Vec::new();
    for job in jobs {
        match groups.iter_mut().find(|(p, _)| p == &job.plugin) {
            Some((_, members)) => members.push(job),
            None => groups.push((job.plugin.clone(), vec![job])),
        }
    }
    for (_, members) in &mut groups {
        if members.iter().all(|j| j.kind == "syx-slot") {
            members.sort_by_key(|j| j.syx_slot.unwrap_or(u32::MAX));
        } else {
            members.sort_by(|a, b| {
                a.bank
                    .cmp(&b.bank)
                    .then_with(|| a.preset.to_lowercase().cmp(&b.preset.to_lowercase()))
            });
        }
    }
    groups
}

/// Find a library master named `capture_name` (`.fxp`/`.vstpreset`, stem
/// compared case-insensitively) inside a plugin preset directory.
pub(crate) fn find_master(dir: &Path, capture_name: &str) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut found = None;
    for e in entries.flatten() {
        let path = e.path();
        let stem_ok = path
            .file_stem()
            .is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case(capture_name));
        let ext_ok = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("fxp") || e.eq_ignore_ascii_case("vstpreset"));
        if path.is_file() && stem_ok && ext_ok {
            found = Some(path);
        }
    }
    found
}

/// Normalise a preset/SFZ name for matching: drop a leading `<digits>_`
/// SFZ numbering, lowercase, non-alphanumerics become single spaces.
fn sfz_slug(name: &str) -> String {
    let digit_end = name
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(name.len());
    let stripped = if digit_end > 0 {
        name[digit_end..]
            .strip_prefix('_')
            .unwrap_or(&name[digit_end..])
    } else {
        name
    };
    let mut out = String::new();
    for c in stripped.chars() {
        if c.is_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out.trim().to_string()
}

/// Collect every `.sfz` below `dir`, recursively (converted banks may nest
/// presets in subdirectories), sorted for deterministic preference.
fn collect_sfz_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_sfz_files(&path, out);
        } else if path
            .extension()
            .and_then(|x| x.to_str())
            .is_some_and(|x| x.eq_ignore_ascii_case("sfz"))
        {
            out.push(path);
        }
    }
}

/// Locate the SFZ file for a preset below a sforzando samples root. The
/// exact `<bank>/<file>` path wins, then slug matches anywhere below the
/// root (recursively), preferring files inside the job's bank folder.
pub(crate) fn find_sfz(
    samples_dir: &Path,
    bank_dir: Option<&str>,
    sfz_file: Option<&str>,
    preset: &str,
) -> Option<PathBuf> {
    if let (Some(dir), Some(file)) = (bank_dir, sfz_file) {
        let candidate = samples_dir.join(dir).join(file);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let wanted = sfz_slug(preset);
    let mut files = Vec::new();
    collect_sfz_files(samples_dir, &mut files);
    files.retain(|p| {
        p.file_stem()
            .is_some_and(|s| sfz_slug(&s.to_string_lossy()) == wanted)
    });
    if let Some(dir) = bank_dir {
        files.sort_by_key(|p| {
            let in_bank = p
                .components()
                .any(|c| c.as_os_str().to_string_lossy().eq_ignore_ascii_case(dir));
            (if in_bank { 0 } else { 1 }, p.clone())
        });
    }
    files.into_iter().next()
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct DistributeReport {
    pub(crate) copied: usize,
    pub(crate) uncommented: usize,
    pub(crate) already_active: usize,
    pub(crate) skipped_excluded: usize,
    pub(crate) errors: Vec<String>,
}

/// Copy one job's master into every slot file and uncomment the matching
/// `# plugin preset load <alias> <file>` line in each `session.spaph`.
/// Excluded (hand-migrated) sessions are never written to.
pub(crate) fn distribute_job(
    job: &PresetJob,
    master: &Path,
    scenes: &Path,
    report: &mut DistributeReport,
) {
    for slot in &job.slots {
        if EXCLUDED_SESSIONS.contains(&session_slug(slot).as_str()) {
            report.skipped_excluded += 1;
            continue;
        }
        let dir = scenes.join(&slot.session);
        let session_file = dir.join("session.spaph");
        let commented = format!("# plugin preset load {} {}", slot.alias, slot.file);
        let active = format!("plugin preset load {} {}", slot.alias, slot.file);
        let text = match std::fs::read_to_string(&session_file) {
            Ok(t) => t,
            Err(e) => {
                report.errors.push(format!(
                    "{}: cannot read {}: {}",
                    slot.session,
                    session_file.display(),
                    e
                ));
                continue;
            }
        };
        let mut saw_commented = false;
        let mut saw_active = false;
        let mut out_lines: Vec<String> = Vec::new();
        for line in text.lines() {
            if line.trim() == commented {
                saw_commented = true;
                out_lines.push(active.clone());
            } else {
                if line.trim() == active {
                    saw_active = true;
                }
                out_lines.push(line.to_string());
            }
        }
        if !saw_commented && !saw_active {
            report.errors.push(format!(
                "{}: load line for {} not found in {}",
                slot.session,
                slot.file,
                session_file.display()
            ));
            continue;
        }
        if let Err(e) = std::fs::create_dir_all(&dir) {
            report.errors.push(format!(
                "{}: cannot create {}: {}",
                slot.session,
                dir.display(),
                e
            ));
            continue;
        }
        let target = dir.join(&slot.file);
        if let Err(e) = std::fs::copy(master, &target) {
            report.errors.push(format!(
                "{}: cannot copy master to {}: {}",
                slot.session,
                target.display(),
                e
            ));
            continue;
        }
        report.copied += 1;
        if saw_commented {
            let mut new_text = out_lines.join("\n");
            if text.ends_with('\n') {
                new_text.push('\n');
            }
            if let Err(e) = std::fs::write(&session_file, new_text) {
                report.errors.push(format!(
                    "{}: cannot write {}: {}",
                    slot.session,
                    session_file.display(),
                    e
                ));
                continue;
            }
            report.uncommented += 1;
        } else {
            report.already_active += 1;
        }
    }
}

fn load_jobs(path: &Path) -> Result<JobsFile, String> {
    let resolved = resolve(&path.to_string_lossy());
    let text = std::fs::read_to_string(&resolved)
        .map_err(|e| format!("cannot read jobs file {}: {}", resolved.display(), e))?;
    let parsed: JobsFile = serde_json::from_str(&text)
        .map_err(|e| format!("cannot parse {}: {}", resolved.display(), e))?;
    if parsed.version != 1 {
        eprintln!(
            "warning: jobs file version {} (expected 1); continuing",
            parsed.version
        );
    }
    Ok(parsed)
}

fn preset_exists(id: u32, capture_name: &str) -> bool {
    match spaph_app::list_plugin_presets(id) {
        Ok(list) => list
            .iter()
            .any(|p| p.name.eq_ignore_ascii_case(capture_name)),
        Err(_) => false,
    }
}

fn dry_run(jobs: &JobsFile) -> i32 {
    let total_slots: usize = jobs.jobs.iter().map(|j| j.slots.len()).sum();
    println!(
        "preset-save dry run: {} jobs, {} slots, scenes_dir={}",
        jobs.jobs.len(),
        total_slots,
        jobs.scenes_dir
    );
    for (plugin, members) in group_jobs(&jobs.jobs) {
        println!("\n== {} ({} jobs)", plugin, members.len());
        for job in members {
            let mut notes = Vec::new();
            if let Some(b) = &job.blocked {
                notes.push(format!("BLOCKED: {}", b));
            }
            match job.kind.as_str() {
                "syx-slot" => {
                    let syx = job.syx_file.as_deref().unwrap_or("?");
                    notes.push(format!(
                        "cartridge {} slot {} ({}){}",
                        syx,
                        job.syx_slot
                            .map(|s| s.to_string())
                            .unwrap_or_else(|| "?".into()),
                        job.voice_name.as_deref().unwrap_or("?"),
                        if resolve(syx).is_file() {
                            ""
                        } else {
                            " [MISSING FILE]"
                        }
                    ));
                }
                "copy-only" => notes.push(match &job.source_file {
                    Some(src) if resolve(src).is_file() => format!("source {}", src),
                    Some(src) => format!("source {} [MISSING FILE]", src),
                    None => "no source file".to_string(),
                }),
                "load-sfz" => notes.push(format!(
                    "samples/ARIAConverted/{}/{}",
                    job.sfz_bank_dir.as_deref().unwrap_or("?"),
                    job.sfz_file.as_deref().unwrap_or("<preset>.sfz")
                )),
                _ => {}
            }
            println!(
                "  [{}] {:?} (bank: {}) -> capture {:?}, {} slot(s){}",
                job.kind,
                job.preset,
                job.bank.as_deref().unwrap_or("-"),
                job.capture_name,
                job.slots.len(),
                if notes.is_empty() {
                    String::new()
                } else {
                    format!(" — {}", notes.join("; "))
                }
            );
        }
    }
    0
}

fn distribute(jobs: &JobsFile) -> i32 {
    let scenes = scenes_root(jobs);
    let mut report = DistributeReport::default();
    let mut missing_masters = 0usize;
    for (plugin, members) in group_jobs(&jobs.jobs) {
        let loaded = match spaph_app::load_plugin(Path::new(&plugin), None, None) {
            Ok(info) => info,
            Err(e) => {
                println!(
                    "error: cannot load {} to resolve its preset folder: {}",
                    plugin, e
                );
                missing_masters += members.len();
                continue;
            }
        };
        let dir = match spaph_app::plugin_preset_dir(loaded.id) {
            Ok(d) => d,
            Err(e) => {
                println!("error: {} ({})", plugin, e);
                let _ = unload_plugin(loaded.id);
                return 1;
            }
        };
        for job in &members {
            match find_master(&dir, &job.capture_name) {
                Some(master) => distribute_job(job, &master, &scenes, &mut report),
                None => {
                    missing_masters += 1;
                    println!(
                        "missing master: {:?} (bank: {}) for {}",
                        job.preset,
                        job.bank.as_deref().unwrap_or("-"),
                        plugin
                    );
                }
            }
        }
        let _ = unload_plugin(loaded.id);
    }
    println!(
        "distribute: {} slot file(s) copied, {} load line(s) uncommented, {} already active, {} skipped (hand-migrated sessions), {} missing master(s)",
        report.copied,
        report.uncommented,
        report.already_active,
        report.skipped_excluded,
        missing_masters
    );
    for e in &report.errors {
        println!("error: {}", e);
    }
    if missing_masters > 0 || !report.errors.is_empty() {
        1
    } else {
        0
    }
}

#[derive(PartialEq)]
enum Answer {
    Save,
    Skip,
    Quit,
}

fn spawn_stdin_reader() -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        let mut locked = stdin.lock();
        let mut line = String::new();
        loop {
            line.clear();
            match locked.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if tx.send(line.clone()).is_err() {
                        break;
                    }
                }
            }
        }
    });
    rx
}

fn wait_answer(rx: &mpsc::Receiver<String>) -> Answer {
    loop {
        pump_editors();
        match rx.recv_timeout(Duration::from_millis(16)) {
            Ok(line) => {
                let answer = line.trim().to_ascii_lowercase();
                match answer.as_str() {
                    "" => return Answer::Save,
                    "s" | "skip" => return Answer::Skip,
                    "q" | "quit" => return Answer::Quit,
                    _ => {
                        println!("  (Enter = save, s = skip, q = quit)");
                        print!("  > ");
                        let _ = std::io::stdout().flush();
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return Answer::Quit,
        }
    }
}

fn interactive(jobs: &JobsFile) -> i32 {
    let rx = spawn_stdin_reader();
    for (plugin, members) in group_jobs(&jobs.jobs) {
        let copy_only_group = members.iter().all(|j| j.kind == "copy-only");
        let loaded = match spaph_app::load_plugin(Path::new(&plugin), None, Some("preset_save")) {
            Ok(info) => info,
            Err(e) => {
                println!("error: cannot load {}: {} (skipping group)", plugin, e);
                continue;
            }
        };
        let id = loaded.id;
        if copy_only_group {
            println!(
                "\n== {} ({}) — copy-only, no editor needed",
                plugin,
                members.len()
            );
        } else {
            println!(
                "\n== {} — \"{}\" ({}) — {} job(s); editor opened",
                plugin,
                loaded.name,
                id,
                members.len()
            );
            apply_editor_action(loaded.editor);
            pump_editors();
        }
        let dir = match spaph_app::plugin_preset_dir(id) {
            Ok(d) => d,
            Err(e) => {
                println!(
                    "error: {} — a preset library root (preset_dirs in spaph.json) is required: {}",
                    plugin, e
                );
                let _ = unload_plugin(id);
                return 1;
            }
        };
        // Canonical SFZ root: the ARIA engine keeps its converted layout
        // under samples/ARIAConverted/. Plain samples/ remains a fallback
        // so banks placed (or already saved from) there keep working.
        let samples_dir = dir.join("samples");
        let aria_samples_dir = samples_dir.join("ARIAConverted");
        println!("  preset library folder: {}", dir.display());

        if members.iter().any(|j| j.kind == "syx-slot")
            && let Some(syx) = members.iter().find_map(|j| j.syx_file.as_deref())
        {
            println!(
                "  Dexed: load cartridge {} in the plugin UI first, then select the slot shown per preset.",
                resolve(syx).display()
            );
        }

        let mut quit = false;
        for job in &members {
            if preset_exists(id, &job.capture_name) {
                println!(
                    "[skip] {:?} already in the library (bank: {})",
                    job.capture_name,
                    job.bank.as_deref().unwrap_or("-")
                );
                continue;
            }
            if job.kind == "copy-only" {
                match &job.source_file {
                    Some(src) => {
                        let src_path = resolve(src);
                        let ext = src_path
                            .extension()
                            .map(|e| e.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "vstpreset".to_string());
                        let dest = dir.join(format!("{}.{}", job.capture_name, ext));
                        match std::fs::create_dir_all(&dir)
                            .and_then(|_| std::fs::copy(&src_path, &dest).map(|_| ()))
                        {
                            Ok(()) => {
                                println!("[copy] {:?} <- {}", job.capture_name, src_path.display())
                            }
                            Err(e) => println!("[error] {:?}: {}", job.preset, e),
                        }
                    }
                    None => println!(
                        "[blocked] {:?}: {} (no source file)",
                        job.preset,
                        job.blocked.as_deref().unwrap_or("missing source")
                    ),
                }
                continue;
            }

            let instruction: String;
            if job.kind == "load-sfz" {
                match find_sfz(
                    &aria_samples_dir,
                    job.sfz_bank_dir.as_deref(),
                    job.sfz_file.as_deref(),
                    &job.preset,
                )
                .or_else(|| {
                    find_sfz(
                        &samples_dir,
                        job.sfz_bank_dir.as_deref(),
                        job.sfz_file.as_deref(),
                        &job.preset,
                    )
                }) {
                    Some(sfz) => {
                        instruction = format!(
                            "load SFZ {} in the sforzando UI, then select preset {:?}",
                            sfz.display(),
                            job.preset
                        );
                    }
                    None => {
                        let expected = aria_samples_dir
                            .join(job.sfz_bank_dir.as_deref().unwrap_or("<bank>_sf2"))
                            .join(job.sfz_file.as_deref().unwrap_or("<preset>.sfz"));
                        println!(
                            "[blocked] {:?} (bank: {}): no SFZ found — expected {} (convert the SF2 bank there, then re-run)",
                            job.preset,
                            job.bank.as_deref().unwrap_or("-"),
                            expected.display()
                        );
                        continue;
                    }
                }
            } else if job.kind == "syx-slot" {
                instruction = format!(
                    "select cartridge slot {} ({:?}) — Zynthian preset {:?} (bank: {})",
                    job.syx_slot
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| "?".into()),
                    job.voice_name.as_deref().unwrap_or("?"),
                    job.preset,
                    job.bank.as_deref().unwrap_or("-")
                );
            } else {
                instruction = format!(
                    "select preset {:?} (bank: {}) in the plugin UI",
                    job.preset,
                    job.bank.as_deref().unwrap_or("-")
                );
            }
            let examples: Vec<String> = job.slots.iter().take(3).map(session_slug).collect();
            println!(
                "\n[next] {:?} (bank: {}) — {}\n  used by: {}{}",
                job.preset,
                job.bank.as_deref().unwrap_or("-"),
                instruction,
                examples.join(", "),
                if job.slots.len() > 3 {
                    format!(" (+{} more)", job.slots.len() - 3)
                } else {
                    String::new()
                }
            );
            if let Some(original) = &job.preset_original {
                println!(
                    "  (session comment says {:?}; the favourite marker is intentionally dropped)",
                    original
                );
            }
            if job.capture_name != job.preset {
                println!("  (saved library name: {:?})", job.capture_name);
            }
            print!("  select it, then Enter = save, s = skip, q = quit > ");
            let _ = std::io::stdout().flush();
            match wait_answer(&rx) {
                Answer::Save => match spaph_app::capture_plugin_preset(id, &job.capture_name) {
                    Ok(entry) => println!("[saved] {}", entry.path.display()),
                    Err(e) => println!("[error] cannot save {:?}: {}", job.capture_name, e),
                },
                Answer::Skip => println!("[skip] {:?}", job.preset),
                Answer::Quit => {
                    println!("quitting — re-run to resume (saved presets are kept)");
                    quit = true;
                    break;
                }
            }
        }
        let _ = unload_plugin(id);
        if quit {
            return 0;
        }
    }
    println!("\ndone — run with --preset-distribute to copy masters into the sessions");
    0
}

/// Entry point for `--preset-save`. Exactly one of `distribute` (copy-only
/// pass) or `dry_run` (list-only) may be combined with the jobs file;
/// otherwise the interactive picking pass runs.
pub(crate) fn run_preset_save(jobs_path: &Path, distribute_only: bool, dry_run_flag: bool) -> i32 {
    let jobs = match load_jobs(jobs_path) {
        Ok(j) => j,
        Err(e) => {
            eprintln!("error: {}", e);
            return 2;
        }
    };
    if dry_run_flag {
        dry_run(&jobs)
    } else if distribute_only {
        distribute(&jobs)
    } else {
        interactive(&jobs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn tempdir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "spaph-preset-save-test-{}-{}",
            tag,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn job(kind: &str, preset: &str, capture: &str, slots: Vec<PresetSlot>) -> PresetJob {
        PresetJob {
            kind: kind.to_string(),
            plugin: "test.dll".to_string(),
            preset: preset.to_string(),
            preset_original: None,
            bank: None,
            capture_name: capture.to_string(),
            slots,
            syx_file: None,
            syx_slot: None,
            voice_name: None,
            sfz_bank_dir: None,
            sfz_file: None,
            source_file: None,
            blocked: None,
        }
    }

    #[test]
    fn distribute_copies_master_and_uncomments() {
        let root = tempdir("distribute");
        let scenes = root.join("scenes");
        let sess = scenes.join("sessions/foo");
        std::fs::create_dir_all(&sess).unwrap();
        std::fs::write(
            sess.join("session.spaph"),
            "# spaph: kind=session\nplugin load \"x.dll\" as foo_chain1\n# plugin preset load foo_chain1 plugin_1.fxp\n# Zynthian preset: Blues\n",
        )
        .unwrap();
        let master = root.join("Blues.fxp");
        std::fs::write(&master, b"state").unwrap();
        let j = job(
            "pick",
            "Blues",
            "Blues",
            vec![PresetSlot {
                session: "sessions/foo".to_string(),
                alias: "foo_chain1".to_string(),
                file: "plugin_1.fxp".to_string(),
            }],
        );
        let mut report = DistributeReport::default();
        distribute_job(&j, &master, &scenes, &mut report);
        assert_eq!(report.copied, 1);
        assert_eq!(report.uncommented, 1);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(std::fs::read(sess.join("plugin_1.fxp")).unwrap(), b"state");
        let text = std::fs::read_to_string(sess.join("session.spaph")).unwrap();
        assert!(
            text.contains("\nplugin preset load foo_chain1 plugin_1.fxp\n"),
            "{}",
            text
        );
        // Idempotent: second run copies again but finds the line active.
        let mut report2 = DistributeReport::default();
        distribute_job(&j, &master, &scenes, &mut report2);
        assert_eq!(report2.copied, 1);
        assert_eq!(report2.already_active, 1);
        assert_eq!(report2.uncommented, 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn distribute_never_writes_hand_migrated_sessions() {
        let root = tempdir("excluded");
        let scenes = root.join("scenes");
        let sess = scenes.join("sessions/bohemian-like-you");
        std::fs::create_dir_all(&sess).unwrap();
        let session_text = "# plugin preset load obxd_chain9 plugin_2.vstpreset\n";
        std::fs::write(sess.join("session.spaph"), session_text).unwrap();
        let master = root.join("Huckleberry.vstpreset");
        std::fs::write(&master, b"state").unwrap();
        let j = job(
            "copy-only",
            "Huckleberry",
            "Huckleberry",
            vec![PresetSlot {
                session: "sessions/bohemian-like-you".to_string(),
                alias: "obxd_chain9".to_string(),
                file: "plugin_2.vstpreset".to_string(),
            }],
        );
        let mut report = DistributeReport::default();
        distribute_job(&j, &master, &scenes, &mut report);
        assert_eq!(report.skipped_excluded, 1);
        assert_eq!(report.copied, 0);
        assert!(!sess.join("plugin_2.vstpreset").exists());
        assert_eq!(
            std::fs::read_to_string(sess.join("session.spaph")).unwrap(),
            session_text
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn find_master_is_case_insensitive_on_stem() {
        let root = tempdir("master");
        std::fs::write(root.join("BRS_Fat sfz  1aS.vstpreset"), b"x").unwrap();
        std::fs::write(root.join("other.fxp"), b"y").unwrap();
        std::fs::create_dir_all(root.join("samples")).unwrap();
        std::fs::write(
            root.join("samples").join("BRS_Fat sfz  1aS.vstpreset"),
            b"z",
        )
        .unwrap();
        assert!(find_master(&root, "brs_fat sfz  1as").is_some());
        assert!(find_master(&root, "missing").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn find_sfz_matches_slug_and_falls_back_across_bank_dirs() {
        let root = tempdir("sfz");
        let samples = root.join("samples");
        let bank = samples.join("FluidPianos_sf2");
        std::fs::create_dir_all(&bank).unwrap();
        std::fs::write(bank.join("007_Bright_Yamaha_Grand.sfz"), b"x").unwrap();
        std::fs::write(bank.join("008_Yamaha_Grand_Piano.sfz"), b"x").unwrap();
        // Exact preferred path wins.
        let hit = find_sfz(
            &samples,
            Some("FluidPianos_sf2"),
            Some("007_Bright_Yamaha_Grand.sfz"),
            "Bright Yamaha Grand",
        );
        assert_eq!(hit, Some(bank.join("007_Bright_Yamaha_Grand.sfz")));
        // Slug match inside the bank folder.
        let hit = find_sfz(
            &samples,
            Some("FluidPianos_sf2"),
            None,
            "Yamaha Grand Piano",
        );
        assert_eq!(hit, Some(bank.join("008_Yamaha_Grand_Piano.sfz")));
        // Unknown bank folder: falls back to scanning other folders.
        let hit = find_sfz(&samples, Some("unknown_sf2"), None, "Bright Yamaha Grand");
        assert_eq!(hit, Some(bank.join("007_Bright_Yamaha_Grand.sfz")));
        assert!(find_sfz(&samples, Some("FluidPianos_sf2"), None, "No Such Preset").is_none());
        // Nested below a bank subdirectory (ARIAConverted-style layout).
        let deep = bank.join("sub").join("deeper");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("009_Flute.sfz"), b"x").unwrap();
        let hit = find_sfz(&samples, Some("FluidPipes_sf2"), None, "Flute");
        assert_eq!(hit, Some(deep.join("009_Flute.sfz")));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sfz_slug_strips_numbering() {
        assert_eq!(sfz_slug("042_Cello"), "cello");
        assert_eq!(sfz_slug("I m Outta Love"), "i m outta love");
        assert_eq!(sfz_slug("000_I_m_Outta_Love"), "i m outta love");
    }

    #[test]
    fn jobs_file_parses_generator_shape() {
        let parsed: JobsFile = serde_json::from_str(
            r#"{"version":1,"scenes_dir":"scenes","jobs":[{"kind":"syx-slot","plugin":"C:/x/Dexed.vst3","preset":"FullTines","bank":"DCDCollection","capture_name":"FullTines","slots":[{"session":"sessions/chupee","alias":"dexed_chain3","file":"plugin_2.vstpreset"}],"syx_file":"preset-sources/dexed/005-set5-required.syx","syx_slot":3,"voice_name":"FullTines"}]}"#,
        )
        .unwrap();
        assert_eq!(parsed.jobs.len(), 1);
        assert_eq!(parsed.jobs[0].syx_slot, Some(3));
        let preset_names: HashSet<&str> = parsed.jobs.iter().map(|j| j.preset.as_str()).collect();
        assert!(preset_names.contains("FullTines"));
    }
}

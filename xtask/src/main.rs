use std::process::{Command, Stdio};

const HELP: &str = "\
Usage: cargo run --package xtask -- <command> [args...]
       cargo xtask <command> [args...]    (with the xtask cargo alias)

Commands:
  check
      Run the CI lint/test gate locally: per-package `cargo fmt --check`,
      `cargo clippy -- -D warnings`, check-arch, and the workspace + web
      test suites. Fails fast on the first failing step.

  check-arch
      Verify crate dependency rules, adapter boundaries and source-level bans.

  docs [--no-open] [cargo doc args...]
      Build the workspace docs including private items, with source-code links to
      definitions, and open them in the browser. --no-open only builds.

      --generate-link-to-definition is still an unstable rustdoc feature: the task
      uses the nightly toolchain when installed, otherwise the current toolchain
      with RUSTC_BOOTSTRAP=1.
";

fn main() {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("check") => check(),
        Some("check-arch") => check_arch(),
        Some("docs") => docs(args.collect()),
        Some("-h" | "--help") | None => print!("{HELP}"),
        Some(other) => {
            eprintln!("xtask: unknown command '{other}'\n\n{HELP}");
            std::process::exit(2);
        }
    }
}

const ENGINE_CRATES: &[&str] = &[
    "spaph-types",
    "spaph-plugin",
    "spaph-midi",
    "spaph-midi-router",
    "spaph-backing",
    "spaph-audio",
    "spaph-config",
];

fn workspace_root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives in the workspace")
        .to_path_buf()
}

/// Normal dependencies a crate must never have. Dev/build dependencies are not
/// checked: test-only clients and tooling are allowed.
fn forbidden_deps(name: &str) -> &'static [&'static str] {
    match name {
        "spaph-app" => &[
            "spaph-cli",
            "spaph-web",
            "axum",
            "tokio",
            "tower-http",
            "rustyline",
            "clap",
        ],
        "spaph-web" => &[
            "spaph-cli",
            "spaph-audio",
            "spaph-midi",
            "spaph-midi-router",
            "spaph-vst2",
            "spaph-vst3",
            "spaph-backing",
            "spaph-osc",
            "spaph-config",
            "spaph-plugin",
            "rustyline",
            "clap",
        ],
        "spaph-cli" => &["axum", "tower-http"],
        _ if ENGINE_CRATES.contains(&name) => &["spaph-app", "spaph-web", "spaph-cli"],
        _ => &[],
    }
}

fn rs_files(dir: &std::path::Path) -> Vec<(std::path::PathBuf, String)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(rs_files(&path));
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs")
            && let Ok(text) = std::fs::read_to_string(&path)
        {
            out.push((path, text));
        }
    }
    out
}

fn scan_banned(dir: &std::path::Path, banned: &[&str], errors: &mut Vec<String>) {
    for (path, text) in rs_files(dir) {
        for (n, line) in text.lines().enumerate() {
            for pattern in banned {
                if line.contains(pattern) {
                    errors.push(format!("{}:{} uses `{}`", path.display(), n + 1, pattern));
                }
            }
        }
    }
}

/// Files in the web adapter that open raw TCP connections (the Engines
/// VNC proxy) must target loopback only: spaph must never become a relay
/// to a configurable or LAN host. File-level rule so multiline connect
/// calls are fine.
fn loopback_violations(files: &[(std::path::PathBuf, String)]) -> Vec<String> {
    files
        .iter()
        .filter(|(_, text)| text.contains("TcpStream::connect") && !text.contains("127.0.0.1"))
        .map(|(path, _)| {
            format!(
                "{}: TcpStream::connect without a 127.0.0.1 loopback target \
                 (the VNC proxy must only ever dial loopback)",
                path.display()
            )
        })
        .collect()
}

fn check_arch() {
    let root = workspace_root();
    let mut errors = Vec::new();

    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let out = Command::new(cargo)
        .current_dir(&root)
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .output()
        .expect("failed to run cargo metadata");
    if !out.status.success() {
        eprintln!(
            "xtask: cargo metadata failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        std::process::exit(1);
    }
    let meta: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("cargo metadata is JSON");
    for pkg in meta["packages"].as_array().into_iter().flatten() {
        let name = pkg["name"].as_str().unwrap_or("");
        let normal: Vec<&str> = pkg["dependencies"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|d| d["kind"].is_null())
            .filter_map(|d| d["name"].as_str())
            .collect();
        for forbidden in forbidden_deps(name) {
            if normal.contains(forbidden) {
                errors.push(format!(
                    "crate `{}` must not depend on `{}`",
                    name, forbidden
                ));
            }
        }
    }

    // The web adapter talks to the app façade, not to engine crates.
    scan_banned(
        &root.join("crates/spaph-web/src"),
        &[
            "spaph_audio::",
            "spaph_midi::",
            "spaph_midi_router::",
            "spaph_vst2::",
            "spaph_vst3::",
            "spaph_backing::",
            "spaph_osc::",
            "spaph_config::",
            "spaph_plugin::",
        ],
        &mut errors,
    );

    // The application layer does not print.
    scan_banned(
        &root.join("crates/spaph-app/src"),
        &["println!(", "eprintln!(", "print!(", "eprint!("],
        &mut errors,
    );

    // Raw events are produced by one module only.
    let emitters: Vec<_> = rs_files(&root.join("crates/spaph-web/src"))
        .into_iter()
        .filter(|(_, text)| text.contains("fn emit("))
        .map(|(path, _)| path)
        .collect();
    if emitters.len() != 1 || !emitters[0].ends_with("events.rs") {
        errors.push(format!(
            "raw event emission must live only in spaph-web/src/events.rs, found {:?}",
            emitters
        ));
    }

    // The session-load bookkeeping has one adapter call site.
    let completions: usize = rs_files(&root.join("crates/spaph-cli/src"))
        .iter()
        .map(|(_, text)| text.matches("complete_session_load(").count())
        .sum();
    if completions != 1 {
        errors.push(format!(
            "complete_session_load must have exactly one caller, found {}",
            completions
        ));
    }

    // The static UI belongs to the web crate.
    if root.join("crates/spaph-cli/web").exists() {
        errors.push("static web assets must not live in spaph-cli".into());
    }
    if !root.join("crates/spaph-web/assets/index.html").is_file() {
        errors.push("spaph-web/assets/index.html is missing".into());
    }

    // The Engines VNC proxy may only dial loopback (see loopback_violations).
    errors.extend(loopback_violations(&rs_files(
        &root.join("crates/spaph-web/src"),
    )));

    if errors.is_empty() {
        println!("architecture check passed");
    } else {
        for error in &errors {
            eprintln!("architecture: {}", error);
        }
        std::process::exit(1);
    }
}

/// Run one cargo command, exiting with its status on failure.
fn run_cargo(args: &[String]) {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    println!("==> cargo {}", args.join(" "));
    let status = Command::new(&cargo)
        .args(args)
        .status()
        .expect("failed to run cargo");
    if !status.success() {
        std::process::exit(status.code().unwrap_or(1));
    }
}

fn strs(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| s.to_string()).collect()
}

/// The CI gate (`.github/workflows/build.yml`, linux job) as one local command:
/// per-package fmt check, clippy with `-D warnings`, check-arch, then tests.
/// The release build/package steps are not repeated; clippy and the test
/// suites already compile everything.
fn check() {
    // `cargo fmt` per package, like CI: formatting `--all` would also walk
    // path-attributed modules in vendored dependency sources.
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let metadata = Command::new(&cargo)
        .args(["metadata", "--no-deps", "--format-version", "1"])
        .output()
        .expect("failed to run cargo metadata");
    if !metadata.status.success() {
        std::process::exit(metadata.status.code().unwrap_or(1));
    }
    let value: serde_json::Value =
        serde_json::from_slice(&metadata.stdout).expect("cargo metadata output is not JSON");
    let mut fmt_args: Vec<String> = Vec::new();
    for package in value["packages"].as_array().expect("metadata has packages") {
        fmt_args.push("-p".into());
        fmt_args.push(
            package["name"]
                .as_str()
                .expect("package has a name")
                .to_string(),
        );
    }
    fmt_args.push("--".into());
    fmt_args.push("--check".into());
    let mut args = vec!["fmt".to_string()];
    args.extend(fmt_args);
    run_cargo(&args);

    run_cargo(&strs(&[
        "clippy",
        "--workspace",
        "--all-targets",
        "--features",
        "spaph-cli/web",
        "--",
        "-D",
        "warnings",
    ]));
    check_arch();
    run_cargo(&strs(&["test", "--workspace"]));
    run_cargo(&strs(&["test", "-p", "spaph-cli", "--features", "web"]));
    println!("all checks passed");
}

/// Build the docs with `--generate-link-to-definition`. The flag is unstable, so it needs
/// either nightly or `RUSTC_BOOTSTRAP=1`; nightly is preferred when it is installed.
fn docs(extra: Vec<String>) {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let nightly = Command::new(&cargo)
        .args(["+nightly", "--version"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);

    let mut args: Vec<String> = Vec::new();
    if nightly {
        args.push("+nightly".into());
    }
    args.extend(["doc".into(), "--document-private-items".into()]);
    if !extra.iter().any(|a| a == "--no-open") {
        args.push("--open".into());
    }
    args.extend(extra.into_iter().filter(|a| a != "--no-open"));

    let mut rustdocflags = String::from("-Zunstable-options --generate-link-to-definition");
    if let Ok(existing) = std::env::var("RUSTDOCFLAGS")
        && !existing.is_empty()
    {
        rustdocflags.push(' ');
        rustdocflags.push_str(&existing);
    }

    let mut cmd = Command::new(&cargo);
    cmd.args(&args).env("RUSTDOCFLAGS", rustdocflags);
    if nightly {
        println!("==> documenting with nightly (source links enabled)");
    } else {
        println!(
            "==> nightly toolchain not found; using the current toolchain with RUSTC_BOOTSTRAP=1"
        );
        println!(
            "    (install it with `rustup toolchain install nightly` to avoid the workaround)"
        );
        cmd.env("RUSTC_BOOTSTRAP", "1");
    }
    println!("==> cargo {}", args.join(" "));

    let status = cmd.status().expect("failed to run cargo");
    if !status.success() {
        std::process::exit(status.code().unwrap_or(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, text: &str) -> (std::path::PathBuf, String) {
        (std::path::PathBuf::from(name), text.to_string())
    }

    #[test]
    fn loopback_connect_is_allowed() {
        let files = vec![file(
            "vnc.rs",
            "let s = TcpStream::connect((\"127.0.0.1\", 5900)).await;",
        )];
        assert!(loopback_violations(&files).is_empty());
    }

    #[test]
    fn lan_connect_is_rejected() {
        let files = vec![file(
            "vnc.rs",
            "let s = TcpStream::connect((\"192.168.1.5\", 5900)).await;",
        )];
        assert_eq!(loopback_violations(&files).len(), 1);
    }

    #[test]
    fn connect_without_loopback_literal_is_rejected() {
        let files = vec![file(
            "vnc.rs",
            "let s = TcpStream::connect((host, port)).await;",
        )];
        assert_eq!(loopback_violations(&files).len(), 1);
    }

    #[test]
    fn multiline_connect_with_loopback_literal_is_allowed() {
        let files = vec![file(
            "vnc.rs",
            "let s = tokio::net::TcpStream::connect((\n    \"127.0.0.1\",\n    5900,\n))\n.await;",
        )];
        assert!(loopback_violations(&files).is_empty());
    }

    #[test]
    fn files_without_connect_are_ignored() {
        let files = vec![
            file("api.rs", "async fn list_scenes() {}"),
            file("gig.rs", "pub fn render_sheet() {}"),
        ];
        assert!(loopback_violations(&files).is_empty());
    }
}

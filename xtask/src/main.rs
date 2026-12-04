use std::process::{Command, Stdio};

const HELP: &str = "\
Usage: cargo run --package xtask -- <command> [args...]
       cargo xtask <command> [args...]    (with the xtask cargo alias)

Commands:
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
        Some("docs") => docs(args.collect()),
        Some("-h" | "--help") | None => print!("{HELP}"),
        Some(other) => {
            eprintln!("xtask: unknown command '{other}'\n\n{HELP}");
            std::process::exit(2);
        }
    }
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
    if let Ok(existing) = std::env::var("RUSTDOCFLAGS") {
        if !existing.is_empty() {
            rustdocflags.push(' ');
            rustdocflags.push_str(&existing);
        }
    }

    let mut cmd = Command::new(&cargo);
    cmd.args(&args).env("RUSTDOCFLAGS", rustdocflags);
    if nightly {
        println!("==> documenting with nightly (source links enabled)");
    } else {
        println!("==> nightly toolchain not found; using the current toolchain with RUSTC_BOOTSTRAP=1");
        println!("    (install it with `rustup toolchain install nightly` to avoid the workaround)");
        cmd.env("RUSTC_BOOTSTRAP", "1");
    }
    println!("==> cargo {}", args.join(" "));

    let status = cmd.status().expect("failed to run cargo");
    if !status.success() {
        std::process::exit(status.code().unwrap_or(1));
    }
}

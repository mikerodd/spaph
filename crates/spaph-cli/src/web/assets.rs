//! Static web client asset location.

fn resolve_relative(base: Option<&std::path::Path>, path: &std::path::Path) -> std::path::PathBuf {
    if path.is_absolute() {
        return path.to_path_buf();
    }
    match base {
        Some(base) => base.join(path),
        None => path.to_path_buf(),
    }
}

pub(super) fn web_dir() -> std::path::PathBuf {
    if let Ok(dir) = std::env::var("SPAPH_WEB_DIR") {
        return std::path::PathBuf::from(dir);
    }

    let config_dir = spaph_app::config_dir();
    if let Ok(cfg) = spaph_app::config().read() {
        if let Some(dir) = &cfg.web_dir {
            return resolve_relative(config_dir.as_deref(), dir);
        }
    }

    let exe_web = spaph_app::exe_dir().join("web");
    if exe_web.is_dir() {
        return exe_web;
    }

    // Development fallback when running from the source tree (`cargo run`).
    let manifest_web = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("web");
    if manifest_web.is_dir() {
        return manifest_web;
    }

    exe_web
}


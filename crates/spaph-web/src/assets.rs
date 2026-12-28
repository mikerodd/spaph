//! Static web client asset location.

pub(super) fn web_dir() -> std::path::PathBuf {
    if let Ok(dir) = std::env::var("SPAPH_WEB_DIR") {
        return spaph_app::resolve_working_path(std::path::Path::new(&dir));
    }

    if let Ok(cfg) = spaph_app::config().read()
        && let Some(dir) = &cfg.web_dir
    {
        return spaph_app::resolve_working_path(dir);
    }

    let exe_web = spaph_app::exe_dir().join("web");
    if exe_web.is_dir() {
        return exe_web;
    }

    // Development fallback when running from the source tree (`cargo run`).
    let manifest_web = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets");
    if manifest_web.is_dir() {
        return manifest_web;
    }

    exe_web
}

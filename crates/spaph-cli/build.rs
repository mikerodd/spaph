fn main() {
    // Build number provided by the GitHub Actions workflow (SPAPH_BUILD_NUMBER).
    // When unset (local builds), the binary reports "Debug build".
    if let Ok(build) = std::env::var("SPAPH_BUILD_NUMBER") {
        let build = build.trim();
        if !build.is_empty() {
            println!("cargo:rustc-env=SPAPH_BUILD_NUMBER={}", build);
        }
    }
    println!("cargo:rerun-if-env-changed=SPAPH_BUILD_NUMBER");
    println!("cargo:rerun-if-env-changed=GITHUB_RUN_NUMBER");
}

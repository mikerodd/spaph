# GitHub Pages site

This directory contains the Jekyll site published to GitHub Pages.

- `_config.yml` configures the Dinky theme.
- `index.md` is the landing page.
- `rustdoc/` holds the generated Rust API documentation (populated by the
  `Pages` workflow from `cargo doc` output).

The site is deployed by `.github/workflows/pages.yml`. To enable it, set the
repository's Pages source to "GitHub Actions" in the repository settings.
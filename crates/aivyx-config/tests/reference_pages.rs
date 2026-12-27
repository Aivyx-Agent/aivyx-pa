//! The configuration and tools pages of the manual are the ones the code
//! gives. After a change to a setting or a tool, write them again with
//!
//!     UPDATE_REFERENCE_PAGES=1 cargo test -p aivyx-config --test reference_pages
//!
//! The words that aren't in the code are in `docs/reference-pages/`.

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn check(page: Result<String, String>, file: &str) {
    let done = page.and_then(|page| aivyx_refdoc::check_or_write(&root().join(file), &page));
    if let Err(problem) = done {
        panic!("{problem}");
    }
}

#[test]
fn the_configuration_page_is_up_to_date() {
    let words = include_str!("../../../docs/reference-pages/config.toml");
    check(aivyx_refdoc::config_page(&root(), words), "docs/manual/reference/02-configuration.md");
}

#[test]
fn the_tools_page_is_up_to_date() {
    let words = include_str!("../../../docs/reference-pages/tools.toml");
    check(aivyx_refdoc::tools_page(&root(), words), "docs/manual/reference/03-tools.md");
}

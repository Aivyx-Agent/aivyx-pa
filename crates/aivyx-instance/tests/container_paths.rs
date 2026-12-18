//! The container image keeps every piece of pa's state on a declared volume.
//!
//! Before 2.3.2 the image declared only `/root/.aivyx-pa`, while the data
//! dir (`~/.local/share/aivyx-pa`: Matrix E2EE state, Proton and Signal
//! state, the federation identity, the KV-cache index, the socket) and the
//! config dir (`~/.config/aivyx-pa`: `card-unlock.toml`) lived in the
//! container's own layer and were lost whenever it was recreated, and so
//! were generated images (`home_data_dir()/vision`, always home-based).
//! This test resolves the default instance's paths from the Dockerfile's
//! `ENV` lines, follows the `ln -s` links its `RUN` lines make, and checks
//! that each one sits under a `VOLUME`.

use std::path::{Path, PathBuf};

use aivyx_instance::{BaseDirs, InstanceName, InstancePaths};

/// `ENV KEY=value` lines (one assignment per line, as the Dockerfile uses).
fn env_value(dockerfile: &str, key: &str) -> Option<PathBuf> {
    dockerfile.lines().find_map(|l| {
        let rest = l.trim().strip_prefix("ENV ")?;
        let (k, v) = rest.split_once('=')?;
        (k.trim() == key).then(|| PathBuf::from(v.trim().trim_matches('"')))
    })
}

/// Every path in `VOLUME ["a", "b"]` lines.
fn volumes(dockerfile: &str) -> Vec<PathBuf> {
    dockerfile
        .lines()
        .filter_map(|l| l.trim().strip_prefix("VOLUME "))
        .flat_map(|list| {
            list.trim()
                .trim_start_matches('[')
                .trim_end_matches(']')
                .split(',')
                .map(|p| PathBuf::from(p.trim().trim_matches('"')))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// `ln -s TARGET LINK` pairs from `RUN` lines (`&&`-chained or not).
fn symlinks(dockerfile: &str) -> Vec<(PathBuf, PathBuf)> {
    dockerfile
        .split("&&")
        .flat_map(|chunk| chunk.lines())
        .filter_map(|l| {
            let l = l.trim().trim_start_matches("RUN ").trim();
            let mut words = l.strip_prefix("ln -s")?.split_whitespace();
            let target = words.find(|w| !w.starts_with('-'))?;
            let link = words.next()?;
            Some((PathBuf::from(target), PathBuf::from(link)))
        })
        .collect()
}

/// `path` with a symlinked prefix replaced by its target.
fn resolve(path: &Path, links: &[(PathBuf, PathBuf)]) -> PathBuf {
    for (target, link) in links {
        if let Ok(rest) = path.strip_prefix(link) {
            return target.join(rest);
        }
    }
    path.to_path_buf()
}

fn on_a_volume(path: &Path, volumes: &[PathBuf]) -> bool {
    volumes.iter().any(|v| path.starts_with(v))
}

#[test]
fn image_keeps_data_and_config_dirs_on_a_volume() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dockerfile = std::fs::read_to_string(root.join("Dockerfile")).expect("read Dockerfile");
    let vols = volumes(&dockerfile);
    let links = symlinks(&dockerfile);
    assert!(!vols.is_empty(), "the Dockerfile declares no VOLUME");

    let dirs = BaseDirs {
        home: env_value(&dockerfile, "HOME"),
        xdg_config_home: env_value(&dockerfile, "XDG_CONFIG_HOME"),
        xdg_data_home: env_value(&dockerfile, "XDG_DATA_HOME"),
        xdg_runtime_dir: env_value(&dockerfile, "XDG_RUNTIME_DIR"),
    };
    let paths = InstancePaths::new(InstanceName::default_instance(), dirs);

    for (what, p) in [
        ("data dir", paths.data_dir()),
        ("config dir", paths.config_dir()),
        ("card unlock file", paths.card_unlock_file()),
        ("vision output", paths.home_data_dir().map(|d| d.join("vision"))),
    ] {
        let p = resolve(&p.unwrap_or_else(|| panic!("{what}: no path")), &links);
        assert!(
            on_a_volume(&p, &vols),
            "{what} {} is not on a declared VOLUME {vols:?}: it would be lost when the \
             container is recreated",
            p.display()
        );
    }
}

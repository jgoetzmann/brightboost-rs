//! No `.env*` file is tracked, except `*.example` templates (SECURITY.md, #754).

use std::{path::Path, process::Command};

fn offenders<'a>(tracked: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    tracked
        .filter(|path| {
            let name = path.rsplit('/').next().unwrap_or(path);
            name.starts_with(".env") && !name.ends_with(".example")
        })
        .collect()
}

#[test]
fn no_env_file_is_tracked() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = Command::new("git")
        .arg("ls-files")
        .current_dir(root)
        .output()
        .expect("git ls-files runs in a checkout");
    assert!(out.status.success(), "git ls-files failed");
    let listing = String::from_utf8(out.stdout).expect("paths are UTF-8");
    assert!(
        listing.lines().count() > 100,
        "git listed too few files to judge"
    );
    assert_eq!(offenders(listing.lines()), Vec::<&str>::new());
}

#[test]
fn a_planted_env_file_is_reported() {
    let planted = [
        ".env.example",
        "backend/.env.example",
        "src/env.ts",
        ".env",
        "backend/.env.production",
    ];
    assert_eq!(
        offenders(planted.into_iter()),
        [".env", "backend/.env.production"]
    );
}

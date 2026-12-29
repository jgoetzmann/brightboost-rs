//! The Node server that ours is compared with, built from the last commit that has it.
use std::{
    collections::BTreeMap,
    fs::{self, File},
    path::{Path, PathBuf},
    process::Command,
};

use brightboost_parity::{Result, ledger::node_binary, postgres::run};

use crate::args::Args;

/// That commit, which is to carry the tag `node-final`. The hash finds it with or without the tag, and
/// cannot move. `--node-ref` or `BB_NODE_REF` names another.
const NODE_FINAL: &str = "78ffae6b70bf6528e0b8485bf9e6a09b8bd29d0a";
/// Below the root. A folder of files without a `.git`, so that a cache can hold it.
const FOLDER: &str = "target/node-final";
/// Holds the commit, and is written last: without it the build did not finish.
const BUILT: &str = ".built";
/// What the server is built from. Its packages are `backend`'s own.
const SOURCES: [&str; 5] = ["backend", "prisma", "scripts", "shared", "package.json"];
const FULL_HASH: usize = 40;

pub const OPTIONS: &[&str] = &["node-root", "node-ref", "commit"];

/// Where `backend/dist` is: `--node-root`, or a build of that commit, made when it is not there.
pub fn root(args: &Args) -> Result<PathBuf> {
    match args.or_env("node-root", "BB_NODE_ROOT", "").as_str() {
        "" => built(&crate::root()?, &reference(args)),
        given => Ok(fs::canonicalize(given).map_err(|e| format!("{given}: {e}"))?),
    }
}

/// The hash of every file of a commit: the one the first word names, or the last with Node.
pub fn tree(args: &Args) -> Result<(String, BTreeMap<String, String>)> {
    let name = args
        .words
        .first()
        .map_or_else(|| reference(args), String::clone);
    let root = crate::root()?;
    let list = git(
        &root,
        &["ls-tree", "-r", "-z", "--full-tree", &commit(&root, &name)?],
    )?;
    let files = list.split('\0').filter_map(|line| {
        let (about, file) = line.split_once('\t')?;
        Some((file.to_owned(), about.split(' ').nth(2)?.to_owned()))
    });
    Ok((name, files.collect()))
}

fn reference(args: &Args) -> String {
    let given = args.or_env("node-ref", "BB_NODE_REF", "");
    if given.is_empty() {
        NODE_FINAL.to_owned()
    } else {
        given
    }
}

/// `cargo bright node`: prints where the build is, or with `--commit` which one it would be.
pub fn node(args: &Args) -> Result<bool> {
    if args.has("commit") {
        println!("{}", commit(&crate::root()?, &reference(args))?);
    } else {
        println!("{}", root(args)?.display());
    }
    Ok(true)
}

fn git(repository: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(repository)
        .output()
        .map_err(|e| format!("git: {e}"))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        return Err(format!("git {}: {}", args.join(" "), why.trim()).into());
    }
    Ok(String::from_utf8(out.stdout)?.trim().to_owned())
}

/// The hash of the commit. One that this clone does not have, as a shallow one, is fetched.
fn commit(repository: &Path, name: &str) -> Result<String> {
    let peeled = format!("{name}^{{commit}}");
    let known = ["rev-parse", "--verify", "--quiet", &peeled];
    if let Ok(found) = git(repository, &known) {
        return Ok(found);
    }
    let is_hash = name.len() == FULL_HASH && name.bytes().all(|b| b.is_ascii_hexdigit());
    let wanted = if is_hash {
        name.to_owned()
    } else {
        format!("refs/tags/{name}:refs/tags/{name}")
    };
    git(
        repository,
        &["fetch", "--quiet", "--depth=1", "origin", &wanted],
    )
    .map_err(|e| {
        format!(
            "the Node server is built from `{name}`, which is neither here nor on origin ({e}). \
             --node-ref names another commit, --node-root a build"
        )
    })?;
    git(repository, &known)
}

fn built(repository: &Path, name: &str) -> Result<PathBuf> {
    let commit = commit(repository, name)?;
    let folder = repository.join(FOLDER);
    fs::create_dir_all(repository.join("target"))?;
    // Two commands that start together build it once.
    let lock = File::create(folder.with_extension("lock"))?;
    lock.lock()?;
    if fs::read_to_string(folder.join(BUILT)).is_ok_and(|of| of == commit) {
        return Ok(folder);
    }
    eprintln!(
        "building the Node server of {name} ({commit}) in {FOLDER}; it takes a minute or two"
    );
    if folder.exists() {
        fs::remove_dir_all(&folder)?;
    }
    fs::create_dir_all(&folder)?;
    let archive = folder.join("sources.tar");
    let output = format!("--output={}", archive.display());
    git(
        repository,
        &[&["archive", &output, &commit, "--"], &SOURCES[..]].concat(),
    )?;
    run(Command::new("tar")
        .args(["-xf", "sources.tar"])
        .current_dir(&folder))?;
    fs::remove_file(archive)?;

    // The schema and the scripts of the root use the packages of `backend`. This has to be there
    // before the build: a Prisma that finds no client beside its schema installs everything the root
    // package.json names, in whatever version is the latest.
    std::os::unix::fs::symlink("backend/node_modules", folder.join("node_modules"))?;

    // npm runs whichever `node` comes first on the path.
    let mut path = node_binary()?
        .parent()
        .map_or_else(Default::default, |p| p.as_os_str().to_owned());
    if !path.is_empty() {
        path.push(":");
    }
    path.push(std::env::var_os("PATH").unwrap_or_default());
    let steps: [&[&str]; 2] = [
        &["ci", "--no-audit", "--no-fund"],
        &["run", "build:railway"],
    ];
    for step in steps {
        run(Command::new("npm")
            .args(step)
            .current_dir(folder.join("backend"))
            .env("PATH", &path))?;
    }
    fs::write(folder.join(BUILT), commit)?;
    Ok(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A repository with two commits, the first one tagged, and a shallow clone that has neither the
    /// tag nor the commit.
    #[test]
    fn a_tag_and_a_commit_are_found_and_fetched_when_they_are_missing() {
        let dir = std::env::temp_dir().join(format!("node-ref-{}", std::process::id()));
        let (origin, clone) = (dir.join("origin"), dir.join("clone"));
        fs::create_dir_all(&origin).unwrap();
        let there = |args: &[&str]| git(&origin, args).unwrap();
        let commits = [
            "-c",
            "user.name=x",
            "-c",
            "user.email=x@x.invalid",
            "commit",
        ];
        let empty = ["--quiet", "--allow-empty", "--no-verify", "-m", "x"];
        there(&["init", "--quiet"]);
        there(&[&commits[..], &empty[..]].concat());
        there(&["tag", "node-final"]);
        let tagged = there(&["rev-parse", "HEAD"]);
        there(&[&commits[..], &empty[..]].concat());
        let from = format!("file://{}", origin.display());
        let to = clone.display().to_string();
        there(&["clone", "--quiet", "--depth=1", "--no-tags", &from, &to]);

        assert!(git(&clone, &["cat-file", "-e", &tagged]).is_err());
        assert_eq!(commit(&clone, "node-final").unwrap(), tagged);
        assert_eq!(commit(&clone, &tagged).unwrap(), tagged);
        let missing = commit(&clone, "no-such-tag").unwrap_err().to_string();
        fs::remove_dir_all(&dir).unwrap();
        assert!(missing.contains("neither here nor on origin"), "{missing}");
    }
}

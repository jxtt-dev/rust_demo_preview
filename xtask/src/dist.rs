//! `cargo xtask dist`: build the release zip.
//!
//! The zip holds the launcher, the command-line tool, the built viewer, the public documents,
//! and the empty `demos/`, `output/`, and `maps/` folders. The file list is built once as a
//! manifest, written straight into the zip, and then checked against the zip that was written.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, BufWriter};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail, ensure};
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const EXECUTABLES: [&str; 2] = ["RustDemoPreview.exe", "rdp-cli.exe"];
const DOCUMENTS: [&str; 10] = [
    "README.md",
    "LICENSE",
    "CONTRIBUTING.md",
    "docs/cli.md",
    "docs/dem-format.md",
    "docs/replay-format.md",
    "docs/map-format.md",
    "docs/game-files.md",
    "docs/live-playback.md",
    "docs/rustpack-format.md",
];
const EMPTY_DIRS: [&str; 3] = ["demos", "output", "maps"];
const VIEWER_DIST: &str = "demo_viewer/dist";

/// One file in the zip: where it comes from and its path inside the zip.
struct Entry {
    source: PathBuf,
    name: String,
}

pub(crate) fn run(root: &Path) -> Result<()> {
    let viewer = root.join("demo_viewer");
    let assets = viewer.join("public").join("assets");
    ensure!(
        !assets.exists(),
        "remove {} before you build the release zip: Vite copies public\\ into dist\\",
        assets.display()
    );

    progress("Building the viewer...");
    run_command(
        Command::new(npm())
            .args(["ci", "--no-audit", "--no-fund"])
            .current_dir(&viewer),
    )?;
    run_command(
        Command::new(npm())
            .args(["run", "build"])
            .current_dir(&viewer),
    )?;

    progress("Building the launcher and the command-line tool...");
    let mut build = Command::new(cargo());
    build
        .args(["build", "--release", "--locked"])
        .args(["-p", "demo_parser_launcher", "-p", "demo_parser_cli"])
        .current_dir(root);
    apply_path_remapping(&mut build, root);
    run_command(&mut build)?;

    let entries = manifest(root)?;
    let package_dir = root.join("target").join("package");
    fs::create_dir_all(&package_dir)?;
    let zip_path = package_dir.join(format!("RustDemoPreview-{}.zip", env!("CARGO_PKG_VERSION")));

    progress(&format!("Writing {}...", zip_path.display()));
    write_zip(&zip_path, &entries)?;

    let archive = ZipArchive::new(File::open(&zip_path)?)?;
    let names: Vec<&str> = archive.file_names().collect();
    check_layout(&names)?;

    progress(&format!("Release zip: {}", zip_path.display()));
    Ok(())
}

/// List every file of the zip in a stable order.
fn manifest(root: &Path) -> Result<Vec<Entry>> {
    let release = root.join("target").join("release");
    let mut entries: Vec<Entry> = EXECUTABLES
        .iter()
        .map(|exe| Entry {
            source: release.join(exe),
            name: (*exe).to_owned(),
        })
        .chain(DOCUMENTS.iter().map(|doc| Entry {
            source: root.join(doc),
            name: (*doc).to_owned(),
        }))
        .collect();

    let dist = root.join(VIEWER_DIST);
    for item in WalkDir::new(&dist).sort_by_file_name() {
        let item = item.with_context(|| format!("cannot read {}", dist.display()))?;
        if item.file_type().is_file() {
            let relative = item.path().strip_prefix(root)?;
            let name = relative
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            entries.push(Entry {
                source: item.into_path(),
                name,
            });
        }
    }
    Ok(entries)
}

fn write_zip(path: &Path, entries: &[Entry]) -> Result<()> {
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut zip = ZipWriter::new(BufWriter::new(File::create(path)?));
    for entry in entries {
        let mut source = File::open(&entry.source)
            .with_context(|| format!("cannot open {}", entry.source.display()))?;
        zip.start_file(entry.name.as_str(), options)?;
        io::copy(&mut source, &mut zip)?;
    }
    for dir in EMPTY_DIRS {
        zip.add_directory(dir, options)?;
    }
    zip.finish()?;
    Ok(())
}

/// Check the names in the written zip. The zip must hold every expected file and folder, no
/// model files, no other top-level items, and empty `demos/`, `output/`, and `maps/` folders.
fn check_layout(names: &[&str]) -> Result<()> {
    let allowed: BTreeSet<&str> = EXECUTABLES
        .iter()
        .chain(&DOCUMENTS)
        .map(|path| top_level(path))
        .chain(EMPTY_DIRS)
        .chain(["demo_viewer"])
        .collect();

    for name in names {
        ensure!(
            !Path::new(name)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("glb")),
            "the zip holds a model file: {name}"
        );
        let top = top_level(name);
        ensure!(
            allowed.contains(top),
            "the zip has an extra top-level item: {top}"
        );
        if let Some(dir) = EMPTY_DIRS.iter().find(|dir| top == **dir) {
            ensure!(
                name.strip_prefix(dir) == Some("/"),
                "the folder {dir}/ must be empty, but the zip holds {name}"
            );
        }
    }
    let index = format!("{VIEWER_DIST}/index.html");
    for file in EXECUTABLES
        .iter()
        .chain(&DOCUMENTS)
        .chain([&index.as_str()])
    {
        ensure!(names.contains(file), "the zip is missing a file: {file}");
    }
    for dir in EMPTY_DIRS {
        let name = format!("{dir}/");
        ensure!(
            names.contains(&name.as_str()),
            "the zip is missing a folder: {name}"
        );
    }
    Ok(())
}

fn top_level(name: &str) -> &str {
    name.split('/').next().unwrap_or(name)
}

fn run_command(command: &mut Command) -> Result<()> {
    let status = command
        .status()
        .with_context(|| format!("cannot start {}", command.get_program().display()))?;
    if !status.success() {
        bail!("{} failed with {status}", command.get_program().display());
    }
    Ok(())
}

/// Strip local user and workspace paths from compiled release binaries.
fn apply_path_remapping(command: &mut Command, root: &Path) {
    let cargo_home = std::env::var_os("CARGO_HOME").map(PathBuf::from);
    let user_home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);
    let pairs = remap_pairs(root, cargo_home.as_deref(), user_home.as_deref());

    let encoded = encode_rustflags(
        std::env::var("CARGO_ENCODED_RUSTFLAGS").ok().as_deref(),
        std::env::var("RUSTFLAGS").ok().as_deref(),
        &pairs,
    );
    command.env_remove("RUSTFLAGS");
    command.env("CARGO_ENCODED_RUSTFLAGS", encoded);

    if cfg!(windows) {
        let cflags = msvc_trimfile_cflags(std::env::var("CFLAGS").ok().as_deref(), &pairs);
        command.env("CFLAGS", cflags);
    }
}

/// Ordered `(local_prefix, replacement)` pairs used to scrub host paths.
fn remap_pairs(
    root: &Path,
    cargo_home: Option<&Path>,
    user_home: Option<&Path>,
) -> Vec<(PathBuf, &'static str)> {
    let mut pairs = Vec::with_capacity(3);
    if let Some(cargo_dir) = cargo_home
        .map(Path::to_path_buf)
        .or_else(|| user_home.map(|home| home.join(".cargo")))
    {
        pairs.push((cargo_dir, "/cargo"));
    }
    pairs.push((root.to_path_buf(), "/src"));
    if let Some(home) = user_home {
        pairs.push((home.to_path_buf(), "/user"));
    }
    pairs
}

fn encode_rustflags(
    existing_encoded: Option<&str>,
    existing_rustflags: Option<&str>,
    pairs: &[(PathBuf, &str)],
) -> String {
    let mut flags: Vec<String> = if let Some(encoded) = existing_encoded {
        encoded
            .split('\x1f')
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect()
    } else if let Some(raw) = existing_rustflags {
        raw.split_whitespace().map(str::to_owned).collect()
    } else {
        Vec::new()
    };
    for (prefix, target) in pairs {
        flags.push(format!("--remap-path-prefix={}={target}", prefix.display()));
    }
    flags.join("\x1f")
}

fn msvc_trimfile_cflags(existing_cflags: Option<&str>, pairs: &[(PathBuf, &str)]) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(existing) = existing_cflags.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(existing.to_owned());
    }
    for (prefix, _) in pairs {
        let text = prefix.display().to_string();
        let trimmed = text.trim_end_matches(['\\', '/']);
        let flag = format!("/d1trimfile:{trimmed}\\");
        if flag.contains(char::is_whitespace) {
            parts.push(format!("\"{flag}\""));
        } else {
            parts.push(flag);
        }
    }
    parts.join(" ")
}

/// The cargo that runs this task, as the xtask convention advises.
fn cargo() -> String {
    std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned())
}

/// On Windows, npm is a `.cmd` shim that `Command` does not find by the bare name.
fn npm() -> &'static str {
    if cfg!(windows) { "npm.cmd" } else { "npm" }
}

#[expect(
    clippy::print_stdout,
    reason = "progress output of a command-line task"
)]
fn progress(message: &str) {
    println!("{message}");
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{check_layout, encode_rustflags, msvc_trimfile_cflags, remap_pairs};

    const VALID: [&str; 17] = [
        "RustDemoPreview.exe",
        "rdp-cli.exe",
        "README.md",
        "LICENSE",
        "CONTRIBUTING.md",
        "docs/cli.md",
        "docs/dem-format.md",
        "docs/replay-format.md",
        "docs/map-format.md",
        "docs/game-files.md",
        "docs/live-playback.md",
        "docs/rustpack-format.md",
        "demo_viewer/dist/index.html",
        "demo_viewer/dist/assets/index.js",
        "demos/",
        "output/",
        "maps/",
    ];

    fn with(extra: &'static str) -> Vec<&'static str> {
        VALID.iter().copied().chain([extra]).collect()
    }

    fn error(names: &[&str]) -> String {
        check_layout(names)
            .expect_err("the layout must fail")
            .to_string()
    }

    #[test]
    fn accepts_the_release_layout() {
        check_layout(&VALID).expect("the layout is valid");
    }

    #[test]
    fn rejects_a_model_file() {
        assert!(error(&with("demo_viewer/dist/assets/model.glb")).contains("model file"));
    }

    #[test]
    fn rejects_an_extra_top_level_item() {
        assert!(error(&with("notes.txt")).contains("extra top-level item: notes.txt"));
    }

    #[test]
    fn rejects_a_file_in_an_empty_folder() {
        assert!(error(&with("demos/a.dem")).contains("must be empty"));
    }

    #[test]
    fn rejects_a_missing_file() {
        let names: Vec<&str> = VALID.iter().copied().filter(|n| *n != "LICENSE").collect();
        assert!(error(&names).contains("missing a file: LICENSE"));
    }

    #[test]
    fn rejects_a_missing_viewer() {
        let names: Vec<&str> = VALID
            .iter()
            .copied()
            .filter(|n| !n.starts_with("demo_viewer"))
            .collect();
        assert!(error(&names).contains("demo_viewer/dist/index.html"));
    }

    #[test]
    fn rejects_a_missing_empty_folder() {
        let names: Vec<&str> = VALID.iter().copied().filter(|n| *n != "output/").collect();
        assert!(error(&names).contains("missing a folder: output/"));
    }

    #[test]
    fn remaps_host_paths_for_rust_and_msvc() {
        let pairs = remap_pairs(
            Path::new(r"C:\work\app"),
            None,
            Some(Path::new(r"C:\Users\example")),
        );
        let rustflags = encode_rustflags(None, Some("-C target-cpu=native"), &pairs);
        assert_eq!(
            rustflags,
            "-C\x1ftarget-cpu=native\x1f--remap-path-prefix=C:\\Users\\example\\.cargo=/cargo\x1f--remap-path-prefix=C:\\work\\app=/src\x1f--remap-path-prefix=C:\\Users\\example=/user"
        );
        let cflags = msvc_trimfile_cflags(Some("/O2"), &pairs);
        assert_eq!(
            cflags,
            r"/O2 /d1trimfile:C:\Users\example\.cargo\ /d1trimfile:C:\work\app\ /d1trimfile:C:\Users\example\"
        );
    }
}

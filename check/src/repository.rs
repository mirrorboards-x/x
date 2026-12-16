//! The repository being checked, as directories and files. Nothing here writes.

use std::fs;
use std::path::{Path, PathBuf};

use crate::lists::{IGNORED_ENTRIES, Layer, SKIPPED_DIRECTORIES};
use crate::report::ToolError;

pub struct Repository {
    root: PathBuf,
}

impl Repository {
    /// The repository at `root`, which must exist.
    pub fn open(root: &Path) -> Result<Self, ToolError> {
        let root = fs::canonicalize(root).map_err(|error| {
            ToolError(format!(
                "cannot open the repository {}: {error}",
                root.display()
            ))
        })?;

        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The directory of a layer, e.g. `<root>/routers`.
    pub fn layer_directory(&self, layer: Layer) -> PathBuf {
        self.root.join(layer.directory())
    }

    /// The crate directories of a layer: the entries with a `Cargo.toml`, sorted. The tools
    /// layer is one crate, its directory itself.
    pub fn crates_of(&self, layer: Layer) -> Result<Vec<PathBuf>, ToolError> {
        let directory = self.layer_directory(layer);

        if layer == Layer::Tools {
            let is_crate = directory.join("Cargo.toml").is_file();
            return Ok(if is_crate {
                vec![directory]
            } else {
                Vec::new()
            });
        }

        if !directory.is_dir() {
            return Ok(Vec::new());
        }

        let crates = sorted_entries(&directory)?
            .into_iter()
            .filter(|entry| entry.join("Cargo.toml").is_file())
            .collect();

        Ok(crates)
    }

    /// The layer a path lies in, from its first directory under the root.
    pub fn layer_of(&self, path: &Path) -> Option<Layer> {
        let inside = path.strip_prefix(&self.root).ok()?;
        let first = inside.components().next()?;

        Layer::ALL
            .into_iter()
            .find(|layer| first.as_os_str() == layer.directory())
    }

    /// The path as a finding shows it: relative to the root, with `/`.
    pub fn display(&self, path: &Path) -> String {
        let relative = path.strip_prefix(&self.root).unwrap_or(path);
        let parts: Vec<String> = relative
            .components()
            .map(|component| component.as_os_str().to_string_lossy().into_owned())
            .collect();

        parts.join("/")
    }
}

pub fn read_text(path: &Path) -> Result<String, ToolError> {
    fs::read_to_string(path)
        .map_err(|error| ToolError(format!("cannot read {}: {error}", path.display())))
}

/// The entries of a directory sorted by name, without what the operating system leaves there.
pub fn sorted_entries(directory: &Path) -> Result<Vec<PathBuf>, ToolError> {
    let reading = fs::read_dir(directory)
        .map_err(|error| ToolError(format!("cannot list {}: {error}", directory.display())))?;

    let mut entries = Vec::new();
    for entry in reading {
        let entry = entry
            .map_err(|error| ToolError(format!("cannot list {}: {error}", directory.display())))?;
        let path = entry.path();

        if !IGNORED_ENTRIES.contains(&file_name(&path).as_str()) {
            entries.push(path);
        }
    }
    entries.sort();

    Ok(entries)
}

/// Every file under a directory whose name ends with `suffix`, sorted; none when the directory
/// does not exist. Links are not followed, and builds and history are skipped.
pub fn files_under(directory: &Path, suffix: &str) -> Result<Vec<PathBuf>, ToolError> {
    let mut files = Vec::new();
    if !directory.is_dir() {
        return Ok(files);
    }

    for entry in sorted_entries(directory)? {
        if entry.is_symlink() {
            continue;
        }

        if entry.is_dir() {
            if !SKIPPED_DIRECTORIES.contains(&file_name(&entry).as_str()) {
                files.extend(files_under(&entry, suffix)?);
            }
            continue;
        }

        if file_name(&entry).ends_with(suffix) {
            files.push(entry);
        }
    }

    Ok(files)
}

/// Every `.rs` file under a directory.
pub fn rust_files_under(directory: &Path) -> Result<Vec<PathBuf>, ToolError> {
    files_under(directory, ".rs")
}

/// Every `.rs` file of a crate: its sources, tests, examples, benches and `build.rs`.
pub fn crate_rust_files(crate_directory: &Path) -> Result<Vec<PathBuf>, ToolError> {
    let mut files = Vec::new();

    for part in ["src", "tests", "examples", "benches"] {
        files.extend(rust_files_under(&crate_directory.join(part))?);
    }

    let build_script = crate_directory.join("build.rs");
    if build_script.is_file() {
        files.push(build_script);
    }

    Ok(files)
}

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The line (from 1) where a manifest declares a dependency, e.g. `tokio = "1"` or
/// `[dependencies.tokio]`.
pub fn manifest_line_of_dependency(manifest: &str, name: &str) -> Option<usize> {
    let table_header = format!(".{name}]");

    let position = manifest.lines().position(|line| {
        let trimmed = line.trim_start();
        let declares_inline = trimmed
            .strip_prefix(name)
            .is_some_and(|rest| rest.trim_start().starts_with('='));
        let declares_table =
            trimmed.starts_with('[') && trimmed.trim_end().ends_with(&table_header);

        declares_inline || declares_table
    });

    position.map(|index| index + 1)
}

/// The line (from 1) where a manifest declares the dependency `name` in the table `section`
/// (`dependencies`, `dev-dependencies` or `build-dependencies`) for `target` (`cfg(unix)`; none
/// for the plain table), e.g. `tokio = "1"` under `[dev-dependencies]` or
/// `[target.'cfg(unix)'.dev-dependencies.tokio]`. A manifest can declare one name in several
/// tables; this is the line of the one asked for.
pub fn manifest_line_of_dependency_in(
    manifest: &str,
    name: &str,
    section: &str,
    target: Option<&str>,
) -> Option<usize> {
    let is_the_table = |table: &str| match target {
        None => table == section,
        Some(target) => {
            table.starts_with("target.")
                && table.ends_with(&format!(".{section}"))
                && table.contains(target)
        }
    };
    let mut in_the_table = false;

    for (index, line) in manifest.lines().enumerate() {
        let trimmed = line.trim();
        if let Some(header) = trimmed
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            let named_table = header
                .strip_suffix(&format!(".{name}"))
                .filter(|table| is_the_table(table));
            if named_table.is_some() {
                return Some(index + 1);
            }
            in_the_table = is_the_table(header);
            continue;
        }

        let declares_inline = trimmed
            .strip_prefix(name)
            .is_some_and(|rest| rest.trim_start().starts_with('='));
        if in_the_table && declares_inline {
            return Some(index + 1);
        }
    }

    None
}

/// The line (from 1) of the first line containing `needle`.
pub fn line_containing(text: &str, needle: &str) -> Option<usize> {
    text.lines()
        .position(|line| line.contains(needle))
        .map(|index| index + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = "[dependencies]
rand_core = \"0.9\"

[dev-dependencies]
rand_core = \"0.6\"

[target.'cfg(unix)'.dev-dependencies.rand_core]
version = \"0.6\"

[build-dependencies]
rand_core = \"0.6\"
";

    #[test]
    fn a_dependency_is_found_in_the_table_of_its_kind_and_target() {
        let line = |section, target| {
            manifest_line_of_dependency_in(MANIFEST, "rand_core", section, target)
        };

        assert_eq!(line("dependencies", None), Some(2));
        assert_eq!(line("dev-dependencies", None), Some(5));
        assert_eq!(line("dev-dependencies", Some("cfg(unix)")), Some(7));
        assert_eq!(line("build-dependencies", None), Some(11));
        assert_eq!(line("dependencies", Some("cfg(unix)")), None);
        assert_eq!(line("dev-dependencies", Some("cfg(windows)")), None);
    }
}

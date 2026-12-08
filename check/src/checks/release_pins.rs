//! R-22: a release builds from pinned sources (decision X-25). `release/mirror.toml` pins every
//! repository of x's closure in the mirror but x itself, each to a full commit, and nothing
//! else; the release workflow lays the mirror out from that file.
//!
//! The closure is what Cargo reads to build x: every dependency a member of x takes by path that
//! lies outside x, what those take by path in their turn (dev-dependencies aside: Cargo reads
//! them for a member only), and the workspace each of them belongs to, whose root manifest they
//! inherit from. The mirror's own configuration says which repository holds a directory: of the
//! repositories `mirror.toml` at the mirror's root lists, with the files it includes, the one
//! with the longest path that contains it.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::context::Context;
use crate::lists::{MIRROR_CONFIGURATION, RELEASE_PINS, RELEASE_WORKFLOW, X_IN_MIRROR};
use crate::report::{Finding, ToolError};
use crate::repository::{line_containing, read_text};

const RULE: u16 = 22;

/// The path of the mirror's root repository in a configuration of mctl.
const ROOT_REPOSITORY: &str = ".";

/// One entry of the release's pins.
struct Pin {
    path: String,
    line: Option<usize>,
}

pub fn check(context: &Context) -> Result<Vec<Finding>, ToolError> {
    let mut findings = Vec::new();

    check_workflow(context, &mut findings)?;

    let Some(pins) = read_pins(context, &mut findings)? else {
        return Ok(findings);
    };

    let Some(mirror) = mirror_root(context.root()) else {
        findings.push(Finding::new(
            RULE,
            RELEASE_PINS,
            None,
            format!(
                "x does not lie at `{X_IN_MIRROR}` of a mirror, so the repositories of its \
                 dependencies are unknown"
            ),
        ));
        return Ok(findings);
    };

    let repositories = match mirror_repositories(&mirror) {
        Ok(repositories) => repositories,
        Err(problem) => {
            findings.push(Finding::new(RULE, RELEASE_PINS, None, problem));
            return Ok(findings);
        }
    };

    let needed = closure(context, &mirror, &repositories, &mut findings);

    for (repository, reason) in &needed {
        if !pins.iter().any(|pin| pin.path == *repository) {
            findings.push(Finding::new(
                RULE,
                RELEASE_PINS,
                None,
                format!("{reason} lies in `{repository}`, which release/mirror.toml does not pin"),
            ));
        }
    }

    for pin in &pins {
        if pin.path == X_IN_MIRROR {
            findings.push(
                Finding::new(
                    RULE,
                    RELEASE_PINS,
                    pin.line,
                    format!("the entry `{}` pins x itself", pin.path),
                )
                .with_fix("remove the entry: the release checks x out at its tag (X-25)"),
            );
        } else if !needed.contains_key(&pin.path) {
            findings.push(
                Finding::new(
                    RULE,
                    RELEASE_PINS,
                    pin.line,
                    format!("the entry `{}` pins a repository x does not take", pin.path),
                )
                .with_fix(
                    "remove the entry with `mctl remove --config release/mirror.toml`: the \
                     release lays out only x's closure (X-25)",
                ),
            );
        }
    }

    Ok(findings)
}

/// The release workflow names `release/mirror.toml` outside a comment. A missing workflow is
/// R-14's finding.
fn check_workflow(context: &Context, findings: &mut Vec<Finding>) -> Result<(), ToolError> {
    let workflow = context.root().join(RELEASE_WORKFLOW);
    if !workflow.is_file() {
        return Ok(());
    }

    let text = read_text(&workflow)?;
    let reads_pins = text.lines().any(|line| {
        let code = line.split(" #").next().unwrap_or_default();
        !code.trim_start().starts_with('#') && code.contains(RELEASE_PINS)
    });

    if !reads_pins {
        findings.push(
            Finding::new(
                RULE,
                RELEASE_WORKFLOW,
                None,
                "the release does not lay the mirror out from release/mirror.toml".to_owned(),
            )
            .with_fix(
                "lay the mirror out with `mctl sync` from release/mirror.toml of the tagged \
                 commit, and check every checkout against its pin (X-25)",
            ),
        );
    }

    Ok(())
}

/// The entries of `release/mirror.toml`, with a finding for each without a full commit; none
/// when the file is missing or unreadable, which is a finding too.
fn read_pins(
    context: &Context,
    findings: &mut Vec<Finding>,
) -> Result<Option<Vec<Pin>>, ToolError> {
    let file = context.root().join(RELEASE_PINS);
    if !file.is_file() {
        findings.push(Finding::new(
            RULE,
            RELEASE_PINS,
            None,
            "there is no release/mirror.toml, the pinned sources of a release".to_owned(),
        ));
        return Ok(None);
    }

    let text = read_text(&file)?;
    let table: toml::Table = match text.parse() {
        Ok(table) => table,
        Err(error) => {
            findings.push(Finding::new(
                RULE,
                RELEASE_PINS,
                None,
                format!(
                    "release/mirror.toml is no TOML: {}",
                    one_line(&error.to_string())
                ),
            ));
            return Ok(None);
        }
    };

    if table.contains_key("includes") {
        findings.push(
            Finding::new(
                RULE,
                RELEASE_PINS,
                line_containing(&text, "[includes]"),
                "release/mirror.toml includes other files".to_owned(),
            )
            .with_fix("list every pin in release/mirror.toml itself (X-25)"),
        );
    }

    let mut pins = Vec::new();
    for entry in repository_entries(&table) {
        let Some(path) = entry.get("path").and_then(toml::Value::as_str) else {
            findings.push(Finding::new(
                RULE,
                RELEASE_PINS,
                None,
                "an entry of release/mirror.toml has no path".to_owned(),
            ));
            continue;
        };
        let path = path.trim_end_matches('/').to_owned();
        let line = line_containing(&text, &format!("path = \"{path}\""));
        match entry.get("rev").and_then(toml::Value::as_str) {
            None => findings.push(Finding::new(
                RULE,
                RELEASE_PINS,
                line,
                format!("the entry `{path}` has no rev"),
            )),
            Some(rev) if !is_full_commit(rev) => findings.push(Finding::new(
                RULE,
                RELEASE_PINS,
                line,
                format!("the rev `{rev}` of the entry `{path}` is no full commit"),
            )),
            Some(_) => {}
        }

        pins.push(Pin { path, line });
    }

    Ok(Some(pins))
}

/// A commit's whole id: 40 lowercase hexadecimal digits.
fn is_full_commit(rev: &str) -> bool {
    rev.len() == 40
        && rev
            .chars()
            .all(|digit| digit.is_ascii_digit() || ('a'..='f').contains(&digit))
}

/// The tables of `[[repositories]]` of a configuration of mctl.
fn repository_entries(table: &toml::Table) -> Vec<&toml::Table> {
    table
        .get("repositories")
        .and_then(toml::Value::as_array)
        .map(|entries| entries.iter().filter_map(toml::Value::as_table).collect())
        .unwrap_or_default()
}

/// The mirror's root: the directory x lies in at `X_IN_MIRROR`.
fn mirror_root(x: &Path) -> Option<PathBuf> {
    let inside = Path::new(X_IN_MIRROR);
    if !x.ends_with(inside) {
        return None;
    }

    x.ancestors()
        .nth(inside.components().count())
        .map(Path::to_path_buf)
}

/// The path of every repository of the mirror, from `mirror.toml` at its root and the files it
/// includes, or what is wrong with them.
fn mirror_repositories(mirror: &Path) -> Result<Vec<String>, String> {
    let mut repositories = Vec::new();
    let mut read = BTreeSet::new();
    read_configuration(
        &mirror.join(MIRROR_CONFIGURATION),
        &mut repositories,
        &mut read,
    )?;

    Ok(repositories)
}

fn read_configuration(
    file: &Path,
    repositories: &mut Vec<String>,
    read: &mut BTreeSet<PathBuf>,
) -> Result<(), String> {
    let file = normalized(file);
    if !read.insert(file.clone()) {
        return Ok(());
    }

    let text = fs::read_to_string(&file).map_err(|error| {
        format!(
            "the mirror's configuration {} cannot be read: {error}",
            file.display()
        )
    })?;
    let table: toml::Table = text.parse().map_err(|error: toml::de::Error| {
        format!(
            "the mirror's configuration {} is no TOML: {}",
            file.display(),
            one_line(&error.to_string())
        )
    })?;

    for entry in repository_entries(&table) {
        if let Some(path) = entry.get("path").and_then(toml::Value::as_str) {
            repositories.push(path.trim_end_matches('/').to_owned());
        }
    }

    let directory = file.parent().unwrap_or(Path::new("/")).to_path_buf();
    let includes: Vec<&str> = table
        .get("includes")
        .and_then(|includes| includes.get("paths"))
        .and_then(toml::Value::as_array)
        .map(|paths| paths.iter().filter_map(toml::Value::as_str).collect())
        .unwrap_or_default();
    for include in includes {
        read_configuration(&directory.join(include), repositories, read)?;
    }

    Ok(())
}

/// The repositories x's closure needs, each with the first reason it is needed, e.g.
/// "`korea-core` (`lib/korea/core`), which `x-core` takes by path,". What lies in no repository
/// of the mirror, or cannot be read, is a finding.
fn closure(
    context: &Context,
    mirror: &Path,
    repositories: &[String],
    findings: &mut Vec<Finding>,
) -> BTreeMap<String, String> {
    let mut needed = BTreeMap::new();
    let mut require =
        |directory: &Path, reason: String, findings: &mut Vec<Finding>| match repository_of(
            mirror,
            repositories,
            directory,
        ) {
            Some(repository) => {
                needed.entry(repository).or_insert(reason);
            }
            None => findings.push(Finding::new(
                RULE,
                RELEASE_PINS,
                None,
                format!("{reason} lies in no repository of the mirror"),
            )),
        };

    let mut queue: VecDeque<(PathBuf, String)> = VecDeque::new();
    for member in &context.workspace.packages {
        for dependency in &member.dependencies {
            if let Some(path) = &dependency.path {
                queue.push_back((normalized(path), member.name.clone()));
            }
        }
    }

    let mut seen = BTreeSet::new();
    while let Some((directory, taker)) = queue.pop_front() {
        if directory.starts_with(context.root()) || !seen.insert(directory.clone()) {
            continue;
        }
        let shown = shown_in(mirror, &directory);

        let manifest = match read_manifest(&directory) {
            Ok(manifest) => manifest,
            Err(problem) => {
                findings.push(Finding::new(
                    RULE,
                    RELEASE_PINS,
                    None,
                    format!("`{shown}`, which `{taker}` takes by path, {problem}"),
                ));
                continue;
            }
        };
        let name = manifest
            .get("package")
            .and_then(|package| package.get("name"))
            .and_then(toml::Value::as_str)
            .unwrap_or(&shown)
            .to_owned();

        require(
            &directory,
            format!("`{name}` (`{shown}`), which `{taker}` takes by path,"),
            findings,
        );

        let workspace = workspace_of(&directory, &manifest, mirror);
        if let Some((root, _)) = &workspace {
            require(
                root,
                format!(
                    "the workspace of `{name}` (`{}`)",
                    shown_in(mirror, &root.join("Cargo.toml"))
                ),
                findings,
            );
        }

        for (key, dependency) in path_dependency_entries(&manifest) {
            let path = match dependency.get("path").and_then(toml::Value::as_str) {
                Some(path) => Some(directory.join(path)),
                None if dependency.get("workspace").and_then(toml::Value::as_bool)
                    == Some(true) =>
                {
                    workspace.as_ref().and_then(|(root, root_manifest)| {
                        root_manifest
                            .get("workspace")
                            .and_then(|table| table.get("dependencies"))
                            .and_then(|table| table.get(key))
                            .and_then(|entry| entry.get("path"))
                            .and_then(toml::Value::as_str)
                            .map(|path| root.join(path))
                    })
                }
                None => None,
            };
            if let Some(path) = path {
                queue.push_back((normalized(&path), name.clone()));
            }
        }
    }

    needed
}

/// The entries of a manifest's dependencies Cargo reads for a package that is no member: normal
/// and build, also of a target, as `(key, table)`; a dependency given as a version is no table.
fn path_dependency_entries(manifest: &toml::Table) -> Vec<(&str, &toml::Table)> {
    const KINDS: [&str; 2] = ["dependencies", "build-dependencies"];

    let mut tables: Vec<&toml::Table> = KINDS
        .iter()
        .filter_map(|kind| manifest.get(*kind).and_then(toml::Value::as_table))
        .collect();
    if let Some(targets) = manifest.get("target").and_then(toml::Value::as_table) {
        for target in targets.values().filter_map(toml::Value::as_table) {
            tables.extend(
                KINDS
                    .iter()
                    .filter_map(|kind| target.get(*kind).and_then(toml::Value::as_table)),
            );
        }
    }

    tables
        .into_iter()
        .flat_map(|table| table.iter())
        .filter_map(|(key, value)| value.as_table().map(|entry| (key.as_str(), entry)))
        .collect()
}

/// The workspace a package outside x belongs to, as Cargo finds it: its own manifest's
/// `[workspace]`, the directory `package.workspace` names, or the nearest manifest above it, up
/// to the mirror's root, with a `[workspace]` that does not exclude it. With the root manifest.
fn workspace_of(
    directory: &Path,
    manifest: &toml::Table,
    mirror: &Path,
) -> Option<(PathBuf, toml::Table)> {
    if manifest.contains_key("workspace") {
        return Some((directory.to_path_buf(), manifest.clone()));
    }

    if let Some(named) = manifest
        .get("package")
        .and_then(|package| package.get("workspace"))
        .and_then(toml::Value::as_str)
    {
        let root = normalized(&directory.join(named));
        let root_manifest = read_manifest(&root).ok()?;
        return Some((root, root_manifest));
    }

    for root in directory.ancestors().skip(1) {
        if !root.starts_with(mirror) {
            break;
        }
        let Ok(root_manifest) = read_manifest(root) else {
            continue;
        };
        let Some(workspace) = root_manifest.get("workspace") else {
            continue;
        };

        let excluded = workspace
            .get("exclude")
            .and_then(toml::Value::as_array)
            .is_some_and(|excluded| {
                excluded
                    .iter()
                    .filter_map(toml::Value::as_str)
                    .any(|path| directory.starts_with(root.join(path)))
            });
        if !excluded {
            return Some((root.to_path_buf(), root_manifest));
        }
    }

    None
}

/// The `Cargo.toml` of a directory, or what is wrong with it.
fn read_manifest(directory: &Path) -> Result<toml::Table, String> {
    let text = fs::read_to_string(directory.join("Cargo.toml"))
        .map_err(|_| "has no Cargo.toml".to_owned())?;

    text.parse().map_err(|error: toml::de::Error| {
        format!(
            "has a Cargo.toml that is no TOML: {}",
            one_line(&error.to_string())
        )
    })
}

/// The repository of the mirror that holds a directory: the longest path that contains it, the
/// root repository `.` last.
fn repository_of(mirror: &Path, repositories: &[String], directory: &Path) -> Option<String> {
    let inside = relative(mirror, directory)?;

    repositories
        .iter()
        .filter(|repository| {
            repository.as_str() == ROOT_REPOSITORY
                || inside == **repository
                || inside.starts_with(&format!("{repository}/"))
        })
        .max_by_key(|repository| {
            if repository.as_str() == ROOT_REPOSITORY {
                0
            } else {
                repository.len()
            }
        })
        .cloned()
}

/// A path inside the mirror relative to its root, with `/`; `.` for the root itself.
fn relative(mirror: &Path, path: &Path) -> Option<String> {
    let inside = path.strip_prefix(mirror).ok()?;
    let parts: Vec<String> = inside
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect();

    Some(if parts.is_empty() {
        ROOT_REPOSITORY.to_owned()
    } else {
        parts.join("/")
    })
}

/// A path as a finding shows it: relative to the mirror, or whole when it lies outside.
fn shown_in(mirror: &Path, path: &Path) -> String {
    relative(mirror, path).unwrap_or_else(|| path.display().to_string())
}

/// The path without `.` and `..`, through the file system when it exists.
fn normalized(path: &Path) -> PathBuf {
    if let Ok(canonical) = fs::canonicalize(path) {
        return canonical;
    }

    let mut normal = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normal.pop();
            }
            other => normal.push(other),
        }
    }
    normal
}

/// An error of the TOML parser on one line.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_directory_lies_in_the_repository_with_the_longest_path_and_the_root_last() {
        let mirror = Path::new("/mirror");
        let repositories = [
            ".".to_owned(),
            "lib/korea".to_owned(),
            "lib/korea-macros".to_owned(),
        ];

        let of = |path: &str| repository_of(mirror, &repositories, Path::new(path));

        assert_eq!(of("/mirror/lib/korea/core").as_deref(), Some("lib/korea"));
        assert_eq!(
            of("/mirror/lib/korea-macros").as_deref(),
            Some("lib/korea-macros")
        );
        assert_eq!(of("/mirror/lib/korea-build").as_deref(), Some("."));
        assert_eq!(of("/mirror").as_deref(), Some("."));
        assert_eq!(of("/elsewhere/korea"), None);
    }

    #[test]
    fn only_a_whole_lowercase_commit_id_is_a_pin() {
        assert!(is_full_commit("20ccce0c1bd4b388b8810d9105d1b258413c5c94"));
        assert!(!is_full_commit("20ccce0"));
        assert!(!is_full_commit("20CCCE0C1BD4B388B8810D9105D1B258413C5C94"));
        assert!(!is_full_commit("main"));
    }
}

//! The Cargo workspace of the repository as its manifests declare it, from
//! `cargo metadata --no-deps`: the members, the dependencies each declares and the features. The
//! checker never resolves or builds anything.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

use crate::report::ToolError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DependencyKind {
    Normal,
    Development,
    Build,
}

impl DependencyKind {
    pub fn name(self) -> &'static str {
        match self {
            DependencyKind::Normal => "normal",
            DependencyKind::Development => "dev",
            DependencyKind::Build => "build",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Dependency {
    /// The package's name, not a rename.
    pub name: String,
    pub kind: DependencyKind,
    pub optional: bool,
    pub uses_default_features: bool,
    pub features: Vec<String>,
    /// The directory of a dependency taken by path.
    pub path: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct Package {
    pub name: String,
    pub manifest_path: PathBuf,
    pub dependencies: Vec<Dependency>,
    pub features: BTreeMap<String, Vec<String>>,
}

impl Package {
    pub fn directory(&self) -> &Path {
        self.manifest_path.parent().unwrap_or(Path::new(""))
    }
}

pub struct Workspace {
    pub packages: Vec<Package>,
}

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<MetadataPackage>,
}

#[derive(Deserialize)]
struct MetadataPackage {
    name: String,
    manifest_path: PathBuf,
    dependencies: Vec<MetadataDependency>,
    features: BTreeMap<String, Vec<String>>,
}

#[derive(Deserialize)]
struct MetadataDependency {
    name: String,
    kind: Option<String>,
    optional: bool,
    uses_default_features: bool,
    features: Vec<String>,
    path: Option<PathBuf>,
}

impl Workspace {
    /// The members of the workspace at `root`, from `cargo metadata --no-deps`.
    pub fn load(root: &Path) -> Result<Self, ToolError> {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let output = Command::new(cargo)
            .args([
                "metadata",
                "--no-deps",
                "--format-version",
                "1",
                "--manifest-path",
            ])
            .arg(root.join("Cargo.toml"))
            .output()
            .map_err(|error| ToolError(format!("cannot run cargo metadata: {error}")))?;

        if !output.status.success() {
            return Err(ToolError(format!(
                "cargo metadata failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }

        let metadata: Metadata = serde_json::from_slice(&output.stdout)
            .map_err(|error| ToolError(format!("cannot read cargo metadata: {error}")))?;

        let packages = metadata
            .packages
            .into_iter()
            .map(|package| Package {
                name: package.name,
                manifest_path: canonical(&package.manifest_path),
                dependencies: package
                    .dependencies
                    .into_iter()
                    .map(|dependency| Dependency {
                        name: dependency.name,
                        kind: match dependency.kind.as_deref() {
                            Some("dev") => DependencyKind::Development,
                            Some("build") => DependencyKind::Build,
                            _ => DependencyKind::Normal,
                        },
                        optional: dependency.optional,
                        uses_default_features: dependency.uses_default_features,
                        features: dependency.features,
                        path: dependency.path.as_deref().map(canonical),
                    })
                    .collect(),
                features: package.features,
            })
            .collect();

        Ok(Self { packages })
    }

    pub fn package_named(&self, name: &str) -> Option<&Package> {
        self.packages.iter().find(|package| package.name == name)
    }

    /// The member a path dependency leads to.
    pub fn package_at(&self, directory: &Path) -> Option<&Package> {
        self.packages
            .iter()
            .find(|package| package.directory() == directory)
    }

    /// Every crate in the normal build of `start` without features beyond the defaults, with
    /// the chain of names from `start` to it. Optional dependencies count only when a feature
    /// that the build turns on enables them; a crate from a registry is listed, not looked
    /// through.
    pub fn normal_build(&self, start: &Package) -> Vec<Built> {
        let mut built = Vec::new();
        let mut seen = BTreeSet::from([start.name.clone()]);
        let mut queue = VecDeque::from([(start, vec![start.name.clone()], default_request())]);

        while let Some((package, chain, requested)) = queue.pop_front() {
            let enabled = enabled_dependencies(package, &requested);

            for dependency in &package.dependencies {
                let is_built = dependency.kind == DependencyKind::Normal
                    && (!dependency.optional || enabled.contains(&dependency.name));
                if !is_built || !seen.insert(dependency.name.clone()) {
                    continue;
                }

                let mut longer = chain.clone();
                longer.push(dependency.name.clone());
                built.push(Built {
                    name: dependency.name.clone(),
                    chain: longer.clone(),
                });

                let member = dependency
                    .path
                    .as_deref()
                    .and_then(|path| self.package_at(path));
                if let Some(member) = member {
                    let mut requested = dependency.features.clone();
                    if dependency.uses_default_features {
                        requested.push("default".to_owned());
                    }
                    queue.push_back((member, longer, requested));
                }
            }
        }

        built
    }
}

/// A crate in a build, with the chain of names that brings it in.
pub struct Built {
    pub name: String,
    pub chain: Vec<String>,
}

/// The features a build of the package itself asks for: its defaults.
fn default_request() -> Vec<String> {
    vec!["default".to_owned()]
}

/// The optional dependencies the requested features of a package enable, through features that
/// name features.
///
/// ```text
/// [features]                                   requested ["default"] enables
/// default = ["keys"]                           x-ports-localnet-keys (through `keys`),
/// keys = ["dep:x-ports-localnet-keys"]         tokio (through `tokio/time`),
/// time = ["tokio/time", "reqwest?/json"]       not reqwest (a weak feature)
/// ```
pub fn enabled_dependencies(package: &Package, requested: &[String]) -> BTreeSet<String> {
    let features = enabled_features(package, requested);
    let mut dependencies = BTreeSet::new();

    for feature in &features {
        let is_dependency_name = !package.features.contains_key(feature)
            && package
                .dependencies
                .iter()
                .any(|dependency| dependency.optional && dependency.name == *feature);
        if is_dependency_name {
            dependencies.insert(feature.clone());
        }

        for entry in package.features.get(feature).into_iter().flatten() {
            // `dep:name` and `name/feature` enable the dependency; a weak `name?/feature` does
            // not.
            let named = entry.strip_prefix("dep:").or_else(|| {
                entry
                    .split_once('/')
                    .map(|(name, _)| name)
                    .filter(|name| !name.ends_with('?'))
            });
            if let Some(name) = named {
                dependencies.insert(name.to_owned());
            }
        }
    }

    dependencies
}

/// The features the requested ones turn on, themselves included.
pub fn enabled_features(package: &Package, requested: &[String]) -> BTreeSet<String> {
    let mut enabled = BTreeSet::new();
    let mut waiting: Vec<String> = requested.to_vec();

    while let Some(feature) = waiting.pop() {
        if !enabled.insert(feature.clone()) {
            continue;
        }

        for entry in package.features.get(&feature).into_iter().flatten() {
            let is_feature = !entry.starts_with("dep:") && !entry.contains('/');
            if is_feature {
                waiting.push(entry.clone());
            }
        }
    }

    enabled
}

fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn optional(name: &str) -> Dependency {
        Dependency {
            name: name.to_owned(),
            kind: DependencyKind::Normal,
            optional: true,
            uses_default_features: true,
            features: Vec::new(),
            path: None,
        }
    }

    #[test]
    fn a_feature_enables_what_it_names_and_a_weak_feature_nothing() {
        let package = Package {
            name: "x-host-terminal".to_owned(),
            manifest_path: PathBuf::new(),
            dependencies: vec![
                optional("x-ports-localnet-keys"),
                optional("tokio"),
                optional("reqwest"),
            ],
            features: BTreeMap::from([
                (
                    "default".to_owned(),
                    vec!["keys".to_owned(), "time".to_owned()],
                ),
                (
                    "keys".to_owned(),
                    vec!["dep:x-ports-localnet-keys".to_owned()],
                ),
                (
                    "time".to_owned(),
                    vec!["tokio/time".to_owned(), "reqwest?/json".to_owned()],
                ),
            ]),
        };

        let enabled = enabled_dependencies(&package, &["default".to_owned()]);

        assert_eq!(
            enabled,
            BTreeSet::from(["tokio".to_owned(), "x-ports-localnet-keys".to_owned()])
        );
    }
}

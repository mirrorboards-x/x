//! The Cargo workspace of the repository as its manifests declare it, from
//! `cargo metadata --no-deps`: the members, the dependencies each declares and the features. The
//! checker builds nothing and asks Cargo for no resolution: [`Workspace::normal_build`] resolves
//! the features of the members itself, as Cargo does, so it needs no registry and no network.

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
    /// The name the manifest gives it (`sub = { package = "x-ports-substitute", … }`), when it
    /// renames the package; features name the dependency by it.
    pub rename: Option<String>,
    pub kind: DependencyKind,
    /// The version requirement the manifest gives (`0.9`, `^0.6.4`).
    pub requirement: String,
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

impl Dependency {
    /// The name the manifest and its features know the dependency by: its rename, or the
    /// package's name.
    pub fn key(&self) -> &str {
        self.rename.as_deref().unwrap_or(&self.name)
    }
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
    rename: Option<String>,
    kind: Option<String>,
    req: String,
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
                        rename: dependency.rename,
                        kind: match dependency.kind.as_deref() {
                            Some("dev") => DependencyKind::Development,
                            Some("build") => DependencyKind::Build,
                            _ => DependencyKind::Normal,
                        },
                        requirement: dependency.req,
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

    /// Every crate in the normal build of `start` with the features `requested`, as Cargo
    /// resolves it, with the chain of package names from `start` to it:
    ///
    /// - the features of a member are the union of what every member that takes it asks for, so
    ///   one member's request turns a feature on for the whole build (feature unification);
    /// - a feature names a dependency by the name its manifest gives it, also a rename;
    /// - an optional dependency counts only when an enabled feature turns it on, and a weak
    ///   `name?/feature` turns nothing on;
    /// - a dependency of any target counts, since a release builds for several;
    /// - dev-dependencies never count, and a crate from a registry is listed, not looked
    ///   through: it cannot take a member of this workspace; [`every_feature`] is what to
    ///   request for the build with every feature on.
    pub fn normal_build(&self, start: &Package, requested: &[String]) -> Vec<Built> {
        let mut built: Vec<Built> = Vec::new();
        let mut requests: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        requests.insert(start.name.clone(), requested.iter().cloned().collect());
        let mut chains: BTreeMap<String, Vec<String>> =
            BTreeMap::from([(start.name.clone(), vec![start.name.clone()])]);
        let mut first_keys: BTreeMap<String, String> = BTreeMap::new();
        // The features the build asks of a crate from a registry, by what its dependents say.
        let mut asked_of_registry: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut required: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

        // Until no member's features grow: each pass reads every member reached so far.
        let mut changed = true;
        while changed {
            changed = false;
            let mut queue = VecDeque::from([start]);
            let mut visited = BTreeSet::new();

            while let Some(package) = queue.pop_front() {
                if !visited.insert(package.name.clone()) {
                    continue;
                }
                let asked: Vec<String> = requests
                    .get(&package.name)
                    .map(|features| features.iter().cloned().collect())
                    .unwrap_or_default();
                let activation = Activation::of(package, &asked);
                let chain = chains.get(&package.name).cloned().unwrap_or_default();

                for dependency in &package.dependencies {
                    let is_built = dependency.kind == DependencyKind::Normal
                        && (!dependency.optional
                            || activation.dependencies.contains(dependency.key()));
                    if !is_built {
                        continue;
                    }

                    required
                        .entry(dependency.name.clone())
                        .or_default()
                        .insert(dependency.requirement.clone());

                    if !chains.contains_key(&dependency.name) {
                        let mut longer = chain.clone();
                        longer.push(dependency.name.clone());
                        chains.insert(dependency.name.clone(), longer.clone());
                        let first_key = match first_keys.get(&package.name) {
                            Some(key) => key.clone(),
                            None => dependency.key().to_owned(),
                        };
                        first_keys.insert(dependency.name.clone(), first_key.clone());
                        built.push(Built {
                            name: dependency.name.clone(),
                            chain: longer,
                            first_key,
                            features: BTreeSet::new(),
                            requirements: BTreeSet::new(),
                        });
                    }

                    let member = dependency
                        .path
                        .as_deref()
                        .and_then(|path| self.package_at(path));
                    let mut wanted: BTreeSet<String> =
                        dependency.features.iter().cloned().collect();
                    if let Some(features) = activation.features_of.get(dependency.key()) {
                        wanted.extend(features.iter().cloned());
                    }
                    let Some(member) = member else {
                        asked_of_registry
                            .entry(dependency.name.clone())
                            .or_default()
                            .extend(wanted);
                        continue;
                    };
                    if dependency.uses_default_features {
                        wanted.insert("default".to_owned());
                    }
                    let features = requests.entry(member.name.clone()).or_default();
                    for feature in wanted {
                        changed |= features.insert(feature);
                    }

                    queue.push_back(member);
                }
            }
        }

        for crate_built in &mut built {
            crate_built.features = requests
                .get(&crate_built.name)
                .or_else(|| asked_of_registry.get(&crate_built.name))
                .cloned()
                .unwrap_or_default();
            crate_built.requirements = required.remove(&crate_built.name).unwrap_or_default();
        }

        built
    }
}

/// Every feature of `package`, as `--all-features` turns them on. `cargo metadata` lists an
/// optional dependency's implicit feature too, as `name = ["dep:name"]`.
pub fn every_feature(package: &Package) -> Vec<String> {
    package.features.keys().cloned().collect()
}

/// A crate in a build, with the chain of package names that brings it in.
pub struct Built {
    pub name: String,
    pub chain: Vec<String>,
    /// The name the start's manifest gives the first dependency of the chain.
    pub first_key: String,
    /// The features the whole build asks of the crate, unified over the members that take it:
    /// a member's own are the ones asked of it, a crate from a registry's the ones its
    /// dependents name (its default features not among them).
    pub features: BTreeSet<String>,
    /// The version requirements the members of the build give the crate.
    pub requirements: BTreeSet<String>,
}

/// What the enabled features of a package turn on: the optional dependencies, by the names the
/// manifest gives them, and the features asked of each dependency.
///
/// ```text
/// [features]                                   requested ["default"] turns on
/// default = ["keys"]                           x-ports-localnet-keys (through `keys`),
/// keys = ["dep:x-ports-localnet-keys"]         tokio with `time` (through `tokio/time`),
/// time = ["tokio/time", "reqwest?/json"]       not reqwest (a weak feature)
/// ```
struct Activation {
    dependencies: BTreeSet<String>,
    features_of: BTreeMap<String, BTreeSet<String>>,
}

impl Activation {
    fn of(package: &Package, requested: &[String]) -> Self {
        let features = enabled_features(package, requested);
        let mut dependencies = BTreeSet::new();
        let mut asked: Vec<(String, String, bool)> = Vec::new();

        for feature in &features {
            // An optional dependency no `dep:` names is a feature of its own name.
            let is_dependency_name = !package.features.contains_key(feature)
                && package
                    .dependencies
                    .iter()
                    .any(|dependency| dependency.optional && dependency.key() == feature);
            if is_dependency_name {
                dependencies.insert(feature.clone());
            }

            for entry in package.features.get(feature).into_iter().flatten() {
                if let Some(name) = entry.strip_prefix("dep:") {
                    dependencies.insert(name.to_owned());
                } else if let Some((name, feature)) = entry.split_once('/') {
                    match name.strip_suffix('?') {
                        Some(weak) => asked.push((weak.to_owned(), feature.to_owned(), true)),
                        None => {
                            dependencies.insert(name.to_owned());
                            asked.push((name.to_owned(), feature.to_owned(), false));
                        }
                    }
                }
            }
        }

        let mut features_of: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (name, feature, is_weak) in asked {
            let is_on = !is_weak
                || dependencies.contains(&name)
                || package
                    .dependencies
                    .iter()
                    .any(|dependency| dependency.key() == name && !dependency.optional);
            if is_on {
                features_of.entry(name).or_default().insert(feature);
            }
        }

        Self {
            dependencies,
            features_of,
        }
    }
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
            rename: None,
            kind: DependencyKind::Normal,
            requirement: "*".to_owned(),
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

        let enabled = Activation::of(&package, &["default".to_owned()]).dependencies;

        assert_eq!(
            enabled,
            BTreeSet::from(["tokio".to_owned(), "x-ports-localnet-keys".to_owned()])
        );
    }
}

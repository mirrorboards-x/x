//! The Cargo workspace of the repository as its manifests declare it, from
//! `cargo metadata --no-deps`: the members, the dependencies each declares and the features. The
//! checker builds nothing. [`Workspace::normal_build`] resolves the features of the members
//! itself, as Cargo does, and needs no registry and no network; [`Workspace::resolved_build`]
//! asks Cargo for the resolution of a crate from the lock file (`--locked`), where a rule has to
//! see the crates of a registry and the versions the lock file chose. None of these calls is
//! `--offline`: a cargo home that was fetched for one target lacks the crates of the others,
//! which Cargo has to read to resolve every target.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

use crate::report::ToolError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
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
    pub optional: bool,
    pub uses_default_features: bool,
    pub features: Vec<String>,
    /// The directory of a dependency taken by path.
    pub path: Option<PathBuf>,
    /// The target a dependency is taken for (`cfg(unix)`), none when it is for every one.
    pub target: Option<String>,
}

/// How a dependency is looked up in the resolution: by the name the compiler knows it by, its
/// kind and its target.
pub type DependencyLookup = (String, DependencyKind, Option<String>);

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
    root: PathBuf,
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
    optional: bool,
    uses_default_features: bool,
    features: Vec<String>,
    path: Option<PathBuf>,
    target: Option<String>,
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
                        optional: dependency.optional,
                        uses_default_features: dependency.uses_default_features,
                        features: dependency.features,
                        path: dependency.path.as_deref().map(canonical),
                        target: dependency.target,
                    })
                    .collect(),
                features: package.features,
            })
            .collect();

        Ok(Self {
            root: root.to_owned(),
            packages,
        })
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
    ///   through: it cannot take a member of this workspace, and no rule asks what it takes
    ///   ([`Workspace::resolved_build`] is the walk that does); [`every_feature`] is what to
    ///   request for the build with every feature on.
    pub fn normal_build(&self, start: &Package, requested: &[String]) -> Vec<Built> {
        let mut built: Vec<Built> = Vec::new();
        let mut requests: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        requests.insert(start.name.clone(), requested.iter().cloned().collect());
        let mut chains: BTreeMap<String, Vec<String>> =
            BTreeMap::from([(start.name.clone(), vec![start.name.clone()])]);
        let mut first_keys: BTreeMap<String, String> = BTreeMap::new();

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

        built
    }

    /// Every crate in the normal build of `package`, as Cargo resolves it for that package alone
    /// (`cargo build -p`, resolver 2): with every feature on, for every target, from the lock
    /// file. A version of a crate is listed once for each parent that takes it (a crate with its
    /// version: two versions of one crate are two parents), by the shortest chain through that
    /// parent, in the order Cargo prints them, with the features Cargo gives it in this build; a
    /// feature that something elsewhere in the workspace asks does not reach a build that does not
    /// contain it.
    pub fn resolved_build(&self, package: &Package) -> Result<Vec<Resolved>, ToolError> {
        let mut crates: Vec<Resolved> = Vec::new();
        let mut at: BTreeMap<(String, String, String), usize> = BTreeMap::new();

        for (depth, resolved) in self.cargo_tree(package)? {
            if depth == 0 {
                continue;
            }
            let key = (
                resolved.name.clone(),
                resolved.version.clone(),
                resolved.parent.clone(),
            );
            match at.entry(key) {
                Entry::Vacant(entry) => {
                    entry.insert(crates.len());
                    crates.push(resolved);
                }
                Entry::Occupied(entry) => {
                    // Cargo prints the features the build gives a crate, the same on every line
                    // of it: no proc-macro or build script is in the tree to give a copy others.
                    let known = &mut crates[*entry.get()];
                    if resolved.chain.len() < known.chain.len() {
                        known.chain = resolved.chain;
                    }
                }
            }
        }

        Ok(crates)
    }

    /// The version each dependency of `package` resolves to, by the name its manifest gives it as
    /// the compiler knows it (`-` is `_`, a rename is the name), by its kind and by its target: a
    /// normal and a development dependency, or one for `cfg(unix)` and one for every target,
    /// under one key can resolve to different versions. From
    /// `cargo metadata` with every feature on: the lock file decides versions, features do not.
    pub fn resolved_versions(
        &self,
        package: &Package,
    ) -> Result<BTreeMap<DependencyLookup, String>, ToolError> {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let output = Command::new(cargo)
            .current_dir(&self.root)
            .args(metadata_arguments(&self.root))
            .output()
            .map_err(|error| ToolError(format!("cannot run cargo metadata: {error}")))?;
        if !output.status.success() {
            return Err(ToolError(format!(
                "cargo metadata of the resolution failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }

        let metadata: ResolvedMetadata = serde_json::from_slice(&output.stdout)
            .map_err(|error| ToolError(format!("cannot read cargo metadata: {error}")))?;
        let versions: BTreeMap<&str, &str> = metadata
            .packages
            .iter()
            .map(|listed| (listed.id.as_str(), listed.version.as_str()))
            .collect();
        let own = metadata
            .packages
            .iter()
            .find(|listed| canonical(&listed.manifest_path) == package.manifest_path);
        let node = own.and_then(|own| metadata.resolve.nodes.iter().find(|node| node.id == own.id));

        Ok(node
            .into_iter()
            .flat_map(|node| &node.deps)
            .filter_map(|dependency| {
                let version = versions.get(dependency.pkg.as_str())?;
                Some((dependency, (*version).to_owned()))
            })
            .flat_map(|(dependency, version)| {
                dependency.dep_kinds.iter().map(move |listed| {
                    let kind = match listed.kind.as_deref() {
                        Some("dev") => DependencyKind::Development,
                        Some("build") => DependencyKind::Build,
                        _ => DependencyKind::Normal,
                    };
                    (
                        (dependency.name.clone(), kind, listed.target.clone()),
                        version.clone(),
                    )
                })
            })
            .collect())
    }

    /// The lines of `cargo tree` for `package`, each with its depth. Cargo resolves features and
    /// versions: the output says which crates a build holds, with what.
    fn cargo_tree(&self, package: &Package) -> Result<Vec<(usize, Resolved)>, ToolError> {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        // The directory of the repository: Cargo reads its configuration (a replaced registry)
        // from where it runs.
        let output = Command::new(cargo)
            .current_dir(&self.root)
            .args(tree_arguments(&self.root, package))
            .output()
            .map_err(|error| ToolError(format!("cannot run cargo tree: {error}")))?;
        if !output.status.success() {
            return Err(ToolError(format!(
                "cargo tree of `{}` failed: {}",
                package.name,
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }

        let text = String::from_utf8_lossy(&output.stdout);
        let lines = parse_tree(&text);
        if lines.is_empty() {
            return Err(ToolError(format!(
                "cargo tree of `{}` printed no crate",
                package.name
            )));
        }

        Ok(lines)
    }
}

/// The arguments of the `cargo metadata` that gives the resolution of the repository, locked and
/// with every feature on. Never `--offline`, as the tree's.
fn metadata_arguments(root: &Path) -> Vec<String> {
    [
        "metadata",
        "--format-version",
        "1",
        "--locked",
        "--all-features",
        "--manifest-path",
        &root.join("Cargo.toml").to_string_lossy(),
    ]
    .map(str::to_owned)
    .to_vec()
}

/// The arguments of the `cargo tree` that lists the normal build of `package`, with every
/// feature on and for every target, from the lock file. Never `--offline`: a cargo home fetched
/// for one target lacks the crates of the others.
fn tree_arguments(root: &Path, package: &Package) -> Vec<String> {
    [
        "tree",
        "--manifest-path",
        &root.join("Cargo.toml").to_string_lossy(),
        "--package",
        &package.name,
        "--edges",
        "normal,no-proc-macro",
        "--all-features",
        "--target",
        "all",
        "--locked",
        "--prefix",
        "depth",
        "--format",
        "@ {p} ## {f}",
    ]
    .map(str::to_owned)
    .to_vec()
}

#[derive(Deserialize)]
struct ResolvedMetadata {
    packages: Vec<ResolvedPackage>,
    resolve: Resolve,
}

#[derive(Deserialize)]
struct ResolvedPackage {
    id: String,
    version: String,
    manifest_path: PathBuf,
}

#[derive(Deserialize)]
struct Resolve {
    nodes: Vec<ResolveNode>,
}

#[derive(Deserialize)]
struct ResolveNode {
    id: String,
    deps: Vec<ResolveDependency>,
}

#[derive(Deserialize)]
struct ResolveDependency {
    name: String,
    pkg: String,
    dep_kinds: Vec<ResolveDependencyKind>,
}

/// One way a dependency is taken: `kind` is `null` for a normal one, `"dev"` or `"build"`.
#[derive(Deserialize)]
struct ResolveDependencyKind {
    kind: Option<String>,
    target: Option<String>,
}

/// A crate in the build Cargo resolves for a package.
#[derive(Debug, PartialEq, Eq)]
pub struct Resolved {
    pub name: String,
    /// The version Cargo chose, `0.6.4`.
    pub version: String,
    /// The features Cargo turns on for it in that build, unified over everything that takes it.
    pub features: BTreeSet<String>,
    /// The names of the crates from the package to this one, both included.
    pub chain: Vec<String>,
    /// The crate that takes this one in the chain, with its version (`ring v0.17.14`); empty for
    /// the package itself. Two versions of a crate are two parents.
    pub parent: String,
}

impl Resolved {
    /// The major and the minor of the version, `0.6` of `0.6.4`: what the rules compare
    /// versions by, exactly (`0.60` is not `0.6`).
    pub fn series(&self) -> String {
        series_of(&self.version)
    }

    /// The chain as a finding shows it, the crate with its version at the end.
    pub fn path(&self) -> String {
        let mut names = self.chain.clone();
        if let Some(last) = names.last_mut() {
            *last = format!("{last} v{}", self.version);
        }

        names.join(" → ")
    }
}

/// The major and the minor of `version`, `0.6` of `0.6.4`.
pub fn series_of(version: &str) -> String {
    version.split('.').take(2).collect::<Vec<_>>().join(".")
}

/// The crates of `cargo tree --prefix depth --format "@ {p} ## {f}"`, with their depths. Each
/// line is the depth, `@ `, the package (`name v1.2.3 (/path)`), ` ## `, the features, and ` (*)`
/// where the crate was printed above in full. Lines that are no crate (the headings of the
/// kinds of dependency) are skipped.
fn parse_tree(text: &str) -> Vec<(usize, Resolved)> {
    let mut lines = Vec::new();
    let mut chain: Vec<String> = Vec::new();
    let mut versioned: Vec<String> = Vec::new();

    for line in text.lines() {
        let Some((depth, rest)) = line.split_once("@ ") else {
            continue;
        };
        let (Ok(depth), Some((package, features))) =
            (depth.parse::<usize>(), rest.rsplit_once(" ##"))
        else {
            continue;
        };
        let mut words = package.split(' ');
        let (Some(name), Some(version)) = (words.next(), words.next()) else {
            continue;
        };

        chain.truncate(depth);
        chain.push(name.to_owned());
        versioned.truncate(depth);
        let parent = versioned.last().cloned().unwrap_or_default();
        versioned.push(format!("{name} {version}"));
        lines.push((
            depth,
            Resolved {
                name: name.to_owned(),
                version: version.trim_start_matches('v').to_owned(),
                features: features
                    .trim()
                    .trim_end_matches("(*)")
                    .trim()
                    .split(',')
                    .filter(|feature| !feature.is_empty())
                    .map(str::to_owned)
                    .collect(),
                chain: chain.clone(),
                parent,
            },
        ));
    }

    lines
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
            optional: true,
            uses_default_features: true,
            features: Vec::new(),
            path: None,
            target: None,
        }
    }

    /// What `cargo tree` prints for a crate with `serde` behind `k256` and `rand_core` twice.
    const TREE: &str = "0@ x-core v0.1.0 (/mirror/x/framework/x-core) ## default
1@ k256 v0.13.0 ## getrandom
2@ rand_core v0.6.4 ## alloc,getrandom
3@ getrandom v0.2.17 ## 
1@ rand_core v0.6.4 ## alloc,getrandom (*)
[dev-dependencies]
1@ 1password v1.0.0 (proc-macro) ## 
";

    #[test]
    fn the_tree_gives_each_crate_with_its_chain_and_features() {
        let lines = parse_tree(TREE);

        assert_eq!(lines.len(), 6);
        let (depth, getrandom) = &lines[3];
        assert_eq!(*depth, 3);
        assert_eq!(getrandom.name, "getrandom");
        assert_eq!(getrandom.version, "0.2.17");
        assert!(getrandom.features.is_empty());
        assert_eq!(
            getrandom.path(),
            "x-core → k256 → rand_core → getrandom v0.2.17"
        );
        let (_, repeated) = &lines[4];
        assert_eq!(repeated.chain, ["x-core", "rand_core"]);
        assert_eq!(
            repeated.features,
            BTreeSet::from(["alloc".to_owned(), "getrandom".to_owned()])
        );
        // A crate named like a depth keeps its name.
        assert_eq!(lines[5].1.name, "1password");
    }

    /// The call of `cargo metadata` is locked and never offline either, for the same reason.
    #[test]
    fn the_metadata_is_asked_locked_and_not_offline() {
        let arguments = metadata_arguments(Path::new("/x"));

        assert!(arguments.contains(&"--locked".to_owned()));
        assert!(arguments.contains(&"--all-features".to_owned()));
        assert!(!arguments.contains(&"--offline".to_owned()));
    }

    /// The tree leaves the proc-macros out (X-8 is about the program, not the compiler), and the
    /// build scripts with them: `normal` alone would keep the proc-macros.
    #[test]
    fn r21_tree_leaves_the_proc_macros_out() {
        let package = Package {
            name: "x-core".to_owned(),
            manifest_path: PathBuf::new(),
            dependencies: Vec::new(),
            features: BTreeMap::new(),
        };
        let arguments = tree_arguments(Path::new("/x"), &package);
        let edges = arguments
            .iter()
            .position(|argument| argument == "--edges")
            .map(|at| arguments[at + 1].as_str());

        assert_eq!(edges, Some("normal,no-proc-macro"));
    }

    /// The calls on the real tree are locked and never offline: a cargo home fetched for the host
    /// alone lacks the crates of the other targets, and `--offline` would fail on them.
    #[test]
    fn the_tree_is_asked_locked_and_not_offline() {
        let package = Package {
            name: "x-core".to_owned(),
            manifest_path: PathBuf::new(),
            dependencies: Vec::new(),
            features: BTreeMap::new(),
        };
        let arguments = tree_arguments(Path::new("/x"), &package);

        assert!(arguments.contains(&"--locked".to_owned()));
        assert!(arguments.contains(&"--all-features".to_owned()));
        assert!(!arguments.contains(&"--offline".to_owned()));
    }

    #[test]
    fn a_series_is_the_major_and_the_minor_of_the_version() {
        let resolved = |version: &str| Resolved {
            name: "rand_core".to_owned(),
            version: version.to_owned(),
            features: BTreeSet::new(),
            chain: Vec::new(),
            parent: String::new(),
        };

        assert_eq!(resolved("0.6.4").series(), "0.6");
        assert_eq!(resolved("0.60.1").series(), "0.60");
        assert_ne!(resolved("0.60.1").series(), "0.6");
        assert_eq!(resolved("1").series(), "1");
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

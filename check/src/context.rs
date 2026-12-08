//! What every check reads: the repository's files and its Cargo workspace.

use std::path::{Path, PathBuf};

use crate::cargo_graph::{Package, Workspace};
use crate::lists::Layer;
use crate::report::ToolError;
use crate::repository::Repository;

pub struct Context {
    pub repository: Repository,
    pub workspace: Workspace,
}

impl Context {
    pub fn open(root: &Path) -> Result<Self, ToolError> {
        let repository = Repository::open(root)?;
        let workspace = Workspace::load(repository.root())?;

        Ok(Self {
            repository,
            workspace,
        })
    }

    pub fn root(&self) -> &Path {
        self.repository.root()
    }

    /// The path as a finding shows it.
    pub fn display(&self, path: &Path) -> String {
        self.repository.display(path)
    }

    /// The members of the workspace that lie in a layer, with it.
    pub fn members(&self) -> Vec<(Layer, &Package)> {
        self.workspace
            .packages
            .iter()
            .filter_map(|package| {
                let layer = self.repository.layer_of(package.directory())?;
                Some((layer, package))
            })
            .collect()
    }

    /// The members of one layer.
    pub fn members_of(&self, layer: Layer) -> Vec<&Package> {
        self.members()
            .into_iter()
            .filter(|(of, _)| *of == layer)
            .map(|(_, package)| package)
            .collect()
    }

    /// The crate directories of a layer, members or not.
    pub fn crates_of(&self, layer: Layer) -> Result<Vec<PathBuf>, ToolError> {
        self.repository.crates_of(layer)
    }
}

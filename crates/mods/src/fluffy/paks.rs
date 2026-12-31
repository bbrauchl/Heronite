//! Resolve store-specific loose paths at deployment time.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::loose;
use crate::layers::Layer;
use crate::model::{ModEntry, ModSource};

pub(crate) fn automatic(entry: &ModEntry) -> bool {
    entry.install_folder.is_none() && entry.fomod.is_none() && !matches!(entry.source, ModSource::Thunderstore { .. })
}

pub(crate) use crate::deployment::Renames;

#[derive(Default)]
pub(crate) struct Setup<'a> {
    pub loose: loose::Layout,
    pub enabled: &'a [Layer<'a>],
}

impl crate::deployment::Planner for Setup<'_> {
    fn resolve(&self, game: &Path, roots: &[PathBuf], overwrite: &Path) -> Result<crate::deployment::DeploymentPlan, String> {
        self.plan(game, roots, overwrite)
    }
}

impl Setup<'_> {
    /// Called after removing any stale deployment, so its PAKs do not
    /// count towards the game's patch numbers.
    pub fn plan(&self, _game: &Path, layers: &[PathBuf], _overwrite: &Path) -> Result<HashMap<usize, Renames>, String> {
        let mut plan = crate::deployment::DeploymentPlan::new();
        for (i, (layer, root)) in self.enabled.iter().zip(layers).enumerate() {
            let names = self.loose.renames(layer, root);
            if !names.is_empty() {
                plan.entry(i).or_default().extend(names);
            }
        }
        Ok(plan)
    }
}

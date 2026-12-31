//! Providers inspect staged downloads. Only the core commits the resulting
//! plan, updates the package registry and assigns permanent layer slots.
mod components;
mod recipe;
pub use recipe::{inspect, Recipe};
#[cfg(test)]
pub(crate) mod tests;
mod zip;

use super::{scan, InstallCtx, Staged};
use crate::{
    fluffy::{loose, paks},
    games::Profile,
    CopyRule, Package,
};
use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Provider {
    Zip,
    /// Legacy installs predate extension ids.
    Fluffy,
    Extension(String),
    Fomod,
}

impl Provider {
    pub fn extension(&self) -> Option<&str> {
        match self {
            Self::Extension(id) => Some(id),
            Self::Fluffy => Some("fluffy"),
            _ => None,
        }
    }
}

/// What goes where.
pub enum Plan {
    /// [`crate::layout::auto`] decides.
    Auto,
    /// The FOMOD wizard's result: sources relative to [`Staged::fomod`],
    /// destinations relative to the mod root of the game (`Data`).
    Rules(Vec<CopyRule>),
    /// Independent, game-relative file trees from a checked provider plan.
    Components(Recipe),
}

pub(super) struct Build<'a> {
    pub ctx: &'a InstallCtx<'a>,
    pub staged: &'a Staged,
    pub into: &'a Path,
    pub seeds: Vec<PathBuf>,
    pub cancel: &'a AtomicBool,
}

/// Only native builders can materialize validated plans in staging.
trait Installer {
    type Recipe;
    fn build(&self, job: Build<'_>, entry: &mut Package, recipe: Self::Recipe) -> Result<scan::Scan, String>;
}

/// The legacy name and serialized provider stay readable by earlier builds.
pub struct Overlay;
// Compatibility for callers of the original installer.
pub use Overlay as Zip;
struct Components;

impl Plan {
    pub(super) fn build(self, job: Build<'_>, entry: &mut Package, previous: Option<&Package>) -> Result<scan::Scan, String> {
        match self {
            Self::Auto => Overlay.build(job, entry, None),
            Self::Rules(rules) => Overlay.build(job, entry, Some(rules)),
            // A legacy flat install has no record of its selected options.
            Self::Components(recipe)
                if previous.is_some_and(|old| old.components.is_none())
                    && recipe.parts.iter().filter(|part| !part.part.dummy).take(2).count() != 1 =>
            {
                Overlay.build(job, entry, None)
            }
            Self::Components(recipe) => Components.build(job, entry, recipe),
        }
    }
}

/// Run any game-specific layout adjustments after generic archive recognition.
fn prepare_automatic(profile: &Profile, package: &Package, rules: &mut [CopyRule]) {
    if profile.paks.is_none() || !paks::automatic(package) {
        return;
    }
    for rule in rules {
        let name = rule.source.rsplit('/').next().unwrap_or_default();
        if !rule.is_folder && paks::is_pak(name) {
            rule.destination = name.to_owned();
        }
    }
}

/// Fluffy also handles bare PAKs in otherwise generic game-relative layers.
/// Both deployment and conflict reporting resolve from this exact order.
pub(crate) fn planner<'a>(
    known: Option<&crate::games::KnownGame>,
    loose: loose::Layout,
    enabled: &'a [crate::layers::Layer<'a>],
) -> impl crate::deployment::Planner + 'a {
    paks::Setup { loose, layout: known.and_then(|g| g.paks), enabled }
}

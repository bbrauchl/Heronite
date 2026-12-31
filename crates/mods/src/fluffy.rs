//! Native game-specific deployment and compatibility checks.
pub(crate) mod game_build;
pub mod loose;
pub(crate) mod pak_index;
pub(crate) mod paks;

/// FMM titles supported by this integration. Keep detection tied to a game
/// identity since unrelated games can also ship a file called modinfo.ini.
pub fn supported(steam_id: Option<&str>, title: &str) -> bool {
    // An explicit Steam ID takes precedence over a user-edited title.
    let id = steam_id.map(str::trim).filter(|id| !id.is_empty());
    crate::games::find(id, if id.is_some() { "" } else { title }).is_some_and(|game| game.fluffy)
}

/// Recognition only, to avoid flattening a bundle if the optional reader is missing.
pub fn has_manifest(root: &std::path::Path) -> bool {
    fn visit(dir: &std::path::Path, depth: usize) -> bool {
        crate::fsutil::entries(dir).into_iter().any(|(name, folder)| {
            if !folder {
                return name.eq_ignore_ascii_case("modinfo.ini");
            }
            depth > 0
                && !matches!(name.to_ascii_lowercase().as_str(), "natives" | "nativepc" | "reframework" | "pak_mods" | "fomod")
                && visit(&dir.join(name), depth - 1)
        })
    }
    visit(root, 6)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_supported_games_get_the_fluffy_installer() {
        assert!(supported(Some("1446780"), "Custom title"));
        assert!(supported(Some("2246340"), "Monster Hunter Wilds"));
        assert!(supported(None, "MONSTER HUNTER RISE"));
        assert!(supported(Some("582010"), "Custom title"));
        assert!(supported(None, "Monster Hunter: World"));
        assert!(supported(None, "Monster Hunter World: Iceborne"));
        assert!(!supported(Some("489830"), "Monster Hunter: World"));
        assert!(!supported(Some("489830"), "Monster Hunter Rise"));
        assert!(!supported(None, "Stardew Valley"));
    }

    #[test]
    fn relative_packages_do_not_enable_re_engine_placement() {
        for (id, title) in [("21690", "Resident Evil 5"), ("221040", "Resident Evil 6"), ("582010", "Monster Hunter World")] {
            assert!(supported(Some(id), "Custom title"));
            assert!(supported(None, title));
            assert!(!supported(Some("unknown"), title));
            let game = crate::games::find(Some(id), "").unwrap();
            assert!(game.paks.is_none());
            assert!(!loose::needs_loader(game, "natives/STM/test.mesh"));
        }
    }
}

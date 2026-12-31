use gpui_kit::prelude::*;
use gpui_kit::*;
use heronite_i18n::{tr, trn};
use heronite_mods::conflicts::ModConflicts;

use super::ModsPanel;
use crate::pages::status_pill;
use crate::theme;

pub(super) fn title_with_conflicts(title: impl IntoElement, badges: Vec<AnyElement>) -> Div {
    div().flex().items_center().min_w_0().gap(px(6.)).child(title).when(!badges.is_empty(), |row| {
        row.child(
            div()
                .id("inline-conflict-badges")
                .flex_none()
                .max_w(relative(0.72))
                .overflow_x_scroll()
                .child(div().flex().gap(px(5.)).children(badges)),
        )
    })
}

fn conflict_badge_labels<Id>(c: &ModConflicts<Id>) -> impl Iterator<Item = (&'static str, String, Rgba)> {
    let counts = c.counts;
    let wins = match (counts.mods_overridden, counts.layers_overridden) {
        (0, 0) => None,
        (0, n) => Some(trn!(n, "Overrides {n} layer", "Overrides {n} layers")),
        (n, _) => Some(trn!(n, "Overrides {n} mod", "Overrides {n} mods")),
    };
    let loses = match (counts.overriding_mods, counts.overriding_layers) {
        (0, 0) => None,
        (0, n) => Some(trn!(n, "Overridden by {n} layer", "Overridden by {n} layers")),
        (n, _) => Some(trn!(n, "Overridden by {n} mod", "Overridden by {n} mods")),
    };
    let wins = wins.map(|text| ("wins", text, theme::accent()));
    let loses = loses.map(|text| ("loses", text, theme::warning()));
    let writes = (c.overwritten > 0).then(|| ("writes", format!("{} · {}", tr!("Overwrite"), c.overwritten), theme::warning()));
    wins.into_iter().chain(loses).chain(writes)
}

impl ModsPanel {
    pub(super) fn conflict_badges<Id>(&self, c: &ModConflicts<Id>) -> Vec<AnyElement> {
        conflict_badge_labels(c).map(|(_, text, color)| status_pill(text, color).into_any_element()).collect()
    }
}

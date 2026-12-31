use gpui_kit::prelude::*;
use gpui_kit::*;
use heronite_i18n::{tr, trn};

use heronite_mods::ModEntry;

use super::browse::Source;
use super::{format, Confirm, ModsPanel, Tab, View};
use crate::icons::Icon;
use crate::theme;
use crate::ui::controls::{button, button_sm, caption, card_box, icon_button, ButtonKind};
use crate::ui::fields;
use crate::ui::heading::empty_state;
use crate::ui::icon;

fn matches_search(entry: &ModEntry, terms: &[&str]) -> bool {
    if terms.is_empty() {
        return true;
    }
    let name = entry.name.to_lowercase();
    let author = entry.author.as_deref().unwrap_or_default().to_lowercase();
    let archive = entry.archive.as_deref().unwrap_or_default().to_lowercase();
    terms.iter().all(|term| name.contains(term) || author.contains(term) || archive.contains(term))
}

impl ModsPanel {
    pub(super) fn render_installed(&mut self, v: &View, scroll: ScrollHandle, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut col = div().flex().flex_col().gap(px(12.));
        for n in self.notices(v, cx) {
            col = col.child(n);
        }
        col = col.children(self.jobs_card(v, cx));
        if v.g.list.mods.is_empty() {
            self.reorder = Default::default();
            return if v.jobs.is_empty() { col.child(self.empty_state(v, cx)) } else { col.child(self.overwrite_card(v, window, cx)) };
        }
        let hint = tr!("A mod lower in the list wins a file when two have it");
        col = col.child(
            div()
                .flex()
                .items_baseline()
                .justify_between()
                .gap(px(12.))
                .child(caption(tr!("Load order")).m_0().mt(px(4.)))
                .child(div().min_w_0().truncate().text_size(px(12.)).text_color(theme::text_dim()).child(hint)),
        );
        let query = self.search.read(cx).value().to_lowercase();
        let terms: Vec<_> = query.split_whitespace().collect();
        let rows: Vec<_> = v.g.list.mods.iter().filter(|m| matches_search(m, &terms)).collect();
        let view = self.order_view(rows.iter().map(|m| m.id.clone()).collect(), scroll);
        col = col.child(self.list_tools(cx));
        if rows.is_empty() {
            col = col.child(card_box().p(px(16.)).items_center().text_sm().text_color(theme::text_muted()).child(tr!("No matches")));
        } else {
            let needed = super::render_row::needed_by(&v.g);
            let mut card = card_box().px(px(6.)).py(px(4.));
            for (position, &index) in view.order.iter().enumerate() {
                let m = rows[index];
                let by = needed.get(&m.id).map(Vec::as_slice).unwrap_or(&[]);
                let row = self.mod_row(v, index, view.rows.clone(), m, by, cx);
                card = card.child(self.order_row(&view, index, position, row));
            }
            col = col.child(self.order_drop_area(card, cx));
        }
        col.child(self.overwrite_card(v, window, cx))
    }

    fn list_tools(&self, cx: &mut Context<Self>) -> Div {
        let search = if self.search.read(cx).value().is_empty() {
            fields::search_box(&self.search)
        } else {
            let clear = icon_button("mods-clear-search", Icon::Close, 14., true).tooltip(crate::ui::tooltip(tr!("Clear"))).on_click(
                cx.listener(|this, _, window, cx| {
                    this.search.update(cx, |input, cx| {
                        input.set_value("", window, cx);
                        input.focus(window, cx);
                    });
                    cx.notify();
                }),
            );
            fields::search_box_with(&self.search, clear.into_any_element())
        };
        let mut bar = div().flex().items_center().flex_wrap().gap(px(8.)).child(search);
        let count = self.reorder.selection.ids.len();
        if count > 1 {
            let mut actions =
                div().flex().items_center().gap(px(5.)).child(div().text_sm().text_color(theme::text_muted()).child(format!("×{count}")));
            for (on, label) in [(true, tr!("Enable")), (false, tr!("Disable"))] {
                actions = actions.child(button_sm(format!("mods-bulk-{on}"), ButtonKind::Glass, label).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.service.update(cx, |s, cx| s.set_mods_enabled(&this.key, &this.reorder.selection.ids, on, cx));
                    },
                )));
            }
            bar = bar.child(actions.child(
                icon_button("mods-clear-selection", Icon::Close, 14., true).tooltip(crate::ui::tooltip(tr!("Clear selection"))).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.reorder.selection.clear();
                        cx.notify();
                    }),
                ),
            ));
        } else {
            bar = bar.child(
                div()
                    .flex_1()
                    .min_w(px(180.))
                    .text_right()
                    .text_size(px(12.))
                    .text_color(theme::text_dim())
                    .child(tr!("Ctrl-click to select several rows. Shift-click to select a range.")),
            );
        }
        bar
    }

    fn empty_state(&mut self, v: &View, cx: &mut Context<Self>) -> Div {
        let mut sites = Vec::new();
        if v.g.info.nexus_domain.is_some() {
            sites.push(("mods-empty-nexus", tr!("Browse Nexus Mods"), Source::Nexus));
        }
        if v.g.info.thunderstore.is_some() {
            sites.push(("mods-empty-ts", tr!("Browse Thunderstore"), Source::Thunderstore));
        }
        let file_kind = if sites.is_empty() { ButtonKind::Primary } else { ButtonKind::Glass };
        let mut actions = div().flex().flex_wrap().justify_center().gap(px(10.)).mt(px(6.));
        for (i, (id, label, source)) in sites.into_iter().enumerate() {
            let kind = if i == 0 { ButtonKind::Primary } else { ButtonKind::Glass };
            actions = actions.child(button(id, kind, label).on_click(cx.listener(move |this, _, _, cx| {
                this.browse.source = source;
                this.show_tab(Tab::Browse, cx);
            })));
        }
        actions = actions.child(
            button("mods-empty-file", file_kind, tr!("Add from file\u{2026}"))
                .on_click(cx.listener(|this, _, window, cx| this.choose_mod(false, window, cx))),
        );
        card_box()
            .items_center()
            .pb(px(28.))
            .child(empty_state(
                Icon::AutoAwesome,
                tr!("No mods yet"),
                tr!(
                    "Mods are added here and applied only when you play from Heronite: the game's own files are never changed. Find some online, or drop an archive on this window."
                ),
            ))
            .child(actions)
    }

    fn overwrite_card(&mut self, v: &View, _window: &mut Window, cx: &mut Context<Self>) -> Div {
        let written = v.g.overwrite;
        if written.is_empty() {
            return div();
        }
        let (files, deleted) = (written.files, written.deleted);
        let info = if files > 0 {
            format!("{} \u{b7} {} \u{b7} {}", tr!("Files the game wrote"), format::files(files), format::size(written.bytes))
        } else {
            tr!("The game wrote no files").to_string()
        };
        let removed = (deleted > 0).then(|| trn!(deleted, "{n} file deleted by the game", "{n} files deleted by the game"));
        let key_dir = self.store_dir(cx).join("overwrite");
        let mut card = card_box().px(px(14.)).py(px(12.)).gap(px(10.));
        card = card.child(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(40.))
                        .rounded(px(10.))
                        .bg(theme::white_a(0.07))
                        .child(icon(Icon::Inbox, px(20.), theme::text_muted())),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(div().text_size(px(14.)).font_weight(theme::W_500).child(tr!("Overwrite")))
                        .child(div().text_size(px(12.5)).text_color(theme::text_muted()).child(info))
                        .children(removed.map(|r| div().text_size(px(12.5)).text_color(theme::text_dim()).child(r))),
                ),
        );
        if let Some(input) = self.naming_overwrite.clone() {
            let make = input.clone();
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().child(fields::input_box(&input, false)))
                    .child(button_sm("mods-ow-create", ButtonKind::Primary, tr!("Create mod")).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.overwrite_into_mod(&make, cx);
                        },
                    )))
                    .child(button_sm("mods-ow-cancel", ButtonKind::Ghost, tr!("Cancel")).on_click(cx.listener(|this, _, _, cx| {
                        this.naming_overwrite = None;
                        cx.notify();
                    }))),
            );
        } else if self.confirm == Some(Confirm::ClearOverwrite) {
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(div().flex_1().text_size(px(13.)).text_color(theme::text_primary()).child(if files > 0 {
                        tr!("Delete these {n} files? The game itself is not touched.", n = files)
                    } else {
                        tr!("Forget what the game deleted? The game itself is not touched.").to_string()
                    }))
                    .child(button_sm("mods-ow-no", ButtonKind::Ghost, tr!("Cancel")).on_click(cx.listener(|this, _, _, cx| {
                        this.confirm = None;
                        cx.notify();
                    })))
                    .child(
                        button_sm("mods-ow-yes", ButtonKind::Danger, tr!("Empty"))
                            .on_click(cx.listener(|this, _, _, cx| this.clear_overwrite(cx))),
                    ),
            );
        } else {
            card = card.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(button_sm("mods-ow-open", ButtonKind::Glass, tr!("Open")).on_click(cx.listener(move |this, _, _, cx| {
                        this.open_dir(key_dir.clone(), cx);
                    })))
                    .children((files > 0).then(|| {
                        button_sm("mods-ow-mod", ButtonKind::Glass, tr!("Turn into a mod"))
                            .on_click(cx.listener(|this, _, window, cx| this.start_naming_overwrite(window, cx)))
                    }))
                    .child(
                        button_sm("mods-ow-empty", ButtonKind::Ghost, tr!("Empty"))
                            .on_click(cx.listener(|this, _, _, cx| this.ask(Confirm::ClearOverwrite, cx))),
                    ),
            );
        }
        card
    }

    pub(super) fn render_footer(&mut self, v: Option<&View>, cx: &mut Context<Self>) -> Div {
        let loaded = v.is_some();
        let mods_dir = self.store_dir(cx).join("mods");
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .w_full()
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        button_sm("mods-add-file", ButtonKind::Primary, tr!("Add from file\u{2026}"))
                            .on_click(cx.listener(|this, _, window, cx| this.choose_mod(false, window, cx))),
                    )
                    .child(
                        button_sm("mods-add-folder", ButtonKind::Glass, tr!("Add a folder\u{2026}"))
                            .on_click(cx.listener(|this, _, window, cx| this.choose_mod(true, window, cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(4.))
                    .child(crate::ui::controls::icon_button_sm(
                        "mods-check-updates",
                        ButtonKind::Ghost,
                        Icon::Refresh,
                        tr!("Check for updates"),
                        loaded,
                        cx.listener(|this, _, _, cx| this.check_updates(cx)),
                    ))
                    .child(crate::ui::controls::icon_button_sm(
                        "mods-open-folder",
                        ButtonKind::Ghost,
                        Icon::FolderOpen,
                        tr!("Open mods folder"),
                        true,
                        cx.listener(move |this, _, _, cx| this.open_dir(mods_dir.clone(), cx)),
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{matches_search, ModEntry};

    #[test]
    fn search_combines_terms_across_name_author_and_archive() {
        let entry = ModEntry {
            name: "Forest textures".into(),
            author: Some("Zoë".into()),
            archive: Some("Spring.zip".into()),
            ..Default::default()
        };
        assert!(matches_search(&entry, &[]));
        assert!(matches_search(&entry, &["spring", "zoë", "forest"]));
        assert!(!matches_search(&entry, &["forest", "snow"]));
    }
}

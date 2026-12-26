use std::collections::HashSet;

use gpui_kit::prelude::*;
use gpui_kit::*;
use heronite_i18n::tr;
use heronite_images::ImageRef;
use heronite_mods::fluffy::{self, Group, OptionRow};

use super::{ModsDialog, View};
use crate::dialogs::art_images::whole_picture;
use crate::icons::Icon;
use crate::theme;
use crate::ui::controls::{button_sm, caption, card_box, icon_button_sm, toggle, ButtonKind};
use crate::ui::fields;

fn active_options(v: &View) -> HashSet<(&str, usize)> {
    fluffy::enabled_layers(&v.g.list)
        .into_iter()
        .filter_map(|layer| layer.part.map(|(index, _)| (layer.entry.id.as_str(), index)))
        .collect()
}

impl ModsDialog {
    pub(super) fn fluffy_group_options(&mut self, v: &View, group: &Group<'_>, paused: bool, cx: &mut Context<Self>) -> Div {
        self.fluffy_submenu(&group.rows, &active_options(v), paused, cx).mx(px(6.)).mb(px(8.))
    }

    pub(super) fn fluffy_options(&mut self, v: &View, ids: &[&str], paused: bool, cx: &mut Context<Self>) -> Div {
        let mut body = div().flex().flex_col().gap(px(8.)).mx(px(6.)).mb(px(8.));
        let active = active_options(v);
        let groups = fluffy::groups(&v.g.list)
            .into_iter()
            .filter(|group| group.rows.iter().any(|row| ids.contains(&row.entry.id.as_str())))
            .collect::<Vec<_>>();
        if groups.is_empty() {
            if ids.len() > 1 {
                return body;
            }
            return body.child(
                div()
                    .px(px(10.))
                    .py(px(8.))
                    .text_size(px(12.5))
                    .text_color(theme::text_muted())
                    .child(tr!("Import an add-on for this package to see its options.")),
            );
        }
        for mut group in groups {
            if ids.len() > 1 {
                // The download row already has this part's switch and preview.
                group.rows.retain(|row| {
                    !ids.contains(&row.entry.id.as_str()) || !matches!(row.entry.fluffy.as_deref(), Some([part]) if !part.dummy)
                });
                if group.rows.is_empty() {
                    continue;
                }
            }
            let mut card = div().flex().flex_col().gap(px(4.));
            if group.rows.len() > 1 || group.rows[0].part.name != group.name {
                card = card.child(caption(group.name.to_string()).ml(px(10.)));
            }
            body = body.child(card.child(self.fluffy_submenu(&group.rows, &active, paused, cx)));
        }
        body
    }

    fn fluffy_submenu(&mut self, mut rows: &[OptionRow<'_>], active: &HashSet<(&str, usize)>, paused: bool, cx: &mut Context<Self>) -> Div {
        let mut menu = div().flex().flex_col().gap(px(4.));
        while let Some((&row, rest)) = rows.split_first() {
            let end = rest.iter().take_while(|child| child.depth > row.depth).count();
            let (children, siblings) = rest.split_at(end);
            let key = (row.entry.id.clone(), row.index);
            let open = self.fluffy_submenus.contains(&key);
            let submenu = (!children.is_empty()).then_some((key, open));
            let effective = paused || active.contains(&(row.entry.id.as_str(), row.index));
            menu = menu.child(self.fluffy_option(row, effective, submenu, cx));
            if open && !children.is_empty() {
                menu = menu.child(self.fluffy_submenu(children, active, paused, cx));
            }
            rows = siblings;
        }
        menu
    }

    fn fluffy_option(
        &mut self,
        row: OptionRow<'_>,
        effective: bool,
        submenu: Option<((String, usize), bool)>,
        cx: &mut Context<Self>,
    ) -> Div {
        let OptionRow { entry, index, part, depth, .. } = row;
        let id = entry.id.clone();
        let row_id = format!("fluffy-{id}-{index}");
        let selected = entry.enabled && part.enabled;
        let mut content = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(5.))
            .child(div().text_size(px(14.)).font_weight(theme::W_500).child(part.name.clone()));
        let details = part.author.iter().chain(part.version.iter()).chain(part.categories.iter()).cloned().collect::<Vec<_>>();
        if !details.is_empty() {
            content = content.child(div().text_size(px(12.)).text_color(theme::text_dim()).child(details.join(" · ")));
        }
        if let Some(parent) = &part.addon_for {
            content = content
                .child(div().text_size(px(12.)).text_color(theme::text_muted()).child(tr!("Add-on for {name}", name = parent.clone())));
        }
        if let Some(description) = &part.description {
            content = content.child(div().text_size(px(12.5)).text_color(theme::text_muted()).child(description.clone()));
        }
        if !part.requirements.is_empty() {
            let names = part.requirements.join(", ");
            let waiting = selected && !effective;
            content = content.child(div().text_size(px(12.)).text_color(if waiting { theme::warning() } else { theme::text_dim() }).child(
                if waiting { tr!("Waiting for required mods: {names}", names = names) } else { tr!("Requires {names}", names = names) },
            ));
        }
        let dirs = self.service.read(cx).root().game(&self.key);
        let mut actions = div().flex().flex_wrap().gap(px(5.));
        if !part.dummy {
            let path = fluffy::Layer { entry, part: Some((index, part)) }.path(&dirs);
            actions = actions.child(
                button_sm(format!("{row_id}-files"), ButtonKind::Ghost, tr!("Open files"))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_dir(path.clone(), cx))),
            );
        }
        if let Some(url) = part.homepage.clone() {
            actions = actions.child(
                button_sm(format!("{row_id}-homepage"), ButtonKind::Ghost, tr!("Mod homepage"))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_url(url.clone(), cx))),
            );
        }

        if !part.dummy || part.homepage.is_some() {
            content = content.child(actions);
        }
        let preview = part.preview(&dirs, &id, index).map(|path| {
            let key = format!("{row_id}-preview:{}", entry.installed_at);
            let file = path.to_string_lossy().into_owned();
            let src = self.images.update(cx, |images, _| images.get_whole(&key, vec![ImageRef::File(path.clone())], 128., 90.));
            whole_picture(src)
                .id(format!("{row_id}-open-preview"))
                .w(px(128.))
                .h(px(90.))
                .flex_none()
                .rounded(px(8.))
                .cursor_pointer()
                .tooltip(crate::ui::tooltip(tr!("Open mod screenshot")))
                .on_click(cx.listener(move |this, _, _, cx| this.open_url(file.clone(), cx)))
        });
        let switch = (!part.dummy).then(|| {
            let part_key = part.key.clone();
            toggle(format!("{row_id}-enabled"), selected, false).on_click(cx.listener(move |this, _, _, cx| {
                let game_key = this.key.clone();
                this.service.update(cx, |s, cx| s.set_fluffy_part(&game_key, &id, &part_key, !selected, cx));
            }))
        });
        let submenu = submenu.map(|(key, open)| {
            icon_button_sm(
                format!("{row_id}-submenu"),
                ButtonKind::Ghost,
                if open { Icon::ExpandMore } else { Icon::ChevronRight },
                if open { tr!("Hide add-ons") } else { tr!("Show add-ons") },
                true,
                cx.listener(move |this, _, _, cx| {
                    if !this.fluffy_submenus.remove(&key) {
                        this.fluffy_submenus.insert(key.clone());
                    }
                    cx.notify();
                }),
            )
        });
        div()
            .flex()
            .items_start()
            .gap(px(12.))
            .ml(px(depth.min(4) as f32 * 16.))
            .px(px(10.))
            .py(px(8.))
            .rounded(px(8.))
            .bg(theme::white_a(0.045))
            .children(submenu)
            .children(preview)
            .child(content)
            .children(switch)
    }

    pub(super) fn fluffy_presets(&self, v: &View, cx: &mut Context<Self>) -> Div {
        let names = self.preset_name.clone();
        let save =
            button_sm("fluffy-save-loadout", ButtonKind::Primary, tr!("Save loadout")).on_click(cx.listener(move |this, _, window, cx| {
                let name = names.read(cx).value().trim().to_string();
                if !name.is_empty() {
                    let key = this.key.clone();
                    this.service.update(cx, |s, cx| s.save_fluffy_preset(&key, name, cx));
                    names.update(cx, |input, cx| input.set_value("", window, cx));
                }
            }));
        let mut card = card_box().px(px(14.)).py(px(12.)).gap(px(10.)).child(caption(tr!("Saved loadouts")));
        for (index, preset) in v.g.list.fluffy_presets.iter().enumerate() {
            let name = preset.name.clone();
            let remove_name = name.clone();
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().truncate().text_size(px(13.)).child(name.clone()))
                    .child(button_sm(format!("fluffy-load-{index}"), ButtonKind::Glass, tr!("Apply")).on_click(cx.listener(
                        move |this, _, _, cx| {
                            let key = this.key.clone();
                            this.service.update(cx, |s, cx| s.apply_fluffy_preset(&key, &name, cx));
                        },
                    )))
                    .child(icon_button_sm(
                        format!("fluffy-remove-{index}"),
                        ButtonKind::Ghost,
                        Icon::DeleteOutline,
                        tr!("Remove loadout"),
                        true,
                        cx.listener(move |this, _, _, cx| {
                            let key = this.key.clone();
                            this.service.update(cx, |s, cx| s.remove_fluffy_preset(&key, &remove_name, cx));
                        }),
                    )),
            );
        }
        card.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().flex_1().min_w_0().child(fields::input_box(&self.preset_name, false)))
                .child(save),
        )
    }
}

use std::collections::HashMap;

use gpui_kit::prelude::*;
use gpui_kit::*;
use heronite_i18n::{tr, trn};
use heronite_images::ImageRef;
use heronite_mods::conflicts::ModConflicts;
use heronite_mods::fluffy::{self, InstalledGroup};
use heronite_mods::{ModEntry, ModSource};

use super::{format, name_of, Confirm, ModsPanel, View};
use crate::dialogs::art_images::picture;
use crate::icons::Icon;
use crate::pages::{status_pill, tag_pill};
use crate::services::mods::GameMods;
use crate::theme;
use crate::ui::controls::{button_sm, caption, toggle, ButtonKind};
use crate::ui::fields;
use crate::ui::icon;

#[derive(Clone)]
struct DragMod {
    ids: Vec<String>,
    name: SharedString,
    from: usize,
}

impl DragMod {
    fn target<'a>(&self, entries: &'a [(usize, String)]) -> Option<(&'a str, bool)> {
        let after = self.from <= entries.first()?.0;
        let mut anchors = entries.iter().filter(|(_, id)| !self.ids.contains(id));
        let (_, id) = if after { anchors.next_back()? } else { anchors.next()? };
        Some((id, after))
    }
}

struct DragChip(SharedString);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ModRowKind {
    Standalone,
    Download,
    ManagedDownload,
}

impl Render for DragChip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        crate::ui::glass::glass_menu_surface(theme::R_ITEM)
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(8.))
            .text_size(px(13.5))
            .text_color(theme::text_primary())
            .child(icon(Icon::DragIndicator, px(16.), theme::text_dim()))
            .child(self.0.clone())
    }
}

fn drag_handle(id: &str, drag: DragMod) -> Stateful<Div> {
    div()
        .id(format!("mods-drag-{id}"))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(20.))
        .h(px(40.))
        .rounded(px(6.))
        .cursor(CursorStyle::OpenHand)
        .hover(|s| s.bg(theme::white_a(0.06)))
        .tooltip(crate::ui::tooltip(tr!("Drag to change the order")))
        .on_drag(drag, |d, _, _, cx| cx.new(|_| DragChip(d.name.clone())))
        .child(icon(Icon::DragIndicator, px(18.), theme::text_dim()))
}

fn metadata_badge(id: String, label: &'static str, hint: &'static str) -> Stateful<Div> {
    div().id(id).flex_none().tooltip(crate::ui::tooltip(hint)).child(tag_pill(label))
}

fn row_title(name: impl Into<SharedString>, version: Option<&str>) -> Div {
    div()
        .flex()
        .items_baseline()
        .gap(px(8.))
        .child(div().min_w_0().truncate().text_size(px(14.)).font_weight(theme::W_500).child(name.into()))
        .children(version.map(|version| div().flex_none().text_size(px(12.)).text_color(theme::text_dim()).child(version.to_string())))
}

fn row_meta() -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(7.))
        .gap_y(px(3.))
        .overflow_hidden()
        .text_size(px(12.5))
        .text_color(theme::text_muted())
}

fn row_details(thumb: Div, title: impl IntoElement, meta: Div) -> Div {
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap(px(12.))
        .child(thumb)
        .child(div().flex().flex_col().flex_1().min_w_0().gap(px(3.)).child(title).child(meta))
}

/// For each mod, the names of the mods that list it as a dependency
/// (Thunderstore: `Namespace-Name`).
pub(super) fn needed_by(g: &GameMods) -> HashMap<String, Vec<String>> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for m in &g.list.mods {
        for dep in &m.depends_on {
            let owner = g.list.mods.iter().find(|o| match &o.source {
                ModSource::Thunderstore { namespace, name, .. } => format!("{namespace}-{name}").eq_ignore_ascii_case(dep),
                _ => false,
            });
            if let Some(o) = owner {
                out.entry(o.id.clone()).or_default().push(m.name.clone());
            }
        }
    }
    out
}

impl ModsPanel {
    fn row_frame(&self, id: &str, entries: Vec<(usize, String)>, cx: &mut Context<Self>) -> Stateful<Div> {
        let anchors = entries.clone();
        div()
            .id(format!("mods-row-{id}"))
            .flex()
            .flex_col()
            .rounded(px(theme::R_ITEM))
            .drag_over::<DragMod>(move |s, drag, _, _| match drag.target(&anchors) {
                Some((_, true)) => s.border_b_2().border_color(theme::accent()),
                Some((_, false)) => s.border_t_2().border_color(theme::accent()),
                None => s,
            })
            .on_drop::<DragMod>(cx.listener(move |this, drag: &DragMod, _, cx| {
                cx.stop_propagation();
                if let Some((target, after)) = drag.target(&entries) {
                    let key = this.key.clone();
                    this.service.update(cx, |service, cx| service.move_downloads(&key, &drag.ids, target, after, cx));
                }
            }))
    }

    pub(super) fn group_row(
        &mut self,
        v: &View,
        group: InstalledGroup<'_>,
        needed: &HashMap<String, Vec<String>>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = group.id();
        let title = group.name();
        let members = group.members();
        let downloads = members.len();
        let has_fluffy = members.iter().any(|(_, entry)| entry.fluffy.is_some());
        let source = format::source_label(&members[0].1.source);
        let mixed_sources = members.iter().any(|(_, entry)| format::source_label(&entry.source) != source);
        let author = members[0]
            .1
            .author
            .as_deref()
            .filter(|author| !author.is_empty() && members.iter().all(|(_, entry)| entry.author.as_deref() == Some(*author)));
        let entries = members.into_iter().map(|(index, entry)| (index, entry.id.clone())).collect::<Vec<_>>();
        let (first, files, kind, options) = match &group {
            InstalledGroup::Downloads(files) => (files[0].1, files, ModRowKind::Download, None),
            InstalledGroup::Fluffy { options, downloads } => (options.rows[0].entry, downloads, ModRowKind::ManagedDownload, Some(options)),
        };
        let drag = DragMod { ids: entries.iter().map(|(_, id)| id.clone()).collect(), name: title.to_string().into(), from: entries[0].0 };
        let mut row = self.row_frame(&id, entries, cx);
        if self.confirm == Some(Confirm::RemoveGroup(id.clone())) {
            let ids = drag.ids;
            let shared = fluffy::installed_groups(&v.g.list, true)
                .into_iter()
                .any(|group| group.id() != id && group.members().iter().any(|(_, entry)| ids.contains(&entry.id)));
            let mut message =
                trn!(ids.len(), "Remove {name} and its {n} download?", "Remove {name} and its {n} downloads?", name = title.to_string());
            if shared {
                message.push(' ');
                message.push_str(tr!("This also removes options from other menus that use these downloads."));
            }
            let confirm =
                button_sm(format!("mods-rm-yes-{id}"), ButtonKind::Danger, tr!("Remove")).on_click(cx.listener(move |this, _, _, cx| {
                    this.confirm = None;
                    let key = this.key.clone();
                    this.service.update(cx, |service, cx| service.remove_downloads(&key, ids.clone(), cx));
                    cx.notify();
                }));
            return row.child(self.removal_prompt(&id, message, confirm, cx));
        }
        let paused = v.g.list.paused_groups.contains(&id);
        let switch = {
            let id = id.clone();
            let label = if paused { tr!("Resume mod group") } else { tr!("Pause mod group") };
            toggle(format!("mods-sw-{id}"), !paused, false).tooltip(crate::ui::tooltip(label)).on_click(cx.listener(
                move |this, _, _, cx| {
                    let key = this.key.clone();
                    this.service.update(cx, |service, cx| service.set_group_paused(&key, &id, !paused, cx));
                },
            ))
        };
        let configuring = self.configuring.as_deref() == Some(id.as_str());
        let conflicts =
            v.g.conflicts
                .as_ref()
                .and_then(|c| c.per_group.get(&id))
                .filter(|c| !paused && (!c.overrides.is_empty() || !c.overridden_by.is_empty()));
        let expanded = self.expanded.contains(&id);
        let thumb = self.thumb(first, cx);
        let mut meta = row_meta().child(metadata_badge(
            format!("mods-source-{id}"),
            if mixed_sources { tr!("Mixed sources") } else { source },
            if mixed_sources { tr!("This group contains downloads from multiple sources.") } else { tr!("Download source") },
        ));
        if has_fluffy {
            meta = meta.child(metadata_badge(
                format!("mods-fluffy-{id}"),
                tr!("Fluffy"),
                tr!("Contains downloads Heronite manages as Fluffy packages."),
            ));
        }
        if downloads > 1 {
            meta = meta.child(div().flex_none().child(trn!(downloads, "{n} download", "{n} downloads")));
        }
        if let Some(author) = author {
            meta = meta.child(div().min_w_0().max_w(px(150.)).truncate().child(author.to_string()));
        }
        if let Some(c) = conflicts {
            meta = meta.children(self.conflict_badges(&id, c, expanded, true, cx));
        }
        row = row.child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(6.))
                .py(px(8.))
                .child(drag_handle(&id, drag))
                .child(switch)
                .child(row_details(thumb, row_title(title.to_string(), None), meta))
                .child(self.configure_button(id.clone(), configuring, cx))
                .child(self.more_button(&id, cx)),
        );
        if expanded {
            if let Some(c) = conflicts {
                row = row.child(conflict_list(&v.g, c));
            }
        }
        if configuring {
            if paused {
                row = row.child(
                    div()
                        .mx(px(16.))
                        .mb(px(8.))
                        .text_size(px(12.5))
                        .text_color(theme::text_muted())
                        .child(tr!("This group is paused. Turn it back on to apply your choices.")),
                );
            }
            if let Some(options) = options {
                row = row.child(self.fluffy_group_options(v, options, paused, cx));
            } else if files.iter().any(|(_, entry)| entry.fluffy.is_some()) {
                let ids = files.iter().map(|(_, entry)| entry.id.as_str()).collect::<Vec<_>>();
                row = row.child(self.fluffy_options(v, &ids, paused, cx));
            }
            let mut downloads = div().flex().flex_col().gap(px(3.)).mx(px(6.)).ml(px(20.)).mb(px(8.));
            if options.is_some() && !files.is_empty() {
                downloads = downloads.child(caption(tr!("Downloads")).ml(px(10.)));
            }
            for &(index, entry) in files {
                let by = needed.get(&entry.id).map(Vec::as_slice).unwrap_or(&[]);
                let kind = if entry.fluffy.is_some() { ModRowKind::ManagedDownload } else { kind };
                downloads = downloads.child(self.mod_row(v, index, entry, by, kind, true, cx));
            }
            if !files.is_empty() {
                row = row.child(downloads);
            }
        }
        row
    }

    fn configure_button(&self, id: String, configuring: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let label = if configuring { tr!("Hide options") } else { tr!("Configure") };
        let kind = if configuring { ButtonKind::Glass } else { ButtonKind::Ghost };
        button_sm(format!("mods-configure-{id}"), kind, label).on_click(cx.listener(move |this, _, _, cx| {
            this.configuring = (this.configuring.as_deref() != Some(id.as_str())).then(|| id.clone());
            cx.notify();
        }))
    }

    fn removal_prompt(&self, id: &str, message: impl Into<SharedString>, confirm: Stateful<Div>, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(10.))
            .py(px(14.))
            .child(div().flex_1().text_size(px(13.5)).line_height(px(19.)).child(message.into()))
            .child(button_sm(format!("mods-rm-no-{id}"), ButtonKind::Ghost, tr!("Cancel")).on_click(cx.listener(|this, _, _, cx| {
                this.confirm = None;
                cx.notify();
            })))
            .child(confirm)
    }

    fn more_button(&self, id: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = id.to_string();
        div()
            .id(format!("mods-more-{id}"))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(32.))
            .rounded_full()
            .cursor_pointer()
            .bg(if self.menu.as_ref().is_some_and(|m| m.id == id) { theme::white_a(0.10) } else { transparent_black() })
            .hover(|s| s.bg(theme::white_a(0.10)))
            .child(icon(Icon::MoreHoriz, px(20.), theme::text_muted()))
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| this.open_menu(&id, ev.position(), cx)))
    }

    pub(super) fn mod_row(
        &mut self,
        v: &View,
        index: usize,
        m: &ModEntry,
        needed: &[String],
        kind: ModRowKind,
        numbered: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = m.id.clone();
        let conflicts = v.g.conflicts.as_ref().and_then(|c| c.per_mod.get(&m.id)).filter(|_| m.enabled);
        let expanded = self.expanded.contains(&id);
        let download = kind != ModRowKind::Standalone;
        let configurable = !download && m.fluffy.is_some();
        let configuring = configurable && self.configuring.as_deref() == Some(id.as_str());
        let name: SharedString = if download { m.download_name().to_string() } else { m.name.clone() }.into();
        let has_selected_parts = m.fluffy.as_ref().is_none_or(|parts| parts.iter().any(|part| part.enabled && !part.dummy));
        let enabled = m.enabled && has_selected_parts;

        let mut row = self.row_frame(&id, vec![(index, id.clone())], cx);

        if self.confirm == Some(Confirm::Remove(id.clone())) {
            let rid = id.clone();
            let confirm = button_sm(format!("mods-rm-yes-{id}"), ButtonKind::Danger, tr!("Remove"))
                .on_click(cx.listener(move |this, _, _, cx| this.remove_mod(&rid, cx)));
            return row
                .child(self.removal_prompt(
                    &id,
                    tr!("Remove {name}? Its files are deleted; the game is not touched.", name = name.to_string()),
                    confirm,
                    cx,
                ))
                .into_any_element();
        }

        let handle = drag_handle(&id, DragMod { ids: vec![id.clone()], name: name.clone(), from: index });
        let sw = (kind != ModRowKind::ManagedDownload).then(|| {
            let id = id.clone();
            let needs_choices =
                m.fluffy.as_ref().is_some_and(|parts| !has_selected_parts && !matches!(parts.as_slice(), [part] if !part.dummy));
            toggle(SharedString::from(format!("mods-sw-{id}")), enabled, needs_choices)
                .on_click(cx.listener(move |this, _, _, cx| this.set_enabled(&id, !enabled, cx)))
        });
        let thumb = self.thumb(m, cx);

        let title: AnyElement = match &self.rename {
            Some(r) if r.id == id => div()
                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                    if ev.keystroke.key == "escape" {
                        this.rename = None;
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .child(fields::input_box(&r.input, false))
                .into_any_element(),
            _ => row_title(name.clone(), m.version.as_deref()).into_any_element(),
        };

        let mut meta = row_meta();
        if !download {
            meta = meta.child(metadata_badge(format!("mods-source-{id}"), format::source_label(&m.source), tr!("Download source")));
        }
        if m.fluffy.is_some() && kind != ModRowKind::ManagedDownload {
            meta = meta.child(metadata_badge(
                format!("mods-fluffy-{id}"),
                tr!("Fluffy"),
                tr!("Heronite manages this download as a Fluffy package."),
            ));
        }
        if let Some(author) = m.author.clone().filter(|a| !download && !a.is_empty()) {
            meta = meta.child(div().min_w_0().max_w(px(150.)).truncate().child(author));
        }
        if numbered {
            meta = meta.child(div().flex_none().child(tr!("Position {n}", n = index + 1)));
        }
        if kind == ModRowKind::Download {
            if let Some([part]) = m.fluffy.as_deref() {
                if let Some(parent) = &part.addon_for {
                    meta = meta.child(div().truncate().child(tr!("Add-on for {name}", name = parent.clone())));
                }
                if !part.requirements.is_empty() {
                    let names = part.requirements.join(", ");
                    let waiting = enabled && v.g.conflicts.is_some() && conflicts.is_none();
                    let label = if waiting {
                        tr!("Waiting for required mods: {names}", names = names)
                    } else {
                        tr!("Requires {names}", names = names)
                    };
                    meta = meta.child(div().truncate().when(waiting, |d| d.text_color(theme::warning())).child(label));
                }
            }
        }
        let misplaced = v.misplaced.contains(&m.id);
        let checking = misplaced && self.checking.contains(&id);
        if misplaced {
            let id = id.clone();
            meta = meta.child(
                div()
                    .id(SharedString::from(format!("mods-check-{id}")))
                    .flex_none()
                    .cursor_pointer()
                    .opacity(if checking { 1. } else { 0.92 })
                    .hover(|s| s.opacity(1.))
                    .tooltip(crate::ui::tooltip(tr!("The game will probably not see this mod. Click to see why.")))
                    .child(status_pill(tr!("Check files"), theme::warning()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.checking.remove(&id) {
                            this.checking.insert(id.clone());
                        }
                        cx.notify();
                    })),
            );
        }
        if let Some(c) = conflicts {
            meta = meta.children(self.conflict_badges(&id, c, expanded, false, cx));
        }
        if !needed.is_empty() {
            meta = meta
                .child(div().min_w_0().truncate().text_color(theme::text_dim()).child(tr!("Needed by {names}", names = needed.join(", "))));
        }

        let update = m.update.as_ref().map(|u| {
            let id = id.clone();
            let label = match &m.version {
                Some(from) => tr!("Update {from} \u{2192} {to}", from = from.clone(), to = u.version.clone()),
                None => tr!("Update to {to}", to = u.version.clone()),
            };
            div()
                .id(SharedString::from(format!("mods-update-{id}")))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(5.))
                .h(px(26.))
                .px(px(10.))
                .rounded_full()
                .bg(theme::accent_tint())
                .text_size(px(12.5))
                .text_color(theme::accent())
                .cursor_pointer()
                .hover(|s| s.bg(theme::accent_tint_border()))
                .child(icon(Icon::Update, px(14.), theme::accent()))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let key = this.key.clone();
                    this.service.update(cx, |s, cx| s.update(&key, &id, cx));
                }))
        });

        let configure = configurable.then(|| self.configure_button(id.clone(), configuring, cx));
        let more = self.more_button(&id, cx);

        row = row.child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(6.))
                .py(px(8.))
                .child(handle)
                .children(sw)
                .child(row_details(thumb, title, meta).when(!m.enabled, |d| d.opacity(0.55)))
                .children(update)
                .children(configure)
                .child(more),
        );
        if checking {
            row = row.child(self.check_files(m, cx));
        }
        if expanded {
            if let Some(c) = conflicts {
                row = row.child(conflict_list(&v.g, c));
            }
        }
        if configuring {
            row = row.child(self.fluffy_options(v, &[id.as_str()], false, cx));
        }
        row.into_any_element()
    }

    fn check_files(&self, m: &ModEntry, cx: &mut Context<Self>) -> Div {
        let id = m.id.clone();
        let c: Hsla = theme::warning().into();
        let mut actions = div().flex().flex_wrap().gap(px(8.)).child({
            let id = id.clone();
            button_sm(SharedString::from(format!("mods-check-open-{id}")), ButtonKind::Glass, tr!("Open folder")).on_click(cx.listener(
                move |this, _, _, cx| {
                    let dir = this.mod_dir(&id, cx);
                    this.open_dir(dir, cx);
                },
            ))
        });
        if let Some(url) = m.source.page_url() {
            actions = actions.child(
                button_sm(SharedString::from(format!("mods-check-page-{id}")), ButtonKind::Glass, tr!("Open mod page"))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_url(url.clone(), cx))),
            );
        }
        if m.archive.is_some() {
            let id = id.clone();
            actions = actions.child(
                button_sm(SharedString::from(format!("mods-check-again-{id}")), ButtonKind::Glass, tr!("Reinstall")).on_click(cx.listener(
                    move |this, _, _, cx| {
                        let key = this.key.clone();
                        this.service.update(cx, |s, cx| s.reinstall(&key, &id, cx));
                    },
                )),
            );
        }
        actions = actions.child(
            button_sm(SharedString::from(format!("mods-check-remove-{id}")), ButtonKind::Ghost, tr!("Remove"))
                .on_click(cx.listener(move |this, _, _, cx| this.ask(Confirm::Remove(id.clone()), cx))),
        );
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .mx(px(36.))
            .mb(px(8.))
            .px(px(14.))
            .py(px(10.))
            .rounded(px(12.))
            .bg(Hsla { a: 0.09, ..c })
            .border_1()
            .border_color(Hsla { a: 0.24, ..c })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(theme::W_500)
                            .text_color(theme::text_primary())
                            .child(tr!("The game will probably not see this mod")),
                    )
                    .child(div().text_size(px(12.5)).line_height(px(17.)).text_color(theme::text_muted()).child(tr!(
                        "Its files were installed, but none of them is in a folder the game has, so they are not where the game looks. Compare the mod's folder with the instructions on its page. If they name a folder, set it in Game \u{2192} Mods go into and reinstall."
                    ))),
            )
            .child(actions)
    }

    fn thumb(&mut self, m: &ModEntry, cx: &mut Context<Self>) -> Div {
        let dirs = self.service.read(cx).root().game(&self.key);
        let preview = m.fluffy.iter().flatten().enumerate().find_map(|(i, part)| part.preview(&dirs, &m.id, i));
        let mut chain: Vec<_> = preview.into_iter().map(ImageRef::File).collect();
        chain.extend(m.picture.as_ref().filter(|url| url.starts_with("http")).cloned().map(ImageRef::Url));
        let src = if chain.is_empty() {
            None
        } else {
            self.images.update(cx, |im, _| im.get(&format!("mod:{}:{}", m.id, m.installed_at), chain, 44., 44.))
        };
        match src {
            Some(src) => picture(Some(src)).size(px(44.)).flex_none().rounded(px(10.)),
            None => div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(44.))
                .rounded(px(10.))
                .bg(theme::white_a(0.07))
                .text_size(px(17.))
                .font_family(theme::font_heading())
                .text_color(theme::text_muted())
                .child(format::initial(&m.name)),
        }
    }

    fn conflict_badges(&self, id: &str, c: &ModConflicts, expanded: bool, grouped: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut badges = Vec::new();
        let warning = if c.fully_overridden {
            Some(tr!("Fully overridden").to_string())
        } else if !c.overridden_by.is_empty() {
            Some(tr!("Overridden by {n}", n = c.overridden_by.len()))
        } else {
            None
        };
        let badge = |direction, text, color| {
            let gpui_id = SharedString::from(if grouped { format!("mods-conf-{direction}-{id}") } else { format!("mods-conf-{id}") });
            let id = id.to_string();
            div()
                .id(gpui_id)
                .flex_none()
                .cursor_pointer()
                .opacity(if expanded { 1. } else { 0.92 })
                .hover(|s| s.opacity(1.))
                .child(status_pill(text, color))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.expanded.remove(&id) {
                        this.expanded.insert(id.clone());
                    }
                    cx.notify();
                }))
                .into_any_element()
        };
        if !c.overrides.is_empty() && (grouped || warning.is_none()) {
            badges.push(badge("wins", tr!("Overrides {n}", n = c.overrides.len()), theme::accent()));
        }
        if let Some(text) = warning {
            badges.push(badge("loses", text, theme::warning()));
        }
        badges
    }
}

fn conflict_list(g: &GameMods, c: &ModConflicts) -> Div {
    let section = |title: SharedString, color: Rgba, rows: &[(String, usize)]| {
        div()
            .flex()
            .flex_col()
            .gap(px(3.))
            .child(div().text_size(px(12.)).font_weight(theme::W_500).text_color(color).child(title))
            .children(rows.iter().map(|(id, n)| {
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .text_size(px(12.5))
                    .child(div().min_w_0().truncate().text_color(theme::text_primary()).child(name_of(g, id).to_string()))
                    .child(div().flex_none().text_color(theme::text_dim()).child(format::files(*n as u64)))
            }))
    };
    let mut col = div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .mx(px(36.))
        .mb(px(8.))
        .px(px(14.))
        .py(px(10.))
        .rounded(px(12.))
        .bg(theme::white_a(0.04))
        .border_1()
        .border_color(theme::white_a(0.07));
    if !c.overrides.is_empty() {
        let n = c.overrides.len();
        col = col.child(section(trn!(n, "Wins files from {n} mod", "Wins files from {n} mods").into(), theme::accent(), &c.overrides));
    }
    if !c.overridden_by.is_empty() {
        let n = c.overridden_by.len();
        col = col.child(section(trn!(n, "Loses files to {n} mod", "Loses files to {n} mods").into(), theme::warning(), &c.overridden_by));
    }
    col
}

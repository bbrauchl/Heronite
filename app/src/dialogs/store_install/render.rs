use gpui_kit::prelude::*;
use gpui_kit::*;
use heronite_epic::util::file_size_local;
use heronite_i18n::tr;
use serde_json::Value;

use super::{install_platform_name, language_name, platform_name, text_of, Loaded, StoreInstallDialog};
use crate::dialogs::DialogEvent;
use crate::icons::Icon;
use crate::services::downloads::Store;
use crate::theme;
use crate::ui::controls::{action_button, button, caption, card, checkbox, ButtonKind};
use crate::ui::dialog::{dialog, DialogProps};
use crate::ui::fields::{choose_path, meta_text, path_field, select_field, select_menu_field, SelectOption};
use crate::ui::icon;

fn size_spinner() -> AnyElement {
    let spinner = icon(Icon::FaSpinner, px(16.), theme::text_primary());
    if !theme::animations() {
        return spinner.into_any_element();
    }
    spinner
        .with_animation(
            "store-install-size-spinner",
            Animation::new(std::time::Duration::from_secs(1)).repeat().with_max_fps(30.),
            |element, t| element.with_transformation(Transformation::rotate(percentage(t))),
        )
        .into_any_element()
}

impl StoreInstallDialog {
    fn size_row(&self) -> Div {
        let cell = |ic: Icon, label: &str, value: String| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(icon(ic, px(16.), theme::text_primary()))
                .child(div().text_size(px(13.)).text_color(theme::text_muted()).child(format!("{label}:")))
                .child(div().text_size(px(14.)).font_weight(theme::W_BOLD).text_color(theme::text_primary()).child(value))
        };
        let mut row = div().flex().flex_wrap().gap_x(px(28.)).gap_y(px(6.));
        if self.info.is_some() {
            let download_available = match &self.info {
                Some(Loaded::Itch(info)) => info.download_available,
                _ => true,
            };
            if download_available {
                row = row.child(cell(Icon::Download, tr!("Download size"), file_size_local(self.download_bytes()))).child(cell(
                    Icon::FaHardDrive,
                    tr!("Install size"),
                    file_size_local(self.disk_bytes()),
                ));
            } else {
                row = row.child(
                    div()
                        .w_full()
                        .text_size(px(13.))
                        .text_color(theme::caution_text())
                        .child(tr!("Butler cannot download this upload directly. Choose a local ZIP archive below.")),
                );
            }
        } else if let Some(err) = &self.info_error {
            row = row.child(
                div().w_full().text_size(px(14.)).text_color(theme::danger_text()).child(err.lines().next().unwrap_or("").to_string()),
            );
        } else {
            row = row.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(size_spinner())
                    .child(div().text_size(px(13.)).text_color(theme::text_muted()).child(tr!("Getting download and install size..."))),
            );
        }
        row
    }

    fn space_line(&self) -> Option<Div> {
        let space = self.space.as_ref()?;
        let after = self.free_after_queue()? - self.disk_bytes();
        let enough = self.info.is_none() || after >= 0.;
        let mut line = div()
            .text_size(px(13.))
            .text_color(theme::text_muted())
            .flex()
            .flex_wrap()
            .gap(px(4.))
            .child(tr!("Space available: {space}", space = space.message));
        if self.reserved > 0 {
            line = line.child(tr!("({size} for the download queue)", size = file_size_local(self.reserved as f64)));
        }
        if self.info.is_some() && enough {
            line = line.child(tr!(" - After install: {size}", size = file_size_local(after)));
        }
        if !space.writable {
            line = line.child(div().text_color(theme::caution_text()).child(tr!("Warning: path might not be writable.")));
        }
        if !enough {
            line = line.child(div().text_color(theme::caution_text()).child(tr!("(Not enough disk space)")));
        }
        Some(line)
    }

    fn choice_row(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        if self.store == Store::Itch {
            if self.platforms.len() < 2 {
                return None;
            }
            let platforms: Vec<(SharedString, bool)> =
                self.platforms.iter().map(|p| (install_platform_name(self.store, p).into(), *p == self.platform)).collect();
            return Some(select_field(
                "store-platform",
                Some(tr!("Install as:")),
                install_platform_name(self.store, &self.platform),
                false,
                self.platform_open,
                platforms,
                cx,
                |this: &mut Self, _, cx| {
                    this.platform_open = !this.platform_open;
                    cx.notify();
                },
                |this: &mut Self, i, _, cx| {
                    this.platform_open = false;
                    this.set_platform(i, cx);
                    cx.notify();
                },
            ));
        }
        if self.store != Store::Gog {
            return None;
        }
        let platforms: Vec<(SharedString, bool)> = self.platforms.iter().map(|p| (platform_name(p).into(), *p == self.platform)).collect();
        let platform = select_field(
            "store-platform",
            Some(tr!("Platform:")),
            platform_name(&self.platform),
            self.platforms.len() < 2,
            self.platform_open,
            platforms,
            cx,
            |this: &mut Self, _, cx| {
                this.platform_open = !this.platform_open;
                this.language_open = false;
                this.build_open = false;
                cx.notify();
            },
            |this: &mut Self, i, _, cx| {
                this.platform_open = false;
                this.set_platform(i, cx);
                cx.notify();
            },
        );
        let languages = self.languages().to_vec();
        let current: SharedString = if self.info.is_some() {
            language_name(&self.language).into()
        } else if self.info_error.is_some() {
            "".into()
        } else {
            tr!("Loading…").into()
        };
        let options: Vec<(SharedString, bool)> = languages.iter().map(|l| (language_name(l).into(), *l == self.language)).collect();
        let language = select_field(
            "store-language",
            Some(tr!("Language:")),
            current,
            languages.len() < 2,
            self.language_open,
            options,
            cx,
            |this: &mut Self, _, cx| {
                this.language_open = !this.language_open;
                this.platform_open = false;
                this.build_open = false;
                cx.notify();
            },
            move |this: &mut Self, i, _, cx| {
                if let Some(l) = languages.get(i) {
                    this.language = l.clone();
                }
                this.language_open = false;
                cx.notify();
            },
        );
        Some(div().flex().gap(px(12.)).child(platform.flex_1().min_w_0()).child(language.flex_1().min_w_0()))
    }

    fn version_row(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        if self.store == Store::Itch {
            let Some(Loaded::Itch(info)) = &self.info else { return None };
            if info.versions.is_empty() {
                return None;
            }
            let selected = info.upload_id;
            let versions = info.versions.clone();
            let picked = versions.iter().position(|v| Some(v.upload_id) == selected).unwrap_or(0);
            let options: Vec<SelectOption> = versions
                .iter()
                .enumerate()
                .map(|(i, v)| SelectOption {
                    label: v.label.clone().into(),
                    selected: i == picked,
                    note: Some(v.version.clone().into()),
                    ..Default::default()
                })
                .collect();
            let current = versions.get(picked).map(|v| format!("{} · {}", v.version, v.label)).unwrap_or_default();
            let select = select_menu_field(
                "itch-version",
                Some(tr!("Version / download:")),
                current,
                versions.len() < 2,
                self.build_open,
                options,
                None,
                cx,
                |this: &mut Self, _, cx| {
                    this.build_open = !this.build_open;
                    this.platform_open = false;
                    cx.notify();
                },
                |this: &mut Self, i, _, cx| {
                    this.build_open = false;
                    this.set_itch_version(i, cx);
                    cx.notify();
                },
            );
            return Some(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(select)
                    .child(meta_text(tr!("Each option is the latest build currently published for that itch.io download."))),
            );
        }
        if self.store != Store::Gog || self.builds.is_empty() {
            return None;
        }
        let picked = self.build_index();
        let options: Vec<SelectOption> = self
            .builds
            .iter()
            .enumerate()
            .map(|(i, b)| SelectOption {
                label: b.label().into(),
                selected: i == picked,
                note: Some(if i == 0 { tr!("Latest") } else { b.date.as_str() }.into()).filter(|n: &SharedString| !n.is_empty()),
                ..Default::default()
            })
            .collect();
        let current = self.builds.get(picked).map(|b| b.label()).unwrap_or_default();
        let current = if picked == 0 { tr!("{version} (latest)", version = current) } else { current };
        let select = select_menu_field(
            "store-build",
            Some(tr!("Version:")),
            current,
            self.builds.len() < 2,
            self.build_open,
            options,
            None,
            cx,
            |this: &mut Self, _, cx| {
                this.build_open = !this.build_open;
                this.platform_open = false;
                this.language_open = false;
                cx.notify();
            },
            |this: &mut Self, i, _, cx| {
                this.build_open = false;
                this.set_build(i, cx);
                cx.notify();
            },
        );
        let mut col = div().flex().flex_col().gap(px(6.)).child(select);
        if self.build.is_some() {
            col = col.child(meta_text(tr!(
                "An older version is not updated automatically. To get the newest one later, choose \"Update to the latest version\" in the game's menu."
            )));
        }
        Some(col)
    }

    fn archive_program_row(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        if self.store != Store::Itch || self.archive_candidates.is_empty() {
            return None;
        }
        let candidates = self.archive_candidates.clone();
        let selected = self.archive_program.as_deref();
        let picked = selected.and_then(|p| candidates.iter().position(|candidate| candidate == p)).unwrap_or(0);
        let options: Vec<SelectOption> = candidates
            .iter()
            .enumerate()
            .map(|(i, candidate)| SelectOption { label: candidate.clone().into(), selected: i == picked, ..Default::default() })
            .collect();
        let select = select_menu_field(
            "itch-archive-program",
            Some(tr!("Program to launch:")),
            selected.unwrap_or("Choose a program").to_string(),
            candidates.len() < 2,
            self.archive_program_open,
            options,
            None,
            cx,
            |this: &mut Self, _, cx| {
                this.archive_program_open = !this.archive_program_open;
                this.build_open = false;
                this.platform_open = false;
                cx.notify();
            },
            |this: &mut Self, i, _, cx| {
                this.archive_program_open = false;
                this.set_archive_program(i, cx);
                cx.notify();
            },
        );
        Some(div().flex().flex_col().gap(px(6.)).child(select))
    }

    fn dlc_list(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        if self.dlcs.is_empty() {
            return None;
        }
        let all = self.dlcs.iter().all(|(_, on)| *on);
        let mut rows: Vec<AnyElement> = vec![checkbox("store-dlc-all", all, tr!("Install all DLCs"))
            .on_click(cx.listener(move |this, _, _, cx| {
                let set = !this.dlcs.iter().all(|(_, on)| *on);
                this.dlcs.iter_mut().for_each(|d| d.1 = set);
                cx.notify();
            }))
            .into_any_element()];
        for (i, (dlc, on)) in self.dlcs.iter().enumerate() {
            rows.push(
                checkbox(SharedString::from(format!("store-dlc-{i}")), *on, dlc.title.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(e) = this.dlcs.get_mut(i) {
                            e.1 = !e.1;
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(caption(tr!("Components to install")))
                .child(div().id("store-dlc-list").max_h(px(240.)).overflow_y_scroll().child(card(rows))),
        )
    }

    fn wine_section(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        if !self.wine_applies() {
            return None;
        }
        let toggle = div()
            .id("store-wine-toggle")
            .flex()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .py(px(8.))
            .text_size(px(14.))
            .text_color(theme::text_primary())
            .on_click(cx.listener(|this, _, _, cx| {
                this.wine_details = !this.wine_details;
                cx.notify();
            }))
            .child(icon(if self.wine_details { Icon::ExpandMore } else { Icon::ChevronRight }, px(18.), theme::text_primary()))
            .child(tr!("Show Wine settings"));
        let mut col = crate::ui::controls::card_box().gap(px(10.)).pb(px(14.)).child(toggle);
        if !self.wine_details {
            // Closed, the section still says that there is no Wine and what
            // the automatic GE-Proton is doing.
            if self.wine_loaded && self.wine_list.is_empty() {
                col = col.child(crate::dialogs::no_proton_note(cx));
            }
            return Some(col);
        }
        let shared = self.shared_prefix;
        col = col.child(checkbox("store-shared-prefix", shared, tr!("Use shared Wine prefix")).on_click(cx.listener(
            |this, _, window, cx| {
                this.shared_prefix = !this.shared_prefix;
                let value = if this.shared_prefix { this.shared_prefix_path.clone() } else { this.suggested_prefix.clone() };
                this.prefix.update(cx, |s, cx| s.set_value(value, window, cx));
                cx.notify();
            },
        )));
        if shared {
            col = col.child(meta_text(tr!("Only use this option if you know what you are doing. Sharing the same prefix for multiple games can create problems if their dependencies are incompatible.")));
        }
        let has_prefix = !text_of(&self.prefix, cx).is_empty();
        col = col.child(path_field(
            "store-prefix-pick",
            Some(tr!("WinePrefix")),
            &self.prefix,
            has_prefix,
            shared,
            cx.listener(move |_, _, window, cx| {
                choose_path(window, cx, true, tr!("Select WinePrefix folder"), |this: &mut Self, p, window, cx| {
                    this.prefix.update(cx, |s, cx| s.set_value(p, window, cx));
                    cx.notify();
                });
            }),
        ));
        let current = if shared {
            self.default_wine.as_ref().and_then(|w| w.get("name")).and_then(Value::as_str).unwrap_or("").to_string()
        } else {
            self.wine_list.get(self.wine_pick).map(|w| w.name.clone()).unwrap_or_else(|| {
                if self.wine_loaded {
                    crate::dialogs::no_wine_text(cx)
                } else {
                    tr!("Looking for Wine and Proton...").into()
                }
            })
        };
        let options: Vec<(SharedString, bool)> =
            self.wine_list.iter().enumerate().map(|(i, w)| (w.name.clone().into(), i == self.wine_pick)).collect();
        col = col.child(select_field(
            "store-wine",
            Some(tr!("Wine version:")),
            current,
            shared || self.wine_list.is_empty(),
            self.wine_open,
            options,
            cx,
            |this: &mut Self, _, cx| {
                this.wine_open = !this.wine_open;
                cx.notify();
            },
            |this: &mut Self, i, _, cx| {
                this.wine_pick = i;
                this.wine_open = false;
                cx.notify();
            },
        ));
        if self.wine_loaded && self.wine_list.is_empty() {
            col = col.child(crate::dialogs::no_proton_note(cx));
        }
        Some(col)
    }

    fn install_body(&mut self, cx: &mut Context<Self>) -> Div {
        let mut body = div().flex().flex_col().gap(px(14.));
        body = body.children(self.choice_row(cx));
        body = body.children(self.version_row(cx));
        body = body.child(self.size_row());
        let has = !text_of(&self.path, cx).is_empty();
        body = body.child(path_field(
            "store-path-pick",
            Some(tr!("Select install path")),
            &self.path,
            has,
            false,
            cx.listener(move |_, _, window, cx| {
                choose_path(window, cx, true, tr!("Select install path"), |this: &mut Self, p, window, cx| {
                    this.path.update(cx, |s, cx| s.set_value(p, window, cx));
                    this.check_space(cx);
                    cx.notify();
                });
            }),
        ));
        if self.store == Store::Itch {
            let sources = vec![
                (tr!("Download via itch.io API").into(), !self.itch_manual_file),
                (tr!("Use a downloaded file").into(), self.itch_manual_file),
            ];
            body = body.child(select_field(
                "itch-install-source",
                Some(tr!("Install source:")),
                if self.itch_manual_file { tr!("Use a downloaded file") } else { tr!("Download via itch.io API") },
                false,
                self.itch_source_open,
                sources,
                cx,
                |this: &mut Self, _, cx| {
                    this.itch_source_open = !this.itch_source_open;
                    cx.notify();
                },
                |this: &mut Self, i, _, cx| this.set_itch_manual_file(i == 1, cx),
            ));
            if self.itch_manual_file {
                body = body.child(path_field(
                    "itch-local-archive",
                    Some(tr!("Downloaded ZIP file")),
                    &self.archive_path,
                    !text_of(&self.archive_path, cx).trim().is_empty(),
                    false,
                    cx.listener(|_this, _, window, cx| {
                        choose_path(window, cx, false, tr!("Select downloaded ZIP file"), |this: &mut Self, path, window, cx| {
                            this.archive_path.update(cx, |s, cx| s.set_value(path.clone(), window, cx));
                            this.load_archive_candidates(path, cx);
                            cx.notify();
                        });
                    }),
                ));
                body = body.child(meta_text(tr!(
                    "Choose a ZIP downloaded from the external file host. Heronite extracts it and associates the install with the selected itch.io version; it cannot verify the archive contents."
                )));
                body = body.children(self.archive_program_row(cx));
                if let Some(error) = &self.archive_scan_error {
                    body = body.child(meta_text(error.clone()));
                } else if !text_of(&self.archive_path, cx).trim().is_empty() && !self.archive_scanned {
                    body = body.child(meta_text(tr!("Inspecting the ZIP archive…")));
                } else if !text_of(&self.archive_path, cx).trim().is_empty() && self.archive_candidates.is_empty() {
                    body = body.child(meta_text(tr!("No likely launch program found; Butler will scan the extracted files.")));
                }
            }
            if let Some(Loaded::Itch(info)) = &self.info {
                if !info.additional_downloads.is_empty() {
                    body = body.child(meta_text(tr!("Additional downloads")));
                    body = body.child(meta_text(tr!(
                        "Soundtracks, mods, books, source code, and other extras are downloaded separately. They are not installed as game versions."
                    )));
                    for upload in &info.additional_downloads {
                        let description = format!("{} · {} · {}", upload.kind, upload.label, file_size_local(upload.size as f64));
                        let row = div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.))
                            .child(div().flex_1().min_w_0().text_size(px(13.)).text_color(theme::text_primary()).child(description));
                        let row = if upload.external {
                            row.child(
                                div().text_size(px(12.)).text_color(theme::text_muted()).child(tr!("External link; download on itch.io")),
                            )
                        } else {
                            let upload = upload.clone();
                            let id = format!("itch-additional-download-{}", upload.upload_id);
                            row.child(action_button(
                                id,
                                ButtonKind::Glass,
                                tr!("Download"),
                                true,
                                cx.listener(move |this, _, _, cx| this.queue_additional_download(upload.clone(), cx)),
                            ))
                        };
                        body = body.child(row);
                    }
                }
            }
        }
        body = body.children(self.space_line());
        body.children(self.dlc_list(cx))
    }

    fn import_body(&mut self, cx: &mut Context<Self>) -> Div {
        let has = !text_of(&self.import_path, cx).is_empty();
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(meta_text(tr!("Choose the folder where the game is already installed (the folder that holds the game files).")))
            .child(path_field(
                "store-import-pick",
                Some(tr!("Select game folder")),
                &self.import_path,
                has,
                false,
                cx.listener(move |this, _, window, cx| {
                    if has {
                        this.import_path.update(cx, |s, cx| s.set_value("", window, cx));
                        cx.notify();
                    } else {
                        choose_path(window, cx, true, tr!("Choose the game folder to import"), |this: &mut Self, p, window, cx| {
                            this.import_path.update(cx, |s, cx| s.set_value(p, window, cx));
                            cx.notify();
                        });
                    }
                }),
            ))
    }
}

impl Render for StoreInstallDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if crate::console::active() {
            return self.render_console(cx);
        }
        let importing = self.importing();
        let mut body = if importing { self.import_body(cx) } else { self.install_body(cx) };
        if let Some(wine) = self.wine_section(cx) {
            body = body.child(wine);
        }
        let primary = if importing {
            action_button(
                "store-do-import",
                ButtonKind::Primary,
                tr!("Import"),
                !text_of(&self.import_path, cx).is_empty(),
                cx.listener(|this, _, _, cx| this.import(cx)),
            )
        } else {
            action_button(
                "store-do-install",
                ButtonKind::Primary,
                tr!("Install"),
                self.can_install(cx),
                cx.listener(|this, _, _, cx| this.install(cx)),
            )
        };
        let switch = self.can_import().then(|| {
            button("store-switch-mode", ButtonKind::Glass, if importing { tr!("Install") } else { tr!("Import game") })
                .on_click(cx.listener(|this, _, _, cx| this.toggle_mode(cx)))
        });
        let footer = div().flex().gap(px(10.)).children(switch).child(primary).into_any_element();
        let entity = cx.entity().downgrade();
        dialog(
            DialogProps { id: "store-install".into(), title: self.title.clone().into(), width: 600., height: None },
            body.into_any_element(),
            Some(footer),
            move |_, cx| {
                entity.update(cx, |_, cx| cx.emit(DialogEvent::Close)).ok();
            },
        )
        .into_any_element()
    }
}

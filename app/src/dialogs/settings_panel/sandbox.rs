use gpui_kit::prelude::*;
use gpui_kit::*;
use heronite_i18n::{tr, trn};
use heronite_launch::sandbox::filesystem::{Access, AdditionalPath, FilesystemPolicy, Resource};
use heronite_launch::sandbox::{self, Exception, Owner, Sandbox};
use heronite_launch::settings::GameSettings;

use super::logic::RunKind;
use super::parts::{column, heading, help, hint, rows};
use super::SettingsPanel;
use crate::icons::Icon;
use crate::theme;
use crate::ui::controls::toggle;
use crate::ui::fields::{choose_path, select_field};
use crate::ui::icon;

/// What an exception is for and what it costs.
pub(super) fn exception_text(e: Exception) -> (&'static str, &'static str, &'static str) {
    match e {
        Exception::Network => (
            tr!("Internet and local network"),
            tr!("For online games, activations and launchers that sign in."),
            tr!("The game can send data it can read over the internet or to devices on your local network."),
        ),
        Exception::GameFolder => (
            tr!("Write to the game's folder"),
            tr!("For games that save, update or keep settings in their own folder."),
            tr!("The game can change or delete files in its install folder, including saved games and other data."),
        ),
        Exception::SharedFolders => (
            tr!("Folders visible to Proton"),
            tr!("The folders chosen in Compatibility (mods, other drives), writable."),
            tr!("The game can change or delete files in these shared folders. Share only folders it needs."),
        ),
        Exception::Devices => (
            tr!("Every device"),
            tr!("For VR headsets, wheels, webcams and controllers plugged in while playing."),
            tr!("The game can use connected devices such as cameras and controllers. Input devices may expose what you type."),
        ),
    }
}

impl SettingsPanel {
    /// Looks at bubblewrap off the UI thread (it runs it once).
    pub(super) fn load_sandbox_host(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let state = cx.background_spawn(async move { sandbox::unavailable(&heronite_launch::SystemProbe) }).await;
            this.update(cx, |this, cx| {
                this.sandbox_host = Some(state);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn sandbox(&self) -> Sandbox {
        Sandbox::from_map(&self.settings)
    }

    /// Flips the sandbox (`None`) or one of its exceptions.
    pub(super) fn toggle_sandbox(&mut self, exception: Option<Exception>, cx: &mut Context<Self>) {
        let s = self.sandbox();
        let s = match exception {
            None => Sandbox { enabled: !s.enabled, ..s },
            Some(e) => s.with(e, !s.allows(e)),
        };
        self.set(sandbox::KEY, s.to_value(), cx);
    }

    /// The folder the game sees as its home.
    pub(super) fn sandbox_home(&self) -> Option<String> {
        let f = self.facts()?;
        Some(match f.run_kind {
            RunKind::Native => sandbox::private_home(&self.paths, Owner::Game(&f.app_name)),
            _ => {
                let prefix = GameSettings::from_map(&self.settings, &self.home).wine_prefix;
                sandbox::private_home(&self.paths, Owner::Prefix(&prefix))
            }
        })
    }

    /// The other games of this game's prefix (Windows games).
    pub(super) fn prefix_neighbours(&self) -> usize {
        let Some(f) = self.facts().filter(|f| f.run_kind == RunKind::Wine) else { return 0 };
        let prefix = GameSettings::from_map(&self.settings, &self.home).wine_prefix;
        let prefix = prefix.trim_end_matches('/');
        self.prefix_list
            .iter()
            .flatten()
            .find(|p| p.path.to_string_lossy().trim_end_matches('/') == prefix)
            .map_or(0, |p| p.games.iter().filter(|g| **g != f.app_name).count())
    }

    fn exception_scope(&self, e: Exception) -> Option<String> {
        match e {
            Exception::Network => Some(tr!("Internet and local network").into()),
            Exception::Devices => Some("/dev".into()),
            Exception::SharedFolders => {
                let settings = GameSettings::from_map(&self.settings, &self.home);
                Some(if settings.shared_folders.is_empty() {
                    tr!("No shared folders are configured").into()
                } else {
                    settings.shared_folders.join(", ")
                })
            }
            Exception::GameFolder => {
                let game = self.facts()?.game.as_ref()?;
                game.game.install.install_path.as_deref().filter(|p| !p.is_empty()).map(str::to_string).or_else(|| {
                    game.game
                        .install
                        .executable
                        .as_deref()
                        .and_then(|p| std::path::Path::new(p).parent())
                        .map(|p| p.to_string_lossy().into_owned())
                })
            }
        }
    }

    pub(super) fn sandbox_tab(&mut self, cx: &mut Context<Self>) -> Div {
        let s = self.sandbox();
        let unavailable = self.sandbox_host.clone().flatten().filter(|_| s.enabled);
        if self.facts().is_none() {
            let card = rows().child(self.sandbox_switch(
                "sandbox-default",
                tr!("Sandbox games by default"),
                tr!("New and existing games use this setting unless a game's own Sandbox setting overrides it."),
                s.enabled,
                false,
                None,
                None,
                cx,
            ));
            return column()
                .child(heading(tr!("Sandbox")))
                .child(card.card())
                .child(hint(tr!(
                    "Steam launches games through its own client, so those games run outside Heronite's sandbox. Other supported launch types remain protected when sandboxing is enabled."
                )));
        }
        if self.facts().is_some_and(|f| matches!(f.run_kind, RunKind::Steam | RunKind::SteamDirect)) {
            return column()
                .child(heading(tr!("Sandbox")))
                .child(rows().child(hint(tr!(
                    "Steam launches this game through its own client. Heronite cannot place that game process in its sandbox, so this launch runs outside Heronite's sandbox."
                ))).card());
        }
        let about = if self.facts().is_some_and(|f| f.run_kind == RunKind::Native) {
            tr!("This game runs without network access and without your real home folder. It sees the system read-only, its private home, the game folder read-only, the graphics card, display, sound and controllers.")
        } else {
            tr!("What this game runs, and what runs in its prefix (installers, Winetricks, Run EXE), starts without network and without your home folder. It sees the system read-only, its prefix, its private home, the game folder read-only, the graphics card, display, sound and controllers.")
        };
        let mut card = rows().child(self.sandbox_switch("sandbox", tr!("Sandbox game"), about, s.enabled, false, None, None, cx));
        let state = if unavailable.is_some() {
            tr!("Unavailable")
        } else if s.enabled {
            tr!("Enabled")
        } else {
            tr!("Disabled")
        };
        card = card.field_help(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().text_size(px(12.)).text_color(theme::text_dim()).child(tr!("Game isolation status")))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(if unavailable.is_some() { theme::accent() } else { theme::text_primary() })
                        .child(state.to_string()),
                ),
            vec![help(tr!("When enabled, this game's launch is stopped with an error if the operating system cannot create its sandbox."))],
        );
        if let Some(why) = &unavailable {
            card = card.child(warning(why));
        }
        if let Some(home) = self.sandbox_home().filter(|_| s.enabled && unavailable.is_none()) {
            let open = home.clone();
            card = card.field_help(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .gap(px(2.))
                            .child(div().text_size(px(14.)).text_color(theme::text_primary()).child(tr!("Its home folder")))
                            .child(help(&home)),
                    )
                    .child(self.outline_button("sandbox-home", tr!("Open"), true, cx, move |_, _, _| {
                        let _ = std::fs::create_dir_all(&open);
                        crate::ui::open_external(&open);
                    })),
                vec![help(tr!(
                    "Saves, settings and caches the game writes to its home stay here between runs. The first runs build its shader cache again, so it may stutter for a while."
                ))],
            );
        }
        let mut col = column().child(card.card());
        if unavailable.is_some() {
            col = col.child(hint(tr!(
                "Install bubblewrap from your distribution: sudo pacman -S bubblewrap · sudo apt install bubblewrap · sudo dnf install bubblewrap"
            )));
        }

        let open = self.sandbox_advanced_open;
        let advanced_header = div()
            .id("sandbox-advanced-toggle")
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(6.))
            .py(px(8.))
            .cursor_pointer()
            .child(icon(if open { Icon::FaChevronDown } else { Icon::ChevronRight }, px(12.), theme::text_dim()))
            .child(heading(tr!("Advanced sandbox settings")))
            .on_click(cx.listener(|this, _, _, cx| {
                this.sandbox_advanced_open = !this.sandbox_advanced_open;
                cx.notify();
            }));
        col = col.child(advanced_header);
        if open {
            let mut exceptions = rows();
            for e in Exception::ALL
                .into_iter()
                .filter(|e| *e != Exception::SharedFolders || self.facts().is_some_and(|f| f.run_kind != RunKind::Native))
            {
                let (label, fixes, risk) = exception_text(e);
                let on = s.allows(e);
                exceptions = exceptions.child(self.sandbox_switch(
                    exception_id(e),
                    label,
                    fixes,
                    on,
                    !s.enabled,
                    Some(risk),
                    self.exception_scope(e),
                    cx,
                ));
            }
            col = col.child(
                div()
                    .px(px(6.))
                    .pb(px(4.))
                    .child(help(tr!("Off until a game needs one. Each lets one thing through: turn on only what makes this game work.")))
                    .child(exceptions.card()),
            );
            col = col.child(self.filesystem_settings(cx));
        }
        if let Some(home) = self.sandbox_home().filter(|_| s.enabled && unavailable.is_none()) {
            let open = home.clone();
            col = col.child(
                rows()
                    .field_help(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(div().text_size(px(14.)).text_color(theme::text_primary()).child(tr!("Private home folder")))
                                    .child(help(&home)),
                            )
                            .child(self.outline_button("sandbox-home", tr!("Open"), true, cx, move |_, _, _| {
                                let _ = std::fs::create_dir_all(&open);
                                crate::ui::open_external(&open);
                            })),
                        vec![help(tr!("The game can read and write this folder. Saves, settings and caches stay here between runs."))],
                    )
                    .card(),
            );
        }
        let neighbours = self.prefix_neighbours();
        if s.enabled && neighbours > 0 {
            col = col.child(hint(&trn!(
                neighbours,
                "Another game uses this prefix. What this game installs in it reaches that game, which runs outside the sandbox unless it is on there too. A prefix of its own keeps it apart.",
                "{n} other games use this prefix. What this game installs in it reaches them, and they run outside the sandbox unless it is on for them too. A prefix of its own keeps it apart."
            )));
        }
        col.child(div().px(px(6.)).pt(px(8.)).child(help(tr!(
            "Outside the sandbox, as before: your scripts before and after launch, cloud saves and the store's own tools (legendary, gogdl, nile)."
        ))))
    }

    fn filesystem_settings(&mut self, cx: &mut Context<Self>) -> Div {
        let policy = FilesystemPolicy::from_value(self.settings.get(heronite_launch::sandbox::filesystem::KEY));
        let disabled = !self.sandbox().enabled || self.sandbox_host.as_ref().is_some_and(Option::is_some);
        let mut defaults = rows();
        for (resource, label, path) in self.filesystem_resources() {
            let access = if resource == Resource::GameInstallation && self.sandbox().game_folder {
                Access::ReadWrite
            } else {
                policy.access(resource)
            };
            let options = [Access::Denied, Access::ReadOnly, Access::ReadWrite]
                .into_iter()
                .map(|a| (SharedString::from(a.label()), a == access))
                .collect();
            let id = resource.key();
            let field = select_field(
                id,
                None,
                access.label(),
                disabled || fixed_resource(resource),
                self.sandbox_resource_open == Some(resource),
                options,
                cx,
                move |this, _, cx| {
                    this.sandbox_resource_open = if this.sandbox_resource_open == Some(resource) { None } else { Some(resource) };
                    cx.notify();
                },
                move |this, index, _, cx| {
                    let chosen = [Access::Denied, Access::ReadOnly, Access::ReadWrite][index];
                    let mut current = FilesystemPolicy::from_value(this.settings.get(heronite_launch::sandbox::filesystem::KEY));
                    current.set_access(resource, chosen);
                    this.set(heronite_launch::sandbox::filesystem::KEY, current.to_value(), cx);
                    if resource == Resource::GameInstallation && this.sandbox().game_folder {
                        let current = Sandbox { game_folder: false, ..this.sandbox() };
                        this.set(sandbox::KEY, current.to_value(), cx);
                    }
                },
            );
            defaults = defaults.field(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(div().text_size(px(14.)).text_color(theme::text_primary()).child(label))
                            .child(div().text_size(px(12.)).text_color(theme::text_muted()).truncate().child(path)),
                    )
                    .child(div().w(px(148.)).child(field)),
            );
        }

        let mut extras = rows();
        for (index, entry) in policy.additional_paths.iter().enumerate() {
            let current = entry.access;
            let options = [Access::Denied, Access::ReadOnly, Access::ReadWrite]
                .into_iter()
                .map(|a| (SharedString::from(a.label()), a == current))
                .collect();
            let id = format!("sandbox.fs.additional.{index}");
            let field = select_field(
                &id,
                None,
                current.label(),
                disabled,
                self.sandbox_path_open == Some(index),
                options,
                cx,
                move |this, _, cx| {
                    this.sandbox_path_open = if this.sandbox_path_open == Some(index) { None } else { Some(index) };
                    cx.notify();
                },
                move |this, option, _, cx| {
                    let mut current = FilesystemPolicy::from_value(this.settings.get(heronite_launch::sandbox::filesystem::KEY));
                    if let Some(path) = current.additional_paths.get_mut(index) {
                        path.access = [Access::Denied, Access::ReadOnly, Access::ReadWrite][option];
                    }
                    this.set(heronite_launch::sandbox::filesystem::KEY, current.to_value(), cx);
                },
            );
            let remove = self.outline_button("sandbox-fs-remove", tr!("Remove"), !disabled, cx, move |this, _, cx| {
                let mut current = FilesystemPolicy::from_value(this.settings.get(heronite_launch::sandbox::filesystem::KEY));
                if index < current.additional_paths.len() {
                    current.additional_paths.remove(index);
                    this.set(heronite_launch::sandbox::filesystem::KEY, current.to_value(), cx);
                }
            });
            extras = extras.field(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div().flex_1().min_w_0().text_size(px(13.)).text_color(theme::text_primary()).truncate().child(entry.path.clone()),
                    )
                    .child(div().w(px(148.)).child(field))
                    .child(remove),
            );
        }

        let add_file = self.outline_button("sandbox-fs-add-file", tr!("Add file"), !disabled, cx, |_this, window, cx| {
            choose_path(window, cx, false, tr!("Choose a file to share with this game"), |this, path, _, cx| {
                this.add_filesystem_path(path, cx);
            });
        });
        let add_folder = self.outline_button("sandbox-fs-add-folder", tr!("Add folder"), !disabled, cx, |_this, window, cx| {
            choose_path(window, cx, true, tr!("Choose a folder to share with this game"), |this, path, _, cx| {
                this.add_filesystem_path(path, cx);
            });
        });
        let restore = self.outline_button("sandbox-fs-restore", tr!("Restore defaults"), !disabled, cx, |this, _, cx| {
            let mut policy = FilesystemPolicy::default();
            policy.additional_paths.clear();
            this.set(heronite_launch::sandbox::filesystem::KEY, policy.to_value(), cx);
        });
        let mut content = column()
            .child(heading(tr!("Filesystem permissions")))
            .child(help(tr!("When sandboxing is disabled or unavailable, these permissions are not enforced.")))
            .child(heading(tr!("Default filesystem permissions")))
            .child(defaults.card())
            .child(heading(tr!("Additional paths")));
        if policy.additional_paths.is_empty() {
            extras = extras.child(help(tr!("No additional files or folders are shared with this game.")));
        }
        content = content.child(extras.card()).child(div().flex().gap(px(8.)).child(add_file).child(add_folder).child(restore));
        content
    }

    fn add_filesystem_path(&mut self, path: String, cx: &mut Context<Self>) {
        let Ok(path) = std::fs::canonicalize(&path) else {
            self.notice = Some(super::Notice { text: tr!("That path is unavailable or cannot be resolved.").into(), error: true });
            cx.notify();
            return;
        };
        let path = path.to_string_lossy().into_owned();
        let mut policy = FilesystemPolicy::from_value(self.settings.get(heronite_launch::sandbox::filesystem::KEY));
        if policy.additional_paths.iter().any(|p| p.path == path) {
            self.notice = Some(super::Notice { text: tr!("That path has already been added.").into(), error: true });
            cx.notify();
            return;
        }
        policy.additional_paths.push(AdditionalPath { path, access: Access::ReadOnly });
        self.notice = None;
        self.set(heronite_launch::sandbox::filesystem::KEY, policy.to_value(), cx);
    }

    fn filesystem_resources(&self) -> Vec<(Resource, String, String)> {
        let Some(facts) = self.facts() else { return Vec::new() };
        let settings = GameSettings::from_map(&self.settings, &self.home);
        let game_dir = facts
            .game
            .as_ref()
            .and_then(|g| {
                g.game.install.install_path.as_deref().filter(|p| !p.is_empty()).map(str::to_string).or_else(|| {
                    g.game
                        .install
                        .executable
                        .as_deref()
                        .and_then(|p| std::path::Path::new(p).parent())
                        .map(|p| p.to_string_lossy().into_owned())
                })
            })
            .unwrap_or_else(|| tr!("Unavailable").to_string());
        let private_home = self.sandbox_home().unwrap_or_else(|| tr!("Unavailable").to_string());
        let mut resources = vec![
            (Resource::GameInstallation, tr!("Game installation").to_string(), game_dir),
            (Resource::GameHome, tr!("Game home").to_string(), private_home.clone()),
            (Resource::GameSaves, tr!("Game saves").to_string(), format!("{private_home}/Saves")),
            (Resource::GameConfig, tr!("Game configuration").to_string(), format!("{private_home}/.config")),
            (Resource::GameData, tr!("Game data").to_string(), format!("{private_home}/.local/share")),
            (Resource::GameCache, tr!("Game cache").to_string(), format!("{private_home}/.cache")),
            (Resource::Temporary, tr!("Temporary files").to_string(), "/tmp (private)".to_string()),
            (Resource::SystemLibraries, tr!("System libraries").to_string(), "/usr, /etc, /opt".to_string()),
            (Resource::HostHome, tr!("Host home directory").to_string(), self.home.clone()),
        ];
        if facts.run_kind != RunKind::Native {
            resources.insert(3, (Resource::WinePrefix, tr!("Wine prefix").to_string(), settings.wine_prefix.clone()));
            resources.insert(4, (Resource::Runtime, tr!("Selected runtime").to_string(), settings.wine_version.bin.clone()));
        }
        resources
    }

    fn sandbox_switch(
        &self,
        id: &'static str,
        label: &str,
        about: &str,
        on: bool,
        disabled: bool,
        risk: Option<&str>,
        scope: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut text = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(2.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().text_size(px(14.)).text_color(theme::text_primary()).child(label.to_string()))
                    .when_some(risk, |d, risk| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("{id}-risk")))
                                .child(icon(Icon::InfoOutlined, px(13.), theme::text_muted()))
                                .tooltip(crate::ui::tooltip(risk.to_string())),
                        )
                    }),
            )
            .child(div().text_size(px(12.)).line_height(px(16.)).text_color(theme::text_dim()).child(about.to_string()));
        if let Some(scope) = scope {
            text = text.child(
                div()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(theme::text_muted())
                    .child(tr!("Access scope: {scope}", scope).to_string()),
            );
        }
        let row = div()
            .id(id)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.))
            .py(px(11.))
            .child(text)
            .child(div().flex_none().child(toggle(SharedString::from(format!("{id}-sw")), on, disabled)));
        let exception = Exception::ALL.into_iter().find(|e| exception_id(*e) == id);
        match disabled {
            true => row.opacity(0.4).cursor_not_allowed().into_any_element(),
            false => {
                row.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.toggle_sandbox(exception, cx))).into_any_element()
            }
        }
    }
}

fn fixed_resource(resource: Resource) -> bool {
    matches!(resource, Resource::HostHome | Resource::SystemLibraries | Resource::Runtime | Resource::WinePrefix)
}

pub(super) fn exception_id(e: Exception) -> &'static str {
    match e {
        Exception::Network => "sandbox-network",
        Exception::GameFolder => "sandbox-game-folder",
        Exception::SharedFolders => "sandbox-shared-folders",
        Exception::Devices => "sandbox-devices",
    }
}

fn warning(text: &str) -> Div {
    div()
        .flex()
        .items_start()
        .gap(px(8.))
        .py(px(11.))
        .child(icon(Icon::Warning, px(15.), theme::accent()))
        .child(div().text_size(px(12.)).line_height(px(16.)).text_color(theme::accent()).child(text.to_string()))
}

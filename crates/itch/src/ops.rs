//! Game operations through butler: install and update as download queue jobs, the update check and uninstall.

use std::path::Path;

use anyhow::{bail, Context, Result};
use heronite_data::proc::Cancel;
use heronite_data::{json_store, DataPaths};
use heronite_epic::manager::{Job, JobResult};
use heronite_epic::progress::Progress;
use heronite_epic::queue::{DmElement, ElementKind};
use heronite_i18n::tr;
use serde_json::{json, Value};

use crate::butler::{self, Butler, Daemon, OnCancel};
use crate::db::Cave;
use crate::files::{Picks, Update};
use crate::{db, files, library};

/// Install and update jobs of the download queue.
pub struct ItchJob {
    pub paths: DataPaths,
}

impl Job for ItchJob {
    fn run(&self, el: &DmElement, cancel: &Cancel, on_progress: &mut dyn FnMut(Progress)) -> JobResult {
        let result = self.perform(el, cancel, on_progress);
        if let Err(err) = library::write_library(&self.paths) {
            log::warn!("itch: rebuilding the library: {err:#}");
        }
        match result {
            Ok(()) => {
                forget_update(&self.paths, &el.params.app_name);
                JobResult::done()
            }
            Err(err) if butler::is_cancelled(&err) || cancel.is_requested() => JobResult::abort(),
            Err(err) => JobResult::error(format!("{err:#}")),
        }
    }
}

impl ItchJob {
    fn perform(&self, el: &DmElement, cancel: &Cancel, on_progress: &mut dyn FnMut(Progress)) -> Result<()> {
        let app_name = el.params.game_info.pointer("/extra/itchGameId").and_then(Value::as_str).unwrap_or(&el.params.app_name).to_string();
        let game_id: i64 = app_name.parse().context("not an itch.io game")?;
        let butler = Butler::locate_or_install(&self.paths)?;
        let account_id = el.params.game_info.pointer("/extra/itchAccountId").and_then(Value::as_str);
        let account_id = library::account_for_game(&self.paths, &app_name, account_id)?;
        let (mut daemon, account) = library::signed_in_for(&self.paths, &butler, &account_id, &app_name)?;
        if el.params.game_info.pointer("/extra/itchAdditionalDownload").and_then(Value::as_bool) == Some(true) {
            let upload_id = el
                .params
                .game_info
                .pointer("/extra/itchUploadId")
                .and_then(Value::as_i64)
                .context("the additional download is missing its itch.io upload ID")?;
            return install_additional_download(
                &self.paths,
                &mut daemon,
                game_id,
                account.profile_id,
                upload_id,
                Path::new(&el.params.path),
                cancel,
                on_progress,
            );
        }
        if let Some(archive) = el.params.game_info.pointer("/extra/itchLocalArchive").and_then(Value::as_str) {
            let upload_id = el
                .params
                .game_info
                .pointer("/extra/itchUploadId")
                .and_then(Value::as_i64)
                .context("select an itch.io upload version before installing a local archive")?;
            let build_id = el.params.game_info.pointer("/extra/itchBuildId").and_then(Value::as_i64);
            let folder_name =
                el.params.game_info.get("folder_name").and_then(Value::as_str).context("the install folder name is missing")?;
            let program = el.params.game_info.pointer("/extra/itchArchiveProgram").and_then(Value::as_str);
            let title = el.params.title();
            return install_local_archive(
                &mut daemon,
                &self.paths,
                game_id,
                account.profile_id,
                upload_id,
                build_id,
                Path::new(archive),
                Path::new(&el.params.path),
                folder_name,
                program,
                &title,
                &app_name,
                cancel,
                on_progress,
            );
        }
        match el.kind {
            ElementKind::Install => {
                let folder = Path::new(&el.params.path);
                let upload = el.params.game_info.pointer("/extra/itchUploadId").and_then(Value::as_i64).or(el.params.upload);
                let (queued, kept) = queue_install(&self.paths, &mut daemon, game_id, account.profile_id, folder, upload)?;
                if let Err(err) = download(&mut daemon, &queued, cancel, on_progress) {
                    remove_unfinished(&self.paths, game_id, &queued, folder);
                    return Err(err);
                }
                let cave = queued.get("caveId").and_then(Value::as_str).unwrap_or_default();
                if let Err(err) = files::pick(&self.paths, game_id, cave, kept) {
                    log::warn!("itch: saving the installed file as the main one: {err:#}");
                }
                Ok(())
            }
            ElementKind::Update => {
                let caves = files::caves_of(&self.paths, game_id)?;
                anyhow::ensure!(!caves.is_empty(), tr!("The game is not installed"));
                let updates = find_updates(&self.paths, &mut daemon, &caves)?;
                let count = updates.len() as f64;
                for (i, update) in updates.into_iter().enumerate() {
                    let queued = queue_update(&mut daemon, update, account.profile_id)?;
                    let mut report = |p: Progress| on_progress(Progress { percent: (i as f64 * 100. + p.percent) / count, ..p });
                    download(&mut daemon, &queued, cancel, &mut report)?;
                }
                Ok(())
            }
        }
    }
}

/// Extracts a user-selected ZIP into Heronite's install location, then asks
/// Butler to adopt it as the exact game/upload/build chosen in the dialog.
#[allow(clippy::too_many_arguments)]
fn install_local_archive(
    daemon: &mut Daemon,
    paths: &DataPaths,
    game_id: i64,
    profile_id: i64,
    upload_id: i64,
    build_id: Option<i64>,
    archive: &Path,
    install_base: &Path,
    folder_name: &str,
    program: Option<&str>,
    title: &str,
    app_name: &str,
    cancel: &Cancel,
    on_progress: &mut dyn FnMut(Progress),
) -> Result<()> {
    if folder_name.is_empty() || folder_name == "." || folder_name == ".." || folder_name.contains(['/', '\\']) {
        bail!("unsafe game install folder name");
    }
    let destination = install_base.join(folder_name);
    crate::archive::extract_zip(archive, &destination, cancel, |written, total| {
        let percent = if total == 0 { 100.0 } else { written as f64 * 100.0 / total as f64 };
        on_progress(Progress { percent: percent.min(100.0), ..Default::default() });
    })?;
    if cancel.is_requested() {
        let _ = std::fs::remove_dir_all(&destination);
        bail!("archive installation was canceled");
    }
    let program_path = program.map(crate::archive::safe_relative).transpose()?.map(|relative| destination.join(relative));
    if program_path.as_ref().is_some_and(|path| !path.is_file()) {
        let _ = std::fs::remove_dir_all(&destination);
        bail!("the selected program is not present in the extracted archive");
    }
    let location_id = install_location(daemon, install_base)?;
    let mut params = json!({
        "gameId": game_id,
        "uploadId": upload_id,
        "installLocationId": location_id,
        "installFolderName": folder_name,
        "profileId": profile_id,
    });
    if let Some(build_id) = build_id {
        params["buildId"] = json!(build_id);
    }
    if let Err(err) = daemon.call("Install.Adopt", params) {
        // A JSON-RPC rejection confirms Butler did not adopt the folder; keep
        // no orphaned copy. On transport errors the outcome is ambiguous, so
        // leave the folder in place rather than risk deleting an adopted game.
        if err.downcast_ref::<crate::butler::RpcError>().is_some() {
            let _ = std::fs::remove_dir_all(&destination);
        }
        return Err(err).context("Butler could not register the extracted game install");
    }
    if let Some(program) = program_path {
        if let Err(err) = save_archive_launch_target(paths, app_name, title, &program) {
            log::warn!("itch: saving the selected launch program for {app_name}: {err:#}");
        }
    }
    Ok(())
}

/// Downloads an itch content upload into a separate folder without creating a game cave.
fn install_additional_download(
    paths: &DataPaths,
    daemon: &mut Daemon,
    game_id: i64,
    profile_id: i64,
    upload_id: i64,
    destination: &Path,
    cancel: &Cancel,
    on_progress: &mut dyn FnMut(Progress),
) -> Result<()> {
    anyhow::ensure!(!destination.exists(), "the additional download folder already exists: {}", destination.display());
    let listing = files::fetch(paths, daemon, game_id, profile_id)?;
    let upload = ["uploads", "incompatibleUploads"]
        .into_iter()
        .flat_map(|key| listing.get(key).and_then(Value::as_array).into_iter().flatten())
        .find(|upload| upload.get("id").and_then(Value::as_i64) == Some(upload_id))
        .cloned()
        .context("the additional itch.io upload is no longer available")?;
    anyhow::ensure!(!is_game_upload(&upload), "the selected upload is a game build, not additional content");

    let plan = if listing["_uploadOnly"] == true {
        daemon.call("Install.PlanUpload", json!({ "uploadId": upload_id }))?
    } else {
        daemon.call("Install.Plan", json!({ "gameId": game_id, "uploadId": upload_id, "profileId": profile_id }))?
    };
    plan_info(&plan).context("itch.io could not plan this additional download")?;
    let build = plan.pointer("/info/build").cloned().unwrap_or(Value::Null);
    let parent = destination.parent().context("additional download has no parent folder")?;
    std::fs::create_dir_all(parent)?;
    let staging = additional_staging_folder(parent)?;
    let queued = daemon.call(
        "Install.Queue",
        json!({
            "noCave": true,
            "installFolder": destination,
            "stagingFolder": staging,
            "game": listing["game"],
            "upload": upload,
            "build": build,
            "profileId": profile_id,
        }),
    )?;
    let id = queued.get("id").cloned().unwrap_or(Value::Null);
    let mut listener = OnCancel {
        cancel,
        on_note: |method: &str, params: &Value| {
            if method == "Progress" {
                on_progress(progress(params));
            }
        },
    };
    let done = daemon.call_with(
        "Install.Perform",
        json!({ "id": id, "stagingFolder": staging }),
        &mut listener,
        Some(("Install.Cancel", json!({ "id": id }))),
    );
    // This staging folder belongs exclusively to this queued bonus download.
    // Butler may leave it behind after cancellation or a failed transfer.
    let _ = std::fs::remove_dir_all(&staging);
    done.context("downloading the additional itch.io content")?;
    Ok(())
}

/// Butler requires an explicit staging folder for `noCave` installs. Give
/// each operation a private sibling folder so simultaneous bonus downloads
/// cannot share temporary files.
fn additional_staging_folder(parent: &Path) -> Result<std::path::PathBuf> {
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(|err| anyhow::anyhow!("creating a staging folder for additional itch.io content: {err}"))?;
    let name = random.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    Ok(parent.join(format!(".itch-additional-staging-{name}")))
}

fn save_archive_launch_target(paths: &DataPaths, app_name: &str, title: &str, program: &Path) -> Result<()> {
    use heronite_data::models::{LocalGameMeta, LocalMetaFile};
    heronite_data::json_store::update::<LocalMetaFile, _>(&paths.local_meta(), |file| {
        let meta = file.games.entry(app_name.to_string()).or_insert_with(|| LocalGameMeta {
            app_name: app_name.to_string(),
            runner: "itch".into(),
            source: "itch".into(),
            title: title.to_string(),
            ..Default::default()
        });
        meta.app_name = app_name.to_string();
        meta.runner = "itch".into();
        meta.launch_kind = "executable".into();
        meta.remapped_executable = Some(program.to_string_lossy().into_owned());
        Ok(())
    })?;
    Ok(())
}

/// Queues the download of `game_id` butler plans for this system (the one the install dialog showed, [`install_info`]) into `folder`.
/// Deletes the folder of a new install that did not finish. butler names it after no folder there was (`game`, then `game 2`), so it
/// is this attempt's own, and a next one makes another. The queue does not know that name: only this deletes it.
fn remove_unfinished(paths: &DataPaths, game_id: i64, queued: &Value, location: &Path) {
    let Some(folder) = queued.get("installFolder").and_then(Value::as_str).map(Path::new) else { return };
    // Cancelled just as it finished: installed.
    let installed = files::caves_of(paths, game_id).map_or(true, |caves| caves.iter().any(|c| c.folder == folder));
    if installed || folder.parent() != Some(location) || !folder.is_dir() {
        return;
    }
    if let Err(err) = std::fs::remove_dir_all(folder) {
        log::warn!("itch: deleting the unfinished install in {}: {err}", folder.display());
    }
}

fn queue_install(
    paths: &DataPaths,
    daemon: &mut Daemon,
    game_id: i64,
    profile_id: i64,
    folder: &Path,
    upload: Option<i64>,
) -> Result<(Value, bool)> {
    let caves = files::caves_of(paths, game_id)?;
    if upload.is_some_and(|id| caves.iter().any(|c| c.upload_id == id)) {
        bail!(tr!("This file is already installed"));
    }
    std::fs::create_dir_all(folder).with_context(|| format!("creating {}", folder.display()))?;
    let location = install_location(daemon, folder)?;
    let found = files::fetch(paths, daemon, game_id, profile_id)?;
    let game = found.get("game").filter(|g| !g.is_null()).cloned().context("itch.io has no such game")?;
    let uploads = files::candidates(&found, cfg!(windows));
    let picked = find_file(&uploads, upload)?;
    let kept = !caves.is_empty() || files::id_of(picked) != uploads.first().and_then(files::id_of);
    // Without a build, butler takes the file's latest one.
    let queued = daemon.call(
        "Install.Queue",
        json!({ "game": game, "upload": picked, "installLocationId": location, "reason": "install", "profileId": profile_id }),
    )?;
    Ok((queued, kept))
}

/// The file `id` of `uploads`, else the suggested one.
fn find_file(uploads: &[Value], id: Option<i64>) -> Result<&Value> {
    match id {
        Some(id) => {
            uploads.iter().find(|u| files::id_of(u) == Some(id)).context(tr!("itch.io no longer has this file: choose another one"))
        }
        None => uploads.first().context(tr!("This game has no download for this system")),
    }
}

/// What installing a game takes, for the install dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallInfo {
    /// Bytes.
    pub download_size: u64,
    pub disk_size: u64,
    /// The download butler picks is a Windows one (on Linux it runs under Wine).
    pub windows: bool,
    /// Installable alternatives on this system, in the order shown in the UI.
    pub platforms: Vec<String>,
    /// Selected Butler upload, pinned through the install queue.
    pub upload_id: Option<i64>,
    /// Stable account resolved for this install request.
    pub account_id: String,
    /// Selected platform (`linux` or `Windows`).
    pub platform: String,
    /// Available upload/build variants returned by Butler.
    pub versions: Vec<InstallVersion>,
    /// Latest build in the selected upload, when it is Wharf-backed.
    pub build_id: Option<i64>,
    /// Human-readable version from the selected upload's latest build.
    pub version_label: String,
    /// Whether Butler can install this upload directly. False still permits
    /// a user-selected local archive to be adopted against its upload record.
    pub download_available: bool,
    /// Non-game content uploads (soundtracks, books, mods, docs, etc.).
    pub additional_downloads: Vec<AdditionalDownload>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallVersion {
    pub upload_id: i64,
    pub build_id: Option<i64>,
    pub platform: String,
    pub label: String,
    pub version: String,
    pub size: u64,
    /// The upload is hosted outside itch.io and must be supplied as a local archive.
    pub external: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdditionalDownload {
    pub upload_id: i64,
    pub label: String,
    pub kind: String,
    pub size: u64,
    pub external: bool,
}

/// The download butler would install for this system (`Install.Plan`).
pub fn install_info(paths: &DataPaths, app_name: &str, requested_platform: &str) -> Result<InstallInfo> {
    install_info_for_upload(paths, app_name, requested_platform, None)
}

pub fn install_info_for_upload(
    paths: &DataPaths,
    app_name: &str,
    requested_platform: &str,
    selected_upload_id: Option<i64>,
) -> Result<InstallInfo> {
    let game_id: i64 = app_name.parse().context("not an itch.io game")?;
    let butler = Butler::locate_or_install(paths)?;
    let account_id = library::account_for_game(paths, app_name, None)?;
    let (mut daemon, account) = library::signed_in_for(paths, &butler, &account_id, app_name)?;
    let listing = files::fetch(paths, &mut daemon, game_id, account.profile_id)?;
    let versions = upload_versions(&listing, requested_platform);
    let selected = match selected_upload_id {
        Some(id) => Some(
            versions
                .iter()
                .find(|o| o.upload_id == id)
                .cloned()
                .context("the selected itch.io upload is no longer available; choose a version again")?,
        ),
        None => versions.iter().find(|o| o.platform.eq_ignore_ascii_case(requested_platform)).or_else(|| versions.first()).cloned(),
    };
    if selected.is_none() {
        return Ok(InstallInfo {
            download_size: 0,
            disk_size: 0,
            windows: false,
            platforms: Vec::new(),
            upload_id: None,
            account_id,
            platform: requested_platform.to_string(),
            versions,
            build_id: None,
            version_label: "Latest".into(),
            download_available: false,
            additional_downloads: additional_downloads(&listing),
        });
    }
    let mut params = json!({ "gameId": game_id, "profileId": account.profile_id });
    if let Some(option) = &selected {
        params["uploadId"] = json!(option.upload_id);
    }
    let external_upload = selected.as_ref().is_some_and(|option| option.external);
    if external_upload {
        let option = selected.as_ref().context("the selected external itch.io upload is unavailable")?;
        return Ok(InstallInfo {
            download_size: option.size,
            disk_size: option.size,
            windows: option.platform.eq_ignore_ascii_case("windows"),
            platforms: available_platforms(&listing),
            upload_id: Some(option.upload_id),
            account_id,
            platform: option.platform.clone(),
            versions,
            build_id: option.build_id,
            version_label: option.version.clone(),
            download_available: false,
            additional_downloads: additional_downloads(&listing),
        });
    }
    let planned = if listing["_uploadOnly"] == true {
        daemon.call("Install.PlanUpload", json!({ "uploadId": selected.as_ref().map(|v| v.upload_id) }))
    } else {
        daemon.call("Install.Plan", params)
    }
    .and_then(|plan| plan_info(&plan));
    let (mut info, download_available) = match planned {
        Ok(info) => (info, !external_upload),
        Err(_err) if selected.is_some() => (
            InstallInfo {
                download_size: 0,
                disk_size: 0,
                windows: false,
                platforms: Vec::new(),
                upload_id: None,
                account_id: String::new(),
                platform: requested_platform.to_string(),
                versions: Vec::new(),
                build_id: None,
                version_label: "Latest".into(),
                download_available: false,
                additional_downloads: additional_downloads(&listing),
            },
            false,
        ),
        Err(err) => return Err(err),
    };
    if let Some(option) = selected {
        info.windows = option.platform.eq_ignore_ascii_case("windows");
        info.platform = option.platform.clone();
        info.upload_id = Some(option.upload_id);
        info.build_id = option.build_id;
        info.version_label = option.version.clone();
        info.versions = versions;
        info.platforms = available_platforms(&listing);
        info.download_available = download_available;
        info.additional_downloads = additional_downloads(&listing);
    }
    info.account_id = account_id;
    Ok(info)
}

fn upload_versions(listing: &Value, requested_platform: &str) -> Vec<InstallVersion> {
    let mut uploads = Vec::new();
    for key in ["uploads", "incompatibleUploads"] {
        uploads.extend(listing.get(key).and_then(Value::as_array).into_iter().flatten());
    }
    let target_os = if cfg!(windows) || requested_platform.eq_ignore_ascii_case("windows") { "windows" } else { "linux" };
    let supports = |upload: &Value, os: &str| {
        upload.get("platforms").and_then(|p| p.get(os)).is_some_and(|v| match v {
            Value::String(s) => !s.trim().is_empty(),
            Value::Bool(b) => *b,
            Value::Null => false,
            _ => true,
        })
    };
    let any_platform_metadata = uploads.iter().any(|upload| supports(upload, "linux") || supports(upload, "windows"));
    let target_os = if !any_platform_metadata || uploads.iter().any(|upload| supports(upload, target_os)) {
        target_os
    } else if target_os == "linux" {
        "windows"
    } else {
        "linux"
    };
    let mut options = Vec::new();
    for upload in uploads {
        if !is_game_upload(upload) {
            continue;
        }
        let Some(id) = upload.get("id").and_then(Value::as_i64) else { continue };
        let platform = if supports(upload, target_os) || !any_platform_metadata {
            Some(if target_os == "linux" { "linux" } else { "Windows" })
        } else {
            None
        };
        if let Some(platform) = platform {
            let version = upload
                .pointer("/build/userVersion")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| upload.pointer("/build/version").and_then(Value::as_i64).map(|v| format!("Build {v}")))
                .or_else(|| upload.get("updatedAt").and_then(Value::as_str).map(str::to_string))
                .unwrap_or_else(|| "Latest".into());
            let display = upload
                .get("displayName")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .or_else(|| upload.get("filename").and_then(Value::as_str))
                .unwrap_or("itch.io upload");
            options.push(InstallVersion {
                upload_id: id,
                build_id: upload.get("buildId").and_then(Value::as_i64).or_else(|| upload.pointer("/build/id").and_then(Value::as_i64)),
                platform: platform.into(),
                label: if any_platform_metadata {
                    format!("{display} · {platform}")
                } else {
                    format!("{display} · platform not specified")
                },
                version,
                size: upload.get("size").and_then(Value::as_u64).unwrap_or_default(),
                external: upload.get("storage").and_then(Value::as_str).is_some_and(|storage| storage.eq_ignore_ascii_case("external")),
            });
        }
    }
    options.sort_by(|a, b| {
        a.platform
            .eq_ignore_ascii_case("linux")
            .cmp(&b.platform.eq_ignore_ascii_case("linux"))
            .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
    });
    options.dedup_by_key(|o| (o.upload_id, o.platform.to_lowercase()));
    options
}

fn is_game_upload(upload: &Value) -> bool {
    matches!(upload.get("type").and_then(Value::as_str).unwrap_or("default"), "default" | "flash" | "unity" | "java" | "html")
}

fn additional_downloads(listing: &Value) -> Vec<AdditionalDownload> {
    let mut result = Vec::new();
    for upload in
        ["uploads", "incompatibleUploads"].into_iter().flat_map(|key| listing.get(key).and_then(Value::as_array).into_iter().flatten())
    {
        if is_game_upload(upload) {
            continue;
        }
        let Some(upload_id) = upload.get("id").and_then(Value::as_i64) else { continue };
        let kind = upload.get("type").and_then(Value::as_str).unwrap_or("other").to_string();
        let label = upload
            .get("displayName")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| upload.get("filename").and_then(Value::as_str))
            .unwrap_or("Additional download")
            .to_string();
        result.push(AdditionalDownload {
            upload_id,
            label,
            kind,
            size: upload.get("size").and_then(Value::as_u64).unwrap_or_default(),
            external: upload.get("storage").and_then(Value::as_str).is_some_and(|s| s.eq_ignore_ascii_case("external")),
        });
    }
    result.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()).then(a.upload_id.cmp(&b.upload_id)));
    result.dedup_by_key(|item| item.upload_id);
    result
}

fn available_platforms(listing: &Value) -> Vec<String> {
    let mut result = Vec::new();
    for key in ["uploads", "incompatibleUploads"] {
        for upload in listing.get(key).and_then(Value::as_array).into_iter().flatten().filter(|upload| is_game_upload(upload)) {
            let platforms = upload.get("platforms");
            for (key, label) in [("linux", "linux"), ("windows", "Windows")] {
                if cfg!(windows) && key == "linux" {
                    continue;
                }
                if platforms.and_then(|p| p.get(key)).is_some_and(|v| match v {
                    Value::String(s) => !s.trim().is_empty(),
                    Value::Bool(b) => *b,
                    Value::Null => false,
                    _ => true,
                }) && !result.iter().any(|p: &String| p.eq_ignore_ascii_case(label))
                {
                    result.push(label.to_string());
                }
            }
        }
    }
    if result.is_empty() && listing.get("uploads").and_then(Value::as_array).is_some_and(|u| u.iter().any(|v| v.get("id").is_some())) {
        result.push("linux".into());
        if !cfg!(windows) {
            result.push("Windows".into());
        }
    }
    result.sort_by_key(|p| !p.eq_ignore_ascii_case("linux"));
    result
}

fn plan_info(plan: &Value) -> Result<InstallInfo> {
    let Some(info) = plan.get("info").filter(|i| !i.is_null()) else {
        bail!(tr!("This game has no download for this system"));
    };
    if let Some(why) = info.get("errorMessage").and_then(Value::as_str).filter(|m| !m.is_empty()) {
        bail!(why.to_string());
    }
    let size = |p: &str| info.pointer(p).and_then(Value::as_f64).filter(|v| *v > 0.).unwrap_or(0.) as u64;
    let download_size = size("/upload/size");
    let platforms = info.pointer("/upload/platforms");
    let has = |os: &str| platforms.and_then(|p| p.get(os)).is_some_and(|v| !v.is_null() && v != "");
    Ok(InstallInfo {
        download_size,
        disk_size: Some(size("/diskUsage/finalDiskUsage")).filter(|s| *s > 0).unwrap_or(download_size),
        windows: cfg!(windows) || (has("windows") && !has("linux")),
        platforms: Vec::new(),
        upload_id: None,
        account_id: String::new(),
        platform: if cfg!(windows) || (has("windows") && !has("linux")) { "Windows".into() } else { "linux".into() },
        versions: Vec::new(),
        build_id: None,
        version_label: "Latest".into(),
        download_available: true,
        additional_downloads: Vec::new(),
    })
}

/// The id of butler's install location at `folder`, added when it has none.
fn install_location(daemon: &mut Daemon, folder: &Path) -> Result<String> {
    let path = folder.to_string_lossy();
    let list = daemon.call("Install.Locations.List", json!({}))?;
    let same = |l: &&Value| l.get("path").and_then(Value::as_str).is_some_and(|p| Path::new(p) == folder);
    if let Some(id) = list.get("installLocations").and_then(Value::as_array).into_iter().flatten().find(same).and_then(|l| l.get("id")) {
        return Ok(id.as_str().unwrap_or_default().to_string());
    }
    let id = format!("heronite-{}", chrono::Utc::now().timestamp_millis());
    daemon.call("Install.Locations.Add", json!({ "id": id, "path": path }))?;
    Ok(id)
}

/// The updates itch.io has for `caves` (none: up to date).
fn find_updates(paths: &DataPaths, daemon: &mut Daemon, caves: &[Cave]) -> Result<Vec<Update>> {
    let ids: Vec<&str> = caves.iter().map(|c| c.id.as_str()).collect();
    let found = daemon.call("CheckUpdate", json!({ "caveIds": ids }))?;
    Ok(files::updates(&found, caves, &Picks::read(paths)))
}

fn queue_update(daemon: &mut Daemon, update: Update, profile_id: i64) -> Result<Value> {
    daemon.call(
        "Install.Queue",
        json!({ "caveId": update.cave, "reason": "update", "upload": update.upload, "build": update.build, "profileId": profile_id }),
    )
}

/// butler's `Progress` (`progress` 0..1, `eta` seconds, `bps` bytes/s) as the queue shows it.
fn progress(params: &Value) -> Progress {
    let num = |k: &str| params.get(k).and_then(Value::as_f64).filter(|v| v.is_finite() && *v >= 0.).unwrap_or(0.);
    let eta = num("eta") as u64;
    Progress {
        percent: (num("progress") * 100.).min(100.),
        eta: format!("{:02}:{:02}:{:02}", eta / 3600, eta % 3600 / 60, eta % 60),
        down_speed: num("bps") / (1024. * 1024.),
        ..Default::default()
    }
}

/// butler deletes an installed file of the game (running its uninstaller when it has one) and forgets it: the install `cave`,
/// else all of them.
pub fn uninstall(paths: &DataPaths, app_name: &str, cave: Option<&str>) -> Result<()> {
    let game_id: i64 = app_name.parse().context("not an itch.io game")?;
    let caves = files::caves_of(paths, game_id)?;
    let (gone, left): (Vec<_>, Vec<_>) = caves.into_iter().partition(|c| cave.is_none_or(|id| c.id == id));
    anyhow::ensure!(!gone.is_empty(), tr!("The game is not installed"));
    let done = forget_caves(paths, &gone);
    // The next check tells which of the installs left has an update.
    if left.is_empty() {
        forget_update(paths, app_name);
    }
    library::write_library(paths)?;
    done
}

/// `Uninstall.Perform` for each of `caves`; one whose folder is gone is only forgotten.
fn forget_caves(paths: &DataPaths, caves: &[Cave]) -> Result<()> {
    let butler = Butler::locate_or_install(paths)?;
    let mut daemon = butler.start(paths)?;
    for cave in caves {
        daemon.call("Uninstall.Perform", json!({ "caveId": cave.id, "hard": !cave.folder.exists() }))?;
        files::unpick(paths, std::slice::from_ref(cave));
    }
    Ok(())
}

/// Takes a game whose folder is gone off the installed games (butler forgets it; with its folder still there, that would delete
/// its files). Its other installs stay: one may be on a drive that is not connected now.
pub fn forget(paths: &DataPaths, app_name: &str) -> Result<()> {
    let game_id: i64 = app_name.parse().context("not an itch.io game")?;
    let caves = files::caves_of(paths, game_id)?;
    let (main, others) = caves.split_first().context(tr!("The game is not installed"))?;
    if main.folder.exists() {
        bail!(tr!("The game's folder is still there: uninstall the game instead"));
    }
    let done = forget_caves(paths, std::slice::from_ref(main));
    if others.is_empty() {
        forget_update(paths, app_name);
    }
    library::write_library(paths)?;
    done
}

fn updates_file(paths: &DataPaths) -> std::path::PathBuf {
    paths.itch_db().with_file_name("updates.json")
}

/// The games with an update found by the last [`check_updates`].
pub fn cached_updates(paths: &DataPaths) -> Vec<String> {
    json_store::read_value(&updates_file(paths))
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect()
}

/// Asks itch.io which installed games have a newer download, and keeps the answer for [`cached_updates`].
pub fn check_updates(paths: &DataPaths, butler: &Butler) -> Result<Vec<String>> {
    let caves = match db::open(paths)? {
        Some(conn) => db::caves(&conn)?,
        None => Vec::new(),
    };
    if caves.is_empty() {
        json_store::write(&updates_file(paths), &json!([]))?;
        return Ok(Vec::new());
    }
    let (mut daemon, _) = library::signed_in(paths, butler)?;
    let mut games: Vec<String> = find_updates(paths, &mut daemon, &caves)?.iter().map(|u| u.game_id.to_string()).collect();
    games.sort();
    games.dedup();
    json_store::write(&updates_file(paths), &json!(games))?;
    Ok(games)
}

/// No update is known any more (signed out).
pub(crate) fn forget_updates(paths: &DataPaths) {
    if updates_file(paths).exists() {
        if let Err(err) = json_store::write(&updates_file(paths), &json!([])) {
            log::warn!("itch: clearing the updates: {err:#}");
        }
    }
}

fn forget_update(paths: &DataPaths, app_name: &str) {
    let mut games = cached_updates(paths);
    if games.iter().any(|g| g == app_name) {
        games.retain(|g| g != app_name);
        if let Err(err) = json_store::write(&updates_file(paths), &json!(games)) {
            log::warn!("itch: saving the updates: {err:#}");
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn write_updates(paths: &DataPaths, games: &[&str]) {
        json_store::write(&updates_file(paths), &json!(games)).unwrap();
    }

    #[test]
    fn updates_are_kept_until_installed() {
        let dir = tempfile::tempdir().unwrap();
        let paths = DataPaths::at(dir.path());
        assert!(cached_updates(&paths).is_empty());
        json_store::write(&updates_file(&paths), &json!(["10", "20"])).unwrap();
        forget_update(&paths, "10");
        assert_eq!(cached_updates(&paths), ["20"]);
    }

    #[test]
    fn provider_plan_rejection_prevents_a_collection_item_install() {
        let err = plan_info(&json!({ "info": { "errorMessage": "No download access for this account" } })).unwrap_err();
        assert!(format!("{err:#}").contains("No download access for this account"));
        assert!(plan_info(&json!({})).is_err(), "without a provider plan, the game is not queued");
    }

    #[test]
    fn linux_install_choices_include_distinct_windows_uploads_for_proton() {
        let listing = json!({
            "uploads": [
                { "id": 11, "displayName": "Linux build", "size": 120, "platforms": { "linux": "all" }, "build": { "id": 101, "version": 4, "userVersion": "0.4" } },
                { "id": 12, "displayName": "Windows build", "platforms": { "windows": "all" }, "buildId": 202, "build": { "version": 7 } }
            ]
        });
        assert_eq!(
            available_platforms(&listing),
            if cfg!(windows) { vec!["Windows".to_string()] } else { vec!["linux".to_string(), "Windows".to_string()] }
        );
        if !cfg!(windows) {
            let linux = upload_versions(&listing, "linux");
            assert_eq!(linux.len(), 1);
            assert_eq!(linux[0].upload_id, 11);
            assert_eq!(linux[0].build_id, Some(101));
            assert_eq!(linux[0].version, "0.4");
            let windows = upload_versions(&listing, "Windows");
            assert_eq!(windows.len(), 1);
            assert_eq!(windows[0].upload_id, 12);
            assert_eq!(windows[0].build_id, Some(202));
            assert_eq!(windows[0].version, "Build 7");
        }
    }

    #[test]
    fn unclassified_external_uploads_can_be_selected_for_local_archive_adoption() {
        let listing = json!({
            "uploads": [{ "id": 55, "storage": "external", "filename": "download.zip" }]
        });
        let linux = upload_versions(&listing, "linux");
        assert_eq!(linux.len(), 1);
        assert_eq!(linux[0].upload_id, 55);
        assert_eq!(linux[0].platform, "linux");
        assert!(linux[0].label.contains("platform not specified"));
    }

    #[test]
    fn selected_archive_program_is_saved_without_replacing_other_game_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let paths = DataPaths::at(dir.path());
        json_store::write(
            &paths.local_meta(),
            &json!({
                "version": "v0",
                "games": { "321": { "appName": "321", "runner": "itch", "source": "itch", "title": "Keep me", "tags": ["custom"] } },
                "futureField": true
            }),
        )
        .unwrap();
        save_archive_launch_target(&paths, "321", "Title", Path::new("/games/title/game.x86_64")).unwrap();
        let saved = json_store::read_value(&paths.local_meta()).unwrap();
        assert_eq!(saved["games"]["321"]["remappedExecutable"], "/games/title/game.x86_64");
        assert_eq!(saved["games"]["321"]["title"], "Keep me");
        assert_eq!(saved["games"]["321"]["tags"], json!(["custom"]));
        assert_eq!(saved["futureField"], true);
    }
}

/// Downloads and installs what `Install.Queue` answered.
fn download(daemon: &mut Daemon, queued: &Value, cancel: &Cancel, on_progress: &mut dyn FnMut(Progress)) -> Result<()> {
    let id = queued.get("id").cloned().unwrap_or(Value::Null);
    let staging = queued.get("stagingFolder").and_then(Value::as_str).unwrap_or_default().to_string();
    let mut listener = OnCancel {
        cancel,
        on_note: |method: &str, params: &Value| {
            if method == "Progress" {
                on_progress(progress(params));
            }
        },
    };
    let done = daemon.call_with(
        "Install.Perform",
        json!({ "id": id, "stagingFolder": staging }),
        &mut listener,
        Some(("Install.Cancel", json!({ "id": id }))),
    );
    if done.is_err() && !staging.is_empty() {
        // A new attempt downloads into a folder of its own; butler's
        // `downloads` folder goes too once empty.
        let _ = std::fs::remove_dir_all(&staging);
        if let Some(parent) = Path::new(&staging).parent().filter(|p| p.ends_with("downloads")) {
            let _ = std::fs::remove_dir(parent);
        }
    }
    done.map(|_| ())
}

//! Safe, bounded extraction for user-selected itch.io game archives.

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Context, Result};
use heronite_data::proc::Cancel;

const MAX_ARCHIVE_BYTES: u64 = 100 * 1024 * 1024 * 1024;
const MAX_UNPACKED_BYTES: u64 = 100 * 1024 * 1024 * 1024;
const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024 * 1024;
const MAX_ENTRIES: usize = 250_000;

/// Extract a local ZIP under a fresh destination directory. Paths that could
/// escape the destination, links, duplicate names, and oversized archives fail.
pub fn extract_zip(archive_path: &Path, destination: &Path, cancel: &Cancel, mut progress: impl FnMut(u64, u64)) -> Result<()> {
    let metadata = fs::metadata(archive_path).with_context(|| format!("reading {}", archive_path.display()))?;
    if !metadata.is_file() || metadata.len() > MAX_ARCHIVE_BYTES {
        bail!("the selected archive is not a regular ZIP file or exceeds the 100 GiB limit");
    }
    if destination.exists() {
        bail!("the game's install folder already exists: {}", destination.display());
    }
    let parent = destination.parent().context("install folder has no parent")?;
    fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    let staging = unique_staging(destination);
    fs::create_dir(&staging).with_context(|| format!("creating {}", staging.display()))?;
    let result = extract_into(archive_path, &staging, cancel, &mut progress);
    if let Err(err) = result {
        let _ = fs::remove_dir_all(&staging);
        return Err(err);
    }
    if cancel.is_requested() {
        let _ = fs::remove_dir_all(&staging);
        bail!("archive extraction was canceled");
    }
    fs::rename(&staging, destination).with_context(|| format!("moving extracted files into {}", destination.display()))?;
    Ok(())
}

/// Finds likely main programs in a user-selected ZIP so the install dialog can
/// let the player choose which one to launch after extraction.
pub fn launch_candidates(archive_path: &Path, platform: &str) -> Result<Vec<String>> {
    let mut zip = zip::ZipArchive::new(File::open(archive_path).with_context(|| format!("opening {}", archive_path.display()))?)
        .context("the selected file is not a readable ZIP archive")?;
    if zip.len() > MAX_ENTRIES {
        bail!("the archive contains too many files (limit: {MAX_ENTRIES})");
    }
    let windows = platform.eq_ignore_ascii_case("windows");
    let mut found = Vec::new();
    for index in 0..zip.len() {
        let entry = zip.by_index(index)?;
        if entry.is_dir() || entry.unix_mode().is_some_and(|mode| mode & 0o170000 == 0o120000) {
            continue;
        }
        let raw = entry.name()?.replace('\\', "/");
        let Ok(path) = safe_relative(&raw) else { continue };
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or_default();
        let lower = name.to_ascii_lowercase();
        let likely = if windows {
            lower.ends_with(".exe")
        } else {
            entry.unix_mode().is_some_and(|mode| mode & 0o111 != 0)
                || lower.ends_with(".sh")
                || lower.ends_with(".x86_64")
                || lower.ends_with(".x86")
                || lower.ends_with(".appimage")
        };
        if likely {
            found.push(path.to_string_lossy().replace('\\', "/"));
        }
    }
    found.sort_by_key(|s| s.to_lowercase());
    found.dedup();
    Ok(found)
}

fn unique_staging(destination: &Path) -> PathBuf {
    let stem = destination.file_name().unwrap_or_default().to_string_lossy();
    destination.with_file_name(format!(".{stem}.heronite-{}-{}.partial", std::process::id(), chrono::Utc::now().timestamp_millis()))
}

fn extract_into(archive_path: &Path, destination: &Path, cancel: &Cancel, progress: &mut impl FnMut(u64, u64)) -> Result<()> {
    let source = File::open(archive_path).with_context(|| format!("opening {}", archive_path.display()))?;
    let mut archive = zip::ZipArchive::new(source).context("the selected file is not a readable ZIP archive")?;
    if archive.len() > MAX_ENTRIES {
        bail!("the archive contains too many files (limit: {MAX_ENTRIES})");
    }
    let expected = (0..archive.len())
        .try_fold(0u64, |sum, i| archive.by_index(i).ok().and_then(|f| sum.checked_add(f.size())))
        .context("the ZIP declares invalid or overflowing entry sizes")?;
    if expected > MAX_UNPACKED_BYTES {
        bail!("the archive expands beyond the 100 GiB limit");
    }
    let mut names = HashSet::new();
    let mut written = 0u64;
    let mut buffer = [0; 128 * 1024];
    for i in 0..archive.len() {
        if cancel.is_requested() {
            bail!("archive extraction was canceled");
        }
        let mut entry = archive.by_index(i).with_context(|| format!("reading ZIP entry {i}"))?;
        let raw = entry.name()?.replace('\\', "/");
        let relative = safe_relative(&raw).with_context(|| format!("unsafe path in archive: {raw}"))?;
        if entry.is_dir() {
            fs::create_dir_all(destination.join(relative))?;
            continue;
        }
        if entry.size() > MAX_FILE_BYTES {
            bail!("archive file is larger than the 32 GiB per-file limit: {raw}");
        }
        if entry.unix_mode().is_some_and(|mode| mode & 0o170000 == 0o120000) {
            bail!("archive contains a symbolic link: {raw}");
        }
        let key = relative.to_string_lossy().to_lowercase();
        if !names.insert(key) {
            bail!("archive contains duplicate paths: {raw}");
        }
        let out = destination.join(relative);
        let out_parent = out.parent().context("archive entry has no parent")?;
        fs::create_dir_all(out_parent)?;
        let mut file = OpenOptions::new().write(true).create_new(true).open(&out).with_context(|| format!("creating {}", out.display()))?;
        let mut actual = 0u64;
        loop {
            if cancel.is_requested() {
                bail!("archive extraction was canceled");
            }
            let n = entry.read(&mut buffer).with_context(|| format!("extracting {raw}"))?;
            if n == 0 {
                break;
            }
            actual = actual.checked_add(n as u64).context("archive file size overflow")?;
            written = written.checked_add(n as u64).context("archive size overflow")?;
            if actual > MAX_FILE_BYTES || written > MAX_UNPACKED_BYTES {
                bail!("archive expanded beyond the configured size limit");
            }
            file.write_all(&buffer[..n]).with_context(|| format!("writing {}", out.display()))?;
            progress(written, expected);
        }
        if actual != entry.size() {
            bail!("archive entry has an unexpected size: {raw}");
        }
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&out, fs::Permissions::from_mode(mode & 0o777))?;
        }
    }
    Ok(())
}

pub fn safe_relative(raw: &str) -> Result<PathBuf> {
    if raw.is_empty() || raw.starts_with('/') || raw.contains(':') || raw.contains('\0') {
        bail!("absolute or invalid path");
    }
    let path = Path::new(raw);
    let mut relative = PathBuf::new();
    for part in path.components() {
        match part {
            Component::Normal(name) => relative.push(name),
            _ => bail!("path contains a traversal component"),
        }
    }
    if relative.as_os_str().is_empty() {
        bail!("empty path");
    }
    Ok(relative)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, bytes) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn extraction_keeps_subfolders_and_refuses_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let archive_path = dir.path().join("game.zip");
        let destination = dir.path().join("game");
        fs::write(&archive_path, archive(&[("Game/bin/start.sh", b"#!/bin/sh\n"), ("Game/data/a", b"a")])).unwrap();
        extract_zip(&archive_path, &destination, &Cancel::default(), |_, _| {}).unwrap();
        assert_eq!(fs::read(destination.join("Game/bin/start.sh")).unwrap(), b"#!/bin/sh\n");

        let evil_path = dir.path().join("evil.zip");
        let evil_destination = dir.path().join("evil");
        fs::write(&evil_path, archive(&[("../outside", b"bad")])).unwrap();
        assert!(extract_zip(&evil_path, &evil_destination, &Cancel::default(), |_, _| {}).is_err());
        assert!(!dir.path().join("outside").exists());
    }

    #[test]
    fn archive_paths_reject_absolute_drive_and_parent_paths() {
        for path in ["/etc/passwd", "C:/game.exe", "../game", "a/../../b", ""] {
            assert!(safe_relative(path).is_err(), "{path}");
        }
        assert_eq!(safe_relative("bin/game").unwrap(), PathBuf::from("bin/game"));
    }

    #[test]
    fn launch_candidates_follow_the_selected_platform() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("game.zip");
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let exec = zip::write::SimpleFileOptions::default().unix_permissions(0o755);
        zip.start_file("Linux/Game", exec).unwrap();
        zip.write_all(b"#!/bin/sh\n").unwrap();
        zip.start_file("Windows/Game.exe", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(b"exe").unwrap();
        fs::write(&path, zip.finish().unwrap().into_inner()).unwrap();
        assert_eq!(launch_candidates(&path, "linux").unwrap(), ["Linux/Game"]);
        assert_eq!(launch_candidates(&path, "Windows").unwrap(), ["Windows/Game.exe"]);
    }
}

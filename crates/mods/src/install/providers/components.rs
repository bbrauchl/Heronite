use super::{recipe::SourcePart, Build, Components, Installer, Provider, Recipe, Zip};
use crate::install::{
    place::{components, resolve, Placer, Transfer},
    scan,
};
use crate::{fsutil::extension, options, ModSource, Package};
use heronite_i18n::tr;
use heronite_installer::engine::CANCELLED;
use std::{fs, path::Path, sync::atomic::Ordering};

impl Installer for Components {
    type Recipe = Recipe;
    fn build(&self, job: Build<'_>, entry: &mut Package, recipe: Self::Recipe) -> Result<scan::Scan, String> {
        let Build { ctx, staged, into, mut seeds, cancel } = job;
        entry.layer_policy = recipe.layer_policy;
        entry.provider = Some(if recipe.automatic() {
            Provider::Zip
        } else if recipe.provider == "fluffy" {
            // Preserve the on-disk enum for libraries shared with earlier builds.
            Provider::Fluffy
        } else {
            Provider::Extension(recipe.provider)
        });
        let exe_dirs = ctx.game_dir.map(scan::exe_dirs).unwrap_or_default();
        let mut parts = Vec::new();
        let mut total = scan::Scan::default();
        for (index, SourcePart { mut part, automatic, files: mappings, preview }) in recipe.parts.into_iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Err(CANCELLED.to_string());
            }
            let dir = options::part_dir(into, index);
            fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            if let Some(preview) = preview {
                let Some((preview, false)) = resolve(&staged.root, &preview)? else {
                    return Err("Missing option preview".into());
                };
                if let Err(error) = copy_preview(&preview, &dir, &mut part) {
                    log::warn!("mods: couldn't import the preview of {}: {error}", part.name);
                }
            }
            if !part.dummy {
                let files = dir.join("files");
                fs::create_dir(&files).map_err(|e| format!("{}: {e}", files.display()))?;
                if automatic {
                    Zip::place(ctx, staged, None, entry, &files, seeds.clone(), cancel)?;
                } else {
                    let mut placer = Placer::new(&files, seeds.clone(), Transfer::Copy, cancel);
                    for mapping in mappings {
                        let (source, is_dir) =
                            resolve(&staged.root, &mapping.source)?.ok_or_else(|| format!("Missing mod source {}", mapping.source))?;
                        placer.place(&source, is_dir, &components(&mapping.destination)?)?;
                    }
                }
                let found = scan(&files, None, &exe_dirs);
                if found.files == 0 {
                    return Err(tr!("The mod {name} has no files to install", name = part.name.clone()));
                }
                part.dll_overrides = found.dll_overrides;
                total.files += found.files;
                total.size += found.size;
                seeds.push(files);
            }
            parts.push(part);
        }
        if let [part] = parts.as_slice() {
            if matches!(entry.source, ModSource::File) && entry.id.is_empty() && entry.components.is_none() {
                entry.name.clone_from(&part.name);
            }
            entry.author = entry.author.take().or_else(|| part.author.clone());
            entry.summary = entry.summary.take().or_else(|| part.description.clone());
            entry.version = entry.version.take().or_else(|| part.version.clone());
        }
        entry.components = Some(parts);
        Ok(total)
    }
}

fn copy_preview(source: &Path, dir: &Path, part: &mut options::Part) -> image::ImageResult<()> {
    if source.metadata()?.len() > 16 * 1024 * 1024 {
        return Ok(());
    }
    let mut ext = extension(source.to_str().unwrap_or_default());
    if ext == "tga" {
        let mut reader = image::ImageReader::open(source)?;
        reader.set_format(image::ImageFormat::Tga);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        limits.max_alloc = Some(48 * 1024 * 1024);
        reader.limits(limits);
        reader.decode()?.save(dir.join("preview.png"))?;
        ext = "png".into();
    } else {
        fs::copy(source, dir.join(format!("preview.{ext}")))?;
    }
    part.screenshot = Some(ext);
    Ok(())
}

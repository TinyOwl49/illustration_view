use std::path::PathBuf;

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::db;
use crate::error::{Error, Result};
use crate::library::{self, Imported, Library, Work};
use crate::title;
use crate::watch::FolderWatch;

pub const WATCH_FOLDER: &str = "watch_folder";

#[derive(Default, Serialize)]
pub struct ImportSummary {
    added: usize,
    duplicates: usize,
    failed: Vec<ImportFailure>,
}

#[derive(Serialize)]
struct ImportFailure {
    path: PathBuf,
    reason: Error,
}

#[derive(Clone, Serialize)]
struct ImportProgress {
    done: usize,
    total: usize,
}

#[derive(Serialize)]
pub struct WatchStatus {
    path: String,
    active: bool,
}

#[tauri::command(async)]
pub fn list_works(library: State<Library>) -> Result<Vec<Work>> {
    library.works()
}

#[tauri::command(async)]
pub fn import_paths(app: AppHandle, library: State<Library>, paths: Vec<PathBuf>) -> ImportSummary {
    let files = library.expand(&paths);
    let total = files.len();
    let mut summary = ImportSummary::default();
    for (done, path) in files.into_iter().enumerate() {
        let _ = app.emit("import-progress", ImportProgress { done, total });
        match library.import(&path) {
            Ok(Imported::Added) => summary.added += 1,
            Ok(Imported::Duplicate) => summary.duplicates += 1,
            Err(reason) => summary.failed.push(ImportFailure { path, reason }),
        }
    }
    summary
}

#[cfg(desktop)]
#[tauri::command(async)]
pub fn import_clipboard(library: State<Library>) -> Result<ImportSummary> {
    let mut summary = ImportSummary::default();
    match library.import_pixels(&crate::clipboard::read_image()?)? {
        Imported::Added => summary.added += 1,
        Imported::Duplicate => summary.duplicates += 1,
    }
    Ok(summary)
}

#[tauri::command(async)]
pub fn set_source(library: State<Library>, work_id: &str, url: &str) -> Result<String> {
    library.set_source(work_id, url)
}

#[tauri::command]
pub async fn fetch_title(library: State<'_, Library>, work_id: String) -> Result<()> {
    let url = library.source_url(&work_id)?;
    let title = title::fetch(&url).await?;
    library.set_title(&work_id, &url, &title)
}

#[tauri::command(async)]
pub fn rename_work(library: State<Library>, work_id: &str, title: &str) -> Result<()> {
    library.rename(work_id, title)
}

#[tauri::command(async)]
pub fn set_note(library: State<Library>, work_id: &str, note: &str) -> Result<()> {
    library.set_note(work_id, note)
}

#[tauri::command(async)]
pub fn delete_work(library: State<Library>, work_id: &str) -> Result<()> {
    library.delete(work_id)
}

#[tauri::command(async)]
pub fn add_tag(library: State<Library>, work_id: &str, name: &str) -> Result<()> {
    library.add_tag(work_id, name)
}

#[tauri::command(async)]
pub fn remove_tag(library: State<Library>, work_id: &str, name: &str) -> Result<()> {
    library.remove_tag(work_id, name)
}

#[tauri::command(async)]
pub fn count_images(folder: PathBuf) -> Result<usize> {
    Ok(library::images_in(&folder)?.len())
}

#[tauri::command(async)]
pub fn watch_status(
    library: State<Library>,
    watch: State<FolderWatch>,
) -> Result<Option<WatchStatus>> {
    let path = db::setting(&library.db(), WATCH_FOLDER)?;
    Ok(path.map(|path| WatchStatus {
        path,
        active: watch.is_active(),
    }))
}

#[tauri::command(async)]
pub fn watch_folder(
    app: AppHandle,
    library: State<Library>,
    watch: State<FolderWatch>,
    folder: PathBuf,
    import_existing: bool,
) -> Result<()> {
    if library.contains_path(&folder) {
        return Err(Error::WatchingLibrary);
    }
    if !import_existing {
        library.skip_existing(&folder)?;
    }
    watch.start(&app, &folder)?;
    db::set_setting(&library.db(), WATCH_FOLDER, Some(&folder.to_string_lossy()))
}

#[tauri::command(async)]
pub fn unwatch_folder(library: State<Library>, watch: State<FolderWatch>) -> Result<()> {
    watch.stop();
    db::set_setting(&library.db(), WATCH_FOLDER, None)
}

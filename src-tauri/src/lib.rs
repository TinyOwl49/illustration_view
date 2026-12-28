#[cfg(desktop)]
mod clipboard;
mod commands;
mod db;
mod error;
mod library;
mod protocol;
mod source;
mod title;
mod watch;

use std::path::{Path, PathBuf};

use tauri::{AppHandle, Manager};

use library::Library;
use watch::FolderWatch;

fn open_library(app: &AppHandle) -> Result<Library, Box<dyn std::error::Error>> {
    // 開発時に本物のライブラリを汚さずに試すための保存先
    if cfg!(debug_assertions)
        && let Some(dir) = std::env::var_os("ILLUSTRATION_VIEW_DIR").map(PathBuf::from)
    {
        return Ok(Library::open(
            dir.join("pictures"),
            &dir.join("library.db"),
            dir.join("thumbnails"),
        )?);
    }
    let path = app.path();
    Ok(Library::open(
        path.picture_dir()?.join(&app.package_info().name),
        &path.app_local_data_dir()?.join("library.db"),
        path.app_cache_dir()?.join("thumbnails"),
    )?)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .register_asynchronous_uri_scheme_protocol("library", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                responder.respond(protocol::respond(
                    &app.state::<Library>(),
                    request.uri().path(),
                ));
            });
        })
        .setup(|app| {
            let library = open_library(app.handle())?;
            let folder = db::setting(&library.db(), commands::WATCH_FOLDER)?;
            app.manage(library);

            let handle = app.handle().clone();
            std::thread::spawn(move || {
                let library = handle.state::<Library>();
                if let Err(e) = library
                    .trash_old_deletions()
                    .and_then(|()| library.backup())
                {
                    eprintln!("{e}");
                }
            });

            let watch = FolderWatch::default();
            if let Some(folder) = folder
                && let Err(e) = watch.start(app.handle(), Path::new(&folder))
            {
                eprintln!("{e}");
            }
            app.manage(watch);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_works,
            commands::import_paths,
            #[cfg(desktop)]
            commands::import_clipboard,
            commands::set_source,
            commands::fetch_title,
            commands::rename_work,
            commands::set_note,
            commands::delete_work,
            commands::add_tag,
            commands::remove_tag,
            commands::count_images,
            commands::watch_status,
            commands::watch_folder,
            commands::unwatch_folder,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

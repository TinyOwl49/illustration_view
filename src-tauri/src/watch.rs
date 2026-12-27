use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use notify_debouncer_mini::notify::{RecommendedWatcher, RecursiveMode};
use notify_debouncer_mini::{Debouncer, new_debouncer};
use tauri::{AppHandle, Emitter, Manager};

use crate::error::Result;
use crate::library::Library;

const DEBOUNCE: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct FolderWatch {
    watcher: Mutex<Option<Debouncer<RecommendedWatcher>>>,
    scan: Arc<Mutex<()>>,
}

impl FolderWatch {
    pub fn is_active(&self) -> bool {
        self.watcher.lock().unwrap().is_some()
    }

    pub fn stop(&self) {
        self.watcher.lock().unwrap().take();
    }

    /// 監視を始め、前回の終了後に増えた画像もバックグラウンドで取り込む。
    pub fn start(&self, app: &AppHandle, folder: &Path) -> Result<()> {
        self.stop();
        let scan = {
            let (app, folder, lock) = (app.clone(), folder.to_path_buf(), self.scan.clone());
            move || scan(&app, &folder, &lock)
        };
        let on_change = scan.clone();
        let mut debouncer = new_debouncer(
            DEBOUNCE,
            move |events: notify_debouncer_mini::DebounceEventResult| {
                if events.is_ok() {
                    on_change();
                }
            },
        )?;
        debouncer
            .watcher()
            .watch(folder, RecursiveMode::NonRecursive)?;
        *self.watcher.lock().unwrap() = Some(debouncer);
        std::thread::spawn(scan);
        Ok(())
    }
}

fn scan(app: &AppHandle, folder: &Path, lock: &Mutex<()>) {
    let _guard = lock.lock().unwrap();
    match app.state::<Library>().import_unseen(folder) {
        Ok(0) => {}
        Ok(_) => {
            let _ = app.emit("library-changed", ());
        }
        Err(e) => eprintln!("監視フォルダの取り込みに失敗しました: {e}"),
    }
}

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::UNIX_EPOCH;

use image::codecs::jpeg::JpegEncoder;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Rgb, RgbImage, RgbaImage};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::Serialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::db::{self, next_rev, now_ms};
use crate::error::{Error, Result};
use crate::source;

const EXTENSIONS: &[&str] = &["jpg", "jpeg", "jfif", "png", "gif", "webp", "bmp"];
/// 保存フォルダに置くDBの控え
const BACKUP: &str = "library-backup.db";
/// ファイルを残していた頃の削除分を、ゴミ箱に送り終えたかどうか
const OLD_DELETIONS_TRASHED: &str = "old_deletions_trashed";
const THUMBNAIL_SHORT_SIDE: f64 = 400.0;

pub struct Library {
    root: PathBuf,
    thumbnails: PathBuf,
    db: Mutex<Connection>,
    /// キャッシュが消えたときに大量の画像を同時にデコードしないようにする
    thumbnail_lock: Mutex<()>,
}

#[derive(Serialize)]
pub struct Work {
    pub id: String,
    pub site: Option<String>,
    pub source_url: Option<String>,
    pub title: Option<String>,
    pub note: Option<String>,
    pub added_at: i64,
    pub images: Vec<WorkImage>,
    pub tags: Vec<String>,
}

#[derive(Serialize)]
pub struct WorkImage {
    pub hash: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Imported {
    Added,
    Duplicate,
}

impl Library {
    pub fn open(root: PathBuf, db_path: &Path, thumbnails: PathBuf) -> Result<Self> {
        fs::create_dir_all(&root)?;
        fs::create_dir_all(&thumbnails)?;
        if let Some(dir) = db_path.parent() {
            fs::create_dir_all(dir)?;
        }
        Ok(Self {
            root: root.canonicalize()?,
            thumbnails,
            db: Mutex::new(db::open(db_path)?),
            thumbnail_lock: Mutex::new(()),
        })
    }

    pub fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap()
    }

    pub fn contains_path(&self, path: &Path) -> bool {
        path.canonicalize().is_ok_and(|p| p.starts_with(&self.root))
    }

    pub fn import(&self, path: &Path) -> Result<Imported> {
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        self.import_bytes(&fs::read(path)?, Some(&stem))
    }

    /// ファイルになっていない画像 (クリップボードなど) をPNGとして取り込む。
    pub fn import_pixels(&self, image: &RgbaImage) -> Result<Imported> {
        let mut bytes = Vec::new();
        image.write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)?;
        self.import_bytes(&bytes, None)
    }

    fn import_bytes(&self, bytes: &[u8], stem: Option<&str>) -> Result<Imported> {
        let hash = hash(bytes);
        if image_path(&self.db(), &hash)?.is_some() {
            return Ok(Imported::Duplicate);
        }

        let (image, format) = decode(bytes)?;
        let ext = format.extensions_str()[0];
        let relative = format!("library/{}/{hash}.{ext}", &hash[..2]);
        write_atomic(&self.root.join(&relative), bytes)?;
        write_atomic(&self.thumbnail_path(&hash), &encode_thumbnail(&image)?)?;

        let (source, page) = stem.and_then(source::from_file_stem).unzip();
        let page = page.unwrap_or(0);

        let mut db = self.db();
        let tx = db.transaction()?;
        // デコード中に別のスレッドが同じ画像を登録した場合
        if image_path(&tx, &hash)?.is_some() {
            return Ok(Imported::Duplicate);
        }
        let now = now_ms();
        if revive(&tx, &hash, now)? {
            tx.commit()?;
            return Ok(Imported::Added);
        }
        let existing = match &source {
            Some(s) => find_work(&tx, &s.site, s.site_work_id.as_deref())?,
            None => None,
        };
        let work_id = match existing {
            Some(id) => id,
            None => {
                let id = Uuid::now_v7().to_string();
                let title = if source.is_none() { stem } else { None };
                tx.execute(
                    "INSERT INTO works (id, site, site_work_id, source_url, title, added_at, updated_at, rev)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7)",
                    params![
                        id,
                        source.as_ref().map(|s| &s.site),
                        source.as_ref().and_then(|s| s.site_work_id.as_ref()),
                        source.as_ref().map(|s| &s.url),
                        title,
                        now,
                        next_rev(&tx)?
                    ],
                )?;
                id
            }
        };
        tx.execute(
            "INSERT INTO images (id, work_id, page, hash, path, width, height, updated_at, rev)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                Uuid::now_v7().to_string(),
                work_id,
                page,
                hash,
                relative,
                image.width(),
                image.height(),
                now,
                next_rev(&tx)?
            ],
        )?;
        tx.commit()?;
        Ok(Imported::Added)
    }

    pub fn works(&self) -> Result<Vec<Work>> {
        let db = self.db();
        let mut tags = tags_by_work(&db)?;
        let mut stmt = db.prepare(
            "SELECT w.id, w.site, w.source_url, w.title, w.added_at, i.hash, i.width, i.height, w.note
             FROM works w JOIN images i ON i.work_id = w.id
             WHERE w.deleted_at IS NULL AND i.deleted_at IS NULL
             ORDER BY w.added_at DESC, w.id DESC, i.page, i.id",
        )?;
        let mut rows = stmt.query([])?;
        let mut works: Vec<Work> = Vec::new();
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            if works.last().is_none_or(|w| w.id != id) {
                works.push(Work {
                    site: row.get(1)?,
                    source_url: row.get(2)?,
                    title: row.get(3)?,
                    added_at: row.get(4)?,
                    note: row.get(8)?,
                    images: Vec::new(),
                    tags: tags.remove(&id).unwrap_or_default(),
                    id,
                });
            }
            works.last_mut().unwrap().images.push(WorkImage {
                hash: row.get(5)?,
                width: row.get(6)?,
                height: row.get(7)?,
            });
        }
        Ok(works)
    }

    /// 出典を設定し、作品のIDを返す。同じ出典の作品が既にあれば、そちらに統合する。
    pub fn set_source(&self, work_id: &str, url: &str) -> Result<String> {
        let source = match url.trim() {
            "" => None,
            url => Some(source::from_url(url)?),
        };
        let mut db = self.db();
        let tx = db.transaction()?;
        let now = now_ms();

        let target = match &source {
            Some(s) => find_work(&tx, &s.site, s.site_work_id.as_deref())?,
            None => None,
        };
        if let Some(target) = target.filter(|id| id != work_id) {
            merge_work(&tx, work_id, &target, now)?;
            tx.commit()?;
            return Ok(target);
        }

        let updated = tx.execute(
            "UPDATE works SET site = ?2, site_work_id = ?3, source_url = ?4, updated_at = ?5, rev = ?6
             WHERE id = ?1 AND deleted_at IS NULL",
            params![
                work_id,
                source.as_ref().map(|s| &s.site),
                source.as_ref().and_then(|s| s.site_work_id.as_ref()),
                source.as_ref().map(|s| &s.url),
                now,
                next_rev(&tx)?
            ],
        )?;
        if updated == 0 {
            return Err(Error::WorkNotFound);
        }
        tx.commit()?;
        Ok(work_id.into())
    }

    pub fn source_url(&self, work_id: &str) -> Result<String> {
        self.db()
            .query_row(
                "SELECT source_url FROM works WHERE id = ?1 AND deleted_at IS NULL",
                [work_id],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?
            .ok_or(Error::WorkNotFound)?
            .ok_or(Error::InvalidUrl)
    }

    /// `source_url` から取得したタイトルを設定する。取得中に出典が変わっていたら何もしない。
    pub fn set_title(&self, work_id: &str, source_url: &str, title: &str) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute(
            "UPDATE works SET title = ?3, updated_at = ?4, rev = ?5
             WHERE id = ?1 AND source_url = ?2 AND deleted_at IS NULL",
            params![work_id, source_url, title, now_ms(), next_rev(&tx)?],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// タイトルを手動で変更する。空にすると未設定に戻す。
    pub fn rename(&self, work_id: &str, title: &str) -> Result<()> {
        let title = Some(title.trim()).filter(|t| !t.is_empty());
        let mut db = self.db();
        let tx = db.transaction()?;
        let updated = tx.execute(
            "UPDATE works SET title = ?2, updated_at = ?3, rev = ?4
             WHERE id = ?1 AND deleted_at IS NULL",
            params![work_id, title, now_ms(), next_rev(&tx)?],
        )?;
        if updated == 0 {
            return Err(Error::WorkNotFound);
        }
        tx.commit()?;
        Ok(())
    }

    /// 作品のメモを書き換える。空にすると未設定に戻す。
    pub fn set_note(&self, work_id: &str, note: &str) -> Result<()> {
        let note = Some(note).filter(|n| !n.trim().is_empty());
        let mut db = self.db();
        let tx = db.transaction()?;
        let updated = tx.execute(
            "UPDATE works SET note = ?2, updated_at = ?3, rev = ?4
             WHERE id = ?1 AND deleted_at IS NULL",
            params![work_id, note, now_ms(), next_rev(&tx)?],
        )?;
        if updated == 0 {
            return Err(Error::WorkNotFound);
        }
        tx.commit()?;
        Ok(())
    }

    /// 作品と、その画像をすべて削除済みにし、画像ファイルをOSのゴミ箱に送る。
    pub fn delete(&self, work_id: &str) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let now = now_ms();
        let deleted = tx.execute(
            "UPDATE works SET deleted_at = ?2, updated_at = ?2, rev = ?3 WHERE id = ?1 AND deleted_at IS NULL",
            params![work_id, now, next_rev(&tx)?],
        )?;
        if deleted == 0 {
            return Err(Error::WorkNotFound);
        }
        let images: Vec<(String, String)> = tx
            .prepare("SELECT hash, path FROM images WHERE work_id = ?1 AND deleted_at IS NULL")?
            .query_map([work_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        tx.execute(
            "UPDATE images SET deleted_at = ?2, updated_at = ?2, rev = ?3 WHERE work_id = ?1 AND deleted_at IS NULL",
            params![work_id, now, next_rev(&tx)?],
        )?;
        // ゴミ箱に送れなければ、削除そのものを取り消す
        self.trash_files(images.iter().map(|(_, path)| path))?;
        tx.commit()?;
        for (hash, _) in &images {
            let _ = fs::remove_file(self.thumbnail_path(hash));
        }
        Ok(())
    }

    fn trash_files<'a>(&self, relative: impl Iterator<Item = &'a String>) -> Result<()> {
        let paths: Vec<_> = relative
            .map(|path| self.root.join(path))
            .filter(|path| path.exists())
            .collect();
        if paths.is_empty() {
            return Ok(());
        }
        move_to_trash(&paths)
    }

    /// 以前の削除で残ったままの画像ファイルを、一度だけOSのゴミ箱に送る。
    /// 毎回行うと、ゴミ箱から戻したファイルまで送り返してしまう。
    pub fn trash_old_deletions(&self) -> Result<()> {
        let db = self.db();
        if db::setting(&db, OLD_DELETIONS_TRASHED)?.is_some() {
            return Ok(());
        }
        let paths: Vec<String> = db
            .prepare(
                "SELECT DISTINCT path FROM images WHERE deleted_at IS NOT NULL
                 AND hash NOT IN (SELECT hash FROM images WHERE deleted_at IS NULL)",
            )?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        self.trash_files(paths.iter())?;
        db::set_setting(&db, OLD_DELETIONS_TRASHED, Some("done"))
    }

    /// 保存フォルダのコピーだけでタグなども残せるように、DBの控えを置く。
    pub fn backup(&self) -> Result<()> {
        let db = self.db();
        let rev = db::rev(&db)?;
        let path = self.root.join(BACKUP);
        // DBを失って作り直した直後に、残っている控えを空の内容で上書きしない
        if rev == 0 {
            return Ok(());
        }
        if path.exists() {
            let saved = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)
                .map_err(Error::from)
                .and_then(|conn| db::rev(&conn));
            match saved {
                Ok(saved) if saved == rev => return Ok(()),
                Ok(saved) if saved < rev => {}
                // 今のDBより進んでいるか読めない控えは、別のDBのものかもしれないので残す
                _ => fs::rename(
                    &path,
                    self.root.join(format!("library-backup-{}.db", now_ms())),
                )?,
            }
        }
        let tmp = self.root.join(format!(".{}.tmp", Uuid::now_v7()));
        let written = db
            .execute("VACUUM INTO ?1", [tmp.to_string_lossy()])
            .map_err(Error::from)
            .and_then(|_| Ok(fs::rename(&tmp, &path)?));
        if written.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        written
    }

    /// 作品にタグを付ける。既に付いていれば何もしない。
    pub fn add_tag(&self, work_id: &str, name: &str) -> Result<()> {
        let name = tag_name(name).ok_or(Error::EmptyTag)?;
        let mut db = self.db();
        let tx = db.transaction()?;
        let now = now_ms();
        let exists: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM works WHERE id = ?1 AND deleted_at IS NULL)",
            [work_id],
            |r| r.get(0),
        )?;
        if !exists {
            return Err(Error::WorkNotFound);
        }
        let tag_id = match find_tag(&tx, &name)? {
            Some(id) => id,
            None => {
                let id = Uuid::now_v7().to_string();
                tx.execute(
                    "INSERT INTO tags (id, name, updated_at, rev) VALUES (?1, ?2, ?3, ?4)",
                    params![id, name, now, next_rev(&tx)?],
                )?;
                id
            }
        };
        if !has_tag(&tx, work_id, &tag_id)? {
            tx.execute(
                "INSERT INTO work_tags (id, work_id, tag_id, updated_at, rev) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![Uuid::now_v7().to_string(), work_id, tag_id, now, next_rev(&tx)?],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn remove_tag(&self, work_id: &str, name: &str) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        if let Some(tag_id) = find_tag(&tx, name)? {
            tx.execute(
                "UPDATE work_tags SET deleted_at = ?3, updated_at = ?3, rev = ?4
                 WHERE work_id = ?1 AND tag_id = ?2 AND deleted_at IS NULL",
                params![work_id, tag_id, now_ms(), next_rev(&tx)?],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// 画像の中身とMIMEタイプ
    pub fn image(&self, hash: &str) -> Result<Option<(Vec<u8>, &'static str)>> {
        let Some(relative) = image_path(&self.db(), hash)? else {
            return Ok(None);
        };
        let mime = ImageFormat::from_path(&relative)?.to_mime_type();
        Ok(Some((fs::read(self.root.join(relative))?, mime)))
    }

    pub fn thumbnail(&self, hash: &str) -> Result<Option<Vec<u8>>> {
        let Some(relative) = image_path(&self.db(), hash)? else {
            return Ok(None);
        };
        let path = self.thumbnail_path(hash);
        if let Ok(bytes) = fs::read(&path) {
            return Ok(Some(bytes));
        }
        let _guard = self.thumbnail_lock.lock().unwrap();
        let (image, _) = decode(&fs::read(self.root.join(relative))?)?;
        let bytes = encode_thumbnail(&image)?;
        write_atomic(&path, &bytes)?;
        Ok(Some(bytes))
    }

    fn thumbnail_path(&self, hash: &str) -> PathBuf {
        self.thumbnails.join(&hash[..2]).join(format!("{hash}.jpg"))
    }

    /// 監視フォルダのうち、まだ処理していない画像を取り込む。追加した件数を返す。
    pub fn import_unseen(&self, folder: &Path) -> Result<usize> {
        let mut added = 0;
        for path in images_in(folder)? {
            let Ok(stamp) = Stamp::of(&path) else {
                continue;
            };
            if stamp.is_seen(&self.db())? {
                continue;
            }
            match self.import(&path) {
                Ok(Imported::Added) => added += 1,
                Ok(Imported::Duplicate) | Err(Error::Image(_)) => {}
                // 次に変更があったときにもう一度試す
                Err(_) => continue,
            }
            stamp.mark_seen(&self.db())?;
        }
        Ok(added)
    }

    /// 監視フォルダに今ある画像を、取り込まずに処理済みとして扱う。
    pub fn skip_existing(&self, folder: &Path) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        for path in images_in(folder)? {
            if let Ok(stamp) = Stamp::of(&path) {
                stamp.mark_seen(&tx)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// ファイルとフォルダの一覧を、対応している画像の一覧に展開する。
    pub fn expand(&self, paths: &[PathBuf]) -> Vec<PathBuf> {
        fn walk(library: &Library, dir: &Path, out: &mut Vec<PathBuf>) {
            if library.contains_path(dir) {
                return;
            }
            let Ok(entries) = fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_dir() {
                    walk(library, &entry.path(), out);
                } else if is_image(&entry.path()) {
                    out.push(entry.path());
                }
            }
        }

        let mut out = Vec::new();
        for path in paths {
            if path.is_dir() {
                walk(self, path, &mut out);
            } else if is_image(path) {
                out.push(path.clone());
            }
        }
        out.sort();
        out
    }
}

struct Stamp {
    path: String,
    size: i64,
    modified: i64,
}

impl Stamp {
    fn of(path: &Path) -> Result<Self> {
        let meta = fs::metadata(path)?;
        let modified = meta.modified()?.duration_since(UNIX_EPOCH);
        Ok(Self {
            path: path.to_string_lossy().into_owned(),
            size: meta.len() as i64,
            modified: modified.map_or(0, |d| d.as_millis() as i64),
        })
    }

    fn is_seen(&self, conn: &Connection) -> Result<bool> {
        Ok(conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM watched_files WHERE path = ?1 AND size = ?2 AND modified = ?3)",
            params![self.path, self.size, self.modified],
            |r| r.get(0),
        )?)
    }

    fn mark_seen(&self, conn: &Connection) -> Result<()> {
        conn.execute(
            "INSERT OR REPLACE INTO watched_files (path, size, modified) VALUES (?1, ?2, ?3)",
            params![self.path, self.size, self.modified],
        )?;
        Ok(())
    }
}

fn is_image(path: &Path) -> bool {
    let hidden = path
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with('.'));
    !hidden
        && path
            .extension()
            .is_some_and(|e| EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// フォルダ直下の画像。サブフォルダは見ない。
pub fn images_in(folder: &Path) -> Result<Vec<PathBuf>> {
    let mut paths: Vec<PathBuf> = fs::read_dir(folder)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| is_image(p) && p.is_file())
        .collect();
    paths.sort();
    Ok(paths)
}

fn image_path(conn: &Connection, hash: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT path FROM images WHERE hash = ?1 AND deleted_at IS NULL",
            [hash],
            |r| r.get(0),
        )
        .optional()?)
}

fn find_work(conn: &Connection, site: &str, site_work_id: Option<&str>) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT id FROM works WHERE site = ?1 AND site_work_id = ?2 AND deleted_at IS NULL",
            params![site, site_work_id],
            |r| r.get(0),
        )
        .optional()?)
}

/// 先頭の # と余分な空白を除いたタグ名
fn tag_name(input: &str) -> Option<String> {
    let name = input.trim().trim_start_matches(['#', '＃']);
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    (!name.is_empty()).then_some(name)
}

/// 英字の大文字と小文字は区別しない。
fn find_tag(conn: &Connection, name: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT id FROM tags WHERE name = ?1 AND deleted_at IS NULL",
            [name],
            |r| r.get(0),
        )
        .optional()?)
}

fn has_tag(conn: &Connection, work_id: &str, tag_id: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM work_tags WHERE work_id = ?1 AND tag_id = ?2 AND deleted_at IS NULL)",
        [work_id, tag_id],
        |r| r.get(0),
    )?)
}

fn tags_by_work(conn: &Connection) -> Result<HashMap<String, Vec<String>>> {
    let mut stmt = conn.prepare(
        "SELECT wt.work_id, t.name FROM work_tags wt JOIN tags t ON t.id = wt.tag_id
         WHERE wt.deleted_at IS NULL AND t.deleted_at IS NULL
         ORDER BY t.name",
    )?;
    let mut rows = stmt.query([])?;
    let mut tags: HashMap<String, Vec<String>> = HashMap::new();
    while let Some(row) = rows.next()? {
        tags.entry(row.get(0)?).or_default().push(row.get(1)?);
    }
    Ok(tags)
}

/// 削除済みの画像を、タグやメモの付いた元の作品ごと復活させる。該当がなければ `false` を返す。
fn revive(conn: &Connection, hash: &str, now: i64) -> Result<bool> {
    let found: Option<(String, String)> = conn
        .query_row(
            "SELECT id, work_id FROM images WHERE hash = ?1 AND deleted_at IS NOT NULL
             ORDER BY deleted_at DESC LIMIT 1",
            [hash],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((image_id, work_id)) = found else {
        return Ok(false);
    };
    conn.execute(
        "UPDATE images SET deleted_at = NULL, updated_at = ?2, rev = ?3 WHERE id = ?1",
        params![image_id, now, next_rev(conn)?],
    )?;
    let source: Option<(Option<String>, Option<String>)> = conn
        .query_row(
            "SELECT site, site_work_id FROM works WHERE id = ?1 AND deleted_at IS NOT NULL",
            [&work_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    // 先に別のページが戻っていて、作品は復活済み
    let Some((site, site_work_id)) = source else {
        return Ok(true);
    };
    // 削除した後に同じ出典の作品が追加されていれば、そちらに統合する
    let same_source = match &site {
        Some(site) => find_work(conn, site, site_work_id.as_deref())?,
        None => None,
    };
    if same_source.is_some() {
        conn.execute(
            "UPDATE works SET site = NULL, site_work_id = NULL WHERE id = ?1",
            [&work_id],
        )?;
    }
    conn.execute(
        "UPDATE works SET deleted_at = NULL, updated_at = ?2, rev = ?3 WHERE id = ?1",
        params![work_id, now, next_rev(conn)?],
    )?;
    if let Some(target) = same_source {
        merge_work(conn, &work_id, &target, now)?;
    }
    Ok(true)
}

fn merge_work(conn: &Connection, from: &str, to: &str, now: i64) -> Result<()> {
    let deleted = conn.execute(
        "UPDATE works SET deleted_at = ?2, updated_at = ?2, rev = ?3 WHERE id = ?1 AND deleted_at IS NULL",
        params![from, now, next_rev(conn)?],
    )?;
    if deleted == 0 {
        return Err(Error::WorkNotFound);
    }
    let note = |id: &str| {
        conn.query_row("SELECT note FROM works WHERE id = ?1", [id], |r| {
            r.get::<_, Option<String>>(0)
        })
    };
    if let Some(from_note) = note(from)? {
        // 両方にメモがあれば、統合先のメモの後ろにつなげる
        let merged = match note(to)? {
            Some(to_note) if to_note != from_note => format!("{to_note}\n\n{from_note}"),
            _ => from_note,
        };
        conn.execute(
            "UPDATE works SET note = ?2, updated_at = ?3, rev = ?4 WHERE id = ?1",
            params![to, merged, now, next_rev(conn)?],
        )?;
    }
    let images: Vec<(String, u32)> = conn
        .prepare("SELECT id, page FROM images WHERE work_id = ?1 AND deleted_at IS NULL ORDER BY page, id")?
        .query_map([from], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (id, page) in images {
        // 統合先とページ番号が重なる画像は末尾に回す
        conn.execute(
            "UPDATE images SET work_id = ?2, updated_at = ?4, rev = ?5, page = CASE
                 WHEN EXISTS (SELECT 1 FROM images WHERE work_id = ?2 AND page = ?3 AND deleted_at IS NULL)
                 THEN (SELECT MAX(page) + 1 FROM images WHERE work_id = ?2 AND deleted_at IS NULL)
                 ELSE ?3 END
             WHERE id = ?1",
            params![id, to, page, now, next_rev(conn)?],
        )?;
    }
    let tags: Vec<(String, String)> = conn
        .prepare("SELECT id, tag_id FROM work_tags WHERE work_id = ?1 AND deleted_at IS NULL")?
        .query_map([from], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (id, tag_id) in tags {
        let sql = if has_tag(conn, to, &tag_id)? {
            "UPDATE work_tags SET deleted_at = ?3, updated_at = ?3, rev = ?4 WHERE id = ?1 AND work_id <> ?2"
        } else {
            "UPDATE work_tags SET work_id = ?2, updated_at = ?3, rev = ?4 WHERE id = ?1"
        };
        conn.execute(sql, params![id, to, now, next_rev(conn)?])?;
    }
    Ok(())
}

fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .fold(String::new(), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

fn decode(bytes: &[u8]) -> Result<(DynamicImage, ImageFormat)> {
    let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let format = reader.format();
    let mut decoder = reader.into_decoder()?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    // 形式が不明なら into_decoder が先に失敗する
    Ok((image, format.unwrap()))
}

fn encode_thumbnail(image: &DynamicImage) -> Result<Vec<u8>> {
    let (w, h) = (f64::from(image.width()), f64::from(image.height()));
    let scale = (THUMBNAIL_SHORT_SIDE / w.min(h)).min(1.0);
    let size = |x: f64| ((x * scale).round() as u32).max(1);
    let small = image.thumbnail_exact(size(w), size(h)).into_rgba8();

    // JPEGは透過を持てないので白背景に重ねる
    let rgb = RgbImage::from_fn(small.width(), small.height(), |x, y| {
        let [r, g, b, a] = small.get_pixel(x, y).0;
        let blend =
            |c: u8| ((u32::from(c) * u32::from(a) + 255 * (255 - u32::from(a))) / 255) as u8;
        Rgb([blend(r), blend(g), blend(b)])
    });
    let mut out = Vec::new();
    rgb.write_with_encoder(JpegEncoder::new_with_quality(&mut out, 85))?;
    Ok(out)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().expect("path has a parent");
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{}.tmp", Uuid::now_v7()));
    let written = fs::write(&tmp, bytes).and_then(|()| fs::rename(&tmp, path));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    Ok(written?)
}

#[cfg(all(desktop, not(test)))]
fn move_to_trash(paths: &[PathBuf]) -> Result<()> {
    Ok(trash::delete_all(paths)?)
}

/// OSのゴミ箱がない環境では、そのまま削除する。テストでも本物のゴミ箱は使わない。
#[cfg(any(mobile, test))]
fn move_to_trash(paths: &[PathBuf]) -> Result<()> {
    for path in paths {
        fs::remove_file(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;
    use tempfile::TempDir;

    fn setup() -> (TempDir, Library, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(
            dir.path().join("pictures"),
            &dir.path().join("data/library.db"),
            dir.path().join("thumbnails"),
        )
        .unwrap();
        let inbox = dir.path().join("inbox");
        fs::create_dir(&inbox).unwrap();
        (dir, library, inbox)
    }

    fn picture(dir: &Path, name: &str, color: u8) -> PathBuf {
        let path = dir.join(name);
        RgbaImage::from_pixel(1000, 500, Rgba([color, 0, 0, 255]))
            .save(&path)
            .unwrap();
        path
    }

    #[test]
    fn imports_once_and_serves_files() {
        let (_dir, library, inbox) = setup();
        let a = picture(&inbox, "a.png", 1);
        assert_eq!(library.import(&a).unwrap(), Imported::Added);
        fs::copy(&a, inbox.join("copy.png")).unwrap();
        assert_eq!(
            library.import(&inbox.join("copy.png")).unwrap(),
            Imported::Duplicate
        );

        let works = library.works().unwrap();
        assert_eq!(works.len(), 1);
        assert_eq!(works[0].title.as_deref(), Some("a"));
        let image = &works[0].images[0];
        assert_eq!((image.width, image.height), (1000, 500));

        let (bytes, mime) = library.image(&image.hash).unwrap().unwrap();
        assert_eq!((bytes, mime), (fs::read(&a).unwrap(), "image/png"));

        fs::remove_file(library.thumbnail_path(&image.hash)).unwrap();
        let thumb =
            image::load_from_memory(&library.thumbnail(&image.hash).unwrap().unwrap()).unwrap();
        assert_eq!((thumb.width(), thumb.height()), (800, 400));
        assert!(library.image("../../etc/passwd").unwrap().is_none());
        assert!(library.thumbnail("").unwrap().is_none());
    }

    #[test]
    fn imports_pixels_once() {
        let (_dir, library, _inbox) = setup();
        let pixels = RgbaImage::from_pixel(30, 20, Rgba([1, 2, 3, 128]));
        assert_eq!(library.import_pixels(&pixels).unwrap(), Imported::Added);
        assert_eq!(library.import_pixels(&pixels).unwrap(), Imported::Duplicate);

        let works = library.works().unwrap();
        assert_eq!(works.len(), 1);
        assert_eq!(works[0].title, None);
        let (bytes, mime) = library.image(&works[0].images[0].hash).unwrap().unwrap();
        assert_eq!(mime, "image/png");
        assert_eq!(
            image::load_from_memory(&bytes).unwrap().into_rgba8(),
            pixels
        );
    }

    #[test]
    fn groups_pixiv_pages_in_order() {
        let (_dir, library, inbox) = setup();
        let p1 = picture(&inbox, "123_p1.png", 1);
        let p0 = picture(&inbox, "123_p0.png", 2);
        library.import(&p1).unwrap();
        library.import(&p0).unwrap();

        let works = library.works().unwrap();
        assert_eq!(works.len(), 1);
        assert_eq!(
            works[0].source_url.as_deref(),
            Some("https://www.pixiv.net/artworks/123")
        );
        let hashes: Vec<_> = works[0].images.iter().map(|i| i.hash.clone()).collect();
        assert_eq!(
            hashes,
            [hash(&fs::read(p0).unwrap()), hash(&fs::read(p1).unwrap())]
        );
    }

    #[test]
    fn same_source_merges_works() {
        let (_dir, library, inbox) = setup();
        for (name, color) in [("a.png", 1), ("b.png", 2), ("c.png", 3)] {
            library.import(&picture(&inbox, name, color)).unwrap();
        }
        let ids: Vec<_> = library.works().unwrap().into_iter().map(|w| w.id).collect();
        let url = "https://x.com/user/status/1";
        assert_eq!(library.set_source(&ids[2], url).unwrap(), ids[2]);
        assert_eq!(library.set_source(&ids[1], url).unwrap(), ids[2]);
        assert_eq!(library.set_source(&ids[0], url).unwrap(), ids[2]);
        assert_eq!(library.set_source(&ids[2], url).unwrap(), ids[2]);

        let works = library.works().unwrap();
        assert_eq!(works.len(), 1);
        assert_eq!(works[0].images.len(), 3);
        let pages: Vec<u32> = library
            .db()
            .prepare("SELECT page FROM images ORDER BY page")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(pages, [0, 1, 2]);

        assert!(matches!(
            library.set_source(&ids[0], url),
            Err(Error::WorkNotFound)
        ));
        library.set_source(&ids[2], "").unwrap();
        assert_eq!(library.works().unwrap()[0].source_url, None);
    }

    #[test]
    fn sets_title_only_for_the_same_source() {
        let (_dir, library, inbox) = setup();
        library.import(&picture(&inbox, "123_p0.png", 1)).unwrap();
        let id = library.works().unwrap().remove(0).id;
        let title = || library.works().unwrap().remove(0).title;

        let url = library.source_url(&id).unwrap();
        library
            .set_title(&id, "https://example.com/", "別")
            .unwrap();
        assert_eq!(title(), None);
        library.set_title(&id, &url, "絵").unwrap();
        assert_eq!(title().as_deref(), Some("絵"));
    }

    #[test]
    fn renames_works() {
        let (_dir, library, inbox) = setup();
        library.import(&picture(&inbox, "a.png", 1)).unwrap();
        let id = library.works().unwrap().remove(0).id;
        let title = || library.works().unwrap().remove(0).title;

        library.rename(&id, " 新しい名前 ").unwrap();
        assert_eq!(title().as_deref(), Some("新しい名前"));
        library.rename(&id, " ").unwrap();
        assert_eq!(title(), None);
        assert!(matches!(
            library.rename("unknown", "a"),
            Err(Error::WorkNotFound)
        ));
    }

    #[test]
    fn adds_and_removes_tags() {
        let (_dir, library, inbox) = setup();
        library.import(&picture(&inbox, "a.png", 1)).unwrap();
        let id = library.works().unwrap().remove(0).id;
        let tags = || library.works().unwrap().remove(0).tags;

        library.add_tag(&id, " #Fate ").unwrap();
        library.add_tag(&id, "fate").unwrap();
        library.add_tag(&id, "＃blue  archive").unwrap();
        assert_eq!(tags(), ["blue archive", "Fate"]);

        library.remove_tag(&id, "Fate").unwrap();
        assert_eq!(tags(), ["blue archive"]);
        library.add_tag(&id, "Fate").unwrap();
        assert_eq!(tags(), ["blue archive", "Fate"]);

        assert!(matches!(library.add_tag(&id, " # "), Err(Error::EmptyTag)));
        assert!(matches!(
            library.add_tag("unknown", "a"),
            Err(Error::WorkNotFound)
        ));
    }

    #[test]
    fn edits_notes() {
        let (_dir, library, inbox) = setup();
        library.import(&picture(&inbox, "a.png", 1)).unwrap();
        let id = library.works().unwrap().remove(0).id;
        let note = || library.works().unwrap().remove(0).note;

        library.set_note(&id, "1行目\n 2行目 ").unwrap();
        assert_eq!(note().as_deref(), Some("1行目\n 2行目 "));
        library.set_note(&id, " \n").unwrap();
        assert_eq!(note(), None);
        assert!(matches!(
            library.set_note("unknown", "a"),
            Err(Error::WorkNotFound)
        ));
    }

    #[test]
    fn deletes_works_and_allows_importing_again() {
        let (_dir, library, inbox) = setup();
        let pages = [
            picture(&inbox, "12345678_p0.png", 1),
            picture(&inbox, "12345678_p1.png", 2),
        ];
        let other = picture(&inbox, "other.png", 3);
        for path in pages.iter().chain([&other]) {
            library.import(path).unwrap();
        }
        let works = library.works().unwrap();
        let work = works.iter().find(|w| w.images.len() == 2).unwrap();

        library.add_tag(&work.id, "タグ").unwrap();
        library.set_note(&work.id, "メモ").unwrap();
        let file = |hash: &str| {
            let path = format!("library/{}/{hash}.png", &hash[..2]);
            library.root.join(path)
        };
        assert!(file(&work.images[0].hash).exists());

        library.delete(&work.id).unwrap();
        assert!(!file(&work.images[0].hash).exists());
        assert!(!file(&work.images[1].hash).exists());
        let left = library.works().unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].title.as_deref(), Some("other"));
        assert!(library.image(&work.images[0].hash).unwrap().is_none());
        assert!(matches!(library.delete(&work.id), Err(Error::WorkNotFound)));

        for path in &pages {
            assert_eq!(library.import(path).unwrap(), Imported::Added);
        }
        let works = library.works().unwrap();
        assert_eq!(works.len(), 2);
        let revived = works.iter().find(|w| w.id == work.id).unwrap();
        assert_eq!(revived.images.len(), 2);
        assert_eq!(revived.tags, ["タグ"]);
        assert_eq!(revived.note.as_deref(), Some("メモ"));
        assert!(library.image(&work.images[0].hash).unwrap().is_some());
        assert_eq!(library.import(&pages[0]).unwrap(), Imported::Duplicate);
    }

    #[test]
    fn revived_work_joins_newer_work_of_the_same_source() {
        let (_dir, library, inbox) = setup();
        let first = picture(&inbox, "12345678_p0.png", 1);
        library.import(&first).unwrap();
        let id = library.works().unwrap().remove(0).id;
        library.add_tag(&id, "タグ").unwrap();
        library.delete(&id).unwrap();
        library
            .import(&picture(&inbox, "12345678_p1.png", 2))
            .unwrap();
        library.import(&first).unwrap();

        let works = library.works().unwrap();
        assert_eq!(works.len(), 1);
        assert_eq!(works[0].images.len(), 2);
        assert_eq!(works[0].tags, ["タグ"]);
    }

    #[test]
    fn trashes_old_deletions_only_once() {
        let (_dir, library, inbox) = setup();
        library.import(&picture(&inbox, "a.png", 1)).unwrap();
        library.import(&picture(&inbox, "b.png", 2)).unwrap();
        let path = |sql: &str| -> PathBuf {
            let relative: String = library.db().query_row(sql, [], |r| r.get(0)).unwrap();
            library.root.join(relative)
        };
        // ファイルを残していた頃の削除と同じ状態にする
        for table in ["works", "images"] {
            let sql = format!(
                "UPDATE {table} SET deleted_at = 1 WHERE rowid = (SELECT MIN(rowid) FROM {table})"
            );
            library.db().execute(&sql, []).unwrap();
        }
        let old = path("SELECT path FROM images WHERE deleted_at IS NOT NULL");
        let kept = path("SELECT path FROM images WHERE deleted_at IS NULL");

        library.trash_old_deletions().unwrap();
        assert!(!old.exists());
        assert!(kept.exists());
        fs::write(&old, b"restored").unwrap();
        library.trash_old_deletions().unwrap();
        assert!(old.exists());
    }

    #[test]
    fn backs_up_database() {
        let (dir, library, inbox) = setup();
        let backup = library.root.join(BACKUP);
        library.backup().unwrap();
        assert!(!backup.exists());

        library.import(&picture(&inbox, "a.png", 1)).unwrap();
        library.backup().unwrap();
        let id = library.works().unwrap().remove(0).id;
        library.set_note(&id, "メモ").unwrap();
        library.backup().unwrap();
        library.backup().unwrap();

        let open = |db: &Path| {
            Library::open(
                dir.path().join("pictures"),
                db,
                dir.path().join("thumbnails"),
            )
            .unwrap()
        };
        let restored = dir.path().join("restored.db");
        fs::copy(&backup, &restored).unwrap();
        let works = open(&restored).works().unwrap();
        assert_eq!(works[0].note.as_deref(), Some("メモ"));

        // DBを失って作り直しても、前の控えは残る
        let count = || {
            fs::read_dir(&library.root)
                .unwrap()
                .flatten()
                .filter(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .starts_with("library-backup")
                })
                .count()
        };
        let fresh = open(&dir.path().join("fresh.db"));
        fresh.backup().unwrap();
        assert_eq!(count(), 1);
        fresh.import(&picture(&inbox, "b.png", 2)).unwrap();
        fresh.backup().unwrap();
        assert_eq!(count(), 2);
    }

    #[test]
    fn merging_works_keeps_notes_of_both() {
        for (from, to, merged) in [
            ("", "", None),
            ("a", "", Some("a")),
            ("", "b", Some("b")),
            ("a", "a", Some("a")),
            ("a", "b", Some("b\n\na")),
        ] {
            let (_dir, library, inbox) = setup();
            library.import(&picture(&inbox, "a.png", 1)).unwrap();
            library.import(&picture(&inbox, "b.png", 2)).unwrap();
            let works = library.works().unwrap();
            library.set_note(&works[0].id, to).unwrap();
            library.set_note(&works[1].id, from).unwrap();
            let url = "https://x.com/user/status/1";
            library.set_source(&works[0].id, url).unwrap();
            library.set_source(&works[1].id, url).unwrap();
            assert_eq!(library.works().unwrap()[0].note.as_deref(), merged);
        }
    }

    #[test]
    fn merging_works_keeps_tags_of_both() {
        let (_dir, library, inbox) = setup();
        library.import(&picture(&inbox, "a.png", 1)).unwrap();
        library.import(&picture(&inbox, "b.png", 2)).unwrap();
        let ids: Vec<_> = library.works().unwrap().into_iter().map(|w| w.id).collect();
        for (id, tag) in [(0, "x"), (0, "both"), (1, "both"), (1, "y")] {
            library.add_tag(&ids[id], tag).unwrap();
        }
        let url = "https://x.com/user/status/1";
        library.set_source(&ids[0], url).unwrap();
        library.set_source(&ids[1], url).unwrap();

        let works = library.works().unwrap();
        assert_eq!(works.len(), 1);
        assert_eq!(works[0].tags, ["both", "x", "y"]);
    }

    #[test]
    fn watched_folder_skips_seen_files() {
        let (_dir, library, inbox) = setup();
        picture(&inbox, "old.png", 1);
        library.skip_existing(&inbox).unwrap();
        picture(&inbox, "new.png", 2);
        fs::write(inbox.join("broken.png"), b"not an image").unwrap();
        fs::write(inbox.join("note.txt"), b"text").unwrap();

        assert_eq!(library.import_unseen(&inbox).unwrap(), 1);
        assert_eq!(library.import_unseen(&inbox).unwrap(), 0);
        assert_eq!(library.works().unwrap()[0].title.as_deref(), Some("new"));

        // ダウンロードが終わって中身が変わったファイルは取り込み直す
        picture(&inbox, "broken.png", 3);
        assert_eq!(library.import_unseen(&inbox).unwrap(), 1);
    }

    #[test]
    fn expands_folders_but_not_the_library() {
        let (_dir, library, inbox) = setup();
        fs::create_dir(inbox.join("sub")).unwrap();
        let a = picture(&inbox.join("sub"), "a.PNG", 1);
        library.import(&a).unwrap();
        fs::write(inbox.join(".hidden.png"), b"").unwrap();

        assert_eq!(library.expand(&[inbox, library.root.clone()]), [a]);
    }
}

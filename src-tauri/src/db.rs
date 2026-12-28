use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};

use crate::error::Result;

/// 末尾に追加していく。適用済みの件数は `user_version` に記録する。
const MIGRATIONS: &[&str] = &[
    "
CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value ANY
);

CREATE TABLE works (
    id           TEXT PRIMARY KEY,
    site         TEXT,
    site_work_id TEXT,
    source_url   TEXT,
    title        TEXT,
    added_at     INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL,
    deleted_at   INTEGER,
    rev          INTEGER NOT NULL
);
CREATE UNIQUE INDEX works_source ON works (site, site_work_id) WHERE deleted_at IS NULL;

CREATE TABLE images (
    id         TEXT PRIMARY KEY,
    work_id    TEXT NOT NULL REFERENCES works (id),
    page       INTEGER NOT NULL,
    hash       TEXT NOT NULL,
    path       TEXT NOT NULL,
    width      INTEGER NOT NULL,
    height     INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    deleted_at INTEGER,
    rev        INTEGER NOT NULL
);
CREATE UNIQUE INDEX images_hash ON images (hash) WHERE deleted_at IS NULL;
CREATE INDEX images_work ON images (work_id);

-- この端末だけの情報なので同期しない
CREATE TABLE watched_files (
    path     TEXT PRIMARY KEY,
    size     INTEGER NOT NULL,
    modified INTEGER NOT NULL
);
",
    "
CREATE TABLE tags (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL COLLATE NOCASE,
    updated_at INTEGER NOT NULL,
    deleted_at INTEGER,
    rev        INTEGER NOT NULL
);
CREATE UNIQUE INDEX tags_name ON tags (name) WHERE deleted_at IS NULL;

CREATE TABLE work_tags (
    id         TEXT PRIMARY KEY,
    work_id    TEXT NOT NULL REFERENCES works (id),
    tag_id     TEXT NOT NULL REFERENCES tags (id),
    updated_at INTEGER NOT NULL,
    deleted_at INTEGER,
    rev        INTEGER NOT NULL
);
CREATE UNIQUE INDEX work_tags_pair ON work_tags (work_id, tag_id) WHERE deleted_at IS NULL;
CREATE INDEX work_tags_tag ON work_tags (tag_id);
",
    "ALTER TABLE works ADD COLUMN note TEXT;",
];

pub fn open(path: &Path) -> Result<Connection> {
    let mut conn = Connection::open(path)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "foreign_keys", true)?;

    let tx = conn.transaction()?;
    let version: usize =
        tx.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? as usize;
    for sql in MIGRATIONS.iter().skip(version) {
        tx.execute_batch(sql)?;
    }
    if version < MIGRATIONS.len() {
        tx.pragma_update(None, "user_version", MIGRATIONS.len() as i64)?;
    }
    tx.commit()?;
    Ok(conn)
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// 同期用の変更連番を1つ進めて返す。
pub fn next_rev(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row(
        "INSERT INTO settings (key, value) VALUES ('rev', 1)
         ON CONFLICT (key) DO UPDATE SET value = value + 1
         RETURNING value",
        [],
        |r| r.get(0),
    )?)
}

/// 現在の変更連番。まだ何も変更していなければ0を返す。
pub fn rev(conn: &Connection) -> Result<i64> {
    Ok(conn
        .query_row("SELECT value FROM settings WHERE key = 'rev'", [], |r| {
            r.get(0)
        })
        .optional()?
        .unwrap_or(0))
}

pub fn setting(conn: &Connection, key: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
            r.get(0)
        })
        .optional()?)
}

pub fn set_setting(conn: &Connection, key: &str, value: Option<&str>) -> Result<()> {
    match value {
        Some(value) => conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?,
        None => conn.execute("DELETE FROM settings WHERE key = ?1", [key])?,
    };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_existing_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.db");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(MIGRATIONS[0]).unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
        conn.execute(
            "INSERT INTO works (id, title, added_at, updated_at, rev) VALUES ('w', '絵', 1, 1, 1)",
            [],
        )
        .unwrap();
        drop(conn);

        for _ in 0..2 {
            let conn = open(&path).unwrap();
            let work: (String, Option<String>) = conn
                .query_row("SELECT title, note FROM works", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .unwrap();
            assert_eq!(work, ("絵".into(), None));
            conn.query_row("SELECT COUNT(*) FROM work_tags", [], |r| r.get::<_, i64>(0))
                .unwrap();
        }
    }
}

use serde::{Serialize, Serializer};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("ファイルを読み書きできません: {0}")]
    Io(#[from] std::io::Error),
    #[error("データベースのエラー: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("画像として読み込めません: {0}")]
    Image(#[from] image::ImageError),
    #[error("フォルダを監視できません: {0}")]
    Watch(#[from] notify_debouncer_mini::notify::Error),
    #[cfg(desktop)]
    #[error("クリップボードを読み込めません: {0}")]
    Clipboard(arboard::Error),
    #[cfg(desktop)]
    #[error("クリップボードに画像がありません")]
    NoClipboardImage,
    #[cfg(desktop)]
    #[error("ゴミ箱に移動できません: {0}")]
    Trash(#[from] trash::Error),
    #[error("ページを読み込めません: {0}")]
    Http(#[from] reqwest::Error),
    #[error("ページからタイトルを取得できませんでした")]
    NoTitle,
    #[error("URLの形式が正しくありません")]
    InvalidUrl,
    #[error("作品が見つかりません")]
    WorkNotFound,
    #[error("タグ名を入力してください")]
    EmptyTag,
    #[error("ライブラリ自身のフォルダは監視できません")]
    WatchingLibrary,
}

pub type Result<T> = std::result::Result<T, Error>;

impl Serialize for Error {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

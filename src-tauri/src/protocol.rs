use tauri::http::{Response, StatusCode, header};

use crate::error::Result;
use crate::library::Library;

/// `library://localhost/thumb-<hash>` と `library://localhost/image-<hash>` に応答する。
pub fn respond(library: &Library, path: &str) -> Response<Vec<u8>> {
    let found = match path.trim_start_matches('/').split_once('-') {
        Some(("thumb", hash)) => library
            .thumbnail(hash)
            .map(|t| t.map(|b| (b, "image/jpeg"))),
        Some(("image", hash)) => library.image(hash),
        _ => Ok(None),
    };
    build(found)
}

fn build(found: Result<Option<(Vec<u8>, &'static str)>>) -> Response<Vec<u8>> {
    let response = Response::builder();
    match found {
        Ok(Some((bytes, mime))) => response
            .header(header::CONTENT_TYPE, mime)
            // 内容のハッシュ値がURLなので変わることがない
            .header(header::CACHE_CONTROL, "max-age=31536000, immutable")
            .body(bytes),
        Ok(None) => response.status(StatusCode::NOT_FOUND).body(Vec::new()),
        Err(e) => {
            eprintln!("画像を表示できません: {e}");
            response
                .status(StatusCode::INTERNAL_SERVER_ERROR)
                .body(Vec::new())
        }
    }
    .expect("valid response")
}

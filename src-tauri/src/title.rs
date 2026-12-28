use std::time::Duration;

use reqwest::{Client, Response, Url, header};
use scraper::{Html, Selector};

use crate::error::{Error, Result};
use crate::source;

const TIMEOUT: Duration = Duration::from_secs(15);
const MAX_BYTES: usize = 2 * 1024 * 1024;

/// 出典のページから作品のタイトルを取得する。
pub async fn fetch(url: &str) -> Result<String> {
    let source = source::from_url(url)?;
    let client = Client::builder()
        .user_agent("Mozilla/5.0 (compatible)")
        .timeout(TIMEOUT)
        .build()?;
    let title = match (source.site.as_str(), &source.site_work_id) {
        // XのページはOGPを返さないため、埋め込み用のAPIを使う
        ("x", Some(_)) => {
            let api = Url::parse_with_params(
                "https://publish.twitter.com/oembed",
                [("omit_script", "1"), ("url", &source.url)],
            )
            .map_err(|_| Error::InvalidUrl)?;
            from_x(&read(client.get(api).send().await?).await?)
        }
        // pixivの og:title はタグや作者名を含む
        ("pixiv", _) => from_page(
            &read(client.get(&source.url).send().await?).await?,
            &[r#"meta[property="twitter:title"]"#],
        ),
        _ => from_page(
            &read(client.get(&source.url).send().await?).await?,
            &[
                r#"meta[property="og:title"]"#,
                r#"meta[name="og:title"]"#,
                r#"meta[name="twitter:title"]"#,
                r#"meta[property="twitter:title"]"#,
                "title",
            ],
        ),
    };
    title.ok_or(Error::NoTitle)
}

async fn read(response: Response) -> Result<String> {
    let mut response = response.error_for_status()?;
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let mut bytes = Vec::new();
    while bytes.len() < MAX_BYTES
        && let Some(chunk) = response.chunk().await?
    {
        bytes.extend_from_slice(&chunk);
    }
    Ok(decode(&bytes, &content_type))
}

fn decode(bytes: &[u8], content_type: &str) -> String {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]);
    let encoding = charset(content_type)
        .or_else(|| charset(&head))
        .unwrap_or(encoding_rs::UTF_8);
    encoding.decode(bytes).0.into_owned()
}

fn charset(text: &str) -> Option<&'static encoding_rs::Encoding> {
    let text = text.to_ascii_lowercase();
    let label = text
        .split_once("charset=")?
        .1
        .trim_start_matches(['"', '\'']);
    let end = label
        .find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_'))
        .unwrap_or(label.len());
    encoding_rs::Encoding::for_label(&label.as_bytes()[..end])
}

fn from_page(html: &str, selectors: &[&str]) -> Option<String> {
    let html = Html::parse_document(html);
    selectors.iter().find_map(|selector| {
        let element = html.select(&Selector::parse(selector).unwrap()).next()?;
        let text = match element.attr("content") {
            Some(content) => content.to_owned(),
            None => element.text().collect(),
        };
        non_empty(normalize(&text))
    })
}

fn from_x(json: &str) -> Option<String> {
    let json: serde_json::Value = serde_json::from_str(json).ok()?;
    let html = Html::parse_fragment(json["html"].as_str()?);
    let text = html
        .select(&Selector::parse("p").unwrap())
        .next()
        .map(|p| p.text().collect::<Vec<_>>().join(" "))
        .unwrap_or_default();
    // 添付画像などの短縮URLを除く
    let words: Vec<&str> = text
        .split_whitespace()
        .filter(|w| {
            !["https://t.co/", "pic.twitter.com/", "pic.x.com/"]
                .iter()
                .any(|prefix| w.starts_with(prefix))
        })
        .collect();
    non_empty(words.join(" ")).or_else(|| {
        let author = json["author_name"].as_str()?;
        Some(format!("{author}の投稿"))
    })
}

fn normalize(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn non_empty(text: String) -> Option<String> {
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_titles() {
        let selectors = [r#"meta[property="og:title"]"#, "title"];
        let html = r#"<title>page</title><meta property="og:title" content=" A &amp;
            B ">"#;
        assert_eq!(from_page(html, &selectors).as_deref(), Some("A & B"));
        let html = r#"<title>page</title><meta property="og:title" content="">"#;
        assert_eq!(from_page(html, &selectors).as_deref(), Some("page"));
        assert_eq!(from_page("not html", &selectors), None);
    }

    #[test]
    fn x_posts() {
        let post = |p: &str| {
            serde_json::json!({ "author_name": "作者", "html": format!("<blockquote><p>{p}</p>&mdash; 作者</blockquote>") })
                .to_string()
        };
        let text = r#"らくがき<br>2枚目 <a href="https://t.co/a">#絵</a> <a href="https://t.co/b">pic.twitter.com/b</a>"#;
        assert_eq!(from_x(&post(text)).as_deref(), Some("らくがき 2枚目 #絵"));
        let only_image = r#"<a href="https://t.co/b">pic.twitter.com/b</a>"#;
        assert_eq!(from_x(&post(only_image)).as_deref(), Some("作者の投稿"));
        assert_eq!(from_x("{}"), None);
    }

    #[test]
    fn decodes_charsets() {
        let html = r#"<meta charset="Shift_JIS"><title>絵</title>"#;
        let bytes = encoding_rs::SHIFT_JIS.encode(html).0;
        assert_eq!(decode(&bytes, "text/html"), html);
        assert_eq!(decode(&bytes, "text/html; charset=shift_jis"), html);
        assert_eq!(decode("絵".as_bytes(), "text/html"), "絵");
    }
}

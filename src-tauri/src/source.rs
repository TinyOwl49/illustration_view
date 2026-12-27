use url::Url;

use crate::error::{Error, Result};

#[derive(Debug, PartialEq, Eq)]
pub struct Source {
    pub site: String,
    pub site_work_id: Option<String>,
    pub url: String,
}

fn is_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn pixiv(id: &str) -> Source {
    Source {
        site: "pixiv".into(),
        site_work_id: Some(id.into()),
        url: format!("https://www.pixiv.net/artworks/{id}"),
    }
}

/// `12345678_p0.jpg` や `12345678_p0_master1200.jpg` から出典とページ番号を取り出す。
pub fn from_file_stem(stem: &str) -> Option<(Source, u32)> {
    let (id, rest) = stem.split_once("_p")?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let (page, suffix) = rest.split_at(digits);
    let known_suffix = suffix.is_empty() || suffix.starts_with(['_', ' ', '(']);
    if !is_digits(id) || !known_suffix {
        return None;
    }
    Some((pixiv(id), page.parse().ok()?))
}

pub fn from_url(input: &str) -> Result<Source> {
    let url = Url::parse(input.trim()).map_err(|_| Error::InvalidUrl)?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(Error::InvalidUrl);
    }
    let host = url.host_str().ok_or(Error::InvalidUrl)?;
    let host = host.strip_prefix("www.").unwrap_or(host);
    let segments: Vec<&str> = url.path_segments().into_iter().flatten().collect();

    match host {
        "pixiv.net" => {
            if let Some(id) = segments
                .windows(2)
                .find_map(|w| (w[0] == "artworks" && is_digits(w[1])).then_some(w[1]))
            {
                return Ok(pixiv(id));
            }
        }
        "x.com" | "twitter.com" | "mobile.twitter.com" | "mobile.x.com" => {
            if let [user, "status", id, ..] = segments[..]
                && is_digits(id)
            {
                return Ok(Source {
                    site: "x".into(),
                    site_work_id: Some(id.into()),
                    url: format!("https://x.com/{user}/status/{id}"),
                });
            }
        }
        _ => {}
    }
    Ok(Source {
        site: host.into(),
        site_work_id: None,
        url: url.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixiv_file_names() {
        for (stem, page) in [
            ("12345678_p0", 0),
            ("12345678_p12", 12),
            ("12345678_p3_master1200", 3),
            ("12345678_p1 (2)", 1),
        ] {
            assert_eq!(from_file_stem(stem), Some((pixiv("12345678"), page)));
        }
        for stem in ["photo_p0", "12345678", "12345678_p", "_p0", "1_p0x"] {
            assert_eq!(from_file_stem(stem), None, "{stem}");
        }
    }

    #[test]
    fn urls() {
        for url in [
            "https://www.pixiv.net/artworks/123",
            "https://www.pixiv.net/en/artworks/123#1",
        ] {
            assert_eq!(from_url(url).unwrap(), pixiv("123"));
        }
        let x = from_url(" https://twitter.com/user/status/99/photo/1?s=20 ").unwrap();
        assert_eq!(x.site, "x");
        assert_eq!(x.site_work_id.as_deref(), Some("99"));
        assert_eq!(x.url, "https://x.com/user/status/99");

        let other = from_url("https://example.com/a?b=1").unwrap();
        assert_eq!(other.site, "example.com");
        assert_eq!(other.site_work_id, None);
        assert_eq!(other.url, "https://example.com/a?b=1");

        assert!(from_url("javascript:alert(1)").is_err());
        assert!(from_url("hello").is_err());
    }
}

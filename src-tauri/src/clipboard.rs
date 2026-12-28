use arboard::Clipboard;
use image::RgbaImage;

use crate::error::{Error, Result};

pub fn read_image() -> Result<RgbaImage> {
    let data = Clipboard::new()
        .and_then(|mut c| c.get_image())
        .map_err(|e| match e {
            arboard::Error::ContentNotAvailable => Error::NoClipboardImage,
            e => Error::Clipboard(e),
        })?;
    RgbaImage::from_raw(
        data.width as u32,
        data.height as u32,
        data.bytes.into_owned(),
    )
    .ok_or(Error::Clipboard(arboard::Error::ConversionFailure))
}

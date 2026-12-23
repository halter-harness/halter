//! The bytes of a picture as text, the way every provider takes them in a request.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use halter_core::file_reader::request::PictureFormat;
use halter_core::picture::Picture;

/// The name of a picture's format in a request, such as `image/png`.
pub(crate) fn media_type(picture: &Picture) -> &'static str {
    match picture.saved.format {
        PictureFormat::Png => "image/png",
        PictureFormat::Jpeg => "image/jpeg",
        PictureFormat::Gif => "image/gif",
        PictureFormat::WebP => "image/webp",
    }
}

/// The bytes of a picture in base64.
pub(crate) fn base64(picture: &Picture) -> String {
    STANDARD.encode(picture.bytes.as_slice())
}

/// The whole picture as a `data:` address.
pub(crate) fn data_address(picture: &Picture) -> String {
    format!("data:{};base64,{}", media_type(picture), base64(picture))
}

/// A picture for a test, whose bytes are `bytes`.
#[cfg(test)]
pub(crate) fn made_up_picture(format: PictureFormat, bytes: &[u8]) -> Picture {
    use halter_core::file_reader::request::PixelSize;
    use halter_core::picture::SavedPicture;

    Picture {
        saved: SavedPicture {
            file: "outputs/4-1.png".to_owned(),
            sha256: "b".repeat(64),
            bytes: bytes.len() as u64,
            format,
            size: PixelSize {
                width: 640,
                height: 480,
            },
            source_sha256: "a".repeat(64),
        },
        bytes: bytes.to_vec().into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_named_by_its_format() {
        for (format, address) in [
            (PictureFormat::Png, "data:image/png;base64,AQI="),
            (PictureFormat::Jpeg, "data:image/jpeg;base64,AQI="),
            (PictureFormat::Gif, "data:image/gif;base64,AQI="),
            (PictureFormat::WebP, "data:image/webp;base64,AQI="),
        ] {
            assert_eq!(data_address(&made_up_picture(format, &[1, 2])), address);
        }
    }
}

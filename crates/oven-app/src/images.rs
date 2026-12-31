//! Imported images are immutable snapshots. Only the digest and metadata travel in records.
use image::{
    DynamicImage, ImageDecoder, ImageFormat, Limits,
    codecs::{jpeg, png},
};
use oven_errors::{Code, Report};
use oven_llm::{ContentBlock, ImageReader, ImageRef, ImageSource};
use oven_proto::read_attachment;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

mod clipboard;
pub use clipboard::ClipboardImages;

pub(crate) const MAX_BYTES: usize = 10 * 1024 * 1024;
const MAX_PIXELS: u64 = 24_000_000;
pub const MAX_IMAGES: usize = 4;
pub const COUNT_LIMIT: &str = "Choose up to four images";
pub const SIZE_LIMIT: &str = "Image exceeds 10 MiB";
pub const TOTAL_LIMIT: &str = "Attachments exceed 20 MiB in total";
pub const DIMENSION_LIMIT: &str = "Image exceeds 24 MP or 16384 pixels per side";
pub const UNSUPPORTED_FORMAT: &str = "Choose a PNG or JPEG image";
pub const ANIMATED_PNG: &str = "Animated PNG is not supported";

fn read_file(file: fs::File) -> Result<Vec<u8>, Report> {
    let file_error = |e: std::io::Error| crate::errors::report(&e, Code::AttachmentFailed);
    let meta = file.metadata().map_err(file_error)?;
    if !meta.is_file() {
        return Err(Report::new(Code::RegularFileOnly, "Expected an image file"));
    }
    if meta.len() > MAX_BYTES as u64 {
        return Err(Report::new(Code::ImageSizeLimit, SIZE_LIMIT));
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(file_error)?;
    Ok(bytes)
}

pub fn load_attachment(path: &Path) -> Result<ImageRef, Report> {
    load_scoped(path, None)
}

/// Open once before checking type, size, header or content.
pub fn open_attachment(path: &Path, workspace: Option<&Path>) -> std::io::Result<fs::File> {
    if let Some(root) = workspace {
        let relative = oven_host::project_relative(path, root).unwrap_or(path);
        oven_host::GuardedRoot::new(root)?.open(relative)
    } else {
        fs::File::open(path)
    }
}

pub fn load_scoped(path: &Path, workspace: Option<&Path>) -> Result<ImageRef, Report> {
    let file = open_attachment(path, workspace)
        .map_err(|e| crate::errors::report(&e, Code::AttachmentFailed))?;
    from_handle(file)
}

pub fn from_handle(file: fs::File) -> Result<ImageRef, Report> {
    from_bytes(&read_file(file)?)
}

pub use load_attachment as from_file;

fn decode_error(error: image::ImageError) -> Report {
    Report::new(Code::ImageFormat, error.to_string())
}

fn dimensions(width: u32, height: u32) -> Result<(), Report> {
    if !(1..=MAX_PIXELS).contains(&(u64::from(width) * u64::from(height)))
        || width.max(height) > 16384
    {
        return Err(Report::new(Code::ImageDimensions, DIMENSION_LIMIT));
    }
    Ok(())
}

// Attachments accept only PNG and JPEG. Select their codecs directly so
// building with Desktop does not pull unrelated image codecs into the CLI.
fn decoder(bytes: &[u8]) -> Result<(ImageFormat, Box<dyn ImageDecoder + '_>), Report> {
    let format = image::guess_format(bytes).map_err(decode_error)?;
    let reader = Cursor::new(bytes);
    let mut decoder: Box<dyn ImageDecoder + '_> = match format {
        ImageFormat::Png => {
            let decoder =
                png::PngDecoder::with_limits(reader, Limits::default()).map_err(decode_error)?;
            if decoder.is_apng().map_err(decode_error)? {
                return Err(Report::new(Code::ImageFormat, ANIMATED_PNG));
            }
            Box::new(decoder)
        }
        ImageFormat::Jpeg => Box::new(jpeg::JpegDecoder::new(reader).map_err(decode_error)?),
        _ => return Err(Report::new(Code::ImageFormat, UNSUPPORTED_FORMAT)),
    };
    decoder
        .set_limits(Limits::default())
        .map_err(decode_error)?;
    let (w, h) = decoder.dimensions();
    dimensions(w, h)?;
    Ok((format, decoder))
}

pub fn from_bytes(bytes: &[u8]) -> Result<ImageRef, Report> {
    if bytes.len() > MAX_BYTES {
        return Err(Report::new(Code::ImageSizeLimit, SIZE_LIMIT));
    }
    let (format, decoder) = decoder(bytes)?;
    decode_snapshot(decoder, format)
}

// GPUI can supply uncompressed TIFF on macOS and BMP on Windows. Keep these
// clipboard-only formats out of file import and persisted attachment decoding.
#[cfg(feature = "clipboard-bitmaps")]
fn from_clipboard(bytes: &[u8]) -> Result<ImageRef, Report> {
    use image::codecs::{bmp::BmpDecoder, tiff::TiffDecoder};

    let reader = Cursor::new(bytes);
    let mut bitmap: Box<dyn ImageDecoder + '_> = match image::guess_format(bytes) {
        Ok(ImageFormat::Tiff) => Box::new(TiffDecoder::new(reader).map_err(decode_error)?),
        Ok(ImageFormat::Bmp) => Box::new(BmpDecoder::new(reader).map_err(decode_error)?),
        _ => return from_bytes(bytes),
    };
    let (width, height) = bitmap.dimensions();
    dimensions(width, height)?;
    bitmap.set_limits(Limits::default()).map_err(decode_error)?;
    decode_snapshot(bitmap, ImageFormat::Png)
}

fn decode_snapshot(
    mut decoder: impl ImageDecoder,
    format: ImageFormat,
) -> Result<ImageRef, Report> {
    let orientation = decoder.orientation().map_err(decode_error)?;
    let mut pixels = DynamicImage::from_decoder(decoder).map_err(decode_error)?;
    pixels.apply_orientation(orientation);
    snapshot(pixels, format)
}

pub fn from_rgba(width: u32, height: u32, bytes: Vec<u8>) -> Result<ImageRef, Report> {
    dimensions(width, height)?;
    let pixels = image::RgbaImage::from_raw(width, height, bytes)
        .ok_or_else(|| Report::new(Code::ImageFormat, "Invalid clipboard image"))?;
    snapshot(DynamicImage::ImageRgba8(pixels), ImageFormat::Png)
}

fn snapshot(pixels: DynamicImage, format: ImageFormat) -> Result<ImageRef, Report> {
    let mut data = Vec::new();
    match format {
        ImageFormat::Png => pixels.write_with_encoder(png::PngEncoder::new(&mut data)),
        ImageFormat::Jpeg => pixels.write_with_encoder(jpeg::JpegEncoder::new(&mut data)),
        _ => return Err(Report::new(Code::ImageFormat, UNSUPPORTED_FORMAT)),
    }
    .map_err(decode_error)?;
    if data.len() > MAX_BYTES {
        return Err(Report::new(Code::ImageSizeLimit, SIZE_LIMIT));
    }
    Ok(ImageRef {
        id: format!("{:x}", Sha256::digest(&data)),
        media_type: format.to_mime_type().into(),
        width: pixels.width(),
        height: pixels.height(),
        bytes: data.len(),
        reader: Some(Arc::new(Draft(data.into()))),
    })
}

/// Keep a draft attachment readable even after its original session is deleted.
pub fn detach(image: &ImageRef) -> Result<ImageRef, String> {
    Ok(ImageRef {
        reader: Some(Arc::new(Draft(image.read()?))),
        ..image.clone()
    })
}

struct Draft(Arc<[u8]>);
impl ImageReader for Draft {
    fn read(&self, _: &ImageRef) -> Result<Arc<[u8]>, String> {
        Ok(self.0.clone())
    }
}

pub use validate_attachments as validate;

pub fn validate_attachments(images: &[ImageRef]) -> Result<(), Report> {
    if !(1..=MAX_IMAGES).contains(&images.len()) {
        return Err(Report::new(Code::ImageCountLimit, COUNT_LIMIT));
    }
    if images.iter().any(|i| i.bytes > MAX_BYTES) {
        return Err(Report::new(Code::ImageSizeLimit, SIZE_LIMIT));
    }
    if images.iter().map(|i| i.bytes).sum::<usize>() > 2 * MAX_BYTES {
        return Err(Report::new(Code::ImageTotalLimit, TOTAL_LIMIT));
    }
    Ok(())
}

pub(crate) fn valid_digest(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

struct Assets(PathBuf);
impl Assets {
    fn load(&self, image: &ImageRef) -> Result<Arc<[u8]>, Report> {
        let path = self.path(image)?;
        let parent = self
            .0
            .parent()
            .ok_or_else(|| Report::new(Code::AttachmentFailed, "Invalid asset directory"))?;
        let data = oven_host::GuardedRoot::session_image(
            parent,
            path.strip_prefix(parent).unwrap_or(&path),
            &image.id,
            image.bytes,
        )
        .map_err(|e| crate::errors::report(&e, Code::AttachmentFailed))?;
        verify(image, &data)?;
        Ok(data.into())
    }

    fn path(&self, image: &ImageRef) -> Result<PathBuf, Report> {
        if !valid_digest(&image.id) || image.bytes > MAX_BYTES {
            return Err(Report::new(
                Code::AttachmentFailed,
                "Invalid attachment ID or size",
            ));
        }
        dimensions(image.width, image.height)?;
        let ext = match image.media_type.as_str() {
            "image/png" => "png",
            "image/jpeg" => "jpg",
            _ => {
                return Err(Report::new(
                    Code::ImageFormat,
                    "Unsupported attachment type",
                ));
            }
        };
        let meta = fs::symlink_metadata(&self.0)
            .map_err(|e| crate::errors::report(&e, Code::AttachmentFailed))?;
        if !meta.is_dir() {
            return Err(Report::new(
                Code::AttachmentFailed,
                "Invalid attachment directory",
            ));
        }
        Ok(self.0.join(format!("{}.{ext}", image.id)))
    }
}

fn verify(image: &ImageRef, data: &[u8]) -> Result<(), Report> {
    if image.bytes != data.len() || image.id != format!("{:x}", Sha256::digest(data)) {
        return Err(Report::new(
            Code::AttachmentFailed,
            "Image attachment checksum mismatch",
        ));
    }
    let (format, decoder) = decoder(data)?;
    if format.to_mime_type() != image.media_type
        || decoder.dimensions() != (image.width, image.height)
    {
        return Err(Report::new(
            Code::AttachmentFailed,
            "Image attachment metadata mismatch",
        ));
    }
    Ok(())
}

impl ImageReader for Assets {
    fn read(&self, image: &ImageRef) -> Result<Arc<[u8]>, String> {
        self.load(image).map_err(|e| e.to_string())
    }

    fn read_with_error(
        &self,
        image: &ImageRef,
    ) -> Result<Arc<[u8]>, Box<dyn std::error::Error + Send + Sync>> {
        self.load(image).map_err(Into::into)
    }
}

/// Bind already persisted assets to the local session store without
/// transferring the entire image history for every new subscriber.
pub fn bind_history(state: &mut oven_proto::AppState) -> Result<(), Report> {
    let Some(id) = &state.levels.session.id else {
        return Ok(());
    };
    if state.history.is_empty() {
        return Ok(());
    }
    let dir = crate::dirs::sessions_dir()
        .ok_or_else(|| Report::new(Code::NoStore, "missing session store"))?;
    let path = crate::session::Session::file_path(&dir, id)
        .map_err(|e| crate::errors::report(&e, Code::HistoryFailed))?;
    for row in Arc::make_mut(&mut state.history) {
        bind(&path, &mut Arc::make_mut(&mut row.message).content);
    }
    Ok(())
}

/// Verify the original encoded snapshot, without re-encoding lossy JPEGs.
pub fn bind_draft(image: &mut ImageRef, bytes: Vec<u8>) -> Result<(), Report> {
    validate(std::slice::from_ref(image))?;
    dimensions(image.width, image.height)?;
    if !matches!(image.media_type.as_str(), "image/jpeg" | "image/png") {
        return Err(Report::new(
            Code::ImageFormat,
            "Unsupported attachment type",
        ));
    }
    verify(image, &bytes)?;
    image.reader = Some(Arc::new(Draft(bytes.into())));
    Ok(())
}

pub(crate) fn bind(path: &Path, blocks: &mut [ContentBlock]) {
    for block in blocks {
        let images = match block {
            ContentBlock::Image {
                source: ImageSource::Asset(image),
            } => std::slice::from_mut(image),
            ContentBlock::ToolResult { images, .. } => images.as_mut_slice(),
            _ => continue,
        };
        for image in images {
            image.reader = Some(Arc::new(Assets(path.with_extension("assets"))));
        }
    }
}

pub(crate) fn save(path: &Path, images: &mut [ImageRef]) -> Result<(), Report> {
    validate(images)?;
    let dir = path.with_extension("assets");
    #[cfg(unix)]
    let created = {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(&dir)
    };
    #[cfg(not(unix))]
    let created = fs::create_dir(&dir);
    if let Err(e) = created
        && e.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err(crate::errors::report(&e, Code::AttachmentFailed));
    }
    let store = Arc::new(Assets(dir));
    for image in images {
        let dest = store.path(image)?;
        if dest
            .try_exists()
            .map_err(|e| crate::errors::report(&e, Code::AttachmentFailed))?
        {
            store.load(image)?;
        } else {
            let bytes = read_attachment(image)?;
            verify(image, &bytes)?;
            let mut tmp = tempfile::NamedTempFile::new_in(&store.0)
                .map_err(|e| crate::errors::report(&e, Code::AttachmentFailed))?;
            tmp.write_all(&bytes)
                .and_then(|_| tmp.as_file().sync_all())
                .map_err(|e| crate::errors::report(&e, Code::AttachmentFailed))?;
            // Parallel tool calls can publish the same normalized image.
            if let Err(e) = tmp.persist_noclobber(dest) {
                if e.error.kind() != std::io::ErrorKind::AlreadyExists {
                    return Err(crate::errors::report(&e.error, Code::AttachmentFailed));
                }
                store.load(image)?;
            }
        }
        image.reader = Some(store.clone());
    }
    Ok(())
}

pub fn preview_pixels(
    image: &ImageRef,
    width: u32,
    height: u32,
) -> Result<image::RgbImage, String> {
    let data = image.read()?;
    Ok(
        DynamicImage::from_decoder(decoder(&data).map_err(|e| e.to_string())?.1)
            .map_err(|e| e.to_string())?
            .resize(width, height, image::imageops::FilterType::Triangle)
            .to_rgb8(),
    )
}

pub fn thumbnail(bytes: &[u8], size: u32) -> Result<Vec<u8>, String> {
    let thumb = DynamicImage::from_decoder(decoder(bytes).map_err(|e| e.to_string())?.1)
        .map_err(|e| e.to_string())?
        .thumbnail(size, size);
    let mut output = Vec::new();
    thumb
        .write_with_encoder(png::PngEncoder::new(&mut output))
        .map_err(|e| e.to_string())?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::Session;
    use oven_llm::Message;
    use oven_proto::Record;

    #[test]
    fn attachment_codecs_preserve_existing_png_and_jpeg_snapshots() {
        let pixels = DynamicImage::ImageRgb8(image::RgbImage::from_fn(8, 4, |x, y| {
            image::Rgb([x as u8 * 30, y as u8 * 60, 128])
        }));
        for format in [ImageFormat::Png, ImageFormat::Jpeg] {
            let mut legacy = Cursor::new(Vec::new());
            pixels.write_to(&mut legacy, format).unwrap();
            let image = snapshot(pixels.clone(), format).unwrap();
            assert_eq!(&*image.read().unwrap(), legacy.get_ref().as_slice());
            let mut imported = from_bytes(legacy.get_ref()).unwrap();
            assert_eq!(imported.media_type, format.to_mime_type());
            let bytes = imported.read().unwrap().to_vec();
            imported.reader = None;
            bind_draft(&mut imported, bytes).unwrap();
            assert_eq!(
                preview_pixels(&imported, 4, 4).unwrap().dimensions(),
                (4, 2)
            );
        }
    }

    #[cfg(feature = "clipboard-bitmaps")]
    #[test]
    fn clipboard_bitmaps_become_previewable_png_snapshots() {
        let pixels = DynamicImage::ImageRgb8(image::RgbImage::from_fn(4, 2, |x, y| {
            image::Rgb([x as u8 * 30, y as u8 * 60, 128])
        }));
        for format in [ImageFormat::Tiff, ImageFormat::Bmp] {
            let mut bitmap = Cursor::new(Vec::new());
            pixels.write_to(&mut bitmap, format).unwrap();
            let bytes = bitmap.get_ref();
            assert!(from_bytes(bytes).is_err());
            assert!(from_clipboard(&bytes[..8]).is_err());
            let image = from_clipboard(bytes).unwrap();
            assert_eq!(image.media_type, "image/png");
            assert_eq!(preview_pixels(&image, 4, 2).unwrap(), pixels.to_rgb8());
            let png = image.read().unwrap();
            verify(&image, &png).unwrap();
            assert!(thumbnail(&png, 2).is_ok());
        }
    }

    #[test]
    fn preview_and_png_thumbnail_preserve_aspect_ratio() {
        let image = from_rgba(8, 4, vec![255; 8 * 4 * 4]).unwrap();
        let preview = preview_pixels(&image, 4, 4).unwrap();
        assert_eq!(preview.dimensions(), (4, 2));
        assert_eq!(preview.get_pixel(0, 0).0, [255; 3]);
        let data = image.read().unwrap();
        // Keep the PNG header and truncate the first data chunk.
        let start = data.windows(4).position(|w| w == b"IDAT").unwrap();
        assert!(from_bytes(&data[..start + 4]).is_err());
        let png = thumbnail(&data, 4).unwrap();
        assert_eq!(image::guess_format(&png).unwrap(), ImageFormat::Png);
        let thumb = image::load_from_memory(&png).unwrap();
        assert_eq!((thumb.width(), thumb.height()), (4, 2));
    }

    #[test]
    fn a_matching_digest_does_not_make_invalid_image_data_trusted() {
        let mut image = from_rgba(1, 1, vec![255; 4]).unwrap();
        for bytes in [b"invalid".as_slice(), b"\x89PNG\r\n\x1a\n"] {
            image.bytes = bytes.len();
            image.id = format!("{:x}", Sha256::digest(bytes));
            assert!(verify(&image, bytes).is_err());
        }
        image.reader = Some(Arc::new(Draft(Arc::from(b"invalid".as_slice()))));
        assert!(preview_pixels(&image, 1, 1).is_err());
    }

    #[test]
    fn incomplete_image_headers_and_missing_files_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing.png");
        assert!(from_file(&path).is_err());
        for bytes in [b"\x89PNG\r\n\x1a\n".as_slice(), b"\xff\xd8\xff"] {
            assert!(from_bytes(bytes).is_err());
            assert!(thumbnail(bytes, 4).is_err());
        }
    }

    #[test]
    fn image_limit_messages_identify_which_limit_was_exceeded() {
        let mut image = from_rgba(1, 1, vec![255; 4]).unwrap();
        assert_eq!(
            validate(&vec![image.clone(); MAX_IMAGES + 1])
                .unwrap_err()
                .code(),
            Code::ImageCountLimit
        );
        image.bytes = MAX_BYTES + 1;
        assert_eq!(
            validate(std::slice::from_ref(&image)).unwrap_err().code(),
            Code::ImageSizeLimit
        );
        image.bytes = MAX_BYTES;
        assert!(validate(&[image.clone(), image.clone()]).is_ok());
        assert_eq!(
            validate(&vec![image; 3]).unwrap_err().code(),
            Code::ImageTotalLimit
        );
    }

    #[test]
    fn scoped_images_and_mentions_exclude_sensitive_and_linked_files() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("workspace");
        fs::create_dir(&root).unwrap();
        let image = from_rgba(1, 1, vec![255; 4]).unwrap();
        for name in ["safe.png", ".env.png", "private.png"] {
            fs::write(root.join(name), image.read().unwrap()).unwrap();
        }
        fs::hard_link(root.join("private.png"), root.join("alias.png")).unwrap();
        fs::write(tmp.path().join("outside.png"), image.read().unwrap()).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join(".env.png"), root.join("link.png")).unwrap();
        for name in [".env.png", "alias.png", "link.png", "../outside.png"] {
            assert!(
                load_scoped(&root.join(name), Some(&root)).is_err(),
                "{name}"
            );
        }
        assert!(load_scoped(&root.join("safe.png"), Some(&root)).is_ok());
        let nested = root.join(".oven/sessions");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("stored.png"), image.read().unwrap()).unwrap();
        assert!(load_scoped(&nested.join("stored.png"), Some(&nested)).is_err());
        let mut index = crate::FileMentions::for_session(&root, true);
        assert_eq!(index.search("png"), ["safe.png"]);
    }

    #[test]
    fn image_import_checks_limits_and_detects_corruption() {
        assert!(from_bytes(b"not an image").is_err());
        assert!(from_rgba(80_000, 2, vec![]).is_err());
        let mut image = from_rgba(1, 1, vec![255; 4]).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("one.jsonl");
        save(&path, std::slice::from_mut(&mut image)).unwrap();
        let file = path
            .with_extension("assets")
            .join(format!("{}.png", image.id));
        fs::hard_link(&file, dir.path().join("archived.png")).unwrap();
        assert!(image.read().is_ok());
        fs::write(&file, b"broken").unwrap();
        assert!(image.read().is_err());
        fs::remove_file(file).unwrap();
        assert!(image.read().is_err());
        image.id = "../other".into();
        assert!(image.read().is_err());
    }

    #[tokio::test]
    async fn image_payload_rejected_before_truncating_session() {
        let dir = tempfile::tempdir().unwrap();
        let session = Session::open(dir.path(), "existing").await.unwrap();
        fs::write(session.path(), "original").unwrap();
        let records = [Record::Message {
            timestamp: 1,
            model: None,
            message: Message::user(vec![ContentBlock::ToolResult {
                tool_use_id: "call".into(),
                images: Vec::new(),
                is_error: false,
                content: vec![ContentBlock::Image {
                    source: ImageSource::Base64 {
                        media_type: "image/png".into(),
                        data: "AAAA".into(),
                    },
                }],
            }]),
        }];
        assert!(session.overwrite(&records).await.is_err());
        assert!(session.append_records(&records).await.is_err());
        assert_eq!(fs::read_to_string(session.path()).unwrap(), "original");
    }
}

#[cfg(test)]
#[tokio::test]
async fn image_collection_requires_a_writer_and_preserves_references() {
    use oven_llm::Message;
    use oven_proto::{Record, SESSION_FORMAT_VERSION, SessionMeta};
    let dir = tempfile::tempdir().unwrap();
    let session = crate::session::Session::open(dir.path(), "gc")
        .await
        .unwrap();
    let mut images = [
        from_rgba(1, 1, vec![0; 4]).unwrap(),
        from_rgba(1, 1, vec![255; 4]).unwrap(),
    ];
    save(session.path(), &mut images).unwrap();
    let records = [
        Record::SessionMeta(SessionMeta {
            archive: None,
            title: None,
            root: "test".into(),
            working_dir: None,
            format_version: SESSION_FORMAT_VERSION,
            created_at: 1,
        }),
        Record::Message {
            timestamp: 2,
            model: None,
            message: Message::user(vec![ContentBlock::Image {
                source: ImageSource::Asset(images[0].clone()),
            }]),
        },
    ];
    session.overwrite(&records).await.unwrap();
    session.collect_unused_images(&records).await;
    assert!(images[1].read().is_ok());
    let session = session.lock_writer().await.unwrap();
    session
        .collect_unused_images(&session.load_records().await.unwrap())
        .await;
    assert!(images[0].read().is_ok());
    assert!(images[1].read().is_err());
}

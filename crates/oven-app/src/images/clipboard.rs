use super::{ImageRef, MAX_IMAGES, load_scoped};
use oven_errors::{Code, Report};
use std::path::PathBuf;
#[cfg(feature = "clipboard-bitmaps")]
use std::sync::Arc;

#[derive(Clone)]
pub enum ClipboardImages {
    #[cfg(feature = "clipboard-bitmaps")]
    Encoded(Arc<[Vec<u8>]>),
    Files(Vec<PathBuf>),
}

impl ClipboardImages {
    // Only file-manager entries qualify. Pasted text can itself look like a path.
    pub fn from_paths(paths: Vec<PathBuf>) -> Option<Self> {
        let only_images = paths.iter().all(|path| {
            let Some(ext) = path.extension().and_then(|ext| ext.to_str()) else {
                return false;
            };
            ["png", "jpg", "jpeg"]
                .iter()
                .any(|suffix| ext.eq_ignore_ascii_case(suffix))
        });
        (!paths.is_empty() && only_images).then_some(Self::Files(paths))
    }

    pub fn load(&self) -> Result<Vec<ImageRef>, Report> {
        self.load_from(None)
    }

    pub fn load_from(&self, workspace: Option<&std::path::Path>) -> Result<Vec<ImageRef>, Report> {
        let count = match self {
            Self::Files(files) => files.len(),
            #[cfg(feature = "clipboard-bitmaps")]
            Self::Encoded(images) => images.len(),
        };
        if !(1..=MAX_IMAGES).contains(&count) {
            return Err(Report::new(Code::ImageCountLimit, super::COUNT_LIMIT));
        }
        match self {
            Self::Files(files) => files
                .iter()
                .map(|path| load_scoped(path, workspace))
                .collect(),
            #[cfg(feature = "clipboard-bitmaps")]
            Self::Encoded(images) => images
                .iter()
                .map(|bytes| super::from_clipboard(bytes))
                .collect(),
        }
    }
}

#[cfg(all(target_os = "macos", feature = "clipboard-bitmaps"))]
mod macos {
    use super::{ClipboardImages, MAX_IMAGES};
    use objc2::rc::autoreleasepool;
    use objc2_app_kit::{NSPasteboard, NSPasteboardItem};
    use objc2_foundation::ns_string;

    impl ClipboardImages {
        pub fn macos_bitmaps() -> Option<Self> {
            autoreleasepool(|_| {
                let items = NSPasteboard::generalPasteboard().pasteboardItems()?;
                let images: Vec<_> = items
                    .iter()
                    .filter_map(|item| bitmap(&item))
                    .take(MAX_IMAGES + 1)
                    .collect();
                (!images.is_empty()).then(|| Self::Encoded(images.into()))
            })
        }
    }

    fn bitmap(item: &NSPasteboardItem) -> Option<Vec<u8>> {
        let types = item.types();
        [
            ns_string!("public.png"),
            ns_string!("public.jpeg"),
            ns_string!("public.tiff"),
        ]
        .into_iter()
        .filter(|kind| types.containsObject(kind))
        .find_map(|kind| item.dataForType(kind).map(|data| data.to_vec()))
    }

    #[test]
    fn browser_image_can_have_a_text_representation() {
        use objc2_foundation::NSData;

        let item = NSPasteboardItem::new();
        assert!(item.setString_forType(
            ns_string!("https://example.org/pic.png"),
            ns_string!("public.utf8-plain-text")
        ));
        assert!(bitmap(&item).is_none());
        let png = b"copied image";
        assert!(item.setData_forType(&NSData::with_bytes(png), ns_string!("public.png")));
        assert_eq!(bitmap(&item).as_deref(), Some(png.as_slice()));
    }
}

#[cfg(test)]
mod tests {
    use super::{ClipboardImages, MAX_IMAGES};
    use crate::images;
    use std::fs;

    #[test]
    fn copied_files_are_imported_together_and_only_sent_images_are_written() {
        let dir = tempfile::tempdir().unwrap();
        let paths = [dir.path().join("one.png"), dir.path().join("two.PNG")];
        for (path, value) in paths.iter().zip([24, 76]) {
            let image = images::from_rgba(2, 1, vec![value; 8]).unwrap();
            fs::write(path, image.read().unwrap()).unwrap();
        }
        assert!(ClipboardImages::from_paths(vec![paths[0].clone(), "notes.md".into()]).is_none());
        let too_many = ClipboardImages::from_paths(vec![paths[0].clone(); MAX_IMAGES + 1]).unwrap();
        assert!(too_many.load().is_err());

        let mut draft = ClipboardImages::from_paths(paths.to_vec())
            .unwrap()
            .load()
            .unwrap();
        let removed = draft.remove(0).id;
        let session = dir.path().join("chat.jsonl");
        let assets = session.with_extension("assets");
        assert!(!assets.exists());
        images::save(&session, &mut draft).unwrap();
        assert!(!assets.join(format!("{removed}.png")).exists());
        assert!(assets.join(format!("{}.png", draft[0].id)).exists());
        assert!(paths.iter().all(|path| path.exists()));
    }
}

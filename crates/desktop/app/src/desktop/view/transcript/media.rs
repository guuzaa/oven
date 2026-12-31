use super::*;
use crate::desktop::view::{TranscriptTarget, inline_error};
use crate::i18n::{
    Caption,
    error::{Localized, describe, diagnostic},
};
use crate::{
    Desktop,
    desktop::{Item, images},
};
use oven_errors::{Code, Report};
use oven_llm::ImageRef;
use std::{ops::Range, path::Path, time::Duration};
use tokio_util::task::AbortOnDropHandle;

pub(super) fn report_links(
    index: usize,
    slice: RenderSlice,
    blocks: &[RenderBlock],
    pane: &TranscriptView,
) -> Vec<Div> {
    let style = &pane.style;
    let target = style.target;
    let mut paths = indexmap::IndexSet::new();
    let mut include = |text: &markdown::RichText| {
        for (_, path) in &text.files {
            if crate::desktop::workbench::is_report(path) {
                paths.insert(path.clone());
            }
        }
    };
    for block in blocks {
        match block {
            RenderBlock::Text(text) | RenderBlock::Heading(_, text) => include(text),
            RenderBlock::Table(table) => table
                .rows
                .iter()
                .skip(usize::from(slice.continuation()))
                .flatten()
                .for_each(&mut include),
            _ => {}
        }
    }
    let t = style.theme;
    paths
        .into_iter()
        .enumerate()
        .map(|(n, path)| {
            let button = |preview: bool| {
                let path = path.clone();
                let (id, key) = if preview {
                    ("preview", Key::ReportPreview)
                } else {
                    ("source", Key::ReportSource)
                };
                t.button((id, n), style.lang.get(key), false)
                    .debug_selector(move || format!("report-{id}-{index}-{}-{n}", slice.start))
                    .on_click(
                        pane.click(move |app, w, cx| target.open_file(&path, preview, app, w, cx)),
                    )
            };
            bar()
                .min_w_0()
                .gap_1()
                .px_2()
                .py_1()
                .rounded(px(ui::RADIUS))
                .bg(rgb(t.faint))
                .child(Icon::Files.tinted(15., t.muted))
                .child(
                    t.muted_marquee(oven_host::display_path(&path))
                        .min_w_0()
                        .truncate()
                        .flex_1(),
                )
                .child(button(true))
                .child(button(false))
        })
        .collect()
}

pub(super) struct RowPictures {
    sources: Arc<[String]>,
    cells: Vec<(usize, Range<usize>)>,
    next: usize,
}

impl RowPictures {
    pub(super) fn new(images: Vec<markdown::CellImage>) -> Self {
        let (sources, cells): (Vec<_>, _) = images
            .into_iter()
            .map(|image| (image.source, (image.column, image.alt)))
            .unzip();
        Self {
            sources: sources.into(),
            cells,
            next: 0,
        }
    }

    pub(super) fn button(
        &mut self,
        col: usize,
        text: &str,
        (index, offset, part): BlockId,
        pane: &TranscriptView,
    ) -> Option<(Stateful<Div>, bool)> {
        let style = &pane.style;
        let target = style.target;
        let start = self.next;
        let mut last = 0;
        let mut only_images = true;
        while let Some((column, alt)) = self.cells.get(self.next)
            && *column == col
        {
            only_images &= text[last..alt.start].trim().is_empty();
            last = alt.end;
            self.next += 1;
        }
        if start == self.next {
            return None;
        }
        only_images &= text[last..].trim().is_empty();
        let sources = self.sources.clone();
        let alt = &text[self.cells[start].1.clone()];
        let title = if alt.is_empty() {
            sources[start].clone()
        } else {
            format!("{alt} · {}", sources[start])
        };
        let button = image_button(part, self.next - start, title, style)
            .debug_selector(move || format!("row-image-{index}-{offset}-{part}"))
            .on_click(pane.attachment_click(move |app, _, cx| {
                if let Some(session) = target.current(app) {
                    session.reading.clear_selection();
                    app.preview_row(target.session, sources.clone(), start, cx);
                }
            }));
        Some((button, only_images))
    }
}

pub(super) fn tool_images(
    index: usize,
    images: &[ImageRef],
    pane: &TranscriptView,
) -> Option<Stateful<Div>> {
    let style = &pane.style;
    let target = style.target;
    if images.is_empty() {
        return None;
    }
    let images: Arc<[ImageRef]> = Arc::from(images);
    Some(
        image_button(
            index,
            images.len(),
            style.lang.get(Key::Image).to_owned(),
            style,
        )
        .debug_selector(move || format!("tool-images-{index}"))
        .on_click(pane.attachment_click(move |s, _, cx| {
            if target.current(s).is_some() {
                s.preview = Some(images::Preview::new(Arc::clone(&images), 0));
                cx.notify();
            }
        })),
    )
}

fn image_button(
    part: usize,
    count: usize,
    title: String,
    style: &TranscriptContext,
) -> Stateful<Div> {
    let t = style.theme;
    let label = style.lang.view_images(count);
    t.control(("view-image", part))
        .focusable()
        .tab_stop(true)
        .focus_visible(move |s| s.border_1().border_color(rgb(t.focus)))
        .aria_label(format!("{label} · {title}"))
        .tooltip(ui::hint(t, title))
        .h(px(t.session_size + 10.))
        .max_w_full()
        .min_w_0()
        .px_1()
        .gap_1()
        .text_color(rgb(t.ink))
        .text_size(px(t.session_size))
        .child(Icon::Image.tinted(t.session_size + 1., t.ink))
        .child(div().truncate().min_w_0().child(label))
}

struct Entry {
    id: BlockId,
    source: String,
    result: Option<Result<ImageRef, Caption>>,
}

#[derive(Default)]
pub(super) struct Cache {
    entries: Vec<Entry>,
    // A single visible answer may exceed the cache budget. Require a click
    // to reload evicted entries so they cannot continually evict one another.
    evicted: HashSet<BlockId>,
}

impl Cache {
    pub(super) fn clear_from(&mut self, start: usize) {
        self.entries.retain(|e| e.id.0 < start);
        self.evicted.retain(|id| id.0 < start);
    }

    fn trim(&mut self) {
        let mut bytes: usize = self
            .entries
            .iter()
            .filter_map(|e| e.result.as_ref()?.as_ref().ok())
            .map(|im| im.bytes)
            .sum();
        while self.entries.len() > 32 || bytes > 32 * 1024 * 1024 {
            let Some(i) = self.entries.iter().position(|e| e.result.is_some()) else {
                break;
            };
            let entry = self.entries.remove(i);
            self.evicted.insert(entry.id);
            if let Some(Ok(im)) = entry.result {
                bytes -= im.bytes;
            }
        }
    }
}

fn image_error(report: Report) -> Caption {
    match report.code() {
        Code::ImageSizeLimit => Key::ImageOversize.into(),
        Code::ImageDimensions => Key::ImageDimensions.into(),
        Code::ImageFormat => Key::ImageFormat.into(),
        _ => diagnostic(Key::ImageMissing, report.to_string()),
    }
}

fn local(root: &Path, target: &str) -> Result<ImageRef, Caption> {
    let target = markdown::local_path(target).ok_or(Key::WorkspaceImageOnly)?;
    oven_app::images::load_scoped(&target, Some(root)).map_err(image_error)
}

async fn download(url: url::Url) -> anyhow::Result<Vec<u8>> {
    const LIMIT: usize = 10 * 1024 * 1024;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .build()?;
    let mut response = client.get(url).send().await?;
    anyhow::ensure!(response.status().is_success(), "HTTP {}", response.status());
    anyhow::ensure!(
        response.content_length().unwrap_or_default() <= LIMIT as u64,
        Localized(Key::ImageOversize)
    );
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        anyhow::ensure!(
            chunk.len() <= LIMIT - bytes.len(),
            Localized(Key::ImageOversize)
        );
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

impl Session {
    fn attachment(&self, key: &str) -> Option<&ImageRef> {
        self.frame
            .history
            .blocks
            .iter()
            .rev()
            .flat_map(|r| &r.images)
            .find(|im| im.id == key)
    }

    // Tool events publish text first. Only committed history carries readers.
    pub(in crate::desktop) fn pending_tool_image(&self, source: &str) -> bool {
        let Some(key) = source.strip_prefix("asset:") else {
            return false;
        };
        self.frame.levels.phase.is_active()
            && self
                .frame
                .live
                .iter()
                .rev()
                .any(|r| matches!(r.kind, BlockKind::Tool(_)) && r.body.contains(source))
            && self.attachment(key).is_none()
    }

    fn refresh_media(&mut self, id: BlockId) {
        self.reading.revision += 1;
        if let Some(index) = (0..self.activity.len()).find(|&ix| match self.activity.item(ix) {
            Item::Block(i) => i == id.0,
            Item::Slice(i, p) => i == id.0 && p.start == id.1,
            _ => false,
        }) {
            self.list.remeasure_items(index..index + 1);
        }
    }
}

impl Desktop {
    pub(in crate::desktop) fn fetch_media(
        &self,
        id: crate::desktop::LocalSessionId,
        source: String,
        remote: Option<url::Url>,
        cx: &Context<Self>,
    ) -> Task<Result<ImageRef, Caption>> {
        let session = &self.sessions[&id];
        let root = session.root.clone();
        let asset = source
            .strip_prefix("asset:")
            .map(|key| session.attachment(key).cloned());
        let task = remote.map(|url| AbortOnDropHandle::new(self.workers.rt.spawn(download(url))));
        cx.background_executor().spawn(async move {
            if let Some(job) = task {
                let bytes = job
                    .await
                    .map_err(|e| describe(Key::RemoteImageFailed, e))?
                    .map_err(|e| describe(Key::RemoteImageFailed, e))?;
                return oven_app::images::from_bytes(&bytes).map_err(image_error);
            }
            if let Some(asset) = asset {
                let image = asset.ok_or(Key::ImageMissing)?;
                return oven_app::images::detach(&image)
                    .map_err(|e| diagnostic(Key::ImageMissing, e));
            }
            local(&root, &source)
        })
    }

    fn request_media(
        &mut self,
        id: BlockId,
        source: String,
        target: TranscriptTarget,
        manual: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = target.current(self) else {
            return;
        };
        let remote = images::remote_url(&source);
        if remote.is_some() && session.frame.guard_context() {
            if manual {
                session.local_error(Key::RemoteImageBlocked);
                cx.notify();
            }
            return;
        }
        if !manual
            && (remote.is_some()
                || session.reading.media.evicted.contains(&id)
                || session.pending_tool_image(&source))
        {
            return;
        }
        let cache = &mut session.reading.media;
        if cache
            .entries
            .iter()
            .any(|e| e.id == id && e.source == source && (!manual || e.result.is_none()))
        {
            return;
        }
        if cache.entries.iter().filter(|e| e.result.is_none()).count() >= 2 {
            return;
        }
        cache.evicted.remove(&id);
        cache.entries.retain(|e| e.id != id);
        cache.entries.push(Entry {
            id,
            source: source.clone(),
            result: None,
        });
        cache.trim();
        if manual {
            session.refresh_media(id);
            cx.notify();
        }
        let job = self.fetch_media(target.session, source.clone(), remote, cx);
        Self::on_task(job, cx, move |s, result, _| {
            let Some(session) = s.sessions.get_mut(&target.session) else {
                return;
            };
            let cache = &mut session.reading.media;
            if let Some(entry) = cache
                .entries
                .iter_mut()
                .find(|e| e.id == id && e.source == source)
            {
                entry.result = Some(result);
                cache.trim();
                session.refresh_media(id);
            }
        });
    }
}

impl Reading {
    pub(super) fn media_view(
        &self,
        id: BlockId,
        source: String,
        text: markdown::RichText,
        pane: &TranscriptView,
    ) -> Div {
        let TranscriptContext {
            theme: t,
            lang,
            target,
        } = pane.style;
        let (index, _, part) = id;
        let entry = self
            .media
            .entries
            .iter()
            .find(|e| e.id == id && e.source == source);
        let mut panel = column()
            .gap_1()
            .w_full()
            .p_2()
            .rounded_md()
            .bg(rgb(t.faint));
        if !text.text.is_empty() {
            let caption = div()
                .text_size(px(t.session_size))
                .line_height(px(t.session_size + 10.));
            panel = panel.child(self.selectable(id, text, pane, false, caption));
        }
        let mut header = bar().gap_1();
        let remote = images::remote_url(&source);
        let result = entry.and_then(|e| e.result.as_ref());
        let manual = remote.is_some() || self.media.evicted.contains(&id);
        if result.is_some_and(Result::is_err) || (manual && entry.is_none()) {
            let label = if let Some(Err(err)) = result {
                panel = panel.child(div().id(("failed-media", part)).child(inline_error(
                    t,
                    lang,
                    err,
                    pane.owner.clone(),
                )));
                Key::Retry
            } else {
                Key::LoadImage
            };
            if let Some(url) = remote {
                header = header.child(
                    t.muted_marquee(url.host_str().unwrap_or_default().to_owned())
                        .truncate()
                        .id(("remote-media", part))
                        .tooltip(ui::hint(t, url.to_string())),
                );
            }
            header = header.child(
                t.button(("load-media", part), lang.get(label), false)
                    .h(px(24.))
                    .px_2()
                    .debug_selector(move || format!("load-media-{index}-{part}"))
                    .on_click(pane.click(move |s, _, cx| {
                        s.request_media(id, source.clone(), target, true, cx)
                    })),
            );
            return panel.child(header);
        }
        if let Some(Ok(image)) = result {
            let scale = (440. / image.width as f32)
                .min(300. / image.height as f32)
                .min(1.);
            let dimensions = size(
                px(image.width as f32 * scale),
                px(image.height as f32 * scale),
            );
            return panel.child(
                images::image_thumbnail(
                    ("answer-image", part),
                    images::Gallery::Single,
                    image.clone(),
                    dimensions,
                    lang,
                    target.session,
                    pane.owner.clone(),
                )
                .debug_selector(move || format!("answer-image-{index}-{part}"))
                .max_w_full()
                .overflow_hidden(),
            );
        }
        if entry.is_none() {
            let view = pane.owner.clone();
            panel = panel.child(
                canvas(
                    move |_, _, cx| {
                        cx.defer(move |cx| {
                            let _ = view
                                .update(cx, |s, cx| s.request_media(id, source, target, false, cx));
                        });
                    },
                    |_, _, _, _| {},
                )
                .size(px(1.)),
            );
        }
        panel.child(t.muted("…"))
    }
}

#[cfg(test)]
mod tests {
    use super::{Cache, Entry, local};

    #[test]
    fn overflow_does_not_restart_visible_jobs() {
        let mut cache = Cache::default();
        for i in 0..40 {
            cache.entries.push(Entry {
                id: (1, 0, i),
                source: "missing".into(),
                result: Some(Err(super::Key::ImageMissing.into())),
            });
            cache.trim();
        }
        assert_eq!(cache.entries.len(), 32);
        assert_eq!(cache.evicted.len(), 8);
        cache.clear_from(1);
        assert!(cache.evicted.is_empty());
    }

    #[tokio::test]
    async fn explicit_download_rejects_redirects_and_oversize() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        for (status, headers, ok) in [
            ("200 OK", "Content-Length: 3", true),
            (
                "302 Found",
                "Location: /outside\r\nContent-Length: 3",
                false,
            ),
            ("200 OK", "Content-Length: 10485761", false),
        ] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/image", listener.local_addr().unwrap());
            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = [0; 2048];
                let _ = stream.read(&mut request).await.unwrap();
                let msg = format!("HTTP/1.1 {status}\r\n{headers}\r\nConnection: close\r\n\r\nabc");
                stream.write_all(msg.as_bytes()).await.unwrap();
            });
            let bytes = super::download(url.parse().unwrap()).await;
            server.await.unwrap();
            assert_eq!(bytes.is_ok(), ok);
            if ok {
                assert_eq!(bytes.unwrap(), b"abc");
            } else if status.starts_with("302") {
                assert!(bytes.unwrap_err().to_string().contains("302"));
            } else {
                assert_eq!(
                    super::describe(super::Key::RemoteImageFailed, bytes.unwrap_err()),
                    super::Key::ImageOversize.into()
                );
            }
        }
    }

    #[test]
    fn workspace_images_stay_under_root() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("project");
        std::fs::create_dir(&root).unwrap();
        let bytes = include_bytes!("../../../../tests/scenarios/button.png");
        std::fs::write(root.join("two words.png"), bytes).unwrap();
        std::fs::write(tmp.path().join("out.png"), bytes).unwrap();
        assert!(local(&root, "two%20words.png").is_ok());
        assert!(local(&root, "../out.png").is_err());
        assert!(local(&root, "https://example.com/a.png").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(tmp.path().join("out.png"), root.join("link.png")).unwrap();
            assert!(local(&root, "link.png").is_err());
        }
    }
}

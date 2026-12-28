use super::{Command, Outbox, Ui};
use crate::platform::clipboard;
use crate::widgets::input::image_prompt;
use oven_app::{Input, images};
use oven_errors::{Code, Report};
use oven_llm::{ImageRef, Role};
use ratatui::{
    style::{Color, Style},
    text::{Line, Span},
};

impl Ui {
    pub(super) fn load_image(&mut self, path: Option<std::path::PathBuf>) {
        if self.input.images().count() >= images::MAX_IMAGES {
            self.status
                .set_reply(crate::errors::message(Code::ImageCountLimit).into());
            return;
        }
        if self.importing.is_some() {
            self.status
                .set_reply("Wait for the image to finish loading".into());
            return;
        }
        let root = self
            .state_rx
            .borrow()
            .levels
            .permissions
            .settings
            .guard_context()
            .then(|| self.app.root().to_owned());
        self.importing = Some(tokio::task::spawn_blocking(move || match path {
            Some(path) => images::load_scoped(&path, root.as_deref()).map(|image| vec![image]),
            None => clipboard::paste_images(root.as_deref()),
        }));
    }

    pub(super) fn finish_images(&mut self, result: Result<Vec<ImageRef>, Report>) {
        let batch = result.and_then(|batch| {
            let images: Vec<_> = self.input.images().chain(&batch).cloned().collect();
            images::validate_attachments(&images)?;
            Ok(batch)
        });
        match batch {
            Ok(images) => {
                for image in images {
                    self.input.insert_image(image);
                }
            }
            Err(e) => self.report(e),
        }
    }

    pub(super) fn image_action(&mut self, text: &str, held: bool) -> bool {
        let (command, arg) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
        let arg = arg.trim();
        let mut images: Vec<_> = self.input.images().cloned().collect();
        match command {
            "/attach" => {
                let path = arg.trim_matches(['"', '\'']);
                if path.is_empty() {
                    self.status
                        .set_reply("Usage: /attach <PNG or JPEG path>".into());
                } else {
                    self.load_image(Some(self.app.root().join(path)));
                }
            }
            "/preview" => self.preview_image(arg),
            "/paste-image" => self.load_image(None),
            "/detach" => {
                if let Ok(n) = arg.parse::<usize>()
                    && (1..=images.len()).contains(&n)
                {
                    images.remove(n - 1);
                } else {
                    self.status
                        .set_reply("Usage: /detach <image number>".into());
                }
            }
            _ if self.importing.is_some() => {
                if images.is_empty() {
                    self.input.set_text(text);
                }
                self.status
                    .set_reply("Wait for the image to finish loading".into());
                return true;
            }
            _ if images.is_empty() => return false,
            _ if !matches!(self.app.classify(text), Input::Chat(_)) => {
                self.status
                    .set_reply("Remove images before running a command".into());
                return true;
            }
            _ => {
                self.views.release();
                self.status.clear_reply();
                self.input.clear();

                let input = Input::Images {
                    text: text.to_owned(),
                    images,
                };
                self.outbox.push(if held {
                    Outbox::deferred(input)
                } else {
                    Outbox::Command(Command::Submit { input })
                });
                return true;
            }
        }
        self.input.set_image_draft("", images);
        true
    }

    pub(super) fn restore_images(&mut self, label: &str) {
        let state = self.state_rx.borrow();
        if let Some(m) = state
            .history
            .iter()
            .map(|entry| &entry.message)
            .rev()
            .find(|m| m.role == Role::User && !m.text().starts_with(oven_app::NOTICE_MARK))
        {
            let images: Vec<_> = m.image_refs().cloned().collect();
            if !images.is_empty() && image_prompt(&m.text(), &images) == label {
                self.input.set_image_draft(&m.text(), images);
                return;
            }
        }
        self.input.set_text(label);
    }
}

pub(super) struct Preview(Vec<Line<'static>>);

impl Preview {
    pub(super) fn draw(&self, f: &mut ratatui::Frame<'_>) {
        let area = f.area();
        let top = area.height.saturating_sub(self.0.len() as u16 + 1) / 2;
        let body = ratatui::layout::Rect {
            y: area.y + top,
            height: area.height - top,
            ..area
        };
        f.render_widget(
            ratatui::widgets::Paragraph::new(self.0.clone()).centered(),
            body,
        );
        if area.height > 0 {
            f.render_widget(
                ratatui::widgets::Paragraph::new("Preview · any key to close").centered(),
                ratatui::layout::Rect {
                    y: area.bottom() - 1,
                    height: 1,
                    ..area
                },
            );
        }
    }
}

impl Ui {
    fn preview_image(&mut self, arg: &str) {
        let (source, rest) = arg.split_once(char::is_whitespace).unwrap_or((arg, ""));
        let archived = source == "archive";
        let arg = if archived { rest.trim() } else { arg };
        let index = if arg.is_empty() {
            Some(0)
        } else {
            arg.parse::<usize>().ok().and_then(|i| i.checked_sub(1))
        };
        let Some(index) = index else {
            self.status.set_reply("Usage: /preview [archive] N".into());
            return;
        };
        let image = if archived {
            self.transcript.archive_image(index)
        } else if !self.input.has_attachments() {
            self.state_rx
                .borrow()
                .history
                .iter()
                .map(|entry| &entry.message)
                .rev()
                .find(|m| m.image_refs().next().is_some())
                .and_then(|m| m.image_refs().nth(index).cloned())
        } else {
            self.input.images().nth(index).cloned()
        };
        let Some(image) = image else {
            self.status.set_reply("No image at that position".into());
            return;
        };
        self.show_image(image);
    }

    pub(super) fn show_image(&mut self, image: ImageRef) {
        let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
        self.preview_task = Some(tokio::task::spawn_blocking(move || {
            let pixels = images::preview_pixels(
                &image,
                cols.clamp(1, 240).into(),
                u32::from(rows.saturating_sub(1).clamp(1, 100)) * 2,
            )?;
            let color = |x, y| {
                let [r, g, b] = pixels.get_pixel(x, y).0;
                Color::Rgb(r, g, b)
            };
            let lines = (0..pixels.height())
                .step_by(2)
                .map(|y| {
                    Line::from(
                        (0..pixels.width())
                            .map(|x| {
                                let style = Style::default()
                                    .fg(color(x, y))
                                    .bg(color(x, (y + 1).min(pixels.height() - 1)));
                                Span::styled("▀", style)
                            })
                            .collect::<Vec<_>>(),
                    )
                })
                .collect();
            Ok(Preview(lines))
        }));
    }
}

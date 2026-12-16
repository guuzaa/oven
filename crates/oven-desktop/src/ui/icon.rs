use gpui::{Svg, prelude::*, px, svg};

/// Inline strokes keep the native bundle independent of the working directory.
#[derive(Clone, Copy)]
pub enum Icon {
    Oven,
    Folder,
    Book,
    New,
    FolderOpen,
    FolderAdd,
    Search,
    Plus,
    Chat,
    Language,
    Sun,
    Moon,
    Monitor,
    Sidebar,
    Files,
    Trace,
    Plug,
    Settings,
    Agent,
    Plan,
    Ask,
    Check,
    Down,
    Up,
    Stop,
    Copy,
    Fork,
    Pin,
    Trash,
    Back,
    Forward,
    Close,
    Send,
}
impl Icon {
    pub fn draw(self, size: f32) -> Svg {
        let path = match self {
            // Monochrome oven arch and terminal prompt for both desktop themes.
            Self::Oven => {
                "M1.5 13a10.5 10.5 0 0 1 21 0v5.5q0 3-3 3h-15q-3 0-3-3Z M4.5 13a7.5 7.5 0 0 1 15 0v5.5h-15Z M9.1 9.4l2.9 2.6q.7.7 0 1.4L9.1 16a1 1 0 0 1-1.4-1.4l2.1-1.9-2.1-1.9a1 1 0 0 1 1.4-1.4Z M13.3 14.4h2.6a1 1 0 0 1 0 2h-2.6a1 1 0 0 1 0-2Z"
            }
            Self::Fork => {
                "M6 15V7m0 10a2 2 0 1 0 0 4 2 2 0 1 0 0-4Zm0-14a2 2 0 1 0 0 4 2 2 0 1 0 0-4Zm12 0a2 2 0 1 0 0 4 2 2 0 1 0 0-4Zm0 4v2q0 3-3 3h-5q-4 0-4 5"
            }
            Self::Book => "M12 6Q8 3 2 5v14q6-2 10 1 4-3 10-1V5q-6-2-10 1v14",
            Self::Folder => "M3 6q0-2 2-2h5l2 3h7q2 0 2 2v9q0 2-2 2H5q-2 0-2-2Z",
            Self::FolderOpen => "M3 19V6q0-2 2-2h5l2 3h6q2 0 2 2M3 19l4-8h16l-4 8Z",
            Self::FolderAdd => "M10 20H5q-2 0-2-2V6q0-2 2-2h5l2 3h7q2 0 2 2v3M17 14v8m-4-4h8",
            Self::New => "M12 4H6Q3 4 3 7v11q0 3 3 3h11q3 0 3-3v-6M10 14l1-4 8-8 3 3-8 8Z",

            Self::Search => "M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0m-2 5 6 6",
            Self::Plus => "M12 5v14M5 12h14",
            Self::Chat => "M6 4h12q3 0 3 3v9q0 3-3 3H8l-5 3V7q0-3 3-3Z",
            Self::Sun => {
                "M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5M7 12a5 5 0 1 0 10 0 5 5 0 1 0-10 0"
            }
            Self::Moon => "M21 13A9 9 0 1 1 11 3a7 7 0 0 0 10 10Z",
            Self::Monitor => "M3 4h18v13H3zM12 17v3m-5 0h10",
            Self::Language => {
                "M3 12a9 9 0 1 0 18 0 9 9 0 1 0-18 0ZM3 12h18M12 3Q4 12 12 21Q20 12 12 3Z"
            }
            Self::Sidebar => "M6 4h12q3 0 3 3v10q0 3-3 3H6q-3 0-3-3V7q0-3 3-3ZM10 4v16",
            Self::Plug => "M9 3v5m6-5v5M5 8h14M7 8v5a5 5 0 0 0 10 0V8m-5 10v3",
            Self::Trace => "M2 12h5l3-9 4 18 3-9h5",
            Self::Files => "M5 3h9l5 5v13H5ZM14 3v5h5M8 12h6M8 16h4",
            Self::Settings => {
                "M3 7h4m4 0h10M3 17h10m4 0h4M7 7a2 2 0 1 0 4 0 2 2 0 1 0-4 0M13 17a2 2 0 1 0 4 0 2 2 0 1 0-4 0"
            }
            Self::Agent => "M12 2Q13 11 22 12Q13 13 12 22Q11 13 2 12Q11 11 12 2ZM19 2v4m-2-2h4",
            Self::Plan => "M3 6l2 2 4-5m3 3h9M3 14l2 2 4-5m3 3h9M12 20h9",
            Self::Ask => "M3 12a9 9 0 1 0 18 0 9 9 0 1 0-18 0ZM9 9a3 3 0 1 1 5 2l-2 2v1m0 3v.2",
            Self::Check => "M4 12l5 5L20 6",
            Self::Down => "M6 9l6 6 6-6",
            Self::Up => "M6 15l6-6 6 6",
            Self::Stop => "M7 5h10q2 0 2 2v10q0 2-2 2H7q-2 0-2-2V7q0-2 2-2Z",
            Self::Pin => "M8 3h8m-7 0v6l-4 4v2h14v-2l-4-4V3m-3 12v6",
            Self::Trash => "M3 6h18M9 6V3h6v3M6 6l1 15h10l1-15M10 10v7m4-7v7",
            Self::Copy => "M9 9h11v12H9ZM15 6V3H4v12h2",
            Self::Forward => "M9 6l6 6-6 6",
            Self::Back => "M20 12H4m6-6-6 6 6 6",
            Self::Close => "M6 6l12 12M6 18 18 6",
            Self::Send => "M12 20V4m-7 7 7-7 7 7",
        };
        let paint = if matches!(self, Self::Oven | Self::Stop) {
            r#"fill="black" fill-rule="evenodd""#
        } else {
            r#"stroke="black" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round""#
        };
        let source = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24"><path d="{path}" {paint}/></svg>"#
        );
        svg()
            .data(source.as_bytes())
            .text_color(gpui::rgb(0x767676))
            .size(px(size))
            .flex_shrink_0()
    }
}

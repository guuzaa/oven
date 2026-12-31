//! Register `Icons` with GPUI's `with_assets`, then use `Icon::Search.draw(16.)`.
//! Use [Lucide](https://lucide.dev/icons/) SVGs for `icons/ui` and register them below.
//! GPUI uses the SVG as a mask and applies the element's text color.

use gpui::{AssetSource, SharedString, Styled, Svg, px, rgb, svg};
use std::borrow::Cow;

pub struct Icons;

macro_rules! icons {
    ($($name:ident => $path:literal,)+) => {
        #[derive(Clone, Copy)]
        pub enum Icon { $($name,)+ }

        impl Icon {
            fn path(self) -> &'static str {
                match self { $(Self::$name => $path,)+ }
            }
        }

        impl AssetSource for Icons {
            fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
                let data: &'static [u8] = match path {
                    $($path => include_bytes!(concat!("../", $path)),)+
                    _ => return Ok(None),
                };
                Ok(Some(Cow::Borrowed(data)))
            }

            fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
                Ok([$($path),+].into_iter()
                    .filter(|name| name.starts_with(path)).map(SharedString::from).collect())
            }
        }
    }
}

icons! {
    // https://github.com/anomalyco/models.dev (labs and providers)
    Alibaba => "icons/brands/alibaba.svg",
    Anthropic => "icons/brands/anthropic.svg",
    ByteDanceSeed => "icons/brands/bytedance-seed.svg",
    DeepSeek => "icons/brands/deepseek.svg",
    Google => "icons/brands/google.svg",
    // https://github.com/ggml-org/llama.cpp/blob/master/ui/lib/ui/static/favicon.svg
    LlamaCpp => "icons/brands/llamacpp.svg",
    Ollama => "icons/brands/ollama.svg",
    MiniMax => "icons/brands/minimax.svg",
    Mistral => "icons/brands/mistral.svg",
    Moonshot => "icons/brands/moonshotai.svg",
    OpenAI => "icons/brands/openai.svg",
    OpenRouter => "icons/brands/openrouter.svg",
    Xai => "icons/brands/xai.svg",
    Xiaomi => "icons/brands/xiaomi.svg",
    Zhipu => "icons/brands/zhipuai.svg",
    Heading2 => "icons/ui/heading-2.svg",
    Bold => "icons/ui/bold.svg",
    Italic => "icons/ui/italic.svg",
    Code => "icons/ui/code.svg",
    SquareCode => "icons/ui/square-code.svg",
    List => "icons/ui/list.svg",
    ListOrdered => "icons/ui/list-ordered.svg",
    ListTodo => "icons/ui/list-todo.svg",
    About => "icons/ui/about.svg",
    Agent => "icons/ui/agent.svg",
    Ask => "icons/ui/ask.svg",
    Back => "icons/ui/back.svg",
    Book => "icons/ui/book.svg",
    Bot => "icons/ui/bot.svg",
    Brain => "icons/ui/brain.svg",
    BrainCog => "icons/ui/brain-cog.svg",
    BriefcaseBusiness => "icons/ui/briefcase-business.svg",
    Chat => "icons/ui/chat.svg",
    Check => "icons/ui/check.svg",
    CircleArrowUp => "icons/ui/circle-arrow-up.svg",
    Clock => "icons/ui/clock.svg",
    Close => "icons/ui/close.svg",
    Copy => "icons/ui/copy.svg",
    Undo => "icons/ui/undo.svg",
    Redo => "icons/ui/redo.svg",
    Scissors => "icons/ui/scissors.svg",
    Clipboard => "icons/ui/clipboard.svg",
    SelectAll => "icons/ui/select-all.svg",
    Cpu => "icons/ui/cpu.svg",
    Dot => "icons/ui/dot.svg",
    LoaderCircle => "icons/ui/loader-circle.svg",
    Down => "icons/ui/down.svg",
    Files => "icons/ui/files.svg",
    Folder => "icons/ui/folder.svg",
    FolderAdd => "icons/ui/folder-add.svg",
    FolderOpen => "icons/ui/folder-open.svg",
    Fork => "icons/ui/fork.svg",
    Forward => "icons/ui/forward.svg",
    Gear => "icons/ui/gear.svg",
    Image => "icons/ui/image.svg",
    Keyboard => "icons/ui/keyboard.svg",
    Language => "icons/ui/language.svg",
    Layers => "icons/ui/layers.svg",
    Monitor => "icons/ui/monitor.svg",
    Moon => "icons/ui/moon.svg",
    New => "icons/ui/new.svg",
    NotebookPen => "icons/ui/notebook-pen.svg",
    Oven => "icons/brands/oven.svg",
    Paperclip => "icons/ui/paperclip.svg",
    Pause => "icons/ui/pause.svg",
    Play => "icons/ui/play.svg",
    External => "icons/ui/external.svg",
    Navigate => "icons/ui/navigate.svg",
    PieChart => "icons/ui/pie-chart.svg",
    HardDrive => "icons/ui/hard-drive.svg",
    Pin => "icons/ui/pin.svg",
    Plan => "icons/ui/plan.svg",
    Plug => "icons/ui/plug.svg",
    Plus => "icons/ui/plus.svg",
    Quote => "icons/ui/quote.svg",
    Refresh => "icons/ui/refresh.svg",
    Search => "icons/ui/search.svg",
    Send => "icons/ui/send.svg",
    Server => "icons/ui/server.svg",
    Settings => "icons/ui/settings.svg",
    SlidersHorizontal => "icons/ui/sliders-horizontal.svg",
    Shield => "icons/ui/shield.svg",
    Sidebar => "icons/ui/sidebar.svg",
    SidebarOpen => "icons/ui/sidebar-open.svg",
    Skill => "icons/ui/skill.svg",
    Stop => "icons/ui/stop.svg",
    Sun => "icons/ui/sun.svg",
    RightPanel => "icons/ui/rightpanel.svg",
    RightPanelOpen => "icons/ui/rightpanel-open.svg",
    Maximize => "icons/ui/maximize.svg",
    Restore => "icons/ui/restore.svg",
    Terminal => "icons/ui/terminal.svg",
    Diff => "icons/ui/diff.svg",
    Trace => "icons/ui/trace.svg",
    Trash => "icons/ui/trash.svg",
    Up => "icons/ui/up.svg",
    Usage => "icons/ui/usage.svg",
    Tokens => "icons/ui/tokens.svg",
    Input => "icons/ui/input.svg",
    Output => "icons/ui/output.svg",
    Cache => "icons/ui/cache.svg",
}

impl Icon {
    pub fn model(id: &str) -> Self {
        // Prefer the model family over a gateway such as OpenRouter.
        let mut parts = id.rsplit('/');
        let name = parts.next().unwrap_or_default();
        let family = name.split(['-', ':']).next().unwrap_or_default();
        match family.to_ascii_lowercase().as_str() {
            "gpt" | "o1" | "o3" | "o4" | "codex" => Self::OpenAI,
            _ => Self::brand(family)
                .or_else(|| parts.find_map(Self::brand))
                .unwrap_or(Self::BrainCog),
        }
    }

    pub fn provider(name: &str) -> Self {
        Self::brand(name).unwrap_or(Self::BrainCog)
    }

    fn brand(name: &str) -> Option<Self> {
        Some(match name.trim().to_ascii_lowercase().as_str() {
            "alibaba" | "qwen" | "dashscope" | "alibaba-cn" | "bailian" | "bailian-coding"
            | "bailian-token" => Self::Alibaba,
            "anthropic" | "claude" => Self::Anthropic,
            "bytedance-seed" | "doubao" | "volcengine" | "volcengine-coding" => Self::ByteDanceSeed,
            "deepseek" | "deep-seek" => Self::DeepSeek,
            "google" | "gemini" => Self::Google,
            "llamacpp" | "llama.cpp" | "llama-cpp" => Self::LlamaCpp,
            "ollama" | "ollama-cloud" => Self::Ollama,
            "minimax" | "mini-max" => Self::MiniMax,
            "mistral" => Self::Mistral,
            "moonshotai" | "moonshot" | "kimi" | "moonshotai-cn" => Self::Moonshot,
            "openai" | "open-ai" | "chatgpt" => Self::OpenAI,
            "openrouter" => Self::OpenRouter,
            "xai" | "grok" | "x.ai" => Self::Xai,
            "xiaomi" | "mimo" | "xiaomi-mimo" => Self::Xiaomi,
            "zhipuai" | "zhipu" | "zai" | "z.ai" | "glm" | "zhipu-coding" | "zai-coding" => {
                Self::Zhipu
            }
            _ => return None,
        })
    }

    pub fn draw(self, size: f32) -> Svg {
        self.tinted(size, 0x767676)
    }

    pub fn tinted(self, size: f32, color: u32) -> Svg {
        svg()
            .path(self.path())
            .text_color(rgb(color))
            .size(px(size))
            .flex_shrink_0()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_icons_recognize_families_and_providers() {
        for (id, icon) in [
            ("mimo/mimo-v2.6-pro", Icon::Xiaomi),
            (
                "volcengine/doubao-seed-2-2-turbo-261215",
                Icon::ByteDanceSeed,
            ),
            ("volcengine-coding/ark-code-latest", Icon::ByteDanceSeed),
            ("openrouter/anthropic/claude-sonnet-4", Icon::Anthropic),
            ("gpt-5", Icon::OpenAI),
            ("google/custom", Icon::Google),
            ("unknown", Icon::BrainCog),
            ("gateway/team/custom", Icon::BrainCog),
        ] {
            assert_eq!(Icon::model(id).path(), icon.path());
        }
    }

    #[test]
    fn provider_aliases_and_unknown_names() {
        for (name, icon) in [
            ("MiMo", Icon::Xiaomi),
            ("DeepSeek", Icon::DeepSeek),
            ("Kimi", Icon::Moonshot),
            ("GLM", Icon::Zhipu),
            ("grok", Icon::Xai),
            ("Qwen", Icon::Alibaba),
            ("bytedance-seed", Icon::ByteDanceSeed),
            ("Volcengine", Icon::ByteDanceSeed),
            ("volcengine-coding", Icon::ByteDanceSeed),
            ("openrouter", Icon::OpenRouter),
            ("ollama", Icon::Ollama),
            ("llama.cpp", Icon::LlamaCpp),
            ("llamacpp", Icon::LlamaCpp),
            ("my-openai-proxy", Icon::BrainCog),
            ("", Icon::BrainCog),
        ] {
            assert_eq!(Icon::provider(name).path(), icon.path());
        }
    }

    #[test]
    fn model_and_provider_icons_render_at_composer_size() {
        let renderer = gpui::SvgRenderer::new(std::sync::Arc::new(Icons));
        let size = gpui::size(gpui::DevicePixels(15), gpui::DevicePixels(15));
        for icon in [Icon::BrainCog, Icon::ByteDanceSeed] {
            let svg = Icons.load(icon.path()).unwrap().unwrap();
            let parsed = renderer.parse_svg(&svg).unwrap();
            let image = renderer
                .render_parsed(&parsed, gpui::SvgSize::Size(size))
                .unwrap();
            let pixels = image.as_bytes(0).unwrap();
            let (rgba, _) = pixels.as_chunks::<4>();
            let visible = rgba.iter().filter(|pixel| pixel[3] > 127).count();
            assert_eq!(image.size(0), size);
            assert!((1..rgba.len()).contains(&visible), "{}", icon.path());
        }
    }

    #[test]
    fn undo_and_redo_render_as_mirrored_arrows() {
        let renderer = gpui::SvgRenderer::new(std::sync::Arc::new(Icons));
        let render = |icon: Icon| {
            let svg = Icons.load(icon.path()).unwrap().unwrap();
            renderer.render_single_frame(&svg, 0.75).unwrap()
        };
        let undo = render(Icon::Undo);
        let redo = render(Icon::Redo);
        let width = undo.size(0).width.0 as usize;
        let alpha = |image: &gpui::RenderImage, x: usize, y: usize| {
            image.as_bytes(0).unwrap()[4 * ((y * width / 24) * width + x * width / 24) + 3] > 127
        };
        for (x, y, marked) in [(4, 9, true), (19, 9, false), (14, 21, true), (9, 21, false)] {
            assert_eq!(alpha(&undo, x, y), marked);
            assert_eq!(alpha(&redo, 23 - x, y), marked);
        }
    }

    #[test]
    fn panel_toggles_mark_the_correct_side_with_a_plus_or_divider() {
        let renderer = gpui::SvgRenderer::new(std::sync::Arc::new(Icons));
        for (icon, expected) in [
            (Icon::Sidebar, [true, false, false, false]),
            (Icon::SidebarOpen, [false, true, false, false]),
            (Icon::RightPanel, [false, false, false, true]),
            (Icon::RightPanelOpen, [false, false, true, false]),
        ] {
            let svg = Icons.load(icon.path()).unwrap().unwrap();
            let image = renderer.render_single_frame(&svg, 0.75).unwrap();
            let pixels = image.as_bytes(0).unwrap();
            let width = image.size(0).width.0 as usize;
            // Sample the plus centers and the dividers above the chevrons.
            let marks = [(5, 12), (9, 6), (15, 6), (19, 12)].map(|(x, y)| {
                let offset = (y * width / 24) * width + x * width / 24;
                pixels[4 * offset + 3] > 127
            });
            assert_eq!(marks, expected, "{}", icon.path());
        }
    }

    #[test]
    fn atlas_assets_have_unique_names_and_borrow_static_data() {
        let names = Icons.list("icons/").unwrap();
        let mut seen = std::collections::HashSet::new();
        for name in names {
            assert!(seen.insert(name.clone()));
            let Some(Cow::Borrowed(data)) = Icons.load(&name).unwrap() else {
                panic!("missing static SVG for {name}");
            };
            assert!(data.starts_with(b"<svg ") && data.trim_ascii_end().ends_with(b"</svg>"));
        }
        assert!(Icons.load("missing").unwrap().is_none());
    }
}

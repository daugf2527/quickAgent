//! Syntax colors shared by the right-panel editor and its line-numbered preview.

use iced::advanced::text::highlighter::{Format, Highlighter as _};
use iced::{Color, Font};
use iced_highlighter::{Highlight, Highlighter, Settings, Theme};
use std::ops::Range;

pub(crate) const MAX_RENDER_LINES: usize = 2000;

type Colors = Vec<(Range<usize>, Color)>;

#[derive(Debug, Default)]
pub(crate) struct PreviewSyntax {
    cached: Option<(Settings, Vec<Colors>)>,
}

impl PreviewSyntax {
    pub(crate) fn lines(&mut self, settings: Settings, source: &str) -> &[Colors] {
        if self.cached.as_ref().is_none_or(|(key, _)| key != &settings) {
            let mut highlighter = Highlighter::new(&settings);
            let lines = source
                .lines()
                .take(MAX_RENDER_LINES)
                .map(|line| {
                    highlighter
                        .highlight_line(line)
                        .filter_map(|(range, highlight)| Some((range, highlight.color()?)))
                        .collect()
                })
                .collect();
            self.cached = Some((settings, lines));
        }
        &self.cached.as_ref().unwrap().1
    }

    pub(crate) fn clear(&mut self) {
        self.cached = None;
    }
}

pub(crate) fn settings(path: &str, dark: bool) -> Settings {
    let name = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase();
    let token = match name.as_str() {
        "makefile" | "gnumakefile" => "make",
        "dockerfile" | "containerfile" => "dockerfile",
        ".bashrc" | ".bash_profile" => "sh",
        ".zshrc" | ".zprofile" => "zsh",
        _ => name.rsplit_once('.').map_or("", |(_, ext)| ext),
    };
    Settings {
        theme: if dark {
            Theme::Base16Ocean
        } else {
            Theme::InspiredGitHub
        },
        token: token.to_owned(),
    }
}

pub(crate) fn editor_format(highlight: &Highlight, _: &iced::Theme) -> Format<Font> {
    // Keep the editor's chosen monospace font on every token.
    Format {
        color: highlight.color(),
        font: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn color_at(colors: &Colors, line: &str, token: &str) -> Option<Color> {
        let start = line.find(token).unwrap();
        colors
            .iter()
            .find_map(|(range, color)| range.contains(&start).then_some(*color))
    }

    #[test]
    fn language_detection_supports_platform_paths_and_plain_text() {
        assert_eq!(settings(r"\\?\C:\project\LIB.RS", false).token, "rs");
        assert_eq!(settings("/project/main.tsx", false).token, "tsx");
        assert_eq!(settings("Dockerfile", false).token, "dockerfile");
        assert!(settings("notes", false).token.is_empty());
    }

    #[test]
    fn rust_keywords_variables_and_strings_are_distinguishable_in_both_themes() {
        let line = "fn format_label(label: &str) -> String { let value = \"hello\"; }";
        let mut syntax = PreviewSyntax::default();
        for dark in [false, true] {
            let colors = &syntax.lines(settings("lib.rs", dark), line)[0];
            let keyword = color_at(colors, line, "fn").unwrap();
            let variable = color_at(colors, line, "label: ");
            let string = color_at(colors, line, "hello").unwrap();
            assert_ne!(Some(keyword), variable);
            assert_ne!(Some(string), variable);
            assert_ne!(keyword, string);
        }
    }

    #[test]
    fn utf8_and_multiline_context_survive_highlighting_and_refresh() {
        let source = "/* 注释\r\nfn ignored() {} */\r\nfn main() {}";
        let config = settings("lib.rs", false);
        let mut syntax = PreviewSyntax::default();
        let highlighted = syntax.lines(config.clone(), source);
        assert_eq!(highlighted.len(), 3);
        for (line, colors) in source.lines().zip(highlighted) {
            assert!(
                colors
                    .iter()
                    .all(|(range, _)| line.get(range.clone()).is_some())
            );
        }
        assert_eq!(highlighted[0][0].1, highlighted[1][0].1);
        assert_ne!(highlighted[1][0].1, highlighted[2][0].1);
        let plain = syntax.lines(settings("example.unknown-extension", false), source);
        assert!(plain.iter().all(Vec::is_empty));
        syntax.clear();
        assert_eq!(syntax.lines(config, "fn refreshed() {}").len(), 1);
    }
}

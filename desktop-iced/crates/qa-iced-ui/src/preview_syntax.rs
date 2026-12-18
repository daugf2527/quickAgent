//! Syntax colors for the numbered editor and SSH command history.

use crate::widgets::OwnedTextSpan;
use iced::{Color, Font};
use iced::advanced::text::highlighter::{Format, Highlighter as _};
use iced_highlighter::{Highlight, Highlighter, Settings, Theme};
#[cfg(test)]
use std::ops::Range;

#[cfg(test)]
type Colors = Vec<(Range<usize>, Color)>;

#[cfg(test)]
#[derive(Debug, Default)]
struct PreviewSyntax {
    cached: Option<(Settings, Vec<Colors>)>,
}

#[cfg(test)]
impl PreviewSyntax {
    pub fn lines(&mut self, settings: Settings, source: &str) -> &[Colors] {
        if self.cached.as_ref().is_none_or(|(key, _)| key != &settings) {
            let mut highlighter = Highlighter::new(&settings);
            let lines = source
                .lines()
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

    pub fn clear(&mut self) {
        self.cached = None;
    }
}

/// Highlight any source code snippet by filename/extension without changing source text used for copying.
pub fn code_spans(
    filename_or_ext: &str,
    source: &str,
    dark: bool,
    foreground: Color,
    font: Font,
) -> Vec<OwnedTextSpan> {
    let mut highlighter = Highlighter::new(&settings(filename_or_ext, dark));
    let mut spans = Vec::new();
    for chunk in source.split_inclusive('\n') {
        let line = chunk.strip_suffix('\n').unwrap_or(chunk);
        let line = line.strip_suffix('\r').unwrap_or(line);
        let mut end = 0;
        for (range, highlight) in highlighter.highlight_line(line) {
            let Some(token) = line.get(range.clone()).filter(|_| range.start >= end) else {
                continue;
            };
            if end < range.start {
                spans.push(OwnedTextSpan::new(&line[end..range.start], foreground, font));
            }
            spans.push(OwnedTextSpan::new(token, highlight.color().unwrap_or(foreground), font));
            end = range.end;
        }
        if end < chunk.len() {
            spans.push(OwnedTextSpan::new(&chunk[end..], foreground, font));
        }
    }
    spans
}

/// Highlight a Shell command without changing any of the source text used for copying.
pub fn shell_spans(
    source: &str,
    dark: bool,
    foreground: Color,
    font: Font,
) -> Vec<OwnedTextSpan> {
    code_spans("command.sh", source, dark, foreground, font)
}

pub fn settings(path: &str, dark: bool) -> Settings {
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
        _ => match name.rsplit_once('.').map_or(name.as_str(), |(_, ext)| ext) {
            "mjs" | "cjs" => "js",
            "mts" | "cts" => "ts",
            ext => ext,
        },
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

pub fn editor_format(highlight: &Highlight, _: &iced::Theme) -> Format<Font> {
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
    fn shell_keywords_variables_and_strings_use_distinct_colors_in_both_themes() {
        let source = "# 路径\r\nif [ -n \"$target\" ]; then\r\n  printf '%s' \"${target}\"\r\nfi\r\n";
        for dark in [false, true] {
            let spans = shell_spans(source, dark, Color::BLACK, Font::MONOSPACE);
            assert_eq!(spans.iter().map(|span| span.text.as_str()).collect::<String>(), source);
            let color_at = |token: &str| {
                let pos = source.find(token).unwrap();
                let mut end = 0;
                spans.iter().find(|span| {
                    end += span.text.len();
                    pos < end
                }).unwrap().color
            };
            let colors = [color_at("if"), color_at("target"), color_at("%s"), color_at("路径")];
            for (index, color) in colors.iter().enumerate() {
                assert!(!colors[..index].contains(color), "duplicate colors in dark={dark}: {colors:?}");
            }
        }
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

//! ANSI SGR parser, Web-aligned 16/256/24-bit terminal palette (`TerminalPane.tsx`),
//! and Oh My Zsh `robbyrussell` session wrapper helpers for the native SSH workbench.

use iced::Color;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnsiColor {
    Indexed(u8),
    Rgb(u8, u8, u8),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnsiSpan {
    pub text: String,
    pub fg: Option<AnsiColor>,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
}

/// Paper-light & dark-ink 16-color ANSI palette strictly synced with
/// `frontend/src/builtin_plugins/ssh/TerminalPane.tsx` (`terminalThemes`).
#[derive(Debug, Clone, Copy)]
pub struct TerminalPalette {
    pub background: Color,
    pub card_bg: Color,
    pub card_header_bg: Color,
    pub card_border: Color,
    pub foreground: Color,
    pub muted: Color,
    #[allow(dead_code)]
    pub cursor: Color,
    pub ansi16: [Color; 16],
}

const fn hex(rgb: u32) -> Color {
    Color {
        r: ((rgb >> 16) & 0xFF) as f32 / 255.0,
        g: ((rgb >> 8) & 0xFF) as f32 / 255.0,
        b: (rgb & 0xFF) as f32 / 255.0,
        a: 1.0,
    }
}

impl TerminalPalette {
    pub const fn for_theme(is_dark: bool) -> Self {
        if is_dark {
            Self {
                background: hex(0x121618),
                card_bg: hex(0x161b1e),
                card_header_bg: hex(0x1c2327),
                card_border: hex(0x283238),
                foreground: hex(0xe4ecef),
                muted: hex(0x8899a2),
                cursor: hex(0x7ce2c3),
                ansi16: [
                    hex(0x1d252a), // 0 black
                    hex(0xf2777a), // 1 red
                    hex(0x6fd4b2), // 2 green
                    hex(0xf0c674), // 3 yellow
                    hex(0x79b8ff), // 4 blue
                    hex(0xc997e6), // 5 magenta
                    hex(0x66d2db), // 6 cyan
                    hex(0xcfd9de), // 7 white
                    hex(0x667882), // 8 brightBlack
                    hex(0xff9699), // 9 brightRed
                    hex(0x95e8cc), // 10 brightGreen
                    hex(0xfae09e), // 11 brightYellow
                    hex(0xa3d0ff), // 12 brightBlue
                    hex(0xe0b8f5), // 13 brightMagenta
                    hex(0x8de6ed), // 14 brightCyan
                    hex(0xf4f8fa), // 15 brightWhite
                ],
            }
        } else {
            Self {
                background: hex(0xf8faf9),
                card_bg: hex(0xffffff),
                card_header_bg: hex(0xf2f5f3),
                card_border: hex(0xe2e8e4),
                foreground: hex(0x1c2421),
                muted: hex(0x5d6a64),
                cursor: hex(0x146c53),
                ansi16: [
                    hex(0x25302c), // 0 black
                    hex(0xb9382c), // 1 red
                    hex(0x146c53), // 2 green
                    hex(0x946200), // 3 yellow
                    hex(0x1f5f9e), // 4 blue
                    hex(0x7a3e8f), // 5 magenta
                    hex(0x0f6f7c), // 6 cyan
                    hex(0x5d6a64), // 7 white
                    hex(0x6b7a73), // 8 brightBlack
                    hex(0xd14334), // 9 brightRed
                    hex(0x1c8566), // 10 brightGreen
                    hex(0xb37400), // 11 brightYellow
                    hex(0x2c75bd), // 12 brightBlue
                    hex(0x9452ab), // 13 brightMagenta
                    hex(0x148896), // 14 brightCyan
                    hex(0x1c2421), // 15 brightWhite
                ],
            }
        }
    }

    pub fn resolve(&self, color: AnsiColor, is_dark: bool, dim: bool) -> Color {
        let mut c = match color {
            AnsiColor::Indexed(idx) if idx < 16 => {
                // Keep black/white legible against the current terminal surface
                if idx == 0 && is_dark {
                    self.ansi16[8]
                } else if idx == 7 && !is_dark {
                    self.foreground
                } else {
                    self.ansi16[idx as usize]
                }
            }
            AnsiColor::Indexed(idx) if idx < 232 => {
                let n = idx - 16;
                let r = n / 36;
                let g = (n % 36) / 6;
                let b = n % 6;
                let scale = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
                Color::from_rgb8(scale(r), scale(g), scale(b))
            }
            AnsiColor::Indexed(idx) => {
                let v = 8 + (idx - 232) * 10;
                Color::from_rgb8(v, v, v)
            }
            AnsiColor::Rgb(r, g, b) => Color::from_rgb8(r, g, b),
        };
        if dim {
            c.a *= 0.72;
        }
        c
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct SgrState {
    fg: Option<AnsiColor>,
    bold: bool,
    dim: bool,
    italic: bool,
    underline: bool,
    strike: bool,
}

impl SgrState {
    fn apply_params(&mut self, params: &str) {
        if params.is_empty() {
            *self = Self::default();
            return;
        }
        let nums: Vec<u16> = params
            .split(';')
            .map(|s| s.trim().parse::<u16>().unwrap_or(0))
            .collect();
        let mut i = 0;
        while i < nums.len() {
            match nums[i] {
                0 => *self = Self::default(),
                1 => self.bold = true,
                2 => self.dim = true,
                3 => self.italic = true,
                4 => self.underline = true,
                9 => self.strike = true,
                22 => {
                    self.bold = false;
                    self.dim = false;
                }
                23 => self.italic = false,
                24 => self.underline = false,
                29 => self.strike = false,
                30..=37 => self.fg = Some(AnsiColor::Indexed((nums[i] - 30) as u8)),
                39 => self.fg = None,
                90..=97 => self.fg = Some(AnsiColor::Indexed((nums[i] - 90 + 8) as u8)),
                38 => {
                    if i + 2 < nums.len() && nums[i + 1] == 5 {
                        self.fg = Some(AnsiColor::Indexed(nums[i + 2].min(255) as u8));
                        i += 2;
                    } else if i + 4 < nums.len() && nums[i + 1] == 2 {
                        self.fg = Some(AnsiColor::Rgb(
                            nums[i + 2].min(255) as u8,
                            nums[i + 3].min(255) as u8,
                            nums[i + 4].min(255) as u8,
                        ));
                        i += 4;
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
}

fn push_span(line: &mut Vec<AnsiSpan>, state: SgrState, buf: &mut String) {
    if buf.is_empty() {
        return;
    }
    let text = std::mem::take(buf);
    if let Some(last) = line.last_mut()
        && last.fg == state.fg
        && last.bold == state.bold
        && last.dim == state.dim
        && last.italic == state.italic
        && last.underline == state.underline
        && last.strike == state.strike
    {
        last.text.push_str(&text);
        return;
    }
    line.push(AnsiSpan {
        text,
        fg: state.fg,
        bold: state.bold,
        dim: state.dim,
        italic: state.italic,
        underline: state.underline,
        strike: state.strike,
    });
}

/// Parse raw terminal output (preserving SGR colors and handling `\r` progress redraws)
/// into lines of styled spans.
pub fn parse_ansi_lines(raw: &str) -> Vec<Vec<AnsiSpan>> {
    let mut lines: Vec<Vec<AnsiSpan>> = Vec::new();
    let mut cur_line: Vec<AnsiSpan> = Vec::new();
    let mut state = SgrState::default();
    let mut buf = String::new();

    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\x1b' => {
                push_span(&mut cur_line, state, &mut buf);
                match chars.peek().copied() {
                    Some('[') => {
                        chars.next();
                        let mut params = String::new();
                        let mut final_byte = '\0';
                        for c in chars.by_ref() {
                            if ('@'..='~').contains(&c) {
                                final_byte = c;
                                break;
                            }
                            if ('0'..='9').contains(&c) || c == ';' || c == ':' {
                                params.push(c);
                            }
                        }
                        if final_byte == 'm' {
                            state.apply_params(&params.replace(':', ";"));
                        } else if final_byte == 'K' && params.is_empty() {
                            // Erase to end of line on progress redraws
                        }
                    }
                    Some(']') => {
                        // OSC sequence: consume until BEL or ESC \
                        chars.next();
                        while let Some(c) = chars.next() {
                            if c == '\x07' {
                                break;
                            }
                            if c == '\x1b' && chars.peek() == Some(&'\\') {
                                chars.next();
                                break;
                            }
                        }
                    }
                    Some(_) => {
                        chars.next();
                    }
                    None => {}
                }
            }
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                    push_span(&mut cur_line, state, &mut buf);
                    lines.push(std::mem::take(&mut cur_line));
                } else {
                    // Carriage-return overwrite (e.g., download progress bar)
                    buf.clear();
                    cur_line.clear();
                }
            }
            '\n' => {
                push_span(&mut cur_line, state, &mut buf);
                lines.push(std::mem::take(&mut cur_line));
            }
            '\t' => buf.push_str("    "),
            c if c.is_control() => {}
            c => buf.push(c),
        }
    }
    push_span(&mut cur_line, state, &mut buf);
    if !cur_line.is_empty() || lines.is_empty() {
        lines.push(cur_line);
    }
    while lines.len() > 1 && lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines
}

const QA_SENTINEL: &str = "__QA_OMZ_STATE__:";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OmzShellMeta {
    pub exit_code: i32,
    pub cwd: String,
    pub git_branch: Option<String>,
    pub git_dirty: bool,
}

/// Wrap a user SSH command so that (a) colored `ls`/`grep` work seamlessly when Oh My Zsh mode is on,
/// and (b) `cd` / working directory + git branch + dirty state persist cleanly across commands
/// without touching any remote config file.
pub fn wrap_omz_remote_command(command: &str, omz_active: bool) -> String {
    let color_setup = if omz_active {
        "export CLICOLOR_FORCE=1 FORCE_COLOR=1 TERM=xterm-256color; \
         shopt -s expand_aliases 2>/dev/null || true; \
         alias ls='ls --color=always' ll='ls -alF --color=always' grep='grep --color=always'; "
    } else {
        ""
    };
    format!(
        "{color_setup}{command}\n\
         __qa_rc=$?\n\
         __qa_pwd=$(pwd 2>/dev/null || echo \"~\")\n\
         __qa_br=$(git rev-parse --abbrev-ref HEAD 2>/dev/null || true)\n\
         __qa_dirty=0\n\
         if [ -n \"$__qa_br\" ]; then git diff --quiet 2>/dev/null && git diff --cached --quiet 2>/dev/null || __qa_dirty=1; fi\n\
         printf '\\n{QA_SENTINEL}%d|%s|%s|%d\\n' \"$__qa_rc\" \"$__qa_pwd\" \"$__qa_br\" \"$__qa_dirty\"\n\
         exit $__qa_rc"
    )
}

/// Strip the trailing `__QA_OMZ_STATE__` sentinel line from stdout and return `(clean_stdout, meta)`.
pub fn extract_omz_state_sentinel(stdout: &str) -> (String, Option<OmzShellMeta>) {
    let Some(idx) = stdout.rfind(QA_SENTINEL) else {
        return (stdout.to_owned(), None);
    };
    let tail = &stdout[idx + QA_SENTINEL.len()..];
    let first_line = tail.lines().next().unwrap_or("").trim();
    let parts: Vec<&str> = first_line.split('|').collect();
    if parts.len() < 4 {
        return (stdout.to_owned(), None);
    }
    let exit_code = parts[0].trim().parse::<i32>().unwrap_or(0);
    let cwd = parts[1].trim().to_owned();
    let branch = parts[2].trim();
    let git_branch = (!branch.is_empty()).then(|| branch.to_owned());
    let git_dirty = parts[3].trim() == "1";

    let cleaned = stdout[..idx].trim_end_matches(['\r', '\n']).to_owned();
    (
        cleaned,
        Some(OmzShellMeta {
            exit_code,
            cwd,
            git_branch,
            git_dirty,
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_16_256_and_truecolor_ansi_sgr_spans() {
        let raw = "\x1b[1;32m➜\x1b[0m \x1b[38;5;39m/opt/rag-go\x1b[0m \x1b[38;2;240;198;116m✗\x1b[0m\nplain";
        let lines = parse_ansi_lines(raw);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0][0].text, "➜");
        assert!(lines[0][0].bold);
        assert_eq!(lines[0][0].fg, Some(AnsiColor::Indexed(2)));
        assert_eq!(lines[0][2].text, "/opt/rag-go");
        assert_eq!(lines[0][2].fg, Some(AnsiColor::Indexed(39)));
        assert_eq!(lines[0][4].text, "✗");
        assert_eq!(lines[0][4].fg, Some(AnsiColor::Rgb(240, 198, 116)));
        assert_eq!(lines[1][0].text, "plain");
        assert_eq!(lines[1][0].fg, None);
    }

    #[test]
    fn handles_carriage_return_progress_overwrite() {
        let lines = parse_ansi_lines("loading 10%\rloading 100%\ndone");
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0][0].text, "loading 100%");
        assert_eq!(lines[1][0].text, "done");
    }

    #[test]
    fn extracts_omz_state_sentinel_cleanly() {
        let raw = "\x1b[1;34mbin\x1b[0m  run-linux.sh\n__QA_OMZ_STATE__:0|/opt/rag-go|main|1\n";
        let (clean, meta) = extract_omz_state_sentinel(raw);
        assert_eq!(clean, "\x1b[1;34mbin\x1b[0m  run-linux.sh");
        let meta = meta.expect("sentinel parsed");
        assert_eq!(meta.exit_code, 0);
        assert_eq!(meta.cwd, "/opt/rag-go");
        assert_eq!(meta.git_branch.as_deref(), Some("main"));
        assert!(meta.git_dirty);
    }
}

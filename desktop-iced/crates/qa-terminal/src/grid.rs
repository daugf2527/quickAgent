//! Streaming VT100 / ANSI / xterm-256color / TrueColor terminal grid emulator
//! with scrollback ring buffer and alternate screen support.

use std::collections::VecDeque;

pub const MAX_SCROLLBACK: usize = 5000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermColor {
    Indexed(u8),
    Rgb(u8, u8, u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellStyle {
    pub fg: Option<TermColor>,
    pub bg: Option<TermColor>,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub inverse: bool,
}

impl Default for CellStyle {
    fn default() -> Self {
        Self {
            fg: None,
            bg: None,
            bold: false,
            dim: false,
            italic: false,
            underline: false,
            inverse: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TermCell {
    pub ch: char,
    pub style: CellStyle,
    /// True if this cell is the trailing continuation cell of a 2-column CJK/wide character.
    pub wide_cont: bool,
}

impl Default for TermCell {
    fn default() -> Self {
        Self {
            ch: ' ',
            style: CellStyle::default(),
            wide_cont: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParseState {
    Ground,
    Escape,
    Csi,
    Osc,
    OscEsc,
    Charset,
}

#[derive(Debug, Clone)]
pub struct TerminalGrid {
    pub rows: usize,
    pub cols: usize,
    pub cursor_row: usize,
    pub cursor_col: usize,
    pub cursor_visible: bool,
    pub title: String,
    pub scroll_offset: usize,
    cells: Vec<Vec<TermCell>>,
    scrollback: VecDeque<Vec<TermCell>>,
    alt_cells: Option<Vec<Vec<TermCell>>>,
    alt_cursor: (usize, usize),
    saved_cursor: (usize, usize),
    scroll_top: usize,
    scroll_bottom: usize,
    style: CellStyle,
    state: ParseState,
    csi_buf: String,
    osc_buf: String,
    utf8_buf: Vec<u8>,
    version: u64,
}

impl TerminalGrid {
    pub fn new(rows: usize, cols: usize) -> Self {
        let rows = rows.max(4);
        let cols = cols.max(16);
        let cells = vec![vec![TermCell::default(); cols]; rows];
        Self {
            rows,
            cols,
            cursor_row: 0,
            cursor_col: 0,
            cursor_visible: true,
            title: String::new(),
            scroll_offset: 0,
            cells,
            scrollback: VecDeque::new(),
            alt_cells: None,
            alt_cursor: (0, 0),
            saved_cursor: (0, 0),
            scroll_top: 0,
            scroll_bottom: rows - 1,
            style: CellStyle::default(),
            state: ParseState::Ground,
            csi_buf: String::new(),
            osc_buf: String::new(),
            utf8_buf: Vec::new(),
            version: 1,
        }
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn scrollback_len(&self) -> usize {
        if self.alt_cells.is_some() {
            0
        } else {
            self.scrollback.len()
        }
    }

    pub fn total_rows(&self) -> usize {
        self.scrollback_len() + self.rows
    }

    pub fn visible_row(&self, screen_row: usize) -> Option<&[TermCell]> {
        let sb_len = self.scrollback_len();
        let offset = self.scroll_offset.min(sb_len);
        let top_abs = sb_len - offset;
        let abs = top_abs + screen_row;
        if abs < sb_len {
            self.scrollback.get(abs).map(Vec::as_slice)
        } else {
            self.cells.get(abs - sb_len).map(Vec::as_slice)
        }
    }

    pub fn clear_scrollback_and_screen(&mut self) {
        self.scrollback.clear();
        for row in &mut self.cells {
            row.fill(TermCell::default());
        }
        self.cursor_row = 0;
        self.cursor_col = 0;
        self.scroll_offset = 0;
        self.version = self.version.wrapping_add(1);
    }

    pub fn resize(&mut self, new_rows: usize, new_cols: usize) {
        let new_rows = new_rows.max(4);
        let new_cols = new_cols.max(16);
        if new_rows == self.rows && new_cols == self.cols {
            return;
        }
        for row in &mut self.cells {
            row.resize(new_cols, TermCell::default());
        }
        if new_rows > self.rows {
            for _ in self.rows..new_rows {
                self.cells.push(vec![TermCell::default(); new_cols]);
            }
        } else {
            // Preserve top lines into scrollback if shrinking above cursor
            while self.cells.len() > new_rows {
                if self.cursor_row >= new_rows && self.alt_cells.is_none() {
                    let top = self.cells.remove(0);
                    self.push_scrollback(top);
                    self.cursor_row = self.cursor_row.saturating_sub(1);
                } else {
                    self.cells.pop();
                }
            }
        }
        self.rows = new_rows;
        self.cols = new_cols;
        self.scroll_top = 0;
        self.scroll_bottom = new_rows - 1;
        self.cursor_row = self.cursor_row.min(new_rows - 1);
        self.cursor_col = self.cursor_col.min(new_cols - 1);
        self.version = self.version.wrapping_add(1);
    }

    pub fn scroll_by(&mut self, delta_lines: i32) {
        let max_off = self.scrollback_len();
        let next = (self.scroll_offset as isize + delta_lines as isize)
            .clamp(0, max_off as isize) as usize;
        if next != self.scroll_offset {
            self.scroll_offset = next;
            self.version = self.version.wrapping_add(1);
        }
    }

    /// Feed raw bytes from PTY or SSH channel into the VT100 emulator.
    pub fn process_bytes(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.scroll_offset = 0;
        for &b in bytes {
            self.process_byte(b);
        }
        self.version = self.version.wrapping_add(1);
    }

    /// Extract plain text of visible screen lines (useful for copy & tests).
    pub fn visible_text(&self) -> String {
        let mut out = Vec::with_capacity(self.rows);
        for r in 0..self.rows {
            if let Some(row) = self.visible_row(r) {
                let s: String = row
                    .iter()
                    .filter(|c| !c.wide_cont)
                    .map(|c| c.ch)
                    .collect();
                out.push(s.trim_end().to_owned());
            }
        }
        while out.last().is_some_and(|s| s.is_empty()) {
            out.pop();
        }
        out.join("\n")
    }

    fn process_byte(&mut self, b: u8) {
        match self.state {
            ParseState::Ground => {
                if !self.utf8_buf.is_empty() {
                    if (b & 0b1100_0000) == 0b1000_0000 {
                        self.utf8_buf.push(b);
                        if let Ok(s) = std::str::from_utf8(&self.utf8_buf) {
                            let chars: Vec<char> = s.chars().collect();
                            self.utf8_buf.clear();
                            for ch in chars {
                                self.put_char(ch);
                            }
                        } else if self.utf8_buf.len() >= 4 {
                            self.utf8_buf.clear();
                        }
                        return;
                    } else {
                        self.utf8_buf.clear();
                    }
                }
                match b {
                    0x1b => self.state = ParseState::Escape,
                    b'\r' => self.cursor_col = 0,
                    b'\n' | 0x0b | 0x0c => self.line_feed(),
                    0x08 => self.cursor_col = self.cursor_col.saturating_sub(1),
                    b'\t' => {
                        let next = ((self.cursor_col / 8) + 1) * 8;
                        self.cursor_col = next.min(self.cols - 1);
                    }
                    0x07 | 0x00 => {}
                    0x20..=0x7e => self.put_char(b as char),
                    0x80..=0xff => {
                        self.utf8_buf.clear();
                        self.utf8_buf.push(b);
                    }
                    _ => {}
                }
            }
            ParseState::Escape => match b {
                b'[' => {
                    self.csi_buf.clear();
                    self.state = ParseState::Csi;
                }
                b']' => {
                    self.osc_buf.clear();
                    self.state = ParseState::Osc;
                }
                b'(' | b')' | b'*' | b'+' => self.state = ParseState::Charset,
                b'7' => {
                    self.saved_cursor = (self.cursor_row, self.cursor_col);
                    self.state = ParseState::Ground;
                }
                b'8' => {
                    self.cursor_row = self.saved_cursor.0.min(self.rows - 1);
                    self.cursor_col = self.saved_cursor.1.min(self.cols - 1);
                    self.state = ParseState::Ground;
                }
                b'M' => {
                    self.reverse_index();
                    self.state = ParseState::Ground;
                }
                b'c' => {
                    self.clear_scrollback_and_screen();
                    self.style = CellStyle::default();
                    self.state = ParseState::Ground;
                }
                _ => self.state = ParseState::Ground,
            },
            ParseState::Charset => {
                self.state = ParseState::Ground;
            }
            ParseState::Csi => {
                if (0x40..=0x7e).contains(&b) {
                    let params = std::mem::take(&mut self.csi_buf);
                    self.execute_csi(&params, b as char);
                    self.state = ParseState::Ground;
                } else if self.csi_buf.len() < 128 {
                    self.csi_buf.push(b as char);
                }
            }
            ParseState::Osc => match b {
                0x07 => {
                    self.finish_osc();
                    self.state = ParseState::Ground;
                }
                0x1b => self.state = ParseState::OscEsc,
                _ if self.osc_buf.len() < 512 => self.osc_buf.push(b as char),
                _ => {}
            },
            ParseState::OscEsc => {
                if b == b'\\' {
                    self.finish_osc();
                }
                self.state = ParseState::Ground;
            }
        }
    }

    fn finish_osc(&mut self) {
        let raw = std::mem::take(&mut self.osc_buf);
        if let Some((code, val)) = raw.split_once(';')
            && matches!(code, "0" | "2")
        {
            self.title = val.trim().to_owned();
        }
    }

    fn put_char(&mut self, ch: char) {
        let wide = is_wide_char(ch);
        let width = if wide { 2 } else { 1 };
        if self.cursor_col + width > self.cols {
            self.cursor_col = 0;
            self.line_feed();
        }
        let r = self.cursor_row.min(self.rows - 1);
        let c = self.cursor_col.min(self.cols - 1);
        self.cells[r][c] = TermCell {
            ch,
            style: self.style,
            wide_cont: false,
        };
        if wide && c + 1 < self.cols {
            self.cells[r][c + 1] = TermCell {
                ch: ' ',
                style: self.style,
                wide_cont: true,
            };
        }
        self.cursor_col = (c + width).min(self.cols);
    }

    fn line_feed(&mut self) {
        if self.cursor_row == self.scroll_bottom {
            self.scroll_up(1);
        } else if self.cursor_row + 1 < self.rows {
            self.cursor_row += 1;
        }
    }

    fn reverse_index(&mut self) {
        if self.cursor_row == self.scroll_top {
            self.scroll_down(1);
        } else {
            self.cursor_row = self.cursor_row.saturating_sub(1);
        }
    }

    fn scroll_up(&mut self, count: usize) {
        let top = self.scroll_top.min(self.rows - 1);
        let bottom = self.scroll_bottom.min(self.rows - 1);
        if top > bottom {
            return;
        }
        for _ in 0..count {
            let removed = self.cells.remove(top);
            if top == 0 && self.alt_cells.is_none() {
                self.push_scrollback(removed);
            }
            self.cells.insert(bottom, vec![TermCell::default(); self.cols]);
        }
    }

    fn scroll_down(&mut self, count: usize) {
        let top = self.scroll_top.min(self.rows - 1);
        let bottom = self.scroll_bottom.min(self.rows - 1);
        if top > bottom {
            return;
        }
        for _ in 0..count {
            self.cells.remove(bottom);
            self.cells.insert(top, vec![TermCell::default(); self.cols]);
        }
    }

    fn push_scrollback(&mut self, row: Vec<TermCell>) {
        self.scrollback.push_back(row);
        while self.scrollback.len() > MAX_SCROLLBACK {
            self.scrollback.pop_front();
        }
    }

    fn execute_csi(&mut self, raw: &str, final_ch: char) {
        let private = raw.starts_with('?');
        let cleaned = raw.trim_start_matches(['?', '>', '!']);
        let params: Vec<usize> = if cleaned.is_empty() {
            Vec::new()
        } else {
            cleaned
                .split(';')
                .map(|s| s.parse::<usize>().unwrap_or(0))
                .collect()
        };
        let p1 = |default: usize| params.first().copied().filter(|&v| v > 0).unwrap_or(default);
        let p1_zero = || params.first().copied().unwrap_or(0);

        if private {
            match final_ch {
                'h' | 'l' => {
                    let enable = final_ch == 'h';
                    for &mode in &params {
                        match mode {
                            25 => self.cursor_visible = enable,
                            1049 | 1047 | 47 => {
                                if enable && self.alt_cells.is_none() {
                                    let prev = std::mem::replace(
                                        &mut self.cells,
                                        vec![vec![TermCell::default(); self.cols]; self.rows],
                                    );
                                    self.alt_cells = Some(prev);
                                    self.alt_cursor = (self.cursor_row, self.cursor_col);
                                    self.cursor_row = 0;
                                    self.cursor_col = 0;
                                } else if !enable
                                    && let Some(main) = self.alt_cells.take()
                                {
                                    self.cells = main;
                                    self.cursor_row = self.alt_cursor.0.min(self.rows - 1);
                                    self.cursor_col = self.alt_cursor.1.min(self.cols - 1);
                                }
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
            return;
        }

        match final_ch {
            'A' => self.cursor_row = self.cursor_row.saturating_sub(p1(1)),
            'B' => self.cursor_row = (self.cursor_row + p1(1)).min(self.rows - 1),
            'C' => self.cursor_col = (self.cursor_col + p1(1)).min(self.cols - 1),
            'D' => self.cursor_col = self.cursor_col.saturating_sub(p1(1)),
            'E' => {
                self.cursor_row = (self.cursor_row + p1(1)).min(self.rows - 1);
                self.cursor_col = 0;
            }
            'F' => {
                self.cursor_row = self.cursor_row.saturating_sub(p1(1));
                self.cursor_col = 0;
            }
            'G' => self.cursor_col = p1(1).saturating_sub(1).min(self.cols - 1),
            'd' => self.cursor_row = p1(1).saturating_sub(1).min(self.rows - 1),
            'H' | 'f' => {
                let r = params.first().copied().filter(|&v| v > 0).unwrap_or(1) - 1;
                let c = params.get(1).copied().filter(|&v| v > 0).unwrap_or(1) - 1;
                self.cursor_row = r.min(self.rows - 1);
                self.cursor_col = c.min(self.cols - 1);
            }
            'J' => {
                let mode = p1_zero();
                match mode {
                    0 => {
                        for c in self.cursor_col.min(self.cols)..self.cols {
                            self.cells[self.cursor_row][c] = TermCell::default();
                        }
                        for r in (self.cursor_row + 1)..self.rows {
                            self.cells[r].fill(TermCell::default());
                        }
                    }
                    1 => {
                        for r in 0..self.cursor_row {
                            self.cells[r].fill(TermCell::default());
                        }
                        for c in 0..=self.cursor_col.min(self.cols - 1) {
                            self.cells[self.cursor_row][c] = TermCell::default();
                        }
                    }
                    2 | 3 => {
                        for r in 0..self.rows {
                            self.cells[r].fill(TermCell::default());
                        }
                        if mode == 3 {
                            self.scrollback.clear();
                        }
                    }
                    _ => {}
                }
            }
            'K' => {
                let mode = p1_zero();
                let r = self.cursor_row.min(self.rows - 1);
                match mode {
                    0 => {
                        for c in self.cursor_col.min(self.cols)..self.cols {
                            self.cells[r][c] = TermCell::default();
                        }
                    }
                    1 => {
                        for c in 0..=self.cursor_col.min(self.cols - 1) {
                            self.cells[r][c] = TermCell::default();
                        }
                    }
                    2 => self.cells[r].fill(TermCell::default()),
                    _ => {}
                }
            }
            'L' => {
                let n = p1(1).min(self.rows);
                for _ in 0..n {
                    if self.cursor_row <= self.scroll_bottom {
                        self.cells.remove(self.scroll_bottom);
                        self.cells
                            .insert(self.cursor_row, vec![TermCell::default(); self.cols]);
                    }
                }
            }
            'M' => {
                let n = p1(1).min(self.rows);
                for _ in 0..n {
                    if self.cursor_row <= self.scroll_bottom {
                        self.cells.remove(self.cursor_row);
                        self.cells
                            .insert(self.scroll_bottom, vec![TermCell::default(); self.cols]);
                    }
                }
            }
            'P' => {
                let n = p1(1).min(self.cols);
                let r = self.cursor_row;
                let c = self.cursor_col.min(self.cols - 1);
                for _ in 0..n {
                    if c < self.cells[r].len() {
                        self.cells[r].remove(c);
                        self.cells[r].push(TermCell::default());
                    }
                }
            }
            '@' => {
                let n = p1(1).min(self.cols);
                let r = self.cursor_row;
                let c = self.cursor_col.min(self.cols - 1);
                for _ in 0..n {
                    self.cells[r].insert(c, TermCell::default());
                    self.cells[r].truncate(self.cols);
                }
            }
            'X' => {
                let n = p1(1);
                let r = self.cursor_row;
                let start = self.cursor_col.min(self.cols);
                let end = (start + n).min(self.cols);
                for c in start..end {
                    self.cells[r][c] = TermCell::default();
                }
            }
            'S' => self.scroll_up(p1(1)),
            'T' => self.scroll_down(p1(1)),
            'r' => {
                let top = params.first().copied().filter(|&v| v > 0).unwrap_or(1) - 1;
                let bot = params
                    .get(1)
                    .copied()
                    .filter(|&v| v > 0)
                    .unwrap_or(self.rows)
                    - 1;
                if top < bot && bot < self.rows {
                    self.scroll_top = top;
                    self.scroll_bottom = bot;
                }
                self.cursor_row = 0;
                self.cursor_col = 0;
            }
            's' => self.saved_cursor = (self.cursor_row, self.cursor_col),
            'u' => {
                self.cursor_row = self.saved_cursor.0.min(self.rows - 1);
                self.cursor_col = self.saved_cursor.1.min(self.cols - 1);
            }
            'm' => self.apply_sgr(&params),
            _ => {}
        }
    }

    fn apply_sgr(&mut self, params: &[usize]) {
        if params.is_empty() {
            self.style = CellStyle::default();
            return;
        }
        let mut i = 0usize;
        while i < params.len() {
            match params[i] {
                0 => self.style = CellStyle::default(),
                1 => self.style.bold = true,
                2 => self.style.dim = true,
                3 => self.style.italic = true,
                4 => self.style.underline = true,
                7 => self.style.inverse = true,
                22 => {
                    self.style.bold = false;
                    self.style.dim = false;
                }
                23 => self.style.italic = false,
                24 => self.style.underline = false,
                27 => self.style.inverse = false,
                30..=37 => self.style.fg = Some(TermColor::Indexed((params[i] - 30) as u8)),
                39 => self.style.fg = None,
                40..=47 => self.style.bg = Some(TermColor::Indexed((params[i] - 40) as u8)),
                49 => self.style.bg = None,
                90..=97 => self.style.fg = Some(TermColor::Indexed((params[i] - 90 + 8) as u8)),
                100..=107 => self.style.bg = Some(TermColor::Indexed((params[i] - 100 + 8) as u8)),
                38 | 48 => {
                    let is_fg = params[i] == 38;
                    if let Some(&mode) = params.get(i + 1) {
                        if mode == 5 && let Some(&idx) = params.get(i + 2) {
                            let c = Some(TermColor::Indexed(idx.min(255) as u8));
                            if is_fg { self.style.fg = c } else { self.style.bg = c }
                            i += 2;
                        } else if mode == 2
                            && let (Some(&r), Some(&g), Some(&b)) =
                                (params.get(i + 2), params.get(i + 3), params.get(i + 4))
                        {
                            let c = Some(TermColor::Rgb(
                                r.min(255) as u8,
                                g.min(255) as u8,
                                b.min(255) as u8,
                            ));
                            if is_fg { self.style.fg = c } else { self.style.bg = c }
                            i += 4;
                        }
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
}

fn is_wide_char(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x1100..=0x115F
            | 0x2E80..=0x303E
            | 0x3041..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE6F
            | 0xFF01..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1FAFF
    )
}

use crate::{
    codec::{ensure_text, set_width},
    formula::{RefEdit, recalculate, rewrite},
    model::{COLS, Cell, Coord, MAX_SELECTION, ROWS, Range, Sheet, Style, Workbook, validate_name},
};
use anyhow::{Result, bail, ensure};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum Input {
    Text(String),
    Number(f64),
    Bool(bool),
    Blank,
}
impl Input {
    fn raw(self) -> String {
        match self {
            Self::Text(s) => s,
            Self::Number(n) => n.to_string(),
            Self::Bool(b) => if b { "TRUE" } else { "FALSE" }.into(),
            Self::Blank => String::new(),
        }
    }
}

pub fn write_cells(
    wb: &mut Workbook,
    sheet: &str,
    cells: BTreeMap<String, Input>,
) -> Result<Vec<String>> {
    let i = wb.sheet_index(sheet)?;
    ensure!(
        cells.len() as u64 <= MAX_SELECTION,
        "too many cells in one transaction"
    );
    let values = cells
        .into_iter()
        .map(|(a, v)| {
            let a = Coord::parse(&a)?.a1();
            let raw = v.raw();
            ensure_text(&raw)?;
            Ok((a, raw))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut changed = Vec::new();
    for (a, raw) in values {
        let old = wb.sheets[i].cells.get(&a);
        let mut c = Cell::from_raw(raw);
        if let Some(old) = old {
            c.style = old.style.clone();
            c.origin = old.origin.clone();
        }
        if !c.raw.is_empty() || old.is_some() {
            wb.sheets[i].cells.insert(a.clone(), c);
        }
        changed.push(a);
    }
    changed.sort_unstable();
    changed.dedup();
    recalculate(wb);
    Ok(changed)
}

// Distinguish an omitted property from an explicit reset to null.
fn nullable<'de, D, T>(decoder: D) -> std::result::Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(decoder).map(Some)
}
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct StylePatch {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    #[serde(deserialize_with = "nullable")]
    pub color: Option<Option<String>>,
    #[serde(deserialize_with = "nullable")]
    pub fill: Option<Option<String>>,
    #[serde(deserialize_with = "nullable")]
    pub align: Option<Option<String>>,
    #[serde(deserialize_with = "nullable")]
    pub number_format: Option<Option<String>>,
}
impl StylePatch {
    fn validate(&self) -> Result<()> {
        for color in [&self.color, &self.fill].into_iter().flatten().flatten() {
            ensure!(
                color.len() == 7
                    && color.starts_with('#')
                    && color.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit),
                "expected #RRGGBB color"
            );
        }
        if let Some(Some(a)) = &self.align {
            ensure!(
                matches!(a.as_str(), "left" | "center" | "right"),
                "invalid alignment"
            );
        }
        if let Some(Some(f)) = &self.number_format {
            ensure!(f.len() <= 255, "number format too long");
            ensure_text(f)?;
        }
        Ok(())
    }
    fn apply(&self, s: &mut Style) {
        if let Some(b) = self.bold {
            s.bold = b;
        }
        if let Some(b) = self.italic {
            s.italic = b;
        }
        if let Some(c) = &self.color {
            s.color = c.as_ref().map(|s| s.to_ascii_uppercase());
        }
        if let Some(c) = &self.fill {
            s.fill = c.as_ref().map(|s| s.to_ascii_uppercase());
        }
        if let Some(a) = &self.align {
            s.align = a.clone();
        }
        if let Some(f) = &self.number_format {
            s.number_format = f.clone().filter(|f| f != "General");
        }
    }
}
pub fn format_range(
    wb: &mut Workbook,
    sheet: &str,
    range: &str,
    style: &StylePatch,
    merge: Option<bool>,
) -> Result<()> {
    let i = wb.sheet_index(sheet)?;
    let range = Range::parse(range)?;
    style.validate()?;
    ensure!(
        range.size() <= MAX_SELECTION,
        "selection is too large to format"
    );
    let s = &mut wb.sheets[i];
    if let Some(merge) = merge {
        if merge {
            ensure!(range.size() > 1, "select more than one cell to merge");
            ensure!(
                !s.merges
                    .iter()
                    .filter_map(|m| Range::parse(m).ok())
                    .any(|m| m != range && m.overlaps(range)),
                "merge overlaps another merged area"
            );
            ensure!(
                !range
                    .iter()
                    .filter(|c| *c != range.start)
                    .any(|c| s.cells.get(&c.a1()).is_some_and(|c| !c.raw.is_empty())),
                "merge would hide non-empty cells"
            );
            if !s.merges.contains(&range.a1()) {
                s.merges.push(range.a1());
            }
        } else {
            s.merges
                .retain(|m| !Range::parse(m).is_ok_and(|m| m.overlaps(range)));
        }
    }
    if style.bold.is_some()
        || style.italic.is_some()
        || style.color.is_some()
        || style.fill.is_some()
        || style.align.is_some()
        || style.number_format.is_some()
    {
        for a in range.iter() {
            style.apply(&mut s.cells.entry(a.a1()).or_default().style);
        }
    }
    recalculate(wb);
    Ok(())
}

pub fn clear_formatting(wb: &mut Workbook, sheet: &str, range: &str) -> Result<()> {
    let i = wb.sheet_index(sheet)?;
    let range = Range::parse(range)?;
    ensure!(
        range.size() <= MAX_SELECTION,
        "selection is too large to clear formatting"
    );
    let s = &mut wb.sheets[i];
    for a in range.iter() {
        let key = a.a1();
        if let Some(cell) = s.cells.get_mut(&key) {
            cell.style = Default::default();
            if cell.raw.is_empty() && cell.formula.is_none() {
                s.cells.remove(&key);
            }
        }
    }
    recalculate(wb);
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum DimensionOp {
    InsertRows {
        at: u32,
        #[serde(default = "one")]
        count: u32,
    },
    DeleteRows {
        at: u32,
        #[serde(default = "one")]
        count: u32,
    },
    InsertColumns {
        at: u32,
        #[serde(default = "one")]
        count: u32,
    },
    DeleteColumns {
        at: u32,
        #[serde(default = "one")]
        count: u32,
    },
    SetWidth {
        column: u32,
        width: f64,
    },
    FreezeFirstRow {
        frozen: bool,
    },
}
fn one() -> u32 {
    1
}
fn rewrite_book(wb: &mut Workbook, target: &str, edit: RefEdit<'_>) {
    for s in &mut wb.sheets {
        for c in s.cells.values_mut() {
            if let Some(f) = &mut c.formula {
                let updated = rewrite(f, &s.name, target, edit);
                if updated != *f {
                    c.raw = format!("={updated}");
                    *f = updated;
                }
            }
        }
    }
}
fn moved_axis(p: u32, at: u32, count: u32, insert: bool) -> Option<u32> {
    if p < at {
        Some(p)
    } else if insert {
        Some(p + count)
    } else if p < at + count {
        None
    } else {
        Some(p - count)
    }
}
fn moved_merge(mut r: Range, rows: bool, at: u32, count: u32, insert: bool) -> Option<Range> {
    let (a, b) = if rows {
        (&mut r.start.row, &mut r.end.row)
    } else {
        (&mut r.start.col, &mut r.end.col)
    };
    if insert {
        *a = moved_axis(*a, at, count, true)?;
        *b = moved_axis(*b, at, count, true)?;
    } else {
        let end = at + count - 1;
        if *a >= at && *b <= end {
            return None;
        }
        *a = moved_axis(*a, at, count, false).unwrap_or(at);
        *b = moved_axis(*b, at, count, false).unwrap_or(at - 1);
    }
    (r.size() > 1).then_some(r)
}
pub fn manage_dimensions(wb: &mut Workbook, sheet: &str, op: DimensionOp) -> Result<()> {
    let i = wb.sheet_index(sheet)?;
    let (rows, insert, at, count) = match op {
        DimensionOp::InsertRows { at, count } => (true, true, at, count),
        DimensionOp::DeleteRows { at, count } => (true, false, at, count),
        DimensionOp::InsertColumns { at, count } => (false, true, at, count),
        DimensionOp::DeleteColumns { at, count } => (false, false, at, count),
        DimensionOp::SetWidth { column, width } => {
            return set_width(&mut wb.sheets[i], column, width);
        }
        DimensionOp::FreezeFirstRow { frozen } => {
            wb.sheets[i].frozen = frozen;
            return Ok(());
        }
    };
    let max = if rows { ROWS } else { COLS };
    ensure!(
        (1..=max).contains(&at) && (1..=max - at + 1).contains(&count),
        "invalid insert/delete range"
    );
    let axis = |c: Coord| if rows { c.row } else { c.col };
    let s = &wb.sheets[i];
    if insert {
        ensure!(
            !s.cells
                .keys()
                .filter_map(|a| Coord::parse(a).ok())
                .any(|a| axis(a) >= at && axis(a) > max - count),
            "would move cells beyond Excel limits"
        );
        ensure!(
            !s.merges
                .iter()
                .filter_map(|a| Range::parse(a).ok())
                .any(|r| axis(r.end) >= at && axis(r.end) > max - count),
            "would move merge beyond Excel limits"
        );
        ensure!(
            rows || !s.widths.keys().any(|&c| c >= at && c > max - count),
            "would move column beyond Excel limits"
        );
    }
    let name = s.name.clone();
    rewrite_book(
        wb,
        &name,
        RefEdit::Shift {
            rows,
            at,
            count,
            insert,
        },
    );
    let s = &mut wb.sheets[i];
    s.cells = std::mem::take(&mut s.cells)
        .into_iter()
        .filter_map(|(a, c)| {
            let mut p = Coord::parse(&a).ok()?;
            let n = moved_axis(axis(p), at, count, insert)?;
            if rows {
                p.row = n;
            } else {
                p.col = n;
            }
            Some((p.a1(), c))
        })
        .collect();
    s.merges = std::mem::take(&mut s.merges)
        .into_iter()
        .filter_map(|m| moved_merge(Range::parse(&m).ok()?, rows, at, count, insert).map(Range::a1))
        .collect();
    if !rows {
        s.widths = std::mem::take(&mut s.widths)
            .into_iter()
            .filter_map(|(c, w)| moved_axis(c, at, count, insert).map(|new| (new, w)))
            .collect();
    }
    recalculate(wb);
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum SheetOp {
    New { name: String },
    Rename { sheet: String, name: String },
    Copy { sheet: String, name: String },
    Delete { sheet: String },
}
pub fn manage_sheets(wb: &mut Workbook, op: SheetOp) -> Result<()> {
    let unique = |wb: &Workbook, name: &str, ignore: Option<usize>| {
        validate_name(name)?;
        ensure!(
            wb.sheet_index(name).ok().is_none_or(|i| Some(i) == ignore),
            "worksheet already exists"
        );
        Ok::<_, anyhow::Error>(())
    };
    match op {
        SheetOp::New { name } => {
            unique(wb, &name, None)?;
            wb.sheets.push(Sheet {
                name,
                ..Sheet::default()
            });
        }
        SheetOp::Rename { sheet, name } => {
            let i = wb.sheet_index(&sheet)?;
            unique(wb, &name, Some(i))?;
            let old = wb.sheets[i].name.clone();
            rewrite_book(wb, &old, RefEdit::Rename(&name));
            wb.sheets[i].name = name;
        }
        SheetOp::Copy { sheet, name } => {
            let i = wb.sheet_index(&sheet)?;
            unique(wb, &name, None)?;
            let mut s = wb.sheets[i].clone();
            s.name = name;
            wb.sheets.insert(i + 1, s);
        }
        SheetOp::Delete { sheet } => {
            if wb.sheets.len() <= 1 {
                bail!("cannot delete the last worksheet");
            }
            let i = wb.sheet_index(&sheet)?;
            let name = wb.sheets.remove(i).name;
            rewrite_book(wb, &name, RefEdit::DeleteSheet);
        }
    }
    recalculate(wb);
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    Write {
        sheet: String,
        cells: BTreeMap<String, Input>,
    },
    Format {
        sheet: String,
        range: String,
        #[serde(default)]
        style: StylePatch,
        merge: Option<bool>,
    },
    Dimensions {
        sheet: String,
        change: DimensionOp,
    },
    Sheets {
        change: SheetOp,
    },
}
pub fn apply(wb: &mut Workbook, op: Operation) -> Result<()> {
    match op {
        Operation::Write { sheet, cells } => write_cells(wb, &sheet, cells).map(|_| ()),
        Operation::Format {
            sheet,
            range,
            style,
            merge,
        } => format_range(wb, &sheet, &range, &style, merge),
        Operation::Dimensions { sheet, change } => manage_dimensions(wb, &sheet, change),
        Operation::Sheets { change } => manage_sheets(wb, change),
    }
}

/// Fill the top row of `range` down through all subsequent rows in `range`,
/// shifting relative cell references inside formulas just like Excel `Ctrl+D`.
pub fn fill_down(wb: &mut Workbook, sheet: &str, range: &str) -> Result<usize> {
    let i = wb.sheet_index(sheet)?;
    let r = Range::parse(range)?;
    ensure!(
        r.end.row > r.start.row,
        "fill_down requires at least 2 rows in range"
    );
    ensure!(r.size() <= MAX_SELECTION, "range exceeds selection limit");
    let mut filled = 0usize;
    for col in r.start.col..=r.end.col {
        let src_a1 = Coord {
            row: r.start.row,
            col,
        }
        .a1();
        let src = wb.sheets[i].cells.get(&src_a1).cloned();
        for row in (r.start.row + 1)..=r.end.row {
            let dst_a1 = Coord { row, col }.a1();
            let delta = (row - r.start.row) as i32;
            match &src {
                Some(cell) if !cell.raw.is_empty() => {
                    let next_raw = if let Some(f) = &cell.formula {
                        format!("={}", crate::formula::shift_relative(f, delta, 0))
                    } else {
                        cell.raw.clone()
                    };
                    let mut next_cell = Cell::from_raw(next_raw);
                    next_cell.style = cell.style.clone();
                    wb.sheets[i].cells.insert(dst_a1, next_cell);
                    filled += 1;
                }
                _ => {
                    if let Some(existing) = wb.sheets[i].cells.get_mut(&dst_a1) {
                        let style = existing.style.clone();
                        *existing = Cell::from_raw(String::new());
                        existing.style = style;
                        filled += 1;
                    }
                }
            }
        }
    }
    recalculate(wb);
    Ok(filled)
}

/// Sort data rows below `header_row` by column `col`, keeping header row and any bottom `=SUM(` total row fixed.
pub fn sort_sheet_by_column(
    wb: &mut Workbook,
    sheet: &str,
    col: u32,
    header_row: u32,
    ascending: bool,
) -> Result<usize> {
    let i = wb.sheet_index(sheet)?;
    ensure!((1..=COLS).contains(&col), "column out of range");
    let s = &mut wb.sheets[i];
    let mut max_r = 0u32;
    let mut max_c = 0u32;
    for (a1, c) in &s.cells {
        if !c.raw.is_empty()
            && let Ok(p) = Coord::parse(a1)
        {
            max_r = max_r.max(p.row);
            max_c = max_c.max(p.col);
        }
    }
    if max_r <= header_row {
        return Ok(0);
    }
    let start_row = header_row + 1;
    let mut end_row = max_r;
    if end_row > start_row {
        let has_sum = (1..=max_c).any(|c| {
            let a1 = Coord { row: end_row, col: c }.a1();
            s.cells
                .get(&a1)
                .and_then(|cell| cell.formula.as_deref())
                .is_some_and(|f| f.to_ascii_uppercase().contains("SUM("))
        });
        if has_sum {
            end_row -= 1;
        }
    }
    if end_row <= start_row {
        return Ok(0);
    }
    let mut rows_buf: Vec<(u32, Vec<(u32, Cell)>)> = Vec::new();
    for r in start_row..=end_row {
        let mut row_cells = Vec::new();
        for c in 1..=max_c {
            let a1 = Coord { row: r, col: c }.a1();
            if let Some(cell) = s.cells.remove(&a1) {
                row_cells.push((c, cell));
            }
        }
        rows_buf.push((r, row_cells));
    }
    let sort_key = |row: &[(u32, Cell)]| -> (u8, f64, String) {
        let Some((_, cell)) = row.iter().find(|(c, _)| *c == col) else {
            return (2, 0.0, String::new());
        };
        if cell.raw.is_empty() {
            return (2, 0.0, String::new());
        }
        match &cell.value {
            crate::model::Value::Number(n) if n.is_finite() => (0, *n, String::new()),
            _ => (1, 0.0, cell.display.to_lowercase()),
        }
    };
    rows_buf.sort_by(|a, b| {
        let ka = sort_key(&a.1);
        let kb = sort_key(&b.1);
        let ord = match (ka.0, kb.0) {
            (2, 2) => std::cmp::Ordering::Equal,
            (2, _) => std::cmp::Ordering::Greater,
            (_, 2) => std::cmp::Ordering::Less,
            (0, 0) => ka.1.partial_cmp(&kb.1).unwrap_or(std::cmp::Ordering::Equal),
            _ => ka.2.cmp(&kb.2),
        };
        if ascending { ord } else { ord.reverse() }
    });
    let count = rows_buf.len();
    for (idx, (orig_r, row_cells)) in rows_buf.into_iter().enumerate() {
        let new_r = start_row + idx as u32;
        let delta = new_r as i32 - orig_r as i32;
        for (c, mut cell) in row_cells {
            if delta != 0
                && let Some(f) = &cell.formula
            {
                let shifted = crate::formula::shift_relative(f, delta, 0);
                let style = cell.style.clone();
                let origin = cell.origin.clone();
                cell = Cell::from_raw(format!("={shifted}"));
                cell.style = style;
                cell.origin = origin;
            }
            s.cells.insert(Coord { row: new_r, col: c }.a1(), cell);
        }
    }
    recalculate(wb);
    Ok(count)
}

/// Literal search-and-replace across one worksheet or the entire workbook.
pub fn search_replace(
    wb: &mut Workbook,
    sheet: Option<&str>,
    query: &str,
    replacement: &str,
    case_sensitive: bool,
    dry_run: bool,
) -> Result<usize> {
    ensure!(!query.is_empty(), "query must not be empty");
    ensure_text(replacement)?;
    let filter = sheet.map(|s| wb.sheet_index(s)).transpose()?;
    let mut total_matches = 0usize;
    let needle_lower = query.to_lowercase();

    for (idx, s) in wb.sheets.iter_mut().enumerate() {
        if filter.is_some_and(|f| f != idx) {
            continue;
        }
        for cell in s.cells.values_mut() {
            if cell.raw.is_empty() {
                continue;
            }
            let hits = if case_sensitive {
                cell.raw.matches(query).count()
            } else {
                cell.raw.to_lowercase().matches(&needle_lower).count()
            };
            if hits == 0 {
                continue;
            }
            total_matches += hits;
            if !dry_run {
                let next_raw = if case_sensitive {
                    cell.raw.replace(query, replacement)
                } else {
                    replace_case_insensitive(&cell.raw, query, replacement)
                };
                let style = cell.style.clone();
                let origin = cell.origin.clone();
                *cell = Cell::from_raw(next_raw);
                cell.style = style;
                cell.origin = origin;
            }
        }
    }
    if !dry_run && total_matches > 0 {
        recalculate(wb);
    }
    Ok(total_matches)
}

fn replace_case_insensitive(haystack: &str, needle: &str, replacement: &str) -> String {
    let needle_chars: Vec<char> = needle.chars().flat_map(|c| c.to_lowercase()).collect();
    if needle_chars.is_empty() {
        return haystack.to_owned();
    }
    let mut folded: Vec<(char, usize, usize)> = Vec::new();
    for (byte_i, ch) in haystack.char_indices() {
        let byte_end = byte_i + ch.len_utf8();
        for lc in ch.to_lowercase() {
            folded.push((lc, byte_i, byte_end));
        }
    }
    let nlen = needle_chars.len();
    let mut out = String::with_capacity(haystack.len());
    let mut cursor = 0usize;
    let mut i = 0usize;
    while i + nlen <= folded.len() {
        if (0..nlen).all(|k| folded[i + k].0 == needle_chars[k]) {
            let start = folded[i].1;
            let end = folded[i + nlen - 1].2;
            out.push_str(&haystack[cursor..start]);
            out.push_str(replacement);
            cursor = end;
            i += nlen;
        } else {
            i += 1;
        }
    }
    out.push_str(&haystack[cursor..]);
    out
}

/// Auto-fit column widths on `sheet` based on cell display widths (CJK = 2 units, ASCII = 1 unit).
pub fn auto_fit_columns(
    wb: &mut Workbook,
    sheet: &str,
    columns: Option<&[u32]>,
) -> Result<Vec<(u32, f64)>> {
    let i = wb.sheet_index(sheet)?;
    let mut max_units: BTreeMap<u32, usize> = BTreeMap::new();
    for (a1, cell) in &wb.sheets[i].cells {
        if cell.display.is_empty() {
            continue;
        }
        let Ok(c) = Coord::parse(a1) else { continue };
        if let Some(cols) = columns
            && !cols.contains(&c.col)
        {
            continue;
        }
        let units: usize = cell
            .display
            .chars()
            .map(|ch| if ch.is_ascii() { 1 } else { 2 })
            .sum();
        let entry = max_units.entry(c.col).or_insert(0);
        *entry = (*entry).max(units);
    }
    let mut updated = Vec::new();
    for (col, units) in max_units {
        let width = ((units as f64) + 3.5).clamp(10.0, 44.0);
        set_width(&mut wb.sheets[i], col, width)?;
        updated.push((col, width));
    }
    Ok(updated)
}

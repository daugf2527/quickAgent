//! Extended Excel Studio handlers (format painter, decimal precision stepping,
//! column deduplication, gridlines/headers/wrap/formulas/conditional heatmap/zoom views).

use crate::QuickAgentApp;
use crate::state::{ExcelMessage, Message};
use excel_editor_engine::formula::recalculate;
use excel_editor_engine::model::{Cell, Coord, Value};
use iced::Task;
use std::collections::{BTreeMap, HashSet};

fn step_number_format_decimals(current: Option<&str>, delta: i8) -> String {
    let raw = current.unwrap_or("General").trim();
    let base = if raw.is_empty() || raw.eq_ignore_ascii_case("General") {
        "0.00"
    } else {
        raw
    };
    let is_percent = base.contains('%');
    let has_cny = base.contains('¥') || base.contains('￥');
    let has_usd = base.contains('$');
    let has_group = base.contains(",0") || base.contains(",#");
    let cur_digits = base
        .split_once('.')
        .map(|(_, suffix)| {
            suffix
                .chars()
                .take_while(|c| matches!(c, '0' | '#'))
                .count() as i8
        })
        .unwrap_or(0);
    let next_digits = (cur_digits + delta).clamp(0, 6) as usize;
    let prefix = if has_cny {
        "¥"
    } else if has_usd {
        "$"
    } else {
        ""
    };
    let int_part = if has_group { "#,##0" } else { "0" };
    let frac_part = if next_digits > 0 {
        format!(".{}", "0".repeat(next_digits))
    } else {
        String::new()
    };
    let suffix = if is_percent { "%" } else { "" };
    format!("{prefix}{int_part}{frac_part}{suffix}")
}

impl QuickAgentApp {
    pub(super) fn handle_excel_ext(&mut self, msg: ExcelMessage) -> Task<Message> {
        use ExcelMessage::*;
        match msg {
            ToggleFormatPainter => {
                let st = &mut self.state.excel_studio;
                if st.format_painter.is_some() {
                    st.format_painter = None;
                    st.notice = Some("已关闭格式刷".into());
                } else {
                    let style = st
                        .selected_cell()
                        .map(|c| c.style.clone())
                        .unwrap_or_default();
                    st.format_painter = Some(style);
                    st.notice = Some("格式刷已就绪：点击任意目标单元格即可套用格式".into());
                }
                Task::none()
            }
            AdjustDecimals(delta) => {
                let st = &mut self.state.excel_studio;
                let range = st.selection_range();
                st.push_undo();
                let active_sheet = st.active_sheet;
                if let Some(sheet) = st.workbook.sheets.get_mut(active_sheet) {
                    for r in range.start.row..=range.end.row {
                        for c in range.start.col..=range.end.col {
                            let a1 = Coord { row: r, col: c }.a1();
                            if let Some(cell) = sheet.cells.get_mut(&a1) {
                                let next_fmt = step_number_format_decimals(
                                    cell.style.number_format.as_deref(),
                                    delta,
                                );
                                cell.style.number_format = Some(next_fmt);
                                cell.display =
                                    cell.value.display(cell.style.number_format.as_deref());
                            }
                        }
                    }
                }
                recalculate(&mut st.workbook);
                st.dirty = true;
                st.notice = Some(if delta > 0 {
                    "已增加小数位数".into()
                } else {
                    "已减少小数位数".into()
                });
                Task::none()
            }
            DeduplicateColumn => {
                let st = &mut self.state.excel_studio;
                let col = st.selected.col;
                let active_sheet = st.active_sheet;
                let Some(sheet) = st.workbook.sheets.get(active_sheet) else {
                    return Task::none();
                };
                let max_row = sheet
                    .cells
                    .keys()
                    .filter_map(|k| Coord::parse(k).ok())
                    .map(|c| c.row)
                    .max()
                    .unwrap_or(1);
                if max_row <= 2 {
                    st.notice = Some("当前工作表数据行不足，无需去重".into());
                    return Task::none();
                }
                let mut seen = HashSet::<String>::new();
                let mut keep_rows = vec![1u32];
                let mut removed = 0usize;
                for r in 2..=max_row {
                    let a1 = Coord { row: r, col }.a1();
                    let key = sheet
                        .cells
                        .get(&a1)
                        .map(|c| c.display.trim().to_owned())
                        .unwrap_or_default();
                    if key.is_empty() || seen.insert(key) {
                        keep_rows.push(r);
                    } else {
                        removed += 1;
                    }
                }
                if removed == 0 {
                    st.notice = Some(format!("{} 列未发现重复项", Coord::column(col)));
                    return Task::none();
                }
                st.push_undo();
                if let Some(sheet) = st.workbook.sheets.get_mut(active_sheet) {
                    let row_map: BTreeMap<u32, u32> = keep_rows
                        .into_iter()
                        .enumerate()
                        .map(|(idx, old_r)| (old_r, idx as u32 + 1))
                        .collect();
                    let mut next_cells = BTreeMap::<String, Cell>::new();
                    for (k, cell) in std::mem::take(&mut sheet.cells) {
                        if let Ok(coord) = Coord::parse(&k)
                            && let Some(&new_r) = row_map.get(&coord.row)
                        {
                            let new_a1 = Coord {
                                row: new_r,
                                col: coord.col,
                            }
                            .a1();
                            next_cells.insert(new_a1, cell);
                        }
                    }
                    sheet.cells = next_cells;
                }
                recalculate(&mut st.workbook);
                st.dirty = true;
                st.sync_formula_input();
                st.notice = Some(format!(
                    "已按 {} 列去除 {removed} 条重复行",
                    Coord::column(col)
                ));
                Task::none()
            }
            ToggleGridlines => {
                self.state.excel_studio.show_gridlines = !self.state.excel_studio.show_gridlines;
                Task::none()
            }
            ToggleHeaders => {
                self.state.excel_studio.show_headers = !self.state.excel_studio.show_headers;
                Task::none()
            }
            ToggleWrapText => {
                let st = &mut self.state.excel_studio;
                st.wrap_text = !st.wrap_text;
                st.notice = Some(if st.wrap_text {
                    "已启用单元格自动换行".into()
                } else {
                    "已关闭单元格自动换行".into()
                });
                Task::none()
            }
            ToggleShowFormulas => {
                let st = &mut self.state.excel_studio;
                st.show_formulas = !st.show_formulas;
                st.notice = Some(if st.show_formulas {
                    "公式审核视图：直接显示单元格公式".into()
                } else {
                    "已切回计算结果视图".into()
                });
                Task::none()
            }
            ToggleCondHeatmap => {
                let st = &mut self.state.excel_studio;
                st.cond_format_heatmap = !st.cond_format_heatmap;
                st.notice = Some(if st.cond_format_heatmap {
                    "已启用条件色阶高亮（正值柔和翠绿 / 负值珊瑚红）".into()
                } else {
                    "已关闭条件色阶高亮".into()
                });
                Task::none()
            }
            SetZoom(pct) => {
                self.state.excel_studio.zoom_pct = pct.clamp(75, 140);
                Task::none()
            }
            _ => Task::none(),
        }
    }

    pub(super) fn maybe_apply_excel_format_painter(&mut self, row: u32, col: u32) {
        let Some(style) = self.state.excel_studio.format_painter.take() else {
            return;
        };
        let st = &mut self.state.excel_studio;
        st.push_undo();
        let active_sheet = st.active_sheet;
        if let Some(sheet) = st.workbook.sheets.get_mut(active_sheet) {
            let a1 = Coord { row, col }.a1();
            let entry = sheet.cells.entry(a1).or_insert_with(|| Cell {
                value: Value::Blank,
                ..Cell::default()
            });
            entry.style = style;
            entry.display = entry.value.display(entry.style.number_format.as_deref());
        }
        st.dirty = true;
        st.notice = Some(format!("已将格式应用到 {}", Coord { row, col }.a1()));
    }
}

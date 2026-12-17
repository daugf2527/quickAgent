//! WPS-Pro style Right-Click Context Menu for Excel Studio grid cells:
//! Top pure-colorful-icon bar + clean one-feature-per-row vertical menu + bottom detached quick dock.

use crate::icons::{UiIcon, ui_icon};
use crate::state::{AppRuntime, ExcelContextMenu, ExcelMessage, ExcelNumberFormat, Message};
use crate::theme::{Palette, flat_button, flat_surface, rgba};
use crate::views::mono_font;
use crate::views::office::menu_icons::{
    OfficeMenuIcon, bottom_dock_card, bottom_dock_tile, dock_vsep, menu_card, menu_divider,
    menu_row, menu_split_row, top_icon_btn,
};
use excel_editor_engine::model::Coord;
use iced::widget::{button, column, container, row, space, text};
use iced::{Alignment, Color, Element, Length, Padding};

pub(super) fn view_excel_context_menu<'a>(
    app: &'a AppRuntime,
    menu: ExcelContextMenu,
    p: Palette,
) -> Element<'a, Message> {
    use ExcelMessage::*;
    use OfficeMenuIcon::*;

    let ex = &app.excel_studio;
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);

    let is_merged = ex.is_selection_merged();
    let is_frozen = ex.current_sheet().is_some_and(|s| s.frozen);
    let coord_label = Coord {
        row: menu.row,
        col: menu.col,
    }
    .a1();

    let top_bar = container(
        row![
            top_icon_btn(Copy, true, p, Message::Excel(CopySelectionTsv)),
            top_icon_btn(Paste, true, p, Message::Excel(PasteClipboardTsv)),
            top_icon_btn(
                OfficeMenuIcon::FillDown,
                true,
                p,
                Message::Excel(ExcelMessage::FillDown),
            ),
            top_icon_btn(Delete, true, p, Message::Excel(ClearCell)),
            space::horizontal(),
            container(
                text(coord_label)
                    .size(10.0)
                    .font(mono_font())
                    .color(brand_deep),
            )
            .padding([2, 6])
            .style(move |_| flat_surface(p.brand_soft, 5.0.into())),
            button(ui_icon(UiIcon::Close, 11.0, ink3))
                .padding(4)
                .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 6.0.into()))
                .on_press(Message::Excel(HideContextMenu)),
        ]
        .spacing(3)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .padding([2, 4]);

    let main_card = menu_card(
        column![
            top_bar,
            menu_divider(p),
            menu_split_row(
                TableInsertRow,
                "插入行",
                Message::Excel(InsertRow),
                Delete,
                Message::Excel(DeleteRow),
                p,
            ),
            menu_split_row(
                TableInsertCol,
                "插入列",
                Message::Excel(InsertCol),
                Delete,
                Message::Excel(DeleteCol),
                p,
            ),
            menu_divider(p),
            menu_row(
                TableMerge,
                if is_merged { "取消合并单元格" } else { "合并选中单元格" },
                "",
                false,
                p,
                Message::Excel(ToggleMerge),
            ),
            menu_row(
                OfficeMenuIcon::FillDown,
                "向下填充公式/值",
                "",
                false,
                p,
                Message::Excel(ExcelMessage::FillDown),
            ),
            menu_split_row(
                SortAsc,
                "按当前列升序",
                Message::Excel(SortColumn(true)),
                SortDesc,
                Message::Excel(SortColumn(false)),
                p,
            ),
            menu_row(
                Freeze,
                if is_frozen { "取消冻结首行" } else { "冻结首行" },
                "",
                false,
                p,
                Message::Excel(ToggleFreezeFirstRow),
            ),
            menu_divider(p),
            menu_row(
                ClearFormat,
                "清除单元格格式",
                "",
                true,
                p,
                Message::Excel(ClearFormatting),
            ),
        ]
        .spacing(1)
        .width(Length::Fill)
        .into(),
        238.0,
        p,
    );

    let dock = bottom_dock_card(
        row![
            bottom_dock_tile(BoldStyle, "加粗", false, p, Message::Excel(ToggleBold)),
            bottom_dock_tile(
                Currency,
                "货币",
                false,
                p,
                Message::Excel(SetNumberFormat(ExcelNumberFormat::CurrencyCny)),
            ),
            bottom_dock_tile(
                Percent,
                "百分比",
                false,
                p,
                Message::Excel(SetNumberFormat(ExcelNumberFormat::Percent)),
            ),
            bottom_dock_tile(
                BorderFrame,
                "居中",
                false,
                p,
                Message::Excel(SetAlign(Some("center".into()))),
            ),
            dock_vsep(p),
            bottom_dock_tile(
                AiPrism,
                "AI 分析",
                true,
                p,
                Message::Excel(TriggerAiAnalyze("数据分析与公式核查")),
            ),
        ]
        .spacing(2)
        .align_y(Alignment::Center)
        .into(),
        p,
    );

    let content = column![main_card, dock]
        .spacing(6)
        .align_x(Alignment::Start);

    // Position smartly near the clicked cell inside the grid viewport
    let left = ((menu.col.saturating_sub(1) as f32) * 114.0 + 48.0).clamp(16.0, 560.0);
    let top = ((menu.row as f32) * ex.row_density.height_px() + 18.0).clamp(16.0, 176.0);

    container(content)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding {
            top,
            left,
            right: 0.0,
            bottom: 0.0,
        })
        .into()
}

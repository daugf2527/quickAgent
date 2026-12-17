//! WPS-Pro style Right-Click Context Menu for PPT Studio:
//! Top pure-colorful-icon bar + clean one-feature-per-row vertical menu + bottom detached quick dock.

use crate::icons::{UiIcon, ui_icon};
use crate::state::{
    AlignOnSlide, AppRuntime, Message, PptContextMenu, PptMessage, PptRibbonTab, PptViewMode,
    ZOrderOp,
};
use crate::theme::{Palette, flat_button, rgba};
use crate::views::office::menu_icons::{
    OfficeMenuIcon, bottom_dock_card, bottom_dock_tile, dock_vsep, menu_card, menu_divider,
    menu_row, menu_split_row, top_icon_btn,
};
use iced::widget::{button, column, container, row, space};
use iced::{Alignment, Color, Element, Length, Padding};

pub(super) fn view_ppt_context_menu<'a>(
    _app: &'a AppRuntime,
    menu: PptContextMenu,
    p: Palette,
) -> Element<'a, Message> {
    use OfficeMenuIcon::*;
    use PptMessage::*;

    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);

    let close_btn = || {
        button(ui_icon(UiIcon::Close, 11.0, ink3))
            .padding(4)
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 6.0.into()))
            .on_press(Message::Ppt(HideContextMenu))
    };

    let content: Element<'a, Message> = if let Some(sidx) = menu.shape_index {
        let top_bar = container(
            row![
                top_icon_btn(Copy, true, p, Message::Ppt(DuplicateSelectedShape)),
                top_icon_btn(EditText, true, p, Message::Ppt(StartEditText(Some(sidx)))),
                top_icon_btn(BringFront, true, p, Message::Ppt(ReorderShape(ZOrderOp::BringToFront))),
                top_icon_btn(Delete, true, p, Message::Ppt(DeleteSelectedShape)),
                space::horizontal(),
                close_btn(),
            ]
            .spacing(4)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        )
        .padding([2, 4]);

        let main_card = menu_card(
            column![
                top_bar,
                menu_divider(p),
                menu_row(Delete, "删除元素", "Del", true, p, Message::Ppt(DeleteSelectedShape)),
                menu_divider(p),
                menu_split_row(
                    BringFront,
                    "置于顶层",
                    Message::Ppt(ReorderShape(ZOrderOp::BringToFront)),
                    BringForward,
                    Message::Ppt(ReorderShape(ZOrderOp::BringForward)),
                    p,
                ),
                menu_split_row(
                    SendBack,
                    "置于底层",
                    Message::Ppt(ReorderShape(ZOrderOp::SendToBack)),
                    SendBackward,
                    Message::Ppt(ReorderShape(ZOrderOp::SendBackward)),
                    p,
                ),
                menu_divider(p),
                menu_row(EditText, "编辑元素文案", "", false, p, Message::Ppt(StartEditText(Some(sidx)))),
                menu_row(Duplicate, "复制一份元素", "", false, p, Message::Ppt(DuplicateSelectedShape)),
                menu_split_row(
                    AlignCenterH,
                    "画布水平居中",
                    Message::Ppt(AlignShape(AlignOnSlide::CenterH)),
                    AlignCenterV,
                    Message::Ppt(AlignShape(AlignOnSlide::CenterV)),
                    p,
                ),
                menu_row(BulletList, "切换项目符号列表", "", false, p, Message::Ppt(ToggleBullets)),
                menu_divider(p),
                menu_row(Properties, "设置对象格式…", "", false, p, Message::Ppt(ToggleInspector)),
            ]
            .spacing(1)
            .width(Length::Fill)
            .into(),
            236.0,
            p,
        );

        let dock = bottom_dock_card(
            row![
                bottom_dock_tile(BoldStyle, "加粗", false, p, Message::Ppt(ToggleBold)),
                bottom_dock_tile(StyleBrush, "字号+", false, p, Message::Ppt(StepFontSize(1))),
                bottom_dock_tile(
                    FillBucket,
                    "主题",
                    false,
                    p,
                    Message::Ppt(SetRibbonTab(PptRibbonTab::Design)),
                ),
                bottom_dock_tile(BorderFrame, "属性", false, p, Message::Ppt(ToggleInspector)),
                dock_vsep(p),
                bottom_dock_tile(
                    AiPrism,
                    "AI 润色",
                    true,
                    p,
                    Message::Ppt(TriggerAiPolish("润色当前选中元素文案")),
                ),
            ]
            .spacing(2)
            .align_y(Alignment::Center)
            .into(),
            p,
        );

        column![main_card, dock]
            .spacing(6)
            .align_x(Alignment::Start)
            .into()
    } else {
        // Slide empty canvas right-click menu
        let top_bar = container(
            row![
                top_icon_btn(EditText, true, p, Message::Ppt(AddTextBox)),
                top_icon_btn(TableInsertRow, true, p, Message::Ppt(AddTable)),
                top_icon_btn(Image, true, p, Message::Ppt(PickInsertImage)),
                top_icon_btn(SlideAdd, true, p, Message::Ppt(AddSlide)),
                space::horizontal(),
                close_btn(),
            ]
            .spacing(4)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        )
        .padding([2, 4]);

        let main_card = menu_card(
            column![
                top_bar,
                menu_divider(p),
                menu_row(SlideAdd, "新建幻灯片", "", false, p, Message::Ppt(AddSlide)),
                menu_row(Duplicate, "复制当前页", "", false, p, Message::Ppt(DuplicateSlide)),
                menu_divider(p),
                menu_row(EditText, "插入文本框", "", false, p, Message::Ppt(AddTextBox)),
                menu_row(BorderFrame, "插入信息卡片", "", false, p, Message::Ppt(AddCardBlock)),
                menu_row(TableInsertRow, "插入数据表格", "", false, p, Message::Ppt(AddTable)),
                menu_row(Image, "插入本地图片…", "", false, p, Message::Ppt(PickInsertImage)),
                menu_divider(p),
                menu_row(Notes, "打开演讲者备注", "", false, p, Message::Ppt(ToggleNotesDrawer)),
                menu_row(Grid, "切换网格总览", "", false, p, Message::Ppt(SetViewMode(PptViewMode::Grid))),
                menu_divider(p),
                menu_row(Delete, "删除当前页", "", true, p, Message::Ppt(DeleteSlide)),
            ]
            .spacing(1)
            .width(Length::Fill)
            .into(),
            236.0,
            p,
        );

        let dock = bottom_dock_card(
            row![
                bottom_dock_tile(SlideAdd, "新建页", false, p, Message::Ppt(AddSlide)),
                bottom_dock_tile(
                    StyleBrush,
                    "主题",
                    false,
                    p,
                    Message::Ppt(SetRibbonTab(PptRibbonTab::Design)),
                ),
                bottom_dock_tile(Notes, "备注", false, p, Message::Ppt(ToggleNotesDrawer)),
                dock_vsep(p),
                bottom_dock_tile(
                    AiPrism,
                    "AI 优化",
                    true,
                    p,
                    Message::Ppt(TriggerAiPolish("优化本页版式、层次与文案")),
                ),
            ]
            .spacing(2)
            .align_y(Alignment::Center)
            .into(),
            p,
        );

        column![main_card, dock]
            .spacing(6)
            .align_x(Alignment::Start)
            .into()
    };

    // Positioned inside full stage viewport so menu + bottom dock never clips on slide borders.
    let left = (menu.x + 28.0).clamp(18.0, (menu.stage_w - 220.0).max(18.0));
    let top = (menu.y - 36.0).clamp(18.0, (menu.stage_h - 140.0).max(18.0));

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

use std::sync::Arc;

pub(crate) const W: f32 = 12_192_000.;
pub(crate) const H: f32 = 6_858_000.;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PptAlign {
    #[default]
    Left,
    Center,
    Right,
}

impl PptAlign {
    pub fn read(s: Option<&str>) -> Self {
        match s {
            Some("ctr") => Self::Center,
            Some("r") => Self::Right,
            _ => Self::Left,
        }
    }

    pub fn from_str_loose(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "center" | "ctr" => Self::Center,
            "right" | "r" => Self::Right,
            _ => Self::Left,
        }
    }

    pub fn xml(self) -> &'static str {
        match self {
            Self::Left => "l",
            Self::Center => "ctr",
            Self::Right => "r",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "左对齐",
            Self::Center => "居中",
            Self::Right => "右对齐",
        }
    }
}

impl std::fmt::Display for PptAlign {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PptVAlign {
    #[default]
    Top,
    Middle,
    Bottom,
}

impl PptVAlign {
    pub fn read(s: Option<&str>) -> Self {
        match s {
            Some("ctr") => Self::Middle,
            Some("b") => Self::Bottom,
            _ => Self::Top,
        }
    }

    pub fn from_str_loose(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "middle" | "center" | "ctr" => Self::Middle,
            "bottom" | "b" => Self::Bottom,
            _ => Self::Top,
        }
    }

    pub fn xml(self) -> &'static str {
        match self {
            Self::Top => "t",
            Self::Middle => "ctr",
            Self::Bottom => "b",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Top => "顶对齐",
            Self::Middle => "垂直居中",
            Self::Bottom => "底对齐",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZOrderOp {
    BringToFront,
    BringForward,
    SendBackward,
    SendToBack,
}

impl ZOrderOp {
    pub fn from_str_loose(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "front" | "bring_to_front" | "top" => Some(Self::BringToFront),
            "forward" | "bring_forward" | "up" => Some(Self::BringForward),
            "backward" | "send_backward" | "down" => Some(Self::SendBackward),
            "back" | "send_to_back" | "bottom" => Some(Self::SendToBack),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignOnSlide {
    Left,
    CenterH,
    Right,
    Top,
    CenterV,
    Bottom,
}

impl AlignOnSlide {
    pub fn from_str_loose(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "left" => Some(Self::Left),
            "center_h" | "center" | "hcenter" => Some(Self::CenterH),
            "right" => Some(Self::Right),
            "top" => Some(Self::Top),
            "center_v" | "middle" | "vcenter" => Some(Self::CenterV),
            "bottom" => Some(Self::Bottom),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PptLayout {
    Blank,
    Cover,
    TitleBody,
    TwoColumn,
    ThreeCards,
    ImageText,
    SectionDivider,
}

impl PptLayout {
    pub const ALL: [Self; 7] = [
        Self::Cover,
        Self::TitleBody,
        Self::TwoColumn,
        Self::ThreeCards,
        Self::ImageText,
        Self::SectionDivider,
        Self::Blank,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Blank => "空白页",
            Self::Cover => "封面页",
            Self::TitleBody => "标题正文",
            Self::TwoColumn => "两栏对比",
            Self::ThreeCards => "三卡片 KPI",
            Self::ImageText => "左图右文",
            Self::SectionDivider => "章节过渡",
        }
    }

    pub fn from_str_loose(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "blank" => Self::Blank,
            "cover" | "title" => Self::Cover,
            "two_column" | "two_col" | "compare" => Self::TwoColumn,
            "three_cards" | "kpi" | "cards" => Self::ThreeCards,
            "image_text" | "media" => Self::ImageText,
            "section" | "section_divider" | "divider" => Self::SectionDivider,
            _ => Self::TitleBody,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PptTheme {
    PurePaper,
    BusinessBlue,
    WarmSand,
    MidnightTech,
}

impl PptTheme {
    pub const ALL: [Self; 4] = [
        Self::PurePaper,
        Self::BusinessBlue,
        Self::WarmSand,
        Self::MidnightTech,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::PurePaper => "素纸翠墨",
            Self::BusinessBlue => "商务深蓝",
            Self::WarmSand => "暖沙极简",
            Self::MidnightTech => "暗夜科技",
        }
    }

    pub fn from_str_loose(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "pure_paper" | "paper" | "green" | "emerald" => Some(Self::PurePaper),
            "business_blue" | "blue" | "corporate" => Some(Self::BusinessBlue),
            "warm_sand" | "sand" | "warm" => Some(Self::WarmSand),
            "midnight_tech" | "dark" | "midnight" | "tech" => Some(Self::MidnightTech),
            _ => None,
        }
    }

    /// (slide_bg, title_fg, body_fg, accent_fg, card_fills, dark_mode)
    pub fn colors(self) -> (u32, u32, u32, u32, [u32; 3], bool) {
        match self {
            Self::PurePaper => (
                0xf8fcfa,
                0x172f47,
                0x344d5b,
                0x087164,
                [0xe0f2ec, 0xe6eef8, 0xf5ede0],
                false,
            ),
            Self::BusinessBlue => (
                0xf8fafc,
                0x0f172a,
                0x334155,
                0x1d4ed8,
                [0xe0f2fe, 0xeef2ff, 0xf1f5f9],
                false,
            ),
            Self::WarmSand => (
                0xfbf8f1,
                0x292524,
                0x57534e,
                0xb45309,
                [0xfef3c7, 0xf5ebe0, 0xede9fe],
                false,
            ),
            Self::MidnightTech => (
                0x0f172a,
                0xf8fafc,
                0xcbd5e1,
                0x10b981,
                [0x1e293b, 0x172554, 0x134e4a],
                true,
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PptVisual {
    Rect,
    RoundRect,
    Oval,
    Line,
    Arrow,
    Image {
        bytes: Arc<[u8]>,
        ext: String,
    },
    Table {
        rows: Vec<Vec<String>>,
        header_fill: u32,
    },
    Unsupported,
}

impl PptVisual {
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Rect => "rect",
            Self::RoundRect => "round_rect",
            Self::Oval => "oval",
            Self::Line => "line",
            Self::Arrow => "arrow",
            Self::Image { .. } => "image",
            Self::Table { .. } => "table",
            Self::Unsupported => "unsupported",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PptShape {
    pub index: Option<usize>,
    pub name: String,
    pub text: String,
    pub xywh: [f32; 4],
    pub size: f32,
    pub align: PptAlign,
    pub valign: PptVAlign,
    pub fg: u32,
    pub fill: Option<u32>,
    pub stroke: Option<u32>,
    pub stroke_width_pt: f32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub visual: PptVisual,
    pub text_box: bool,
    pub title: bool,
    pub bullets: bool,
}

impl PptShape {
    pub fn text_box() -> Self {
        Self {
            align: PptAlign::Center,
            valign: PptVAlign::Middle,
            ..make_shape(
                "文本框",
                "双击编辑正文内容",
                [0.22, 0.38, 0.56, 0.18],
                24.,
                0x182331,
                None,
                false,
                false,
            )
        }
    }

    pub fn card_block() -> Self {
        Self {
            align: PptAlign::Left,
            valign: PptVAlign::Top,
            stroke: Some(0xb7d9cd),
            stroke_width_pt: 1.0,
            ..make_shape(
                "卡片模块",
                "要点标题\n在此补充关键指标或行动说明",
                [0.18, 0.44, 0.34, 0.28],
                18.,
                0x172f47,
                Some(0xe0f2ec),
                false,
                false,
            )
        }
    }

    pub fn round_card() -> Self {
        let mut s = Self::card_block();
        s.name = "圆角卡片".into();
        s.visual = PptVisual::RoundRect;
        s.fill = Some(0xe6eef8);
        s.stroke = Some(0x93c5fd);
        s.stroke_width_pt = 1.2;
        s.xywh = [0.24, 0.40, 0.34, 0.28];
        s
    }

    pub fn oval_badge() -> Self {
        let mut s = make_shape(
            "椭圆徽章",
            "核心亮点",
            [0.38, 0.34, 0.22, 0.28],
            20.,
            0xffffff,
            Some(0x0d7a66),
            true,
            false,
        );
        s.align = PptAlign::Center;
        s.valign = PptVAlign::Middle;
        s.visual = PptVisual::Oval;
        s
    }

    pub fn arrow_badge() -> Self {
        let mut s = make_shape(
            "流程箭头",
            "下一步",
            [0.36, 0.44, 0.24, 0.12],
            15.,
            0xffffff,
            Some(0x087164),
            true,
            false,
        );
        s.align = PptAlign::Center;
        s.valign = PptVAlign::Middle;
        s.visual = PptVisual::Arrow;
        s
    }

    pub fn divider_line() -> Self {
        let mut s = make_shape(
            "分割线",
            "",
            [0.08, 0.48, 0.84, 0.012],
            12.,
            0x087164,
            None,
            false,
            false,
        );
        s.visual = PptVisual::Line;
        s.stroke = Some(0x087164);
        s.stroke_width_pt = 2.0;
        s.text_box = false;
        s
    }

    pub fn table_block(rows: usize, cols: usize) -> Self {
        let r_cnt = rows.clamp(2, 12);
        let c_cnt = cols.clamp(2, 8);
        let mut data = Vec::with_capacity(r_cnt);
        for r in 0..r_cnt {
            let mut row = Vec::with_capacity(c_cnt);
            for c in 0..c_cnt {
                if r == 0 {
                    row.push(format!("列 {}", c + 1));
                } else {
                    row.push(format!("数据 {}-{}", r, c + 1));
                }
            }
            data.push(row);
        }
        Self::table_with_data("数据表格", data, [0.08, 0.36, 0.84, 0.42], 0x087164)
    }

    pub fn table_with_data(
        name: &str,
        rows: Vec<Vec<String>>,
        xywh: [f32; 4],
        header_fill: u32,
    ) -> Self {
        let mut s = make_shape(name, "", xywh, 14., 0x172f47, None, false, false);
        s.visual = PptVisual::Table { rows, header_fill };
        s.stroke = Some(0xcbd5e1);
        s.stroke_width_pt = 1.0;
        s.text_box = false;
        s
    }

    pub fn image_block(name: &str, bytes: Vec<u8>, ext: &str, xywh: [f32; 4]) -> Self {
        let mut s = make_shape(name, "", xywh, 14., 0x172f47, None, false, false);
        s.visual = PptVisual::Image {
            bytes: bytes.into(),
            ext: ext.to_ascii_lowercase(),
        };
        s.text_box = false;
        s
    }
}

#[derive(Debug, Clone)]
pub struct PptSlide {
    pub source: Option<usize>,
    pub primary: bool,
    pub shapes: Vec<PptShape>,
    pub background: u32,
    pub notes: String,
    pub unsupported: bool,
}

impl PptSlide {
    pub fn empty() -> Self {
        Self {
            source: None,
            primary: false,
            shapes: vec![],
            background: 0xffffff,
            notes: String::new(),
            unsupported: false,
        }
    }

    pub fn from_layout(layout: PptLayout, slide_number: usize) -> Self {
        match layout {
            PptLayout::Blank => Self {
                background: 0xf8fcfa,
                ..Self::empty()
            },
            PptLayout::Cover => {
                let mut accent = make_shape(
                    "AccentBar",
                    "",
                    [0.08, 0.64, 0.14, 0.014],
                    12.,
                    0x10b981,
                    Some(0x10b981),
                    false,
                    false,
                );
                accent.text_box = false;
                Self {
                    source: None,
                    primary: false,
                    shapes: vec![
                        make_shape(
                            "Badge",
                            "PRESENTATION  ·  OVERVIEW",
                            [0.08, 0.16, 0.56, 0.05],
                            14.,
                            0x5eead4,
                            None,
                            true,
                            false,
                        ),
                        make_shape(
                            "Title",
                            "演示文稿主标题",
                            [0.08, 0.27, 0.84, 0.18],
                            48.,
                            0xffffff,
                            None,
                            true,
                            true,
                        ),
                        make_shape(
                            "Subtitle",
                            "副标题 / 汇报人 / 日期",
                            [0.08, 0.48, 0.78, 0.10],
                            22.,
                            0xcbd5e1,
                            None,
                            false,
                            false,
                        ),
                        accent,
                    ],
                    background: 0x102520,
                    notes: String::new(),
                    unsupported: false,
                }
            }
            PptLayout::TitleBody => Self::titled_blank(slide_number),
            PptLayout::TwoColumn => {
                let mut left = make_shape(
                    "LeftCol",
                    "左栏主题\n核心现状与背景拆解\n关键数据指标与约束",
                    [0.073, 0.34, 0.41, 0.50],
                    18.,
                    0x172f47,
                    Some(0xe0f2ec),
                    false,
                    false,
                );
                left.visual = PptVisual::RoundRect;
                left.stroke = Some(0xb7d9cd);
                left.stroke_width_pt = 1.0;
                left.bullets = true;
                let mut right = make_shape(
                    "RightCol",
                    "右栏方案\n优化动作与实施路线\n预期收益与验收口径",
                    [0.517, 0.34, 0.41, 0.50],
                    18.,
                    0x172f47,
                    Some(0xe6eef8),
                    false,
                    false,
                );
                right.visual = PptVisual::RoundRect;
                right.stroke = Some(0xbfdbfe);
                right.stroke_width_pt = 1.0;
                right.bullets = true;
                Self {
                    source: None,
                    primary: false,
                    shapes: vec![
                        make_shape(
                            "Kicker",
                            &format!("COMPARISON  ·  {:02}", slide_number),
                            [0.073, 0.085, 0.45, 0.045],
                            13.,
                            0x087164,
                            None,
                            true,
                            false,
                        ),
                        make_shape(
                            "Title",
                            &format!("第 {slide_number} 页 · 两栏对比分析"),
                            [0.073, 0.155, 0.85, 0.12],
                            38.,
                            0x172f47,
                            None,
                            true,
                            true,
                        ),
                        left,
                        right,
                    ],
                    background: 0xf8fcfa,
                    notes: String::new(),
                    unsupported: false,
                }
            }
            PptLayout::ThreeCards => {
                let mut shapes = vec![
                    make_shape(
                        "Kicker",
                        &format!("KEY METRICS  ·  {:02}", slide_number),
                        [0.073, 0.085, 0.45, 0.045],
                        13.,
                        0x087164,
                        None,
                        true,
                        false,
                    ),
                    make_shape(
                        "Title",
                        &format!("第 {slide_number} 页 · 核心指标总览"),
                        [0.073, 0.155, 0.85, 0.12],
                        38.,
                        0x172f47,
                        None,
                        true,
                        true,
                    ),
                ];
                let presets = [
                    ("99.9%", "可用性达成", "同比提升 0.4 个百分点", 0xe0f2ec),
                    ("3.2x", "效率倍增", "全流程自动化提速验证", 0xe6eef8),
                    ("-42%", "成本下降", "资源复用与架构精简收益", 0xf5ede0),
                ];
                for (j, (num, h, desc, bg)) in presets.into_iter().enumerate() {
                    let x = 0.073 + j as f32 * 0.295;
                    let mut card = make_shape(
                        &format!("KpiCard{}", j + 1),
                        &format!("{num}\n{h}\n{desc}"),
                        [x, 0.36, 0.268, 0.44],
                        20.,
                        0x172f47,
                        Some(bg),
                        false,
                        false,
                    );
                    card.visual = PptVisual::RoundRect;
                    card.align = PptAlign::Center;
                    card.valign = PptVAlign::Middle;
                    shapes.push(card);
                }
                Self {
                    source: None,
                    primary: false,
                    shapes,
                    background: 0xf8fcfa,
                    notes: String::new(),
                    unsupported: false,
                }
            }
            PptLayout::ImageText => {
                let mut media_box = make_shape(
                    "MediaSlot",
                    "图片 / 架构图区域\n点击顶部「+ 图片」替换",
                    [0.073, 0.32, 0.42, 0.52],
                    16.,
                    0x415967,
                    Some(0xe2e8f0),
                    false,
                    false,
                );
                media_box.visual = PptVisual::RoundRect;
                media_box.align = PptAlign::Center;
                media_box.valign = PptVAlign::Middle;
                media_box.stroke = Some(0x94a3b8);
                media_box.stroke_width_pt = 1.2;
                let mut body = make_shape(
                    "Body",
                    "核心要点一：直观呈现产品视觉与架构亮点\n核心要点二：用简短文字解释右侧关键结论\n核心要点三：明确下一步行动项与负责人",
                    [0.53, 0.34, 0.40, 0.48],
                    19.,
                    0x344d5b,
                    None,
                    false,
                    false,
                );
                body.bullets = true;
                Self {
                    source: None,
                    primary: false,
                    shapes: vec![
                        make_shape(
                            "Title",
                            &format!("第 {slide_number} 页 · 图文亮点展示"),
                            [0.073, 0.13, 0.85, 0.12],
                            38.,
                            0x172f47,
                            None,
                            true,
                            true,
                        ),
                        media_box,
                        body,
                    ],
                    background: 0xf8fcfa,
                    notes: String::new(),
                    unsupported: false,
                }
            }
            PptLayout::SectionDivider => {
                let mut title = make_shape(
                    "Title",
                    &format!("PART {:02} · 章节标题", slide_number),
                    [0.10, 0.36, 0.80, 0.16],
                    44.,
                    0xffffff,
                    None,
                    true,
                    true,
                );
                title.align = PptAlign::Center;
                title.valign = PptVAlign::Middle;
                let mut sub = make_shape(
                    "Subtitle",
                    "用一句话概括本章节的核心议题与目标",
                    [0.16, 0.55, 0.68, 0.10],
                    20.,
                    0xcbd5e1,
                    None,
                    false,
                    false,
                );
                sub.align = PptAlign::Center;
                Self {
                    source: None,
                    primary: false,
                    shapes: vec![title, sub],
                    background: 0x0d7a66,
                    notes: String::new(),
                    unsupported: false,
                }
            }
        }
    }

    pub fn titled_blank(slide_number: usize) -> Self {
        Self {
            source: None,
            primary: false,
            shapes: vec![
                make_shape(
                    "Kicker",
                    &format!("SECTION  {:02}", slide_number),
                    [0.073, 0.09, 0.45, 0.045],
                    14.,
                    0x087164,
                    None,
                    true,
                    false,
                ),
                make_shape(
                    "Title",
                    &format!("第 {slide_number} 页标题"),
                    [0.07, 0.17, 0.86, 0.13],
                    40.,
                    0x172f47,
                    None,
                    true,
                    true,
                ),
                make_shape(
                    "Body",
                    "双击画布任意文本框即可编辑要点\n拖动右下角绿色锚点调整尺寸",
                    [0.073, 0.35, 0.84, 0.42],
                    20.,
                    0x344d5b,
                    None,
                    false,
                    false,
                ),
            ],
            background: 0xf8fcfa,
            notes: String::new(),
            unsupported: false,
        }
    }

    pub fn title_index(&self) -> Option<usize> {
        self.shapes.iter().position(|s| s.title).or_else(|| {
            self.shapes
                .iter()
                .position(|s| s.text_box && !s.text.trim().is_empty())
        })
    }

    pub fn title(&self) -> &str {
        self.title_index()
            .and_then(|i| self.shapes[i].text.lines().next())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("未命名幻灯片")
    }
}

#[derive(Debug, Clone)]
pub(crate) struct SourceSlide {
    pub path: String,
    pub id: String,
    pub rid: String,
    pub notes: Option<String>,
    pub links: Vec<Link>,
}

#[derive(Debug, Clone)]
pub(crate) struct Link {
    pub id: String,
    pub kind: String,
    pub target: String,
    pub external: bool,
}

impl Link {
    pub(crate) fn is(&self, kind: &str) -> bool {
        self.kind.rsplit('/').next() == Some(kind)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Source {
    pub bytes: Arc<[u8]>,
    pub slides: Vec<SourceSlide>,
    pub original: Vec<PptSlide>,
}

#[derive(Debug, Clone)]
pub struct PptDeck {
    pub slides: Vec<PptSlide>,
    pub width: f32,
    pub height: f32,
    pub footer_text: String,
    pub show_slide_numbers: bool,
    pub(crate) source: Option<Arc<Source>>,
}

impl Default for PptDeck {
    fn default() -> Self {
        Self::new()
    }
}

impl PptDeck {
    pub fn new() -> Self {
        Self {
            slides: vec![PptSlide::titled_blank(1)],
            width: W,
            height: H,
            footer_text: String::new(),
            show_slide_numbers: false,
            source: None,
        }
    }

    pub fn empty_single() -> Self {
        Self {
            slides: vec![PptSlide::empty()],
            width: W,
            height: H,
            footer_text: String::new(),
            show_slide_numbers: false,
            source: None,
        }
    }

    pub fn blank() -> PptSlide {
        PptSlide::empty()
    }

    /// Rich 4-slide Pure Paper quarterly review deck.
    pub fn demo() -> Self {
        let titles = [
            "QuickAgent v2.0 季度交付复盘",
            "三大核心产品优先级",
            "关键里程碑与决策节点",
            "从规划走向高质量落地",
        ];
        let subtitles = [
            "全内置原生 Office 创作台  ·  产品与工程联合汇报",
            "聚焦最高复利回报的能力建设与体验打磨",
            "四个可量化检查点，确保版本节奏稳定可控",
            "明确负责人、度量标准与下一阶段评审机制",
        ];
        let mut slides = vec![];
        for i in 0..titles.len() {
            let mut shapes = vec![
                make_shape(
                    "Kicker",
                    "QUICKAGENT   /   FY26  Q3",
                    [0.073, 0.088, 0.70, 0.045],
                    14.,
                    0x087164,
                    None,
                    true,
                    false,
                ),
                make_shape(
                    "Title",
                    titles[i],
                    [0.07, 0.175, 0.86, 0.145],
                    46.,
                    0x172f47,
                    None,
                    true,
                    true,
                ),
                make_shape(
                    "Subtitle",
                    subtitles[i],
                    [0.073, 0.335, 0.83, 0.085],
                    21.,
                    0x415967,
                    None,
                    false,
                    false,
                ),
            ];
            let cards = match i {
                0 => [
                    ("01", "全内置套件", "Word / Excel / PDF / PPT 零外跳"),
                    ("02", "原生渲染", "16:9 矢量画布与离线高清预览"),
                    ("03", "无损写回", "保留原始 OOXML 样式与关系"),
                ],
                1 => [
                    ("01", "极致响应", "纯 Rust 进程内引擎毫秒启动"),
                    ("02", "跨平台一致", "Linux / Windows / macOS 全覆盖"),
                    ("03", "AI 协同", "右侧随时唤起工作区对话助手"),
                ],
                2 => [
                    ("JUL", "底座成型", "完成 Word 与 Markdown 内置化"),
                    ("AUG", "表格与文档", "上线 Excel 公式引擎与 PDF 批注"),
                    ("SEP", "演示收官", "交付 16:9 PPT 编辑器与放映模式"),
                ],
                _ => [
                    ("01", "责任到人", "明确各模块质量守护单测"),
                    ("02", "双周复盘", "基于无头截图持续打磨视觉细节"),
                    ("03", "持续演进", "沉淀更多模板与 AI 一键生成"),
                ],
            };
            for (j, (n, h, d)) in cards.into_iter().enumerate() {
                let x = 0.073 + j as f32 * 0.291;
                let mut card = make_shape(
                    "Card",
                    "",
                    [x, 0.52, 0.266, 0.275],
                    18.,
                    0x16344b,
                    Some([0xe0f2ec, 0xe6eef8, 0xf5ede0][j]),
                    false,
                    false,
                );
                card.visual = PptVisual::RoundRect;
                shapes.push(card);
                shapes.push(make_shape(
                    "Index",
                    n,
                    [x + 0.022, 0.548, 0.22, 0.048],
                    14.,
                    0x23575c,
                    None,
                    true,
                    false,
                ));
                shapes.push(make_shape(
                    "Heading",
                    h,
                    [x + 0.022, 0.612, 0.23, 0.068],
                    23.,
                    0x172f47,
                    None,
                    true,
                    false,
                ));
                shapes.push(make_shape(
                    "Caption",
                    d,
                    [x + 0.022, 0.702, 0.232, 0.075],
                    13.,
                    0x344d5b,
                    None,
                    false,
                    false,
                ));
            }
            shapes.push(make_shape(
                "Footer",
                "QUICKAGENT OFFICE STUDIO  /  INTERNAL",
                [0.073, 0.895, 0.63, 0.043],
                12.,
                0x4a646a,
                None,
                true,
                false,
            ));
            shapes.push(make_shape(
                "Page",
                &format!("{:02}", i + 1),
                [0.879, 0.895, 0.08, 0.05],
                14.,
                0x087164,
                None,
                true,
                false,
            ));
            let notes = [
                "开场概述本季度核心交付：六大 Office 工作台全部内置到主窗口，彻底消除外部浏览器跳转割裂感。",
                "重点演示响应速度、跨平台一致性和 AI 侧边协同三大优势。",
                "回顾三个阶段的里程碑达成情况，确认剩余验收细节。",
                "收尾并明确下个迭代的模板生态与 AI 自动排版计划。",
            ];
            slides.push(PptSlide {
                source: None,
                primary: false,
                shapes,
                background: 0xf8fcfa,
                notes: notes[i].into(),
                unsupported: false,
            });
        }
        Self {
            slides,
            width: W,
            height: H,
            footer_text: "QUICKAGENT OFFICE STUDIO  /  INTERNAL".into(),
            show_slide_numbers: true,
            source: None,
        }
    }

    pub fn product_launch() -> Self {
        let mut s1 = PptSlide::from_layout(PptLayout::Cover, 1);
        s1.shapes[0].text = "PRODUCT LAUNCH  ·  2026".into();
        s1.shapes[1].text = "新一代原生智能工作台".into();
        s1.shapes[2].text = "文档、表格、演示稿与 AI 深度融合于同一窗口".into();
        s1.notes = "封面页：用简洁深绿底色突出发布主题。".into();

        let mut s2 = PptSlide::titled_blank(2);
        s2.shapes[1].text = "为什么现在重构桌面体验".into();
        s2.shapes[2].text = "多窗口频繁切换打断创作心流\n跨端渲染性能与字体排版亟待统一\nAI 助手需要直接读取当前文档上下文".into();
        s2.shapes[2].bullets = true;
        s2.notes = "痛点页：结合用户日常工作流说明重构动机。".into();

        let mut s3 = PptSlide::titled_blank(3);
        s3.shapes[1].text = "现场演示与下一步计划".into();
        s3.shapes[2].text = "展示 Word / Excel / PDF / PPT 一体化编辑\n开放插件 SDK 支持自定义文档工作流\n下月发布团队共享模板库".into();
        s3.shapes[2].bullets = true;
        s3.notes = "演示页：切换至放映模式逐条讲解。".into();

        Self {
            slides: vec![s1, s2, s3],
            width: W,
            height: H,
            footer_text: String::new(),
            show_slide_numbers: false,
            source: None,
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn make_shape(
    name: &str,
    text: &str,
    xywh: [f32; 4],
    size: f32,
    fg: u32,
    fill: Option<u32>,
    bold: bool,
    title: bool,
) -> PptShape {
    PptShape {
        index: None,
        name: name.into(),
        text: text.into(),
        xywh,
        size,
        align: PptAlign::Left,
        valign: PptVAlign::Top,
        fg,
        fill,
        stroke: None,
        stroke_width_pt: 0.0,
        bold,
        italic: false,
        underline: false,
        visual: PptVisual::Rect,
        text_box: !text.is_empty() || name == "文本框" || name == "Text box",
        title,
        bullets: false,
    }
}

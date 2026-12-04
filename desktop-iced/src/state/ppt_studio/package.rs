use anyhow::{Context, Result, ensure};
use iced::widget::image;
use roxmltree::{Document, Node};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::Arc,
};
use zip::ZipArchive;

#[path = "write.rs"]
pub(crate) mod write;

pub(super) const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
pub(super) const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
pub(super) const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub(super) const RP: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
pub(super) const CT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
pub(super) const PRES: &str = "ppt/presentation.xml";
const MAX_XML: u64 = 12 * 1024 * 1024;
const MAX_PACKAGE: u64 = 160 * 1024 * 1024;
const W: f32 = 12_192_000.;
const H: f32 = 6_858_000.;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PptAlign {
    #[default]
    Left,
    Center,
    Right,
}

impl PptAlign {
    fn read(s: Option<&str>) -> Self {
        match s {
            Some("ctr") => Self::Center,
            Some("r") => Self::Right,
            _ => Self::Left,
        }
    }

    pub(super) fn xml(self) -> &'static str {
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

#[derive(Debug, Clone)]
pub enum PptVisual {
    Rect,
    Oval,
    Image(image::Handle),
    Unsupported,
}

#[derive(Debug, Clone)]
pub struct PptShape {
    pub index: Option<usize>,
    pub name: String,
    pub text: String,
    pub xywh: [f32; 4],
    pub size: f32,
    pub align: PptAlign,
    pub fg: u32,
    pub fill: Option<u32>,
    pub bold: bool,
    pub visual: PptVisual,
    pub text_box: bool,
    pub title: bool,
    pub bullets: bool,
}

impl PptShape {
    /// Create a centered editable text box.
    pub fn text_box() -> Self {
        Self {
            align: PptAlign::Center,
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

    /// Create a Pure Paper tinted card block.
    pub fn card_block() -> Self {
        Self {
            align: PptAlign::Left,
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

    /// Create a decorative oval badge with centered label.
    pub fn oval_badge() -> Self {
        let mut s = make_shape(
            "椭圆图形",
            "核心亮点",
            [0.36, 0.34, 0.24, 0.30],
            20.,
            0xffffff,
            Some(0x0d7a66),
            true,
            false,
        );
        s.align = PptAlign::Center;
        s.visual = PptVisual::Oval;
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
    #[cfg(test)]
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
pub(super) struct SourceSlide {
    pub path: String,
    pub id: String,
    pub rid: String,
    pub notes: Option<String>,
    pub links: Vec<Link>,
}

#[derive(Debug, Clone)]
pub(super) struct Link {
    pub id: String,
    pub kind: String,
    pub target: String,
    pub external: bool,
}

impl Link {
    pub(super) fn is(&self, kind: &str) -> bool {
        self.kind.rsplit('/').next() == Some(kind)
    }
}

#[derive(Debug, Clone)]
pub(super) struct Source {
    pub bytes: Arc<[u8]>,
    pub slides: Vec<SourceSlide>,
    pub original: Vec<PptSlide>,
}

#[derive(Debug, Clone)]
pub struct PptDeck {
    pub slides: Vec<PptSlide>,
    pub width: f32,
    pub height: f32,
    pub(super) source: Option<Arc<Source>>,
}

impl Default for PptDeck {
    fn default() -> Self {
        Self::new()
    }
}

impl PptDeck {
    /// Create a presentation with one clean blank slide.
    pub fn new() -> Self {
        Self {
            slides: vec![PptSlide::titled_blank(1)],
            width: W,
            height: H,
            source: None,
        }
    }

    /// Create a completely empty single-slide deck (used for roundtrip tests).
    #[cfg(test)]
    pub fn empty_single() -> Self {
        Self {
            slides: vec![PptSlide::empty()],
            width: W,
            height: H,
            source: None,
        }
    }

    pub fn open(path: &Path) -> Result<Self> {
        let f = File::open(path)?;
        ensure!(f.metadata()?.len() <= MAX_PACKAGE, "PPTX 文件超过 160 MiB 限制");
        let mut bytes = Vec::new();
        f.take(MAX_PACKAGE + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= MAX_PACKAGE, "PPTX 文件超过 160 MiB 限制");
        Self::read(bytes.into())
    }

    pub fn read(bytes: Arc<[u8]>) -> Result<Self> {
        let mut z = ZipArchive::new(Cursor::new(bytes.clone()))
            .context("不是有效的 PPTX ZIP 演示文稿")?;
        ensure!(z.len() <= 20_000, "PPTX ZIP 条目数超过上限");
        let main = xml(&mut z, PRES)?;
        let doc = Document::parse(&main)?;
        let root = doc.root_element();
        ensure!(
            root.tag_name().name() == "presentation",
            "缺少有效的 presentation 根节点"
        );
        let dims = child(root, "sldSz");
        let width = dims
            .and_then(|n| num(n, "cx"))
            .filter(|v| *v >= 1.)
            .unwrap_or(W);
        let height = dims
            .and_then(|n| num(n, "cy"))
            .filter(|v| *v >= 1.)
            .unwrap_or(H);
        let rel = relationships(&mut z, PRES)?;
        let mut slides = vec![];
        let mut items = vec![];
        let mut images = BTreeMap::<String, image::Handle>::new();
        let mut image_budget = 96 * 1024 * 1024;
        let ids = child(root, "sldIdLst").context("缺少幻灯片列表 sldIdLst")?;
        for n in ids.children().filter(|n| named(*n, "sldId")) {
            ensure!(slides.len() < 500, "暂不支持超过 500 页的演示文稿");
            let rid = rel_attr(n, "id").context("缺少幻灯片关系 ID")?;
            let r = rel
                .iter()
                .find(|r| r.id == rid && r.is("slide") && !r.external)
                .context("无法解析幻灯片关系目标")?;
            let path = part(PRES, &r.target).context("无效的幻灯片路径")?;
            let links = relationships(&mut z, &path)?;
            let data = xml(&mut z, &path)?;
            let doc = Document::parse(&data)?;
            let root = doc.root_element();
            let notes = links
                .iter()
                .find(|r| r.is("notesSlide") && !r.external)
                .and_then(|r| part(&path, &r.target));
            let note = notes
                .as_ref()
                .and_then(|p| xml(&mut z, p).ok())
                .and_then(|s| {
                    Document::parse(&s)
                        .ok()
                        .and_then(|d| notes_body(d.root_element()).map(text_of))
                })
                .unwrap_or_default();
            let layout = links
                .iter()
                .find(|r| r.is("slideLayout") && !r.external)
                .and_then(|r| part(&path, &r.target))
                .and_then(|p| xml(&mut z, &p).ok());
            let layout = layout.as_ref().and_then(|s| Document::parse(s).ok());
            let mut slide = PptSlide {
                source: Some(slides.len()),
                primary: true,
                shapes: vec![],
                background: 0xffffff,
                notes: note,
                unsupported: false,
            };
            if let Some(bg) = child(root, "cSld")
                .and_then(|c| child(c, "bg"))
                .and_then(|b| child(b, "bgPr"))
                .and_then(solid)
            {
                slide.background = bg;
            }
            if descendant(root, "timing").is_some() || descendant(root, "transition").is_some() {
                slide.unsupported = true;
            }
            if let Some(shapes) = tree(root) {
                for (i, node) in shapes.children().filter(Node::is_element).enumerate() {
                    let tag = node.tag_name().name();
                    if matches!(tag, "nvGrpSpPr" | "grpSpPr" | "extLst") {
                        continue;
                    }
                    let body = child(node, "txBody");
                    let txt = body.map(text_of).unwrap_or_default();
                    let placeholder = descendant(node, "ph");
                    let title = placeholder
                        .and_then(|p| p.attribute("type"))
                        .is_some_and(|t| matches!(t, "title" | "ctrTitle"));
                    let inherited = placeholder.and_then(|ph| {
                        layout
                            .as_ref()
                            .and_then(|d| tree(d.root_element()))
                            .and_then(|t| {
                                t.children().find(|q| {
                                    descendant(*q, "ph").is_some_and(|p| placeholder_matches(p, ph))
                                })
                            })
                    });
                    let props = child(node, "spPr");
                    let xf = props
                        .and_then(|s| child(s, "xfrm"))
                        .or_else(|| child(node, "xfrm"))
                        .or_else(|| {
                            inherited
                                .and_then(|n| child(n, "spPr"))
                                .and_then(|n| child(n, "xfrm"))
                        });
                    let xywh = xf
                        .and_then(|n| geometry(n, width, height))
                        .unwrap_or(if title {
                            [0.07, 0.075, 0.86, 0.18]
                        } else {
                            [0.10, 0.27, 0.80, 0.56]
                        });
                    let rpr = body.and_then(|b| descendant(b, "rPr"));
                    let ppr = body.and_then(|b| descendant(b, "pPr"));
                    let size = rpr
                        .and_then(|n| num(n, "sz"))
                        .map(|s| s / 100.)
                        .filter(|s| (1. ..=400.).contains(s))
                        .unwrap_or(if title { 36. } else { 22. });
                    let fg = rpr
                        .and_then(solid)
                        .unwrap_or(if slide.background < 0x555555 {
                            0xffffff
                        } else {
                            0x182331
                        });
                    let fill = props.and_then(solid);
                    let geom = props
                        .and_then(|p| child(p, "prstGeom"))
                        .and_then(|n| n.attribute("prst"));
                    let visual = match tag {
                        "sp" if geom == Some("ellipse") => PptVisual::Oval,
                        "sp" if geom.is_none_or(|v| matches!(v, "rect" | "roundRect"))
                            && !props.is_some_and(|p| child(p, "custGeom").is_some()) =>
                        {
                            PptVisual::Rect
                        }
                        "pic" => {
                            let name = descendant(node, "blip")
                                .and_then(|n| rel_attr(n, "embed"))
                                .and_then(|id| links.iter().find(|r| r.id == id && !r.external))
                                .and_then(|r| part(&path, &r.target));
                            name.and_then(|p| {
                                if let Some(h) = images.get(&p) {
                                    return Some(h.clone());
                                }
                                let suffix = p.rsplit('.').next()?.to_ascii_lowercase();
                                if !matches!(
                                    suffix.as_str(),
                                    "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp"
                                ) {
                                    return None;
                                }
                                let data =
                                    read_part(&mut z, &p, image_budget.min(16 * 1024 * 1024))
                                        .ok()?;
                                image_budget -= data.len() as u64;
                                let h = image::Handle::from_bytes(data);
                                images.insert(p, h.clone());
                                Some(h)
                            })
                            .map_or(PptVisual::Unsupported, PptVisual::Image)
                        }
                        _ => PptVisual::Unsupported,
                    };
                    slide.unsupported |= matches!(visual, PptVisual::Unsupported)
                        || xf.is_some_and(|n| {
                            ["rot", "flipH", "flipV"]
                                .iter()
                                .any(|a| n.attribute(*a).is_some())
                        });
                    let name = descendant(node, "cNvPr")
                        .and_then(|n| n.attribute("name"))
                        .unwrap_or(tag)
                        .to_owned();
                    slide.shapes.push(PptShape {
                        index: Some(i),
                        name,
                        text: txt,
                        xywh,
                        size,
                        align: PptAlign::read(ppr.and_then(|n| n.attribute("algn"))),
                        fg,
                        fill,
                        bold: rpr
                            .and_then(|r| r.attribute("b"))
                            .or_else(|| {
                                body.and_then(|b| descendant(b, "endParaRPr")?.attribute("b"))
                            })
                            .or_else(|| ppr.and_then(|p| child(p, "defRPr")?.attribute("b")))
                            .map_or(title, |b| matches!(b, "1" | "true")),
                        visual,
                        text_box: body.is_some() && tag == "sp",
                        title,
                        bullets: ppr.is_some_and(|r| {
                            child(r, "buChar").is_some() || child(r, "buAutoNum").is_some()
                        }),
                    });
                }
            }
            slides.push(slide);
            items.push(SourceSlide {
                path,
                id: n.attribute("id").unwrap_or("256").to_owned(),
                rid: rid.to_owned(),
                notes,
                links,
            });
        }
        ensure!(!slides.is_empty(), "演示文稿不包含任何幻灯片");
        Ok(Self {
            width,
            height,
            source: Some(Arc::new(Source {
                bytes,
                slides: items,
                original: slides.clone(),
            })),
            slides,
        })
    }

    pub fn export(&self, path: &Path, replace: bool) -> Result<()> {
        write::export(self, path, replace)
    }

    #[cfg(test)]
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
                shapes.push(make_shape(
                    "Card",
                    "",
                    [x, 0.52, 0.266, 0.275],
                    18.,
                    0x16344b,
                    Some([0xe0f2ec, 0xe6eef8, 0xf5ede0][j]),
                    false,
                    false,
                ));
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
            source: None,
        }
    }

    /// Concise 3-slide product launch template.
    pub fn product_launch() -> Self {
        let mut s1 = PptSlide {
            source: None,
            primary: false,
            shapes: vec![
                make_shape(
                    "Badge",
                    "PRODUCT LAUNCH  ·  2026",
                    [0.08, 0.14, 0.50, 0.05],
                    14.,
                    0x5eead4,
                    None,
                    true,
                    false,
                ),
                make_shape(
                    "Title",
                    "新一代原生智能工作台",
                    [0.08, 0.26, 0.84, 0.18],
                    50.,
                    0xffffff,
                    None,
                    true,
                    true,
                ),
                make_shape(
                    "Subtitle",
                    "文档、表格、演示稿与 AI 深度融合于同一窗口",
                    [0.08, 0.48, 0.78, 0.10],
                    22.,
                    0xcbd5e1,
                    None,
                    false,
                    false,
                ),
            ],
            background: 0x102520,
            notes: "封面页：用简洁深绿底色突出发布主题。".into(),
            unsupported: false,
        };
        s1.shapes.push(make_shape(
            "AccentBar",
            "",
            [0.08, 0.66, 0.14, 0.012],
            12.,
            0x10b981,
            Some(0x10b981),
            false,
            false,
        ));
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
            source: None,
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn make_shape(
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
        fg,
        fill,
        bold,
        visual: PptVisual::Rect,
        text_box: !text.is_empty() || name == "文本框" || name == "Text box",
        title,
        bullets: false,
    }
}

pub(super) fn named(n: Node<'_, '_>, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name
}

pub(super) fn child<'a, 'd>(n: Node<'a, 'd>, name: &str) -> Option<Node<'a, 'd>> {
    n.children().find(|n| named(*n, name))
}

pub(super) fn descendant<'a, 'd>(n: Node<'a, 'd>, name: &str) -> Option<Node<'a, 'd>> {
    n.descendants().find(|n| named(*n, name))
}

pub(super) fn tree<'a, 'd>(n: Node<'a, 'd>) -> Option<Node<'a, 'd>> {
    child(child(n, "cSld")?, "spTree")
}

pub(super) fn notes_body<'a, 'd>(n: Node<'a, 'd>) -> Option<Node<'a, 'd>> {
    tree(n)?
        .children()
        .find(|q| descendant(*q, "ph").is_some_and(|p| p.attribute("type") == Some("body")))
        .and_then(|n| child(n, "txBody"))
}

pub(super) fn text_of(n: Node<'_, '_>) -> String {
    n.children()
        .filter(|p| named(*p, "p"))
        .map(|p| {
            p.children()
                .filter_map(|r| {
                    if named(r, "br") {
                        Some("\n")
                    } else {
                        child(r, "t").and_then(|n| n.text())
                    }
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn num(n: Node<'_, '_>, key: &str) -> Option<f32> {
    n.attribute(key)?
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
}

fn geometry(n: Node<'_, '_>, w: f32, h: f32) -> Option<[f32; 4]> {
    let o = child(n, "off")?;
    let e = child(n, "ext")?;
    Some([
        num(o, "x")? / w,
        num(o, "y")? / h,
        num(e, "cx")? / w,
        num(e, "cy")? / h,
    ])
}

fn placeholder_matches(p: Node<'_, '_>, q: Node<'_, '_>) -> bool {
    p.attribute("idx").unwrap_or("0") == q.attribute("idx").unwrap_or("0")
        && p.attribute("type").unwrap_or("obj") == q.attribute("type").unwrap_or("obj")
}

fn solid(n: Node<'_, '_>) -> Option<u32> {
    let f = child(n, "solidFill")?;
    let color = child(f, "srgbClr")?;
    u32::from_str_radix(color.attribute("val")?, 16)
        .ok()
        .filter(|v| *v <= 0xffffff)
}

pub(super) fn rel_attr<'a>(node: Node<'a, '_>, key: &str) -> Option<&'a str> {
    node.attributes()
        .find(|a| {
            a.name() == key
                && a.namespace()
                    .is_some_and(|ns| ns.ends_with("/relationships"))
        })
        .map(|a| a.value())
}

pub(super) fn rel_name(owner: &str) -> String {
    let (dir, name) = owner.rsplit_once('/').unwrap_or(("", owner));
    if dir.is_empty() {
        format!("_rels/{name}.rels")
    } else {
        format!("{dir}/_rels/{name}.rels")
    }
}

pub(super) fn part(owner: &str, target: &str) -> Option<String> {
    if target.contains(['\\', '\0', '?', '#']) || target.starts_with("//") {
        return None;
    }
    let target = urlencoding::decode(target).ok()?;
    if target.contains(['\\', '\0', ':', '?', '#']) {
        return None;
    }
    let mut out: Vec<&str> = if target.starts_with('/') {
        vec![]
    } else {
        owner
            .rsplit_once('/')
            .map_or_else(Vec::new, |(dir, _)| dir.split('/').collect())
    };
    for s in target.split('/') {
        match s {
            "" | "." => {}
            ".." => {
                out.pop()?;
            }
            _ => out.push(s),
        }
    }
    (!out.is_empty()).then(|| out.join("/"))
}

pub(super) fn relationships(
    z: &mut ZipArchive<Cursor<Arc<[u8]>>>,
    owner: &str,
) -> Result<Vec<Link>> {
    let name = rel_name(owner);
    if z.index_for_name(&name).is_none() {
        return Ok(vec![]);
    }
    let doc = xml(z, &name)?;
    let doc = Document::parse(&doc)?;
    Ok(doc
        .root_element()
        .children()
        .filter(|n| named(*n, "Relationship"))
        .filter_map(|n| {
            Some(Link {
                id: n.attribute("Id")?.into(),
                kind: n.attribute("Type")?.into(),
                target: n.attribute("Target")?.into(),
                external: n.attribute("TargetMode") == Some("External"),
            })
        })
        .collect())
}

pub(super) fn read_part(
    z: &mut ZipArchive<Cursor<Arc<[u8]>>>,
    name: &str,
    limit: u64,
) -> Result<Vec<u8>> {
    let f = z
        .by_name(name)
        .with_context(|| format!("缺少演示文稿部件 {name}"))?;
    ensure!(f.size() <= limit, "部件体积超出限制: {name}");
    let mut data = Vec::new();
    f.take(limit + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= limit, "部件体积超出限制: {name}");
    Ok(data)
}

pub(super) fn xml(z: &mut ZipArchive<Cursor<Arc<[u8]>>>, name: &str) -> Result<String> {
    Ok(String::from_utf8(read_part(z, name, MAX_XML)?)?)
}

/// Cross-platform relative path validation for newly created `.pptx` files.
pub fn normalize_new_ppt_relpath(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("请输入演示文稿路径，例如 decks/q3-review.pptx".to_string());
    }
    let stripped = trimmed
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| trimmed.strip_prefix(r"\\?\"))
        .unwrap_or(trimmed);
    if stripped.starts_with('/') || stripped.starts_with('\\') {
        return Err("新建路径必须位于当前工作区内（请使用相对路径）".to_string());
    }
    let bytes = stripped.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err("新建路径不能使用绝对盘符（请使用工作区相对路径）".to_string());
    }
    let normalized = stripped.replace('\\', "/");
    let mut parts = Vec::new();
    for seg in normalized.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err("路径不能包含上级目录跳转（..）".to_string());
        }
        if seg.contains('\0') {
            return Err("路径包含非法字符".to_string());
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        return Err("请输入有效文件名".to_string());
    }
    let mut rel = parts.join("/");
    if !rel.to_ascii_lowercase().ends_with(".pptx") {
        rel.push_str(".pptx");
    }
    Ok(rel)
}

/// Strip Windows verbatim `\\?\` prefix for display and path comparisons.
pub fn strip_verbatim_path(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

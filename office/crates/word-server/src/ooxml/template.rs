use super::*;
use package::Parts;

pub fn new_package() -> Parts {
    let mut parts = Parts::new();
    for (part, data) in [
        (
            CONTENT_TYPES,
            format!(
                r#"<Types xmlns="{CT}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/><Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/></Types>"#
            ),
        ),
        (
            "_rels/.rels",
            format!(
                r#"<Relationships xmlns="{REL}"><Relationship Id="rId1" Type="{R}/officeDocument" Target="word/document.xml"/><Relationship Id="rId2" Type="{REL}/metadata/core-properties" Target="docProps/core.xml"/></Relationships>"#
            ),
        ),
        (
            DOC_RELS,
            format!(
                r#"<Relationships xmlns="{REL}"><Relationship Id="rId1" Type="{R}/styles" Target="styles.xml"/><Relationship Id="rId2" Type="{R}/numbering" Target="numbering.xml"/></Relationships>"#
            ),
        ),
        (STYLES, styles()),
        (NUM, numbering(0, 1, 1, 2)),
    ] {
        parts.insert(part.into(), data.into_bytes());
    }
    parts
}

pub fn styles() -> String {
    let mut out = format!(
        r#"<w:styles xmlns:w="{W}"><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>"#
    );
    for level in 1..=6 {
        let size = [48, 34, 28, 24, 22, 20][level - 1];
        let outline = level - 1;
        out.push_str(&format!(r#"<w:style w:type="paragraph" w:styleId="Heading{level}"><w:name w:val="heading {level}"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="240" w:after="120"/><w:outlineLvl w:val="{outline}"/></w:pPr><w:rPr><w:b/><w:sz w:val="{size}"/></w:rPr></w:style>"#));
    }
    out.push_str("</w:styles>");
    out
}

pub fn numbering(a1: u32, a2: u32, n1: u32, n2: u32) -> String {
    let mut out = format!(r#"<w:numbering xmlns:w="{W}">"#);
    for (id, ordered) in [(a1, false), (a2, true)] {
        out += &format!(
            r#"<w:abstractNum w:abstractNumId="{id}"><w:multiLevelType w:val="multilevel"/>"#
        );
        for level in 0..9 {
            let (fmt, text) = if ordered {
                ("decimal", format!("%{}.", level + 1))
            } else {
                ("bullet", "•".into())
            };
            let left = 720 + 360 * level;
            out += &format!(
                r#"<w:lvl w:ilvl="{level}"><w:start w:val="1"/><w:numFmt w:val="{fmt}"/><w:lvlText w:val="{text}"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="{left}" w:hanging="360"/></w:pPr></w:lvl>"#
            );
        }
        out += "</w:abstractNum>";
    }
    for (id, aid) in [(n1, a1), (n2, a2)] {
        out += &format!(r#"<w:num w:numId="{id}"><w:abstractNumId w:val="{aid}"/></w:num>"#);
    }
    out + "</w:numbering>"
}

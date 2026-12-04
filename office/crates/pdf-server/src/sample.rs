use anyhow::Result;
use lopdf::{
    content::{Content, Operation},
    dictionary, Document, Object, Stream,
};

pub fn generate() -> Result<Vec<u8>> {
    let mut doc = Document::with_version("1.7");
    let root = doc.new_object_id();
    let regular = doc.add_object(dictionary! {"Type"=>"Font", "Subtype"=>"Type1", "BaseFont"=>"Helvetica", "Encoding"=>"WinAnsiEncoding"});
    let bold = doc.add_object(dictionary! {"Type"=>"Font", "Subtype"=>"Type1", "BaseFont"=>"Helvetica-Bold", "Encoding"=>"WinAnsiEncoding"});
    let fonts = doc.add_object(dictionary! {"Font"=>dictionary! {"F1"=>regular,"F2"=>bold}});
    let mut pages = Vec::new();
    let mut titles = Vec::new();
    for (i, (kicker, title, subtitle, section, body)) in [
        (
            "01 / OVERVIEW",
            "The Paper Trail",
            "A field guide to working with PDFs",
            "01  Read with intent",
            [
                "Keep source documents intact while you review, mark up, and share.",
                "Search every page for a keyword, or follow the document outline.",
                "Use highlights to capture the ideas you want to return to.",
            ],
        ),
        (
            "02 / WORKFLOW",
            "A Better Review",
            "From first read to a clean handoff",
            "02  Make the evidence visible",
            [
                "Start by looking for a recurring keyword in the source document.",
                "Draw a box around a detail or leave a short note beside it.",
                "Turn a landscape page before sending it to your team.",
            ],
        ),
        (
            "03 / HANDOFF",
            "Ready to Share",
            "A short checklist for your final PDF",
            "03  Export with confidence",
            [
                "Confirm that the page order and orientation tell the right story.",
                "Export the marked-up copy and keep the original for reference.",
                "Search for the keyword again to verify the text is still selectable.",
            ],
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let mut ops = vec![];
        let mut rect = |x, y, w, h, color: [f32; 3]| {
            ops.push(Operation::new(
                "rg",
                color.into_iter().map(Object::from).collect(),
            ));
            ops.push(Operation::new("re", vec![x, y, w, h]));
            ops.push(Operation::new("f", vec![]));
        };
        rect(
            56.into(),
            727.into(),
            500.into(),
            1.into(),
            [0.80, 0.84, 0.83],
        );
        rect(
            56.into(),
            518.into(),
            500.into(),
            2.into(),
            [0.06, 0.38, 0.31],
        );
        rect(
            56.into(),
            153.into(),
            500.into(),
            88.into(),
            [0.91, 0.96, 0.94],
        );
        rect(
            56.into(),
            70.into(),
            500.into(),
            1.into(),
            [0.80, 0.84, 0.83],
        );
        let mut text = |x: i32, y: i32, size: i32, font: &str, s: &str, color: [f32; 3]| {
            ops.extend([
                Operation::new("rg", color.into_iter().map(Object::from).collect()),
                Operation::new("BT", vec![]),
                Operation::new(
                    "Tf",
                    vec![Object::Name(font.as_bytes().to_vec()), size.into()],
                ),
                Operation::new("Td", vec![x.into(), y.into()]),
                Operation::new("Tj", vec![Object::string_literal(s)]),
                Operation::new("ET", vec![]),
            ]);
        };
        let ink = [0.08, 0.14, 0.13];
        let green = [0.06, 0.38, 0.31];
        text(56, 745, 10, "F2", "PDF STUDIO / FIELD NOTES", green);
        text(56, 647, 11, "F2", kicker, green);
        text(56, 592, 48, "F2", title, ink);
        text(57, 552, 18, "F1", subtitle, [0.31, 0.39, 0.37]);
        text(56, 472, 21, "F2", section, ink);
        for (j, line) in body.iter().enumerate() {
            text(56, 427 - (j as i32) * 27, 13, "F1", line, ink);
        }
        text(74, 209, 10, "F2", "WORKING COPY", green);
        text(
            74,
            181,
            13,
            "F1",
            "Keep the original. Share the annotated copy.",
            ink,
        );
        text(56, 50, 9, "F2", "THE PAPER TRAIL / SAMPLE DOCUMENT", green);
        text(518, 50, 9, "F2", &format!("0{} / 03", i + 1), green);
        let stream = doc.add_object(Stream::new(
            dictionary! {},
            Content { operations: ops }.encode()?,
        ));
        pages.push(doc.add_object(dictionary! {"Type"=>"Page","Parent"=>root,"Contents"=>stream}));
        titles.push(title);
    }
    doc.set_object(root,dictionary! {"Type"=>"Pages","Kids"=>pages.iter().copied().map(Object::Reference).collect::<Vec<_>>(),"Count"=>3,"MediaBox"=>vec![0.into(),0.into(),612.into(),792.into()],"Resources"=>fonts});
    let outline = doc.new_object_id();
    let items: Vec<_> = (0..pages.len()).map(|_| doc.new_object_id()).collect();
    for (i, &id) in items.iter().enumerate() {
        let mut item = dictionary! {"Title"=>Object::string_literal(titles[i]),"Parent"=>outline,"Dest"=>vec![Object::Reference(pages[i]),Object::Name(b"Fit".to_vec())]};
        if i > 0 {
            item.set("Prev", items[i - 1]);
        }
        if i + 1 < items.len() {
            item.set("Next", items[i + 1]);
        }
        doc.set_object(id, item);
    }
    doc.set_object(
        outline,
        dictionary! {"Type"=>"Outlines","First"=>items[0],"Last"=>items[2],"Count"=>3},
    );
    let catalog = doc.add_object(dictionary! {"Type"=>"Catalog","Pages"=>root,"Outlines"=>outline});
    let info = doc.add_object(dictionary! {"Title"=>Object::string_literal("The Paper Trail"),"Author"=>Object::string_literal("PDF Studio")});
    doc.trailer.set("Root", catalog);
    doc.trailer.set("Info", info);
    crate::save(doc)
}

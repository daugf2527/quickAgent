use crate::model::{Block, Document, Heading};
use serde_json::{Value, json};

pub const TITLE: &str = "Fieldwork Report";

pub fn document() -> Document {
    let para = |id, text| json!({"id":id,"type":"paragraph","runs":[{"text":text}],"align":"left"});
    let heading =
        |id, level, text| json!({"id":id,"type":"heading","level":level,"runs":[{"text":text}]});
    let item = |id, text| json!({"id":id,"type":"list_item","level":0,"ordered":false,"runs":[{"text":text}]});
    let rows = [
        ["Workstream", "Owner", "Status"],
        ["Site interviews", "A. Chen", "Complete"],
        ["Sample validation", "M. Rivera", "In review"],
        ["Briefing draft", "J. Patel", "Scheduled"],
    ]
    .into_iter()
    .enumerate()
    .map(|(r, values)| {
        let cells = values.into_iter().enumerate().map(|(c, text)| {
            json!({"id":format!("cell-{r}-{c}"),"blocks":[para(format!("cell-p-{r}-{c}"), text)]})
        }).collect::<Vec<Value>>();
        json!({"cells":cells})
    })
    .collect::<Vec<Value>>();
    let selected = json!({"id":"p_summary","type":"paragraph","align":"left","runs":[
        {"text":"The spring field review is complete. Three teams documented the current process and agreed on a shared set of measures for the next cycle.","fontFamily":"Aptos","fontSizePt":11}
    ]});
    let raw = [
        heading("h_report", 1, TITLE),
        para(
            "p_deck".to_owned(),
            "Operations research  /  Spring cycle  /  12 March 2026",
        ),
        heading("h_summary", 2, "01  Executive summary"),
        selected,
        heading("h_findings", 3, "Key findings"),
        item(
            "p_list1",
            "Interviews are complete across all three pilot sites.",
        ),
        item(
            "p_list2",
            "Sample validation remains the only dependency for sign-off.",
        ),
        heading("h_status", 2, "02  Workstream status"),
        json!({"id":"t_status","type":"table","rows":rows}),
        heading("h_next", 2, "03  Next steps"),
        para(
            "p_next".to_owned(),
            "Close the validation review, record exceptions, and circulate the briefing before the April planning meeting.",
        ),
        heading("h_notes", 3, "Review notes"),
        para(
            "p_notes".to_owned(),
            "This report reflects interviews recorded during the pilot. Open questions will be reviewed with the workstream owners at the next coordination meeting.",
        ),
    ];
    let blocks: Vec<Block> = raw
        .into_iter()
        .map(|b| serde_json::from_value(b).expect("valid demo block"))
        .collect();
    let outline = blocks
        .iter()
        .filter(|b| b.kind == "heading")
        .map(|b| Heading {
            id: b.id.clone(),
            level: b.level,
            text: b.text(),
        })
        .collect();
    let words = blocks
        .iter()
        .map(|b| {
            b.text().split_whitespace().count()
                + b.rows
                    .iter()
                    .flat_map(|r| &r.cells)
                    .map(|c| c.text().split_whitespace().count())
                    .sum::<usize>()
        })
        .sum();
    Document {
        path: None,
        outline,
        blocks,
        words,
        tables: 1,
    }
}

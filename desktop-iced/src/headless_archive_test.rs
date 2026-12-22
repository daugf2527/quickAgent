use super::*;
use crate::state::{PreviewReview, file_project};
use excel_editor_engine::{
    codec,
    model::{Cell, Workbook},
};
use quickagent_bridge::engineering::{archive, review};
use rust_docx::{ast::*, ooxml};
use std::fs;
use std::sync::atomic::AtomicBool;
#[test]
fn filing_from_chat() {
    let _guard = super::super::tests::UI_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
        .block_on(exercise_filing());
}
async fn exercise_filing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("东区项目");
    fs::create_dir_all(root.join("图纸")).unwrap();
    let ws = root.to_string_lossy().to_string();
    let original = "图号 T-01 版次 A\n东区 通道净宽4.0m";
    fs::write(root.join("图纸/平面图_A版.txt"), original).unwrap();
    fs::write(
        root.join("图纸/平面图_B版.txt"),
        "图号 T-01 版次 B\n东区 通道净宽4.2m",
    )
    .unwrap();
    fs::write(
        root.join("图纸/平面图_B版复印件.txt"),
        "图号 T-01 版次 B\n东区 通道净宽4.3m",
    )
    .unwrap();
    fs::write(root.join("图纸/副本.txt"), original).unwrap();
    fs::write(root.join("缺少部位.txt"), "通道净宽4.6m").unwrap();
    fs::write(root.join("损坏.pdf"), "invalid file").unwrap();
    fs::write(root.join("资料.pdf"), rust_pdf::sample::generate().unwrap()).unwrap();
    let doc = Document {
        blocks: vec![Block::Paragraph {
            id: "a".into(),
            align: Default::default(),
            runs: vec![Run {
                text: "东区 通道净宽按原图采用4.0m。".into(),
                ..Default::default()
            }],
        }],
        ..Default::default()
    };
    fs::write(root.join("施工方案.docx"), ooxml::export(&doc).unwrap()).unwrap();
    let mut book = Workbook::blank();
    book.sheets[0].name = "输入".into();
    for (key, val) in [
        ("A1", "部位"),
        ("B1", "通道净宽(m)"),
        ("A2", "东区"),
        ("B2", "4.0"),
        ("A3", "西区"),
        ("B3", "4.2"),
    ] {
        book.sheets[0]
            .cells
            .insert(key.into(), Cell::from_raw(val.into()));
    }
    fs::write(root.join("计算书.xlsx"), codec::encode(&book).unwrap()).unwrap();
    let mut s = HeadlessSession::new(Size::new(1360., 830.), 1., Some("tiny-skia"), None, 1500)
        .await
        .unwrap();
    let app = &mut s.app.state;
    app.active_dock = ActiveDock::Home;
    app.hero_mode = false;
    app.right_open = true;
    app.right_panel_width = 540.;
    app.selected_workspace = Some(ws.clone());
    app.switch_main_draft(SidebarMode::Code, Some("archive-demo".into()));
    app.preview_review = PreviewReview::new(dir.path().into());
    app.transcript_blocks = vec![TranscriptBlock::Assistant {
        seq: 1,
        turn: 1,
        text: "请核对东区通道的图纸、方案和计算书。".into(),
        reasoning: String::new(),
        streaming: false,
        tool_progress: None,
        question: None,
    }]
    .into();
    click(&mut s, "意见").await;
    click(&mut s, "资料建档").await;
    click(&mut s, "扫描当前项目").await;
    for _ in 0..80 {
        if s.app
            .state
            .preview_review
            .book(&ws)
            .unwrap()
            .desk
            .filing
            .job
            .is_empty()
        {
            break;
        }
        s.pump_task(iced::Task::none(), Duration::from_millis(100))
            .await;
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    let f = &s.app.state.preview_review.book(&ws).unwrap().desk.filing;
    assert_eq!(f.status, "建档完成", "{:?}", f.data);
    let a = archive::load(&root).unwrap();
    assert_eq!(a.files.len(), 9, "{a:?}");
    assert_eq!(a.links.len(), 2, "{a:?}");
    let east = a.links.iter().find(|g| g.part == "东区").unwrap();
    assert!(east.mismatch);
    assert_eq!(east.members.len(), 5, "{a:?}");
    assert!(
        a.files
            .iter()
            .any(|f| f.kind == "计算书" && f.facts[0].locator.contains("B2"))
    );
    assert!(
        a.files
            .iter()
            .any(|f| f.kind == "方案" && !f.facts.is_empty())
    );
    assert!(
        a.files
            .iter()
            .any(|f| f.path == "资料.pdf" && f.warnings.is_empty())
    );
    assert!(a.issues.iter().any(|s| s.contains("同图号同版")));
    assert!(a.issues.iter().any(|s| s.contains("损坏.pdf")));
    assert_eq!(f.data, a);
    let query = review(
        &root,
        serde_json::json!({"action":"query","query":"通道净宽"}),
    )
    .unwrap();
    assert_eq!(query["archive"]["groups"].as_array().unwrap().len(), 2);
    shot(&mut s, "archive").await;
    click(&mut s, "图纸 4").await;
    shot(&mut s, "drawings").await;
    click(&mut s, &format!("待核 {}", a.issues.len())).await;
    shot(&mut s, "warnings").await;
    let folder = ws.clone();
    let b = tokio::task::spawn_blocking(move || {
        assert!(file_project(&folder, &folder, &AtomicBool::new(true)).is_err());
        assert!(
            file_project(
                &folder,
                Path::new(&folder).parent().unwrap().to_str().unwrap(),
                &AtomicBool::new(false)
            )
            .is_err()
        );
        file_project(&folder, &folder, &AtomicBool::new(false)).unwrap()
    })
    .await
    .unwrap();
    assert_eq!(a, b);
    fs::write(root.join("计算书.xlsx"), "已换版").unwrap();
    let q = a.query(&root, "东区");
    assert!(
        q["groups"][0]["uses"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["kind"] == "计算书" && v["current"] == false)
    );
    let f = ws.clone();
    let sub = tokio::task::spawn_blocking(move || {
        file_project(&f, &format!("{f}/图纸"), &AtomicBool::new(false))
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(sub.files.len(), 9);
    assert!(
        sub.files
            .iter()
            .any(|f| f.kind == "计算书" && !f.facts.is_empty())
    );
    assert_eq!(
        fs::read_to_string(root.join("图纸/平面图_A版.txt")).unwrap(),
        original
    );
}
#[test]
fn archive_native_cad() {
    let Ok(path) = std::env::var("QA_ARCHIVE_DXF") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::copy(path, root.join("测试图.dxf")).unwrap();
    let ws = root.to_string_lossy().to_string();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let result = rt
        .block_on(rt.spawn_blocking(move || file_project(&ws, &ws, &AtomicBool::new(false))))
        .unwrap()
        .unwrap();
    assert_eq!(result.files.len(), 1);
    assert_eq!(result.files[0].number, "T-07", "{result:?}");
    assert_eq!(result.files[0].revision, "A", "{result:?}");
    assert_eq!(result.files[0].facts.len(), 1, "{result:?}");
}

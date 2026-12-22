use super::*;
use crate::kernel::compute_doc_version;
use crate::state::{
    Desk, NoteAction, PreviewNote, PreviewQuote, PreviewReview, ReviewAnchor, Suggestion, Work,
    plain, ref_note,
};
use std::fs;
#[path = "headless_engineering_test.rs"]
mod engineering_test;

fn desk(s: &HeadlessSession) -> &Desk {
    &s.app
        .state
        .preview_review
        .book(&s.app.state.active_workspace())
        .unwrap()
        .desk
}
async fn type_text(s: &mut HeadlessSession, t: &str) {
    let event = iced::advanced::graphics::core::input_method::Event::Commit(t.into());
    s.sync_ui_events(&[Event::InputMethod(event)], Duration::from_millis(120))
        .await;
}
#[test]
fn review_from_chat() {
    let _guard = super::super::tests::UI_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(exercise());
}
async fn exercise() {
    let mut s = HeadlessSession::new(Size::new(1360., 800.), 1., Some("tiny-skia"), None, 1500)
        .await
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("桥梁工程");
    fs::create_dir_all(&ws).unwrap();
    let phrase = "支架间距按计算书确定。";
    let body = format!("# 支架施工方案\n\n## 编制依据\n\n{phrase}\n\n## 现场布置\n\n{phrase}");
    let new = "支架间距按计算书确定，施工前复核现场记录。";
    let md = ws.join("方案.md");
    fs::write(&md, &body).unwrap();
    fs::write(ws.join("计算书.pdf"), rust_pdf::sample::generate().unwrap()).unwrap();
    let app = &mut s.app.state;
    app.active_dock = ActiveDock::Home;
    app.hero_mode = false;
    app.right_open = false;
    app.preview_review = PreviewReview::new(tmp.path().into());
    app.right_panel_width = 520.;
    app.selected_workspace = Some(ws.to_string_lossy().into_owned());
    app.switch_main_draft(SidebarMode::Code, Some("review-case".into()));
    app.set_draft("这两处是否一致？");
    app.transcript_blocks = vec![
        TranscriptBlock::User {
            seq: 1,
            turn: 1,
            text: "给我看一下方案和计算书。".into(),
            studio_badge: None,
            attachments: vec![],
            interjection: false,
        },
        TranscriptBlock::Assistant {
            seq: 2,
            turn: 1,
            text: "请核对以下文件。\n\n- [方案.md](方案.md)\n- [计算书.pdf](计算书.pdf)".into(),
            reasoning: String::new(),
            streaming: false,
            tool_progress: None,
            question: None,
        },
    ]
    .into();
    click(&mut s, "计算书.pdf").await;
    click(&mut s, "下一页").await;
    select(&mut s, "A Better Review", 0).await;
    click(&mut s, "问 AI").await;
    click(&mut s, "方案.md").await;
    select(&mut s, phrase, 0).await;
    click(&mut s, "问 AI").await;
    assert_eq!(s.app.state.composer_quotes.len(), 2);
    shot(&mut s, "multi").await;
    select(&mut s, phrase, 0).await;
    click(&mut s, "审阅").await;
    click(&mut s, "查看出处").await;
    click(&mut s, "设为依据").await;
    assert_eq!(desk(&s).journal.links.len(), 1);
    click(&mut s, "收起").await;
    select(&mut s, phrase, 0).await;
    click(&mut s, "审阅").await;
    click(&mut s, "关联查找").await;
    assert_eq!(desk(&s).hits.len(), 2);
    shot(&mut s, "search").await;
    click(&mut s, "收起").await;
    select(&mut s, phrase, 0).await;
    click(&mut s, "审阅").await;
    click(&mut s, "锁定选区").await;
    assert_eq!(desk(&s).journal.locks.len(), 1);
    click(&mut s, "收起").await;
    for accept in [false, true] {
        select(&mut s, phrase, 1).await;
        click(&mut s, "审阅").await;
        click(&mut s, "手动修改").await;
        type_text(&mut s, new).await;
        assert_eq!(desk(&s).input.text(), new);
        click(&mut s, "对比改稿").await;
        assert_eq!(fs::read_to_string(&md).unwrap(), body);
        shot(&mut s, "compare").await;
        check_position(&mut s);
        if !accept {
            click(&mut s, "收起").await;
            assert!(desk(&s).folded);
            click(&mut s, "展开").await;
            click(&mut s, "定位原文").await;
            check_position(&mut s);
            assert_eq!(s.app.state.active_preview_tab().unwrap().path, "方案.md");
            assert_eq!(s.app.state.draft, "这两处是否一致？");
        }
        click(&mut s, if accept { "接受修改" } else { "拒绝" }).await;
        assert!(s.find_text_nodes("待确认建议", true).is_empty());
        assert_eq!(
            s.find_text_nodes(phrase, true)
                .into_iter()
                .filter(|n| n.x > 800.)
                .count(),
            if accept { 1 } else { 2 }
        );
        let expected = if accept {
            format!("{}{new}", body.strip_suffix(phrase).unwrap())
        } else {
            body.clone()
        };
        assert_eq!(fs::read_to_string(&md).unwrap(), expected);
    }
    click(&mut s, "意见").await;
    click(&mut s, "历史与锁定").await;
    assert_eq!(desk(&s).snapshot(0).unwrap(), body.as_bytes());
    shot(&mut s, "history").await;
    click(&mut s, "撤销上次修订").await;
    assert_eq!(fs::read_to_string(&md).unwrap(), body);
    let context = s
        .app
        .state
        .take_composer(PermissionTarget::Main)
        .context
        .unwrap();
    assert!(
        context.contains("方案.md")
            && context.contains("计算书.pdf")
            && context.contains("第 2 页")
            && context.contains("A Better Review")
    );
    let mut reloaded = PreviewReview::new(tmp.path().into());
    let book = reloaded.ensure(ws.to_str().unwrap());
    assert_eq!(book.desk.journal.history.len(), 2);
    assert_eq!(book.desk.journal.locks.len(), 1);
    assert_eq!(book.desk.journal.links.len(), 1);
    let key = ws.to_str().unwrap().to_string();
    let draft = "核对材料。\n核对日期。";
    let path = "核对.txt";
    fs::write(ws.join(path), draft).unwrap();
    let mut a = note(path, draft.as_bytes(), "核对材料。", 0);
    a.comment = "补充证明".into();
    let mut b = note(path, draft.as_bytes(), "核对日期。", "核对材料。\n".len());
    b.comment = "补充记录".into();
    let mut c = note(path, draft.as_bytes(), "核对日期。", "核对材料。\n".len());
    c.comment = "待核实".into();
    s.app
        .state
        .preview_review
        .ensure(&key)
        .persist(vec![a.clone(), b.clone(), c.clone()])
        .unwrap();
    let event = |w| Message::PreviewReview(NoteAction::Work(w));
    s.app.state.client = Some(Arc::new(KernelClient::test_client()));
    let pending = s.app.update(event(Work::Generate(true)));
    let job = desk(&s).job.clone();
    assert_eq!(desk(&s).proposals.iter().filter(|s| s.pending).count(), 3);
    drop(pending);
    let reply = |job: &str, n: &PreviewNote, t: &str| {
        event(Work::Reply(
            key.clone(),
            job.into(),
            n.id.clone(),
            Ok(serde_json::json!({"replacement":t,"reason":"据审阅意见补充"}).to_string()),
        ))
    };
    let _ = s.app.update(reply("stale", &a, "过期"));
    assert!(desk(&s).proposals[0].pending);
    let _ = s.app.update(reply(&job, &a, "核对材料合格证明。"));
    let _ = s.app.update(reply(&job, &b, "核对记录日期。"));
    let _ = s.app.update(reply(&job, &c, "过期文本"));
    assert_eq!(fs::read_to_string(ws.join(path)).unwrap(), draft);
    shot(&mut s, "batch").await;
    check_position(&mut s);
    for n in [&a, &b, &c] {
        let _ = s.app.update(event(Work::Accept(n.id.clone())));
    }
    assert_eq!(
        fs::read_to_string(ws.join(path)).unwrap(),
        "核对材料合格证明。\n核对记录日期。"
    );
    assert_eq!(s.app.state.preview_review.ensure(&key).pending(), 1);
    assert_eq!(desk(&s).proposals.len(), 1);
    let _ = s.app.update(event(Work::Reject(c.id)));
    assert_eq!(s.app.state.preview_review.ensure(&key).pending(), 1);
}
fn check_position(s: &mut HeadlessSession) {
    let headers = s.find_text_nodes("待确认建议", true);
    assert_eq!(headers.len(), 1);
    let input = s
        .collect_tree()
        .into_iter()
        .find(|n| {
            n.id.as_deref()
                .is_some_and(|id| id.contains("main-chat-input"))
        })
        .expect("main chat composer");
    assert!(
        headers[0].cy < input.y
            && headers[0].x < input.x + input.width
            && headers[0].x >= input.x - 26.
    );
}

#[test]
fn rag_original_in_chat() {
    let _guard = super::super::tests::UI_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async{
    use crate::state::RagAction;
    let mut s=HeadlessSession::new(Size::new(1360.,800.),1.,Some("tiny-skia"),None,1500).await.unwrap();
    let tmp=tempfile::tempdir().unwrap();let ws=tmp.path().to_string_lossy().to_string();
    let phrase="复测结果应留存记录。";let path="施工方案.md";
    fs::write(tmp.path().join(path),phrase).unwrap();
    let app=&mut s.app.state;app.active_dock=ActiveDock::Home;app.hero_mode=false;app.right_panel_width=520.;
    app.selected_workspace=Some(ws.clone());app.switch_main_draft(SidebarMode::Code,Some("rag-demo".into()));
    app.preview_review=PreviewReview::new(tmp.path().into());
    let name="十四局工程.检索知识库";
    let result=serde_json::json!({"base_url":"http://example.invalid","ok":true,"evidence_status":"sufficient","text_matches":[{"filename":"示例项目测量管理办法.pdf","doc_id":"demo-01","chunk_id":"part-02","content_version":1,"snippet":"复测后应登记日期、测点和复核人员。","prev_snippet":"复测资料按工区归档。","next_snippet":"记录应随附测量原始数据。","page_start":12,"section_path":["第四章","记录与归档"]}]});
    let mut result=result;
    let live=std::env::var("QA_RAG_LOCAL_FIXTURE").ok();
    if let Some(url)=&live{
        assert!(url.starts_with("http://127.0.0.1:")&&url==&crate::state::configured());
        result["base_url"]=url.clone().into();
    }
    app.transcript_blocks=vec![
    TranscriptBlock::Tool{seq:1,call_id:"demo".into(),name:name.into(),meta:crate::tool_format::classify_tool(name,&serde_json::Value::Null,&result,"done",None),status:"done".into(),full_result:result.to_string().into(),full_args:Default::default(),detail_seq:None,result_preview:String::new()},
    TranscriptBlock::Assistant{seq:2,turn:1,text:"请核对 [施工方案.md](施工方案.md)".into(),reasoning:String::new(),streaming:false,tool_progress:None,question:None}].into();
    let t=s.app.update(Message::PreviewFile(path.into()));s.pump_task(t,Duration::from_millis(800)).await;
    select(&mut s,phrase,0).await;click(&mut s,"审阅").await;click(&mut s,"查看出处").await;
    assert_eq!(desk(&s).rag.hits.len(),1);assert!(desk(&s).journal.citations.is_empty());
    click(&mut s,"关联片段").await;
    let h=desk(&s).journal.citations[0].1.clone();
    assert_eq!(PreviewReview::new(tmp.path().into()).ensure(&ws).desk.journal.citations.len(),1);
    click(&mut s,"定位原文").await;
    if live.is_none(){assert!(desk(&s).rag.now.as_ref().unwrap().is_err());}
    let mut raw=serde_json::json!({"chunk_id":"part-02","doc_id":"wrong","content_version":2,"content":"复测后应登记日期、测点、仪器编号和复核人员。","page_start":13,"retrieval_enabled":true});
    assert!(h.verify(&raw).is_err());raw["doc_id"]="demo-01".into();
    let current=h.verify(&raw).unwrap();assert!(current.changed);
    let id=desk(&s).rag.job.clone();
    if live.is_none(){
      let _=s.app.update(Message::PreviewReview(NoteAction::Work(Work::Rag(RagAction::Loaded(id,Ok(current))))));
    }else{
      let v=desk(&s).rag.now.as_ref().unwrap().as_ref().unwrap();assert!(v.changed&&v.page==13&&v.version==2);
    }
    shot(&mut s,"rag-original").await;
    assert_eq!(s.find_text_nodes(&h.snippet,true).len(),1);
    if live.is_some(){
     click(&mut s,"查看原页图").await;
     assert!(desk(&s).rag.image.as_ref().unwrap().is_ok());
    }
    click(&mut s,"返回方案").await;
    assert!(desk(&s).rag.selected.is_empty());assert_eq!(fs::read_to_string(tmp.path().join(path)).unwrap(),phrase);
 });
}
fn note(path: &str, content: &[u8], sel: &str, start: usize) -> PreviewNote {
    ref_note(
        PreviewQuote {
            path: path.into(),
            version: compute_doc_version(content),
            location: "第 1 行".into(),
            text: sel.into(),
        },
        ReviewAnchor::Exact {
            first: 1,
            last: 1,
            start,
        },
    )
}
#[test]
fn protected_ranges_and_version_conflicts() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().to_str().unwrap();
    let mut app = PreviewReview::new(dir.path().into());
    let desk = &mut app.ensure(ws).desk;
    let text = "ab参数\r\n";
    let file = dir.path().join("稿.txt");
    fs::write(&file, text).unwrap();
    let lock = note("稿.txt", text.as_bytes(), "参数", 2);
    desk.change(|j| {
        j.locks.push(lock.clone());
        Ok(())
    })
    .unwrap();
    let bad = note("./稿.txt", text.as_bytes(), "b参", 1);
    assert!(desk.apply(ws, &bad, "x", None).is_err());
    let other = note("稿.txt", text.as_bytes(), "ab", 0);
    desk.apply(ws, &other, "段落", None).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "段落参数\r\n");
    assert!(
        desk.apply(ws, &desk.journal.locks[0].clone(), "x", None)
            .is_err()
    );
    fs::write(&file, "外部修改").unwrap();
    assert!(desk.apply(ws, &other, "禁止覆盖", None).is_err());
    assert_eq!(fs::read_to_string(file).unwrap(), "外部修改");
    assert!(
        desk.apply(ws, &note("../越界", b"abc", "abc", 0), "x", None)
            .is_err()
    );
}
#[test]
fn revise_docx_and_restore_original_bytes() {
    use rust_docx::{ast::*, ooxml};
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().to_str().unwrap();
    let mut app = PreviewReview::new(dir.path().into());
    let desk = &mut app.ensure(ws).desk;
    let doc = Document {
        blocks: vec![Block::Paragraph {
            id: "a".into(),
            align: Default::default(),
            runs: vec![
                Run {
                    text: "核对原".into(),
                    ..Default::default()
                },
                Run {
                    text: "文后签字".into(),
                    ..Default::default()
                },
            ],
        }],
        ..Default::default()
    };
    let path = "方案.docx";
    let file = dir.path().join(path);
    let bytes = ooxml::export(&doc).unwrap();
    fs::write(&file, &bytes).unwrap();
    let n = note(path, &bytes, "原文", 6);
    desk.apply(ws, &n, "新版", None).unwrap();
    let revised = fs::read(&file).unwrap();
    assert_eq!(plain(path, &revised).unwrap(), "核对新版后签字");
    desk.apply(ws, &note(path, &revised, "新版", 6), "原文", Some(0))
        .unwrap();
    assert_eq!(fs::read(file).unwrap(), bytes);
}
#[test]
fn no_automatic_edits_from_ambiguous_replies() {
    let mut s = Suggestion {
        citations: vec![],
        original_comment: None,
        references: vec![],
        note: note("方案.md", b"AB", "AB", 0),
        reason: String::new(),
        pending: true,
        replacement: None,
    };
    for raw in [
        "not JSON",
        r#"{"replacement":null,"reason":"缺少计算书"}"#,
        r#"{"replacement":"AB","reason":"原文无需修改"}"#,
    ] {
        s.receive(Ok(raw.into()));
        assert!(s.replacement.is_none());
    }
    s.receive(Ok(r#"{"replacement":"新文","reason":"核对"}"#.into()));
    assert_eq!(s.replacement.as_deref(), Some("新文"));
}

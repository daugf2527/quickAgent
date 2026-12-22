use super::*;
use quickagent_bridge::engineering::{capture_plan, review};
use serde_json::json;
#[test]
fn project_change_in_chat() {
    let _guard = super::super::super::tests::UI_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
 let tmp=tempfile::tempdir().unwrap();
 let root=tmp.path();
 let ws=root.to_string_lossy().into_owned();
 let path="output/chapters/方案.md";
 let phrase="东区通道净宽按原图采用4.0m，验收时复测。";
 fs::create_dir_all(root.join("output/chapters")).unwrap();
 fs::create_dir(root.join("input")).unwrap();
 fs::write(root.join(path),phrase).unwrap();
 fs::write(root.join("A图.txt"),"通道净宽4.0m").unwrap();
 fs::write(root.join("B图.txt"),"通道净宽4.2m").unwrap();
 fs::write(root.join("计算书.md"),"净宽输入4.0m").unwrap();
 let index=json!({"base_url":"http://example.invalid","chunks":[{"doc_id":"d","chunk_id":"c","filename":"项目要求.pdf","snippet":phrase,"page_start":3,"content_version":1},{"doc_id":"other","chunk_id":"unused","snippet":"未采用的要求不能被误记为正式依据。"}]});
 fs::write(root.join("input/online-knowledge-index.json"),index.to_string()).unwrap();
 assert_eq!(capture_plan(root,root).unwrap()["added_citations"],1);
 assert_eq!(capture_plan(root,root).unwrap()["added_citations"],0);
 let req=json!({"action":"record","parameters":[
 {"part":"东区","name":"通道净宽","unit":"m","value":"4.0","revision":"A","source":{"path":"A图.txt","quote":"通道净宽4.0m"},"uses":[{"kind":"方案","target":{"path":path,"quote":phrase}},{"kind":"计算书","target":{"path":"计算书.md","quote":"净宽输入4.0m"}}]},
 {"part":"东区","name":"通道净宽","unit":"m","value":"4.2","revision":"B","previous_revision":"A","reason":"设计变更通知第 2 项","source":{"path":"B图.txt","quote":"通道净宽4.2m"}}]});
 let res=review(root,req).unwrap();
 assert_eq!(res["impacts"][0]["recalculate"],true);
 assert_eq!(res["professionalApproval"],false);
 let query=review(root,json!({"action":"query","query":"东区"})).unwrap();
 assert_eq!(query["records"][1]["evidence"].as_array().unwrap().len(),1);
 let mut s=HeadlessSession::new(Size::new(1360.,800.),1.,Some("tiny-skia"),None,1500).await.unwrap();
 let app=&mut s.app.state;
 app.active_dock=ActiveDock::Home;
 app.hero_mode=false;app.right_panel_width=520.;
 app.selected_workspace=Some(ws.clone());app.switch_main_draft(SidebarMode::Code,Some("change-demo".into()));
 app.preview_review=PreviewReview::new(tmp.path().into());
 app.transcript_blocks=vec![TranscriptBlock::Assistant{seq:2,turn:1,text:"请核对 [方案.md](output/chapters/方案.md)".into(),reasoning:String::new(),streaming:false,tool_progress:None,question:None}].into();
 let t=s.app.update(Message::PreviewFile(path.into()));s.pump_task(t,Duration::from_millis(900)).await;
 assert_eq!(desk(&s).journal.citations.len(),1);
 let notes=s.app.state.preview_review.book(&ws).unwrap().notes.clone();
 assert_eq!(notes.len(),2);
 assert!(notes[1].comment.contains("需复算")&&crate::state::check_only(&notes[1]));
 select(&mut s,phrase,0).await;click(&mut s,"审阅").await;click(&mut s,"查看出处").await;
 assert!(!s.find_text_nodes("定位原文",true).is_empty());
 shot(&mut s,"auto-citation").await;
 click(&mut s,"收起").await;click(&mut s,"意见 2").await;
 shot(&mut s,"impact").await;
 click(&mut s,"参数台账").await;
 assert_eq!(desk(&s).project.ledger.rows.len(),2);
 shot(&mut s,"ledger").await;
 click(&mut s,"收起").await;
 let t=s.app.update(Message::PreviewReview(NoteAction::Resolve(notes[1].id.clone())));s.pump_task(t,Duration::from_millis(300)).await;
 let t=s.app.update(Message::PreviewReview(NoteAction::Reload));s.pump_task(t,Duration::from_millis(500)).await;
 let b=s.app.state.preview_review.book(&ws).unwrap();
 assert_eq!(b.pending(),1);
 assert_eq!(b.notes.len(),2);
 assert_eq!(fs::read_to_string(root.join(path)).unwrap(),phrase);
 click(&mut s,"修订").await;
 click(&mut s,"手动修改").await;
 let new="东区通道净宽按变更图采用4.2m，验收时复测。";
 type_text(&mut s,new).await;
 click(&mut s,"对比改稿").await;
 assert_eq!(desk(&s).proposals.len(),1);
 fs::write(root.join("B图.txt"),"通道净宽已有新版").unwrap();
 let t=s.app.update(Message::PreviewReview(NoteAction::Work(Work::Accept(notes[0].id.clone()))));
 s.pump_task(t,Duration::from_millis(300)).await;
 assert_eq!(fs::read_to_string(root.join(path)).unwrap(),phrase);
 assert_eq!(desk(&s).proposals.len(),1);
 fs::write(root.join("B图.txt"),"通道净宽4.2m").unwrap();
 let t=s.app.update(Message::PreviewReview(NoteAction::Work(Work::Accept(notes[0].id.clone()))));
 s.pump_task(t,Duration::from_millis(300)).await;
 assert_eq!(fs::read_to_string(root.join(path)).unwrap(),new);
 assert_eq!(fs::read_to_string(root.join("计算书.md")).unwrap(),"净宽输入4.0m");
 });
}

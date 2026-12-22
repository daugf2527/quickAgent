use super::*;
#[test]
fn verified_citations_and_workspace_boundary() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let ws = tmp.path();
    fs::write(ws.join("plan.md"), "one\none")?;
    let mut search = json!({"ok":true,"base_url":"http://example.invalid","evidence_status":"sufficient","text_matches":[
        {"doc_id":"d","chunk_id":"c1","snippet":"measurement record","content_version":2},
        {"doc_id":"d","chunk_id":"c2","snippet":"unused"},
        {"doc_id":"d","chunk_id":"c3","snippet":"expired","norm_status":"abolished"}]});
    remember(ws, &mut search)?;
    assert!(search["text_matches"][2]["evidence_id"].is_null());
    assert!(read(ws)?.citations.is_empty());
    let mut request = json!({"action":"record","citations":[{"target":{"path":"plan.md","quote":"one"},"evidence_id":search["text_matches"][0]["evidence_id"]}]});
    assert!(review(ws, request.clone()).is_err());
    request["citations"][0]["target"]["line"] = json!(2);
    assert_eq!(review(ws, request.clone())?["added_citations"], 1);
    assert_eq!(review(ws, request.clone())?["added_citations"], 0);
    let other = tempfile::tempdir()?;
    fs::write(other.path().join("plan.md"), "one\none")?;
    assert!(review(other.path(), request.clone()).is_err());
    for path in [
        "../plan.md",
        r"C:\plan.md",
        r"\\?\C:\plan.md",
        r"..\plan.md",
        "file:///tmp/plan.md",
    ] {
        request["citations"][0]["target"]["path"] = json!(path);
        assert!(review(ws, request.clone()).is_err());
    }
    let book = read(ws)?;
    assert_eq!(book.citations.len(), 1);
    assert_eq!(
        book.citations[0].evidence["text_matches"][0]["chunk_id"],
        "c1"
    );
    fs::write(ws.join("plan.md"), "two")?;
    assert!(!book.citations[0].target.current(ws));
    assert!(
        review(ws, json!({"action":"workflow"}))?["skill"]
            .as_str()
            .unwrap()
            .contains("design-change-review")
    );
    Ok(())
}
#[test]
fn reject_conflicts_and_rollback_batch() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::create_dir(root.join("doc"))?;
    fs::write(root.join("doc/a.txt"), "width 14m")?;
    let mut row = json!({"part":"west","name":"width","value":"4","unit":"m","revision":"A","source":{"path":r"doc\a.txt","quote":"width 14m"}});
    assert!(review(root, json!({"action":"record","parameters":[row]})).is_err());
    row["value"] = json!("14");
    let mut next = row.clone();
    next["unit"] = json!("cm");
    assert!(review(root, json!({"action":"record","parameters":[row,next]})).is_err());
    assert!(read(root)?.rows.is_empty());
    next["part"] = json!("east");
    next["unit"] = json!("m");
    assert_eq!(
        review(root, json!({"action":"record","parameters":[row,next]}))?["added_versions"],
        2
    );
    assert_eq!(
        review(root, json!({"action":"query","query":"west"}))?["records"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    Ok(())
}

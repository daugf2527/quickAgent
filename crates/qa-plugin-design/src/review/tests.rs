use super::super::{VisualContext, dispatch, dispatch_with_scope};
use super::*;
use image::{Rgb, RgbImage};
use tempfile::tempdir;

#[path = "proportion_tests.rs"]
mod proportion_tests;

fn paint(ws: &Workspace, color: &str) {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="48" viewBox="0 0 64 48"><rect width="64" height="48" fill="{color}"/></svg>"#
    );
    dispatch(
        ws,
        "design__compose_svg",
        &json!({"path":"p.qdesign","mode":"create","svg":svg}),
    )
    .unwrap();
}
fn call(ws: &Workspace, name: &str, args: Value) -> Value {
    let name = format!("design__{name}");
    let def = definitions().into_iter().find(|v| v["name"] == name).unwrap();
    assert!(
        jsonschema::validator_for(&def["inputSchema"])
            .unwrap()
            .is_valid(&args),
        "{args}"
    );
    dispatch(ws, &name, &args).unwrap()
}

#[test]
fn alignment_heatmap_and_exact_match() {
    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    paint(&ws, "#ffffff");
    let mut img = RgbImage::from_pixel(64, 48, Rgb([255; 3]));
    let path = dir.path().join("ref.png");
    img.save(&path).unwrap();
    let mut args = json!({"path":"p.qdesign","reference_path":"ref.png","rect":[16,8,32,32]});
    let out = call(&ws, "compare_reference", args.clone());
    assert_eq!(out["levels"][2]["size"], json!([8, 8]));
    for level in out["levels"].as_array().unwrap() {
        assert_eq!(level["worst_regions"], json!([]));
        assert!(
            level["metrics"]
                .as_object()
                .unwrap()
                .values()
                .all(|v| v["error"] == 0.)
        );
    }
    for y in 12..16 {
        for x in 24..28 {
            img.put_pixel(x, y, Rgb([0; 3]));
        }
    }
    img.save(&path).unwrap();
    args["metrics"] = json!(["luminance"]);
    args["heatmap_metric"] = json!("luminance");
    let scope = DesignVisualScope {
        state_root: dir.path().join("state"),
        visual: VisualContext {
            identity: json!({"task_id":"design-heat-test","request_id":1,"runtime":"single_agent"}),
            turn: Some(1),
            ..Default::default()
        },
    };
    let heat = dispatch_with_scope(&ws, "design__compare_reference", &args, Some(&scope)).unwrap();
    assert!(heat["artifact_id"].is_string());
    let first = &heat["levels"][0];
    assert_eq!(first["worst_regions"][0]["rect"], json!([24, 12, 4, 4]));
    assert!(first["metrics"]["luminance"]["delta"].as_f64().unwrap() > 0.);
    let map = image::open(dir.path().join(heat["heatmap"]["path"].as_str().unwrap()))
        .unwrap()
        .into_rgb8();
    assert_eq!(map.dimensions(), (32, 32));
    assert_eq!(map.get_pixel(8, 4).0, [255, 255, 0]);
    assert_eq!(map.get_pixel(0, 0).0, [0; 3]);
    let stats = call(
        &ws,
        "analyze_region",
        json!({"path":"p.qdesign","rect":[1,2,1,1]}),
    );
    assert_eq!(stats["levels"][0]["metrics"]["color"], json!([255., 255., 255.]));
}

#[test]
fn stripes_are_not_a_flat_mid_tone() {
    let flat = RgbImage::from_pixel(32, 32, Rgb([128; 3]));
    let stripes = RgbImage::from_fn(32, 32, |x, _| Rgb([if x % 2 == 0 { 0 } else { 255 }; 3]));
    let opts = metrics::Options::parse(&json!({})).unwrap();
    let (levels, _) = metrics::measure(&flat, &stripes, [0, 0, 32, 32], &opts, false);
    let m = &levels[0]["metrics"];
    assert!(m["luminance"]["delta"].as_f64().unwrap().abs() < 0.01);
    for key in ["edge_density", "structure", "texture", "spatial_frequency"] {
        assert!(m[key]["error"].as_f64().unwrap() > 0.4);
    }
    let ramp = RgbImage::from_fn(32, 32, |x, _| Rgb([((x % 8) * 30) as u8; 3]));
    let (levels, _) = metrics::measure(&stripes, &ramp, [0, 0, 32, 32], &opts, false);
    assert!(levels[0]["metrics"]["edge_softness"]["delta"].as_f64().unwrap() > 0.);
}

#[test]
fn rollback_and_recall_preserve_positive_negative_and_user_evidence() {
    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let file = dir.path().join("p.qdesign");
    let p = json!({"path":"p.qdesign"});
    RgbImage::new(64, 48).save(dir.path().join("ref.png")).unwrap();
    paint(&ws, "#ffffff");
    let white = fs::read(&file).unwrap();
    let before = call(&ws, "create_checkpoint", p.clone());
    assert_eq!(before, call(&ws, "create_checkpoint", p.clone()));
    paint(&ws, "#000000");
    let black = fs::read(&file).unwrap();
    let current = call(&ws, "list_checkpoints", p.clone());
    assert_eq!(current["total"], 1);
    let mut args = json!({"path":"p.qdesign","reference_path":"ref.png","checkpoint_id":before["checkpoint_id"],
        "trial":{"expected_version":current["version"],"style":"study","subject":"hair","stage":"values",
        "problem":"tone","strategy":"darken","visual_review":"better","decision":"keep","note":"matched"}});
    args["trial"]["expected_reference_version"] = json!("0".repeat(64));
    assert!(dispatch(&ws, "design__compare_versions", &args).is_err());
    assert_eq!(call(&ws, "recall_strategies", json!({}))["matched"], 0);
    let baseline = call(
        &ws,
        "compare_reference",
        json!({"path":"p.qdesign","reference_path":"ref.png"}),
    );
    args["trial"]["expected_reference_version"] = baseline["reference"]["version"].clone();
    let better = call(&ws, "compare_versions", args.clone());
    assert!(
        better["levels"][0]["metrics"]["color"]["improvement"]
            .as_f64()
            .unwrap()
            > 0.99
    );
    assert_eq!(
        call(&ws, "compare_versions", args.clone())["case_id"],
        better["case_id"]
    );
    let mut restore = json!({"path":"p.qdesign","checkpoint_id":before["checkpoint_id"],"expected_version":before["version"]});
    assert!(dispatch(&ws, "design__restore_checkpoint", &restore).is_err());
    assert_eq!(black, fs::read(&file).unwrap());
    restore["expected_version"] = current["version"].clone();
    let restored = call(&ws, "restore_checkpoint", restore.clone());
    assert_eq!(white, fs::read(&file).unwrap());
    assert_eq!(restored["undo_checkpoint_id"], current["version"]);
    args["checkpoint_id"] = restored["undo_checkpoint_id"].clone();
    args["trial"]["expected_version"] = restored["version"].clone();
    args["trial"]["decision"] = json!("revert");
    args["trial"]["visual_review"] = json!("worse");
    args["trial"]["strategy"] = json!("lighten");
    args["trial"]["view"] = json!("three_quarter");
    let bad = call(&ws, "compare_versions", args.clone());
    let filtered = call(
        &ws,
        "recall_strategies",
        json!({"view":"three_quarter","subject":"hair"}),
    );
    assert_eq!(filtered["matched"], 1);
    assert_eq!(filtered["cases"][0]["case_id"], bad["case_id"]);
    assert_eq!(
        call(&ws, "recall_strategies", json!({"view":"profile"}))["matched"],
        0
    );
    assert!(
        bad["levels"][0]["metrics"]["color"]["improvement"]
            .as_f64()
            .unwrap()
            < -0.99
    );
    let ws = Workspace::new(dir.path()).unwrap();
    assert_eq!(
        call(&ws, "recall_strategies", json!({"problem":"tone"}))["matched"],
        2
    );
    call(
        &ws,
        "review_strategy",
        json!({"case_id":bad["case_id"],"verdict":"approved","quote":"keep light"}),
    );
    let recalled = call(&ws, "recall_strategies", json!({"case_id":bad["case_id"]}));
    let evidence = &recalled["cases"][0];
    assert_eq!(evidence["visual_review"], "worse");
    assert_eq!(evidence["user_feedback"]["verdict"], "approved");
    assert_eq!(evidence["evidence"][0]["metrics"]["color"]["after"], 1.0);
    let mut tagged = args.clone();
    tagged["trial"]["proportions"] = json!({"aspect":0.3,"gap":0.});
    let near_case = call(&ws, "compare_versions", tagged.clone());
    tagged["trial"]["proportions"] = json!({"aspect":0.8,"gap":0.});
    call(&ws, "compare_versions", tagged);
    let mut filter = json!({"proportions":{"aspect":0.33,"gap":0.},"limit":1});
    let top = call(&ws, "recall_strategies", filter.clone());
    assert_eq!(top["matched"], 2);
    assert_eq!(top["cases"][0]["case_id"], near_case["case_id"]);
    assert!(top["cases"][0]["proportion_distance"].as_f64().unwrap() < 0.05);
    filter["max_proportion_distance"] = json!(0.05);
    assert_eq!(call(&ws, "recall_strategies", filter)["matched"], 1);
    assert_eq!(
        call(&ws, "recall_strategies", json!({"proportions":{"unknown":1}}))["matched"],
        0
    );
    assert!(
        dispatch(
            &ws,
            "design__recall_strategies",
            &json!({"max_proportion_distance":0.1})
        )
        .is_err()
    );
    restore["expected_version"] = restored["version"].clone();
    restore["checkpoint_id"] = restored["undo_checkpoint_id"].clone();
    call(&ws, "restore_checkpoint", restore);
    assert_eq!(black, fs::read(file).unwrap());
}

#[test]
fn input_guards_and_document_isolation() {
    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    for bad in [
        json!({"metrics":[]}),
        json!({"metrics":["bogus"]}),
        json!({"scales":[0]}),
        json!({"heatmap_metric":"x"}),
    ] {
        assert!(metrics::Options::parse(&bad).is_err());
    }
    for r in [
        json!([0, 0, 0, 2]),
        json!([63, 0, 3, 2]),
        json!([-1, 0, 5, 3]),
        json!([0, 0, 4294967295u64, 3]),
    ] {
        assert!(region(&json!({"rect":r}), [64, 48]).is_err());
    }
    paint(&ws, "#333333");
    let input = json!({"path":"p.qdesign"});
    let cp = call(&ws, "create_checkpoint", input.clone());
    fs::copy(dir.path().join("p.qdesign"), dir.path().join("other.qdesign")).unwrap();
    let other = Project::open(&ws, &json!({"path":"other.qdesign"})).unwrap();
    assert!(other.snapshot(cp["checkpoint_id"].as_str().unwrap()).is_err());
    for id in ["../bad", r"..\bad", r"C:\outside", r"\\?\C:\outside"] {
        assert!(other.snapshot(id).is_err());
    }
    let folder = dir
        .path()
        .join(".quickagent/design-review/checkpoints")
        .join(storage::digest(b"p.qdesign"));
    let corrupt = folder.join(format!("{}.qdesign", cp["version"].as_str().unwrap()));
    fs::write(corrupt, b"corrupt").unwrap();
    assert!(
        Project::open(&ws, &input)
            .unwrap()
            .snapshot(cp["version"].as_str().unwrap())
            .is_err()
    );
    assert!(Project::open(&ws, &json!({"path":"../p.qdesign"})).is_err());
}

#[test]
fn landmarks_and_curve_preserve_feature_anchors_and_tangents() {
    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let input = json!({"points":[[0,0],[3,4],[7,1]]});
    let marks = call(&ws, "measure_landmarks", input.clone());
    assert_eq!(marks["segments"][0]["length_px"], 5.0);
    assert_eq!(marks["segments"][1]["ratio_to_first"], 1.0);
    assert_eq!(marks["interior_angles_deg"][0], 90.0);
    let contour = call(&ws, "measure_contour", input);
    assert_eq!(contour["length_px"], 10.0);
    assert_eq!(contour["nodes"][1]["turn_deg"], -90.0);
    assert!(contour["nodes"][1]["curvature_per_px"].as_f64().unwrap() < 0.);
    let fit = call(
        &ws,
        "fit_curve",
        json!({"points":[[10,12],[16,8],[22,12]],"steps":4,"start_deg":0,"end_deg":0}),
    );
    let pts = &fit["points"];
    assert_eq!(pts[0], json!([10., 12.]));
    assert_eq!(pts[4], json!([16., 8.]));
    assert_eq!(pts[8], json!([22., 12.]));
    assert!(fit["d"].as_str().unwrap().contains("12.000000"));
    let painted = dispatch(
        &ws,
        "design__paint_stroke",
        &json!({"path":"eye.qdesign","strokes":[{
        "points":pts,"pressure_profile":[[0,0.2],[0.6,1],[1,0.1]],"radius":2}]}),
    )
    .unwrap();
    assert!(painted["layer_id"].is_string());
    let vector = dispatch(
        &ws,
        "design__add_layer",
        &json!({"path":"eye.qdesign","kind":"path","d":fit["d"],
        "name":"upper_lid","stroke":"#222222","stroke_width":1}),
    )
    .unwrap();
    assert!(vector["layer_id"].is_string());
}

#[test]
fn compares_reversed_resampled_contours_in_canvas_coordinates() {
    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let diff = call(
        &ws,
        "compare_contour",
        json!({"reference_points":[[0,0],[10,0]],
        "canvas_points":[[10,3],[9,3],[4,3],[0,3]],"samples":5}),
    );
    assert_eq!(diff["canvas_reversed"], true);
    for k in ["mean_px", "rms_px", "max_px"] {
        assert_eq!(diff[k], 3.);
    }
    assert_eq!(diff["offsets"][2]["move_px"], json!([0., -3.]));
    assert_eq!(diff["offsets"][2]["rotate_deg"], 0.);
    let cusp = call(&ws, "measure_contour", json!({"points":[[1,1],[2,1],[1,1]]}));
    assert!(cusp["nodes"][1]["curvature_per_px"].is_null());
    assert!(dispatch(&ws, "design__fit_curve", &json!({"points":[[0,0],[0,0]]})).is_err());
    assert!(dispatch(&ws, "design__measure_contour", &json!({"points":[[1,1]]})).is_err());
}

#[test]
fn image_probes_find_real_offsets_ignore_ambiguous_edges_and_do_not_edit() {
    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="48" viewBox="0 0 64 48"><rect width="64" height="48" fill="#ffffff"/><rect x="0" y="21" width="64" height="27" fill="#000000"/></svg>"##;
    dispatch(
        &ws,
        "design__compose_svg",
        &json!({"path":"lid.qdesign","mode":"create","svg":svg}),
    )
    .unwrap();
    let file = dir.path().join("lid.qdesign");
    let original = fs::read(&file).unwrap();
    let img = RgbImage::from_fn(64, 48, |_, y| {
        Rgb([if (18..24).contains(&y) { 0 } else { 255 }; 3])
    });
    img.save(dir.path().join("eye.png")).unwrap();
    let mut args = json!({"path":"lid.qdesign","reference_path":"eye.png","rect":[10,12,20,18],"scans":5});
    let both = call(&ws, "find_edges", args.clone());
    assert_eq!(both["ambiguous"], 5);
    assert_eq!(both["runs"], json!([]));
    args["polarity"] = json!("falling");
    let target = call(&ws, "find_edges", args.clone());
    assert_eq!(target["runs"][0][0], json!([10.5, 18.]));
    args.as_object_mut().unwrap().remove("reference_path");
    let canvas = call(&ws, "find_edges", args.clone());
    let delta = call(
        &ws,
        "compare_contour",
        json!({"reference_points":target["runs"][0],"canvas_points":canvas["runs"][0]}),
    );
    assert_eq!(delta["mean_px"], 3.);
    args["axis"] = json!("x");
    assert_eq!(call(&ws, "find_edges", args)["missing"], 5);
    let line = call(
        &ws,
        "sample_profile",
        json!({"path":"lid.qdesign","reference_path":"eye.png",
        "rect":[10,12,20,18],"from":[12.5,17.5],"to":[12.5,18.5],"samples":3}),
    );
    assert_eq!(line["samples"][1]["rgb"], json!([128, 128, 128]));
    let overlay = call(
        &ws,
        "overlay_reference",
        json!({"path":"lid.qdesign","reference_path":"eye.png","rect":[10,12,20,18]}),
    );
    let img = image::open(dir.path().join(overlay["overlay_path"].as_str().unwrap()))
        .unwrap()
        .into_rgb8();
    assert_eq!(img.dimensions(), (20, 18));
    assert_eq!(img.get_pixel(2, 7).0, [128; 3]);
    assert_eq!(img.get_pixel(2, 10).0, [0; 3]);
    assert!(
        dispatch(
            &ws,
            "design__sample_profile",
            &json!({"path":"lid.qdesign","from":[-1,0],"to":[1,1]})
        )
        .is_err()
    );
    assert_eq!(original, fs::read(file).unwrap());
}

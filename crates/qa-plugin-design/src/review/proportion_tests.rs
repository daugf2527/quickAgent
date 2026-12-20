use super::*;

fn near(value: &Value, expected: f64) {
    assert!(
        (value.as_f64().unwrap() - expected).abs() < 1e-8,
        "{value} != {expected}"
    );
}

#[test]
fn proportions_prioritize_global_relationships_and_keep_the_denominator_fixed() {
    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let reference = json!({"a":[0,0],"b":[100,0],"c":[50,30],"d":[50,0],"e":[200,0],"f":[50,0]});
    let mut plan = json!({"landmarks":reference,
        "measurements":{"width":["a","b"],"opening":["c","d"],"gap":["b","e"],"offset":["d","f"]},
        "ratios":{"eye":["opening","width"],"spacing":["gap","width"],"offset":["offset","width"]},
        "levels":{"eye":4,"spacing":3}});
    let measured = call(&ws, "analyze_proportions", plan.clone());
    near(&measured["ratios"]["eye"], 0.3);
    plan.as_object_mut().unwrap().remove("landmarks");
    plan["reference_landmarks"] = reference;
    plan["canvas_landmarks"] =
        json!({"a":[0,0],"b":[0,200],"c":[-80,100],"d":[0,100],"e":[0,410],"f":[0,105]});
    let report = call(&ws, "compare_proportions", plan);
    assert_eq!(report["review_order"], json!(["spacing", "eye", "offset"]));
    let eye = &report["differences"]["eye"];
    near(&eye["delta"], 0.1);
    near(&eye["relative_percent"], 100. / 3.);
    near(&eye["target_numerator"], 60.);
    near(&eye["adjust_by"], -20.);
    assert!(report["differences"]["offset"]["relative_percent"].is_null());
}

#[test]
fn negative_space_uses_simple_polygons_and_rejects_bad_constraints() {
    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let input = json!({"landmarks":{"a":[0,0],"b":[4,0],"c":[4,4],"d":[0,4],"e":[2,1],"f":[0,0]},
        "areas":{"box":["a","b","c","d"],"gap":["d","c","e","b","a"]},
        "ratios":{"empty":["gap","box"]}});
    let result = call(&ws, "analyze_proportions", input.clone());
    near(&result["areas_px2"]["gap"], 12.);
    near(&result["ratios"]["empty"], 0.75);
    for patch in [
        json!({"areas":{"box":["a","b","c","d"],"gap":["a","c","b","d"]}}),
        json!({"measurements":{"gap":["a","b"]}}),
        json!({"measurements":{"w":["a","b"]},"ratios":{"mix":["box","w"]}}),
        json!({"levels":{"wrong":1}}),
        json!({"measurements":{"w":["a","missing"]}}),
        json!({"measurements":{"zero":["a","f"]},"ratios":{"bad":["zero","zero"]}}),
    ] {
        let mut bad = input.clone();
        bad.as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
        assert!(
            dispatch(&ws, "design__analyze_proportions", &bad).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn local_eye_round_trip_rotation_scale_and_brush_width() {
    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let anchors = json!([[10, 20], [110, 20]]);
    let points = json!([[10., 20.], [60., 0.], [110., 20.]]);
    let local = call(
        &ws,
        "transform_proportions",
        json!({"mode":"to_local","anchors":anchors,
        "points":points,"lengths":{"brush":2}}),
    );
    near(&local["points"][1][0], 0.5);
    near(&local["points"][1][1], 0.2);
    near(&local["lengths"]["brush"], 0.02);
    let back = call(
        &ws,
        "transform_proportions",
        json!({"mode":"to_canvas","anchors":anchors,
        "points":local["points"],"lengths":local["lengths"]}),
    );
    assert_eq!(back["points"], points);
    let target = json!([[3, 5], [3, 205]]);
    let mapped = call(
        &ws,
        "transform_proportions",
        json!({"mode":"retarget","anchors":anchors,
        "target_anchors":target,"points":points,"lengths":{"brush":2}}),
    );
    assert_eq!(mapped["points"], json!([[3., 5.], [43., 105.], [3., 205.]]));
    near(&mapped["lengths"]["brush"], 4.);
    let reversed = call(
        &ws,
        "transform_proportions",
        json!({"mode":"to_local","anchors":target,"points":mapped["points"]}),
    );
    assert_eq!(local["points"], reversed["points"]);
    for invalid in [
        json!({"mode":"to_local","anchors":[[0,0],[0,0]],"points":points}),
        json!({"mode":"retarget","anchors":anchors,"points":points}),
    ] {
        assert!(dispatch(&ws, "design__transform_proportions", &invalid).is_err());
    }
}

use super::metrics::NAMES;
use serde_json::{Value, json};

fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({"name":format!("design__{name}"),"description":description,
        "inputSchema":{"type":"object","additionalProperties":false,"properties":properties,"required":required}})
}

pub(in crate::server::builtin_plugins::design) fn definitions() -> Vec<Value> {
    let path = json!({"type":"string","description":"工作区内已保存的 .qdesign 工程"});
    let id = json!({"type":"string","pattern":"^[a-f0-9]{64}$"});
    let short = json!({"type":"string","minLength":1,"maxLength":96});
    let note = json!({"type":"string","minLength":1,"maxLength":512});
    let decision = json!({"type":"string","enum":["keep","revert"]});
    let mut trial = json!({"style":short,"subject":short,"stage":short,"problem":short,"strategy":short,"decision":decision});
    trial["view"] = json!({"type":"string","minLength":1,"maxLength":96,
        "description":"稳定视角标签，如 frontal、three_quarter；留空时不分视角筛选"});
    trial["proportions"] = json!({"type":"object","minProperties":1,"maxProperties":128,
        "additionalProperties":{"type":"number","minimum":0},
        "description":"参考形体的命名比例标签（analyze_proportions.ratios），仅作检索上下文，非验收证据。检索时须包含全部查询键，按平均归一化差异从小到大排序。"});
    let mut filters = trial.clone();
    filters["max_proportion_distance"] = json!({"type":"number","minimum":0,"maximum":1,
        "description":"需同时传 proportions。每项 |a-b|/max(a,b)，均为零记 0，取均值。默认 1。"});
    filters["path"] = path.clone();
    filters["case_id"] = id.clone();
    filters["limit"] = json!({"type":"integer","minimum":1,"maximum":30});
    filters["include_evidence"] = json!({"type":"boolean"});
    trial["expected_version"] = id.clone();
    trial["expected_reference_version"] = id.clone();
    trial["visual_review"] = json!({"type":"string","enum":["better","worse","mixed","unchanged"]});
    trial["note"] = note.clone();
    let region = json!({"path":path,
        "rect":{"type":"array","items":{"type":"integer","minimum":0},"minItems":4,"maxItems":4,
            "description":"画板整数像素 [x,y,w,h]，必须完全位于画板内，默认全图"},
        "scales":{"type":"array","minItems":1,"maxItems":4,"uniqueItems":true,
            "items":{"type":"number","minimum":0.0625,"maximum":1},"description":"从高到低分析，默认 [1,0.5,0.25]"},
        "metrics":{"type":"array","minItems":1,"uniqueItems":true,"items":{"type":"string","enum":NAMES}}});
    let mut compare = region.clone();
    compare["reference_path"] =
        json!({"type":"string","description":"工作区图片，白底合成后按整张画板拉伸对齐，再裁 rect"});
    compare["heatmap"] = json!({"type":"boolean","description":"保存最大尺度误差 PNG 并在会话可用时返回 artifact_id；默认按所选指标平均"});
    compare["heatmap_metric"] =
        json!({"type":"string","enum":NAMES,"description":"指定已选指标并开启热力图"});
    let mut versions = compare.clone();
    versions["checkpoint_id"] = id.clone();
    versions["trial"] = json!({"type":"object","additionalProperties":false,"properties":trial,
        "required":["style","subject","stage","problem","strategy","decision","expected_version","expected_reference_version","visual_review","note"],
        "description":"可选。视觉复核后用候选 version 记录本次画法、前后工程和实测证据。decision 是 Agent 判断，不执行回滚。"});
    let mut tools = observation_tools(&path, &region["rect"], &compare["reference_path"]);
    tools.extend(proportion_tools());
    tools.extend([
        tool(
            "compare_reference",
            "多尺度对照，levels[].metrics 含参考/画布均值与逐像素绝对误差 error（0..1），delta=画布−参考；color 用 RGB 均值及归一化 RGB MAE。worst_regions 是误差最高的画板分区，不是审美结论。",
            compare,
            &["path", "reference_path"],
        ),
        tool(
            "compare_versions",
            "同一参考、区域和尺度重测 checkpoint_id 与当前画布。各指标 improvement = before_error − error，正数改善，负数退化；trial 可选记录成功或失败案例。",
            versions,
            &["path", "reference_path", "checkpoint_id"],
        ),
        tool(
            "analyze_region",
            "画布分区统计：RGB 均值、亮度、梯度强度、边缘占比、边缘柔和度、邻域反差与高频残差。",
            region,
            &["path"],
        ),
        tool(
            "create_checkpoint",
            "永久保存当前完整可编辑工程；同路径同内容去重。返回 checkpoint_id 和 version。",
            json!({"path":path}),
            &["path"],
        ),
        tool(
            "list_checkpoints",
            "列出本工程最近 100 个可恢复的版本及当前 version。",
            json!({"path":path}),
            &["path"],
        ),
        tool(
            "restore_checkpoint",
            "恢复本工程检查点，必须传入刚审阅的当前 version 作为 expected_version。保存并返回撤销此次恢复的 undo_checkpoint_id。",
            json!({"path":path,"checkpoint_id":id,"expected_version":id}),
            &["path", "checkpoint_id", "expected_version"],
        ),
        tool(
            "recall_strategies",
            "按风格、对象、阶段、问题、画法等筛选工作区案例，默认最新优先；指定 proportions 则按比例相似度优先，同分取最新。可只按问题跨对象检索；case_id 获取完整实测证据。",
            filters,
            &[],
        ),
        tool(
            "review_strategy",
            "仅在收到用户明确评价时追加或更新案例的用户反馈，不覆盖 Agent 判断与实测证据。",
            json!({"case_id":id,"verdict":{"type":"string","enum":["approved","rejected","mixed"]},"quote":note}),
            &["case_id", "verdict", "quote"],
        ),
    ]);
    tools
}

fn proportion_tools() -> Vec<Value> {
    let coord = json!({"type":"number","minimum":-1000000,"maximum":1000000});
    let xy = json!({"type":"array","minItems":2,"maxItems":2,"items":coord});
    let anchors = json!({"type":"array","minItems":2,"maxItems":2,"items":xy});
    let label = json!({"type":"string","minLength":1,"maxLength":64});
    let marks = json!({"type":"object","minProperties":1,"maxProperties":256,"additionalProperties":xy,
        "description":"命名画板坐标，如 {inner:[10,30],outer:[110,30]}，不自动识别解剖点。"});
    let pair = json!({"type":"array","minItems":2,"maxItems":2,"items":label});
    let mut compare = json!({
        "measurements":{"type":"object","maxProperties":128,"additionalProperties":pair,
            "description":"命名长度，值为两个关键点名，如 width:['inner','outer']"},
        "areas":{"type":"object","maxProperties":32,
            "additionalProperties":{"type":"array","minItems":3,"maxItems":128,"items":label},
            "description":"命名正形或负形面积，沿空隙等闭合轮廓依序列出点名。不重复首点，不自交。"},
        "ratios":{"type":"object","minProperties":1,"maxProperties":128,"additionalProperties":pair,
            "description":"比例名 → [分子测量名,分母测量名]，只能长度比长度或面积比面积。"},
        "levels":{"type":"object","maxProperties":128,"additionalProperties":{"type":"integer","minimum":1,"maximum":5},
            "description":"比例名 → 检查优先级 1 构图、2 形体、3 部位间、4 部位内、5 表现，未指定最后检查。"}
    });
    let mut single = compare.clone();
    single["landmarks"] = marks.clone();
    compare["reference_landmarks"] = marks.clone();
    compare["canvas_landmarks"] = marks;
    vec![
        tool(
            "analyze_proportions",
            "用命名关键点计算 lengths_px、areas_px2 及无量纲 ratios。按原作实测，不套标准比例；不读写工程。",
            single,
            &["landmarks", "ratios"],
        ),
        tool(
            "compare_proportions",
            "对两套同名点使用同一测量定义。delta=画布−参考，relative_percent 以参考为基准（参考为零时 null）；adjust_by 为固定画布分母时分子应增减的量。review_order 先按层级、再按 |差|/较大值降序。",
            compare,
            &["reference_landmarks", "canvas_landmarks", "ratios"],
        ),
        tool(
            "transform_proportions",
            "以 anchors=[A,B] 建系：A=(0,0)，B=(1,0)，从 A 面向 B 左手侧为正 y（朝右时向上）。to_local 画板转局部；to_canvas 反向；retarget 将原画板点等比联动到 target_anchors，不镜像、不推测透视。返回 points、同步缩放的 lengths 和 scale，不改工程。",
            json!({"mode":{"type":"string","enum":["to_local","to_canvas","retarget"]},"anchors":anchors,"target_anchors":anchors,
            "points":{"type":"array","minItems":1,"maxItems":256,"items":xy},
            "lengths":{"type":"object","maxProperties":64,"additionalProperties":{"type":"number","minimum":0,"maximum":1000000},"description":"可选笔刷半径等，to_canvas 输入基准长度的倍数，其余模式输入像素。"}}),
            &["mode", "anchors", "points"],
        ),
    ]
}

fn observation_tools(path: &Value, rect: &Value, reference: &Value) -> Vec<Value> {
    let xy = json!({"type":"array","minItems":2,"maxItems":2,"items":{"type":"number"}});
    let points = json!({"type":"array","minItems":2,"maxItems":256,"items":xy,
        "description":"同一条开放轮廓的有序画板坐标 [[x,y],...]，+x 向右、+y 向下；相邻点不能重合"});
    let samples = json!({"type":"integer","minimum":2,"maximum":256});
    let deg = json!({"type":"number","minimum":-360,"maximum":360});
    let mut line = json!({"path":path,"rect":rect,"reference_path":reference});
    let mut scan = line.clone();
    let mut overlay = line.clone();
    line["from"] = xy.clone();
    line["to"] = xy;
    line["samples"] = samples.clone();
    scan["axis"] = json!({"type":"string","enum":["x","y"],"description":"沿 x 向右扫，或沿 y 向下扫（默认，适合眼睑）"});
    scan["threshold"] =
        json!({"type":"number","minimum":0.001,"maximum":1,"description":"相邻像素强度差下限，默认 0.06"});
    scan["polarity"] = json!({"type":"string","enum":["rising","falling","either"],"description":"按扫描方向亮度上升、下降，或不限方向兼顾色差"});
    scan["scans"] = json!({"type":"integer","minimum":1,"maximum":128,"description":"平行剖面条数，不超过垂直于扫描方向的像素数，默认最多 24"});
    overlay["opacity"] =
        json!({"type":"number","minimum":0,"maximum":1,"description":"参考图权重，默认 0.5"});
    vec![
        tool(
            "sample_profile",
            "沿线双线性采样 RGB、亮度及相邻亮度差。传 reference_path 测参考图，否则测画布。用画板坐标，左上像素中心为 (0.5,0.5)。",
            line,
            &["path", "from", "to"],
        ),
        tool(
            "find_edges",
            "在 rect 内平行扫描参考图（传 reference_path）或画布（省略），每条最多 3 个候选。runs 在缺失或歧义处断开；须目视确认对应轮廓，非人脸识别。",
            scan,
            &["path", "rect"],
        ),
        tool(
            "measure_landmarks",
            "相邻关键点距离、位移、相对首段比例、与水平线的夹角（顺时针为正）和连续三点内角。",
            json!({"points":points}),
            &["points"],
        ),
        tool(
            "measure_contour",
            "有序折线累计弧长、各点切向角、转角及有符号三点曲率，单位 px⁻¹。退化点未定义量为 null。",
            json!({"points":points}),
            &["points"],
        ),
        tool(
            "fit_curve",
            "按顺序穿过关键点的三次贝塞尔曲线，返回 add_layer 用的 d 和 paint_stroke 用的 points。可指定首尾切线角（度，顺时针正），不改画布。",
            json!({"points":points,"start_deg":deg,"end_deg":deg,
                "smoothness":{"type":"number","minimum":0,"maximum":1},
                "steps":{"type":"integer","minimum":1,"maximum":32,"description":"每段采样间隔数，默认最多 8，总间隔不得超过 255"}}),
            &["points"],
        ),
        tool(
            "compare_contour",
            "比较对应的两条开放轮廓。按端点方向对齐、等相对弧长采样，不平移或缩放。move_px 是画布向参考的修正向量，rotate_deg 是切线纠偏角。",
            json!({"reference_points":points,"canvas_points":points,"samples":samples}),
            &["reference_points", "canvas_points"],
        ),
        tool(
            "overlay_reference",
            "生成同坐标半透明参考叠图 PNG（overlay_path），仅作检查，绝不写入画稿图层。",
            overlay,
            &["path", "reference_path"],
        ),
    ]
}

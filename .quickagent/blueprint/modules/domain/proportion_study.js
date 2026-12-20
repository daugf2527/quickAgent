export class ProportionStudy {
  static kind = "knowledge";
  static domain = "domain";
  static tags = ["比例分析", "负形", "眼宽", "三庭五眼", "局部坐标", "构形", "compare_proportions", "比例检索", "analyze_proportions", "transform_proportions", "等比迁移"];
  static anchors = [ "src/server/builtin_plugins/design/SKILL.md", "#design.analyze_proportions", "#design.compare_proportions", "#design.transform_proportions"];
  static summary = "用可见同名点分析不同绘画对象的比例、比较偏差并等比迁移形体。内置 plan 仅为全脸和单眼生成测量方案，先查全脸再查眼形，不预设标准比例。";
  static rules = ["按实际透视和轮廓重新定点。比较同侧、同视角和相同语义的点，缺测不补零。", "用眼角基线的局部坐标衡量睑峰、偏移和负形；颠倒锚点会翻转局部轴。", "比例误差只说明关系变化；先核对分母，再决定要改哪一处。比例特征是检索标签，不是验收证据。", "design.analyze_proportions 用命名关键点分析长度比、面积比和负形；design.compare_proportions 对照参考图与画布的同名测量关系，计算偏差和修正量。", "design.transform_proportions 通过局部坐标系等比迁移形体，可同步缩放笔刷参数。", "用 design.compare_versions 记录案例时可保存参考对象的比例特征，再用 design.recall_strategies 按比例相似度检索案例。"];

  // Only pairs visible in both images can be compared. No guessed points or ideal ratios.
  plan(subject, reference, canvas) {
    const face = [
      ["faceAspect", 2, "faceHeight", "chin", "hairline", "faceWidth", "cheekA", "cheekB"],
      ["lowerThirdShare", 2, "lowerThird", "noseBase", "chin", "faceHeight", "chin", "hairline"],
      ["gapOverEyeA", 3, "eyeGap", "innerA", "innerB", "eyeA", "innerA", "outerA"],
      ["eyeBOverEyeA", 3, "eyeB", "innerB", "outerB", "eyeA", "innerA", "outerA"],
      ["noseOverEyeA", 3, "noseWidth", "wingA", "wingB", "eyeA", "innerA", "outerA"],
      ["mouthOverNose", 3, "mouthWidth", "cornerA", "cornerB", "noseWidth", "wingA", "wingB"],
      ["philtrumShare", 3, "philtrum", "noseBase", "upperLip", "lowerThird", "noseBase", "chin"]
    ];
    const eye = [
      ["eyeOpening", 4, "opening", "upper", "lower", "width", "inner", "outer"],
      ["irisOverEye", 4, "irisWidth", "irisA", "irisB", "width", "inner", "outer"],
      ["browGapOverEye", 4, "browGap", "upper", "brow", "width", "inner", "outer"]
    ];
    if (subject !== "face" && subject !== "eye") throw new Error("expected face or eye");
    const layouts = subject === "face" ? face : eye;
    const measurements = {}, ratios = {}, levels = {}, skipped = [];
    for (const [key, level, a, a0, a1, b, b0, b1] of layouts) {
      const points = [a0, a1, b0, b1];
      if (points.some(p => reference?.[p] == null || (canvas !== undefined && canvas?.[p] == null))) {
        skipped.push(key);
        continue;
      }
      measurements[a] = [a0, a1];
      measurements[b] = [b0, b1];
      ratios[key] = [a, b];
      levels[key] = level;
    }
    if (!Object.keys(ratios).length) throw new Error("no comparable visible landmarks");
    const select = marks => Object.fromEntries(Object.values(measurements).flat().map(k => [k, marks[k]]));
    const args = { measurements, ratios, levels };
    if (canvas === undefined) args.landmarks = select(reference);
    else {
      args.reference_landmarks = select(reference);
      args.canvas_landmarks = select(canvas);
    }
    return { tool: canvas === undefined ? "analyze_proportions" : "compare_proportions", args, skipped };
  }
  static provenance = [{"task_id":"task_a5996759ab48e52658618ac019f4ed4b","turn":59,"seq":29122,"note":"两处比例分析源码锚点失效，改用既有规则中的工具名。","updated_at":""}];
}

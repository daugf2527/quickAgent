export class ReferenceEvidence {
  static kind = "knowledge";
  static domain = "domain";
  static tags = ["临摹", "参考图差异", "结构", "明暗", "边缘虚实", "细节分布", "compare_reference", "analyze_region", "多尺度分析"];
  static anchors = ["#design.compare_reference", "#design.analyze_region"];
  static summary = "按阶段选择测量尺度与指标；局部返工还须全图复查。";
  static rules = ["正 improvement 表示到同一参考的误差降低。梯度不是五官位置，颜色误差也不是审美评分。", "参考图纵横比不同，先检查拉伸对齐是否符合意图。", "design.compare_reference 对照参考图与画布，可测全图或矩形局部；design.analyze_region 可独立分析画布局部。", "默认按 100%、50%、25% 三档尺度测量，可定位误差最大的三个区域。七项指标为 luminance、color、structure、edge_density、edge_softness、texture、spatial_frequency。"];

  target(stage) {
    const goals = {
      structure: [0.25, ["structure"]],
      values: [0.25, ["luminance"]],
      planes: [0.5, ["luminance", "color"]],
      detail: [1, ["edge_density", "edge_softness", "texture", "spatial_frequency"]],
      finish: [0.5, ["color", "luminance", "structure"]]
    };
    if (!Object.prototype.hasOwnProperty.call(goals, stage)) throw new Error("Unknown painting stage");
    const [scale, metrics] = goals[stage];
    return { scale, metrics };
  }
  static provenance = [{"task_id":"task_a5996759ab48e52658618ac019f4ed4b","turn":58,"seq":28730,"note":"参考测量改用图谱已记录的两项工具作锚点，移除失效源码路径。","updated_at":""}];
}

export class StageReview extends ReferenceEvidence {
  static kind = "knowledge";
  static tags = ["阶段验收", "局部返工", "compare_versions", "恢复检查点", "create_checkpoint", "list_checkpoints", "restore_checkpoint"];
  static domain = "domain";
  static anchors = ["src/server/builtin_plugins/design/SKILL.md"];
  static summary = "对齐基线、候选和参考版本后，结合局部改善、全图保护项和实际观感给出保留或回滚建议。";
  static rules = ["不执行写操作，缺证据时补查而非自动通过。连续两轮未改善换方法，单一区域最多三次尝试。", "局部返工前用 design.create_checkpoint 保存完整可编辑工程；用 design.compare_versions 检查改善与退化。需要回滚时用 design.list_checkpoints 查询，再用 design.restore_checkpoint 恢复指定版本。", "工具提供客观测量，Skill 指导 Agent 自主纠错，Blueprint 关联可复用经验；验收建议不自动触发回滚。"];

  assess(stage, local, globalReport, visual) {
    const { scale, metrics } = this.target(stage);
    const missing = { decision: "inspect", reason: "incomplete_or_mismatched_evidence" };
    if (!local?.checkpoint_id || !local.version || !local.reference?.version ||
        local.reference.version !== globalReport?.reference?.version || local.path !== globalReport.path ||
        local.version !== globalReport.version || local.checkpoint_id !== globalReport.checkpoint_id ||
        !globalReport.artboard_size || globalReport.rect?.join() !== [0, 0, ...globalReport.artboard_size].join() ||
        !["better", "worse", "mixed", "unchanged"].includes(visual)) return missing;
    const region = local.levels?.find(v => v.scale === scale)?.metrics;
    const whole = globalReport.levels?.find(v => v.scale === 0.25)?.metrics;
    const gains = metrics.map(k => region?.[k]?.improvement);
    const guards = ["structure", "luminance"].map(k => whole?.[k]?.improvement);
    if (![...gains, ...guards].every(Number.isFinite)) return missing;
    const gain = gains.reduce((a,b) => a+b,0) / gains.length;
    const protectedLoss = guards.some(v => v < -0.002);
    const keep = visual === "better" && gain > 0 && !protectedLoss;
    return { decision: keep ? "keep" : "revert", gain, protectedLoss, metrics, scale };
  }
  static provenance = [{"task_id":"task_a5996759ab48e52658618ac019f4ed4b","turn":58,"seq":28730,"note":"移除失效的存储路径，保留阶段验收的 Skill 锚点。","updated_at":""}];
}

export class StrategyMemory {
  static kind = "knowledge";
  static domain = "domain";
  static tags = ["画法", "策略记忆", "成功案例", "失败案例", "经验迁移", "recall_strategies", "review_strategy"];
  static anchors = [ "src/server/builtin_plugins/design/SKILL.md"];
  static summary = "把检索结果连成风格/对象/阶段/问题→策略→案例，保留正反例与用户异议。";
  static rules = ["按问题扩大检索不等于跨画风通用。不要把同一作品重复尝试当成多个独立证据。", "提升条件是跨作品复现和人工复核，不自动把单次试验写成规则。", "design.compare_versions 可记录返工案例，design.recall_strategies 检索成功和失败经验；design.review_strategy 记录用户实际评价，不用指标改善替代用户认可。"];

  summarize(result) {
    const groups = new Map();
    for (const c of result.cases) {
      const context = [c.style, c.subject, c.stage, c.problem, c.strategy, c.view ?? null];
      const key = JSON.stringify(context);
      if (!groups.has(key)) groups.set(key, { context, support: [], counter: [], uncertain: [], works: new Set(), conflicts: [] });
      const g = groups.get(key);
      const verdict = c.user_feedback?.verdict;
      const positive = c.decision === "keep" && c.visual_review === "better";
      if ((positive && verdict === "rejected") || (!positive && verdict === "approved")) g.conflicts.push(c.case_id);
      if (verdict === "rejected" || c.decision === "revert") g.counter.push(c.case_id);
      else if (positive && verdict !== "mixed") {
        g.support.push(c.case_id);
        if (c.reference?.version) g.works.add(c.reference.version);
      } else g.uncertain.push(c.case_id);
    }
    return Array.from(groups.values(), g => ({ ...g, works: g.works.size,
      reviewForReuse: g.works.size >= 2 && !g.counter.length && !g.uncertain.length && !g.conflicts.length &&
        !result.truncated && !result.skipped_unreadable }));
  }
  static provenance = [{"task_id":"task_a5996759ab48e52658618ac019f4ed4b","turn":58,"seq":28730,"note":"移除失效的存储路径，保留策略记忆的 Skill 锚点。","updated_at":""}];
}

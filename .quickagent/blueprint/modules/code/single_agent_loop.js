export class RejectionRetryLoop {
  static tags = ["single_agent", "NextAction::Rejected", "REPLY_TRUNCATED", "空回复", "上下文增量", "NO_ROUND_LIMIT", "用量百分比", "诊断"];
  static kind = "code-component";
  static domain = "code";
  static anchors = [
    "src/runtime/single_agent/model_call.rs",
    "src/runtime/single_agent/model_call.rs::parse_main_submission",
    "src/runtime/single_agent/model_call.rs::extract_tool_js",
    "src/runtime/single_agent.rs",
    "src/runtime/single_agent/context_doc/mod.rs",
    "src/model/model_stream.rs",
    "src/context/context_window.rs",
    "desktop-iced/src/views/chat/composer_usage.rs",
    "src/server/agent_service/routes.rs", "src/runtime/single_agent/tests/step1_protocol.rs::step1_consecutive_reply_truncated_trips_circuit_breaker_and_valid_step_resets"
  ];
  static rules = [
    "回复的 finish_reason 为 \"length\" 时，model_call.rs 的 extract_tool_js 与 parse_main_submission 直接把该步判为 RunSubmission::Rejected（REPLY_TRUNCATED），不把正文当作工具调用解析；Gemini 的 MAX_TOKENS 在 model_stream 中映射为该 finish_reason。",
    
    "context_doc 的 record_rejection_with_hint 每步追加一条固定 // [REJECTED (...)] 注释，单步上下文增长很小，所以连续拒绝表现为步数与输入 token 持续上升，而比例数值长时间停在同一个整数百分比。",
    "顶栏上下文百分比由 composer_usage 计算（round(clamp(used/budget,0,1)*100)，budget 来自模型上下文窗口）：分母很大时，每步只追加几十 token 需要很多步才跳 1%，不能凭百分比不动判定会话停滞；应先看步数增长与 provider_usage 输入 token 增量。",
    "缓存命中率接近 100% 而费用持续上涨，是重复重发同一大前缀的信号：命中缓存不等于零成本，每次请求仍按输入 token 计费（含缓存读取），先核对步数是否异常增长再怀疑计费。",
    "排查这类失控会话的验证路径：读取会话历史统计连续步的 provider_usage 输入 token、输出 token、结束原因与正文是否为空，与本地 estimated_input_tokens 交叉核对，并记录原始响应事件以区分网关截断与模型返回异常。", "AgentTurnRunner::run 用常量 MAX_CONSECUTIVE_MODEL_REJECTIONS（值 3）给连续模型级拒绝加熔断：每收到一个 NextAction::Rejected 就累加 consecutive_rejections，先写带 code、error、raw_preview 与 consecutive_rejections 的 program/source_invalid 事件、把拒绝记进 context_doc 并 save_window，计数达到阈值时 bail 终止本轮，错误文本含连续次数与最后一次拒绝 code；NextAction::FinalReply 与 NextAction::RunJs 成功分支把计数清零，因此中间有一次有效步骤就重新计数，达到阈值即不再调用 provider。", "验证方法（拒绝熔断）：假 provider 连续返回 finish_reason=length（REPLY_TRUNCATED）并以 NO_ROUND_LIMIT 运行，断言本轮返回 Err、错误文本含 REPLY_TRUNCATED 与连续次数、且 provider 只被调用到阈值次数；再让拒绝与有效 run_js 步骤交替后以正常回复结束，断言有效步骤重置计数器并正常返回回复正文。"
    
  ];
  static summary = "single_agent 主循环的模型拒绝处理与熔断：REPLY_TRUNCATED、空回复等 NextAction::Rejected 记录事件与拒绝提示后继续下一步，连续拒绝达到 MAX_CONSECUTIVE_MODEL_REJECTIONS 即终止本轮并报错，FinalReply/RunJs 有效步骤把计数清零；生产入口迭代上限仍为 NO_ROUND_LIMIT，排查停滞以步数、输入 token 增量和费用为准。";
  static provenance = [{"task_id":"task_77046ac99cd0e827278e0231b4b1446b","turn":1,"seq":271,"note":"archivist update","updated_at":"2026-12-27T07:04:49.556885300+00:00"},{"task_id":"task_77046ac99cd0e827278e0231b4b1446b","turn":2,"seq":390,"note":"archivist update","updated_at":"2026-12-27T07:09:14.970275900+00:00"}];
}
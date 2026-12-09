//! Prepare a main-turn JS segment, drive it to completion, and record its result.

use super::{
    Session, Window, append_event, context_engine::ContextEngine, model_call, program_bundle,
    runtime_nudges, tool_executor::ToolExecutor, vm_driver,
};
use crate::runtime::agent_program::{self, State, libraries::Libraries};
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(PartialEq, Eq)]
pub(super) enum StepFlow {
    Continue,
    Stop,
}

pub(super) struct JsStepRunner<'s, 'a> {
    session: &'s Session<'a>,
}

impl<'s, 'a> JsStepRunner<'s, 'a> {
    pub(super) fn new(session: &'s Session<'a>) -> Self {
        Self { session }
    }

    /// Execute a verified plugin fixed-program bundle before any model turn.
    /// Compilation failures MUST abort the turn with an error — never silently
    /// fall back to model-written orchestration.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn execute_fixed_program(
        &self,
        context: &ContextEngine<'_, '_>,
        tools: &ToolExecutor<'_, '_>,
        w: &mut Window,
        libs: &Libraries,
        allow_shell: bool,
        turn_started: std::time::Instant,
        bundle: program_bundle::LoadedBundle,
    ) -> Result<StepFlow> {
        let s = self.session;
        let Some(mut runtime) = w.program.take() else {
            bail!("turn VM missing");
        };
        runtime.install_static_libraries(libs)?;
        let pre_fps = runtime.user_binding_fingerprints();
        let log_start = runtime.logs_len();

        if let Err(compile_err) = runtime.prepare_segment(&bundle.source, libs.clone(), false) {
            let msg = format!("{compile_err:#}");
            append_event(
                s,
                "program/source_invalid",
                json!({
                    "actor": "host",
                    "turn": s.turn,
                    "step": 0,
                    "code": "PLUGIN_PROGRAM_COMPILE_ERROR",
                    "resource": bundle.resource,
                    "origin": bundle.origin,
                    "error": msg,
                    "diagnostic": {"error": msg},
                }),
                false,
            )
            .await?;
            w.program = Some(runtime);
            bail!(
                "plugin fixed program `{}` could not be compiled: {msg}",
                bundle.resource
            );
        }

        let node = format!("fixed_{}_0", s.turn);
        let source_lines = bundle.source.lines().count();
        let compact_source = format!(
            "// [Host fixed plugin program executed: {} ({} lines)]",
            bundle.resource, source_lines
        );
        append_event(
            s,
            "program/start",
            json!({
                "actor": "host",
                "turn": s.turn,
                "step": 0,
                "fixed_program": true,
                "resource": bundle.resource,
                "origin": bundle.origin,
                "source": bundle.source,
                "lines": source_lines,
            }),
            false,
        )
        .await?;
        if w.next_ref_id == 0 {
            w.next_ref_id = 1;
        }
        let mut fallback_file_refs = std::collections::BTreeMap::new();
        let file_refs = w
            .context_doc
            .active_turn_mut()
            .map(|turn| &mut turn.file_handle_refs)
            .unwrap_or(&mut fallback_file_refs);
        let mut step_obs = runtime_nudges::StepObservation::new(0);
        let exec_started = std::time::Instant::now();
        let (final_state, external_tool_calls, mut hints) = vm_driver::drive_vm_segment(
            s,
            tools,
            &mut runtime,
            libs,
            &node,
            0,
            allow_shell,
            &mut w.next_ref_id,
            file_refs,
            &mut step_obs,
        )
        .await?;
        step_obs.tools_ms = exec_started.elapsed().as_millis() as u64;
        let turn_elapsed_ms = turn_started.elapsed().as_millis() as u64;
        hints.timing_footer = Some(step_obs.format_timing_footer(turn_elapsed_ms));
        let logs = runtime.logs_since(log_start);

        match final_state {
            State::Returned(val) => {
                let raw_json = serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
                let max_bytes = 24 * 1024;
                let preview = if raw_json.len() > max_bytes {
                    let end = raw_json.floor_char_boundary(max_bytes);
                    format!("{}...\n[truncated {} bytes]", &raw_json[..end], raw_json.len() - end)
                } else {
                    raw_json
                };
                append_event(
                    s,
                    "program/end",
                    json!({
                        "actor": "host",
                        "turn": s.turn,
                        "step": 0,
                        "fixed_program": true,
                        "resource": bundle.resource,
                        "status": "returned",
                        "external_tool_calls": external_tool_calls,
                    }),
                    false,
                )
                .await?;
                let note = format!(
                    "// [Host fixed plugin program `{}` completed ({external_tool_calls} host/virtual call(s)).]\n// Returned JSON:\n{preview}\n// [Follow any `delivery.instruction` or `instruction` in the returned JSON above and report the result concisely to the user.]",
                    bundle.resource
                );
                w.context_doc.record_completed_segment(
                    compact_source,
                    &runtime,
                    &pre_fps,
                    &logs,
                    Some(note),
                    &hints,
                    None,
                    None,
                );
                w.context_doc.mark_last_segment_host_program();
                w.program = Some(runtime);
                w.nudges.observe_step(&step_obs, libs);
                context.save_window(w).await?;
                Ok(StepFlow::Continue)
            }
            State::Failed(_) | State::Action(_) | State::Waiting => {
                self.finish_non_return_outcome(
                    context,
                    w,
                    libs,
                    runtime,
                    &pre_fps,
                    &logs,
                    &hints,
                    step_obs,
                    0,
                    "host",
                    Some(bundle.resource.as_str()),
                    compact_source,
                    None,
                    None,
                    final_state,
                    &format!(
                        "Fixed plugin program `{}` suspended in an unexpected waiting state.",
                        bundle.resource
                    ),
                )
                .await
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn finish_non_return_outcome(
        &self,
        context: &ContextEngine<'_, '_>,
        w: &mut Window,
        libs: &Libraries,
        runtime: agent_program::Runtime,
        pre_fps: &BTreeMap<String, String>,
        logs: &[String],
        hints: &super::context_doc::SegmentContextHints,
        mut step_obs: runtime_nudges::StepObservation,
        step: usize,
        actor: &str,
        fixed_resource: Option<&str>,
        source: String,
        assistant_msg: Option<Value>,
        call_id: Option<String>,
        final_state: State,
        suspend_message: &str,
    ) -> Result<StepFlow> {
        let s = self.session;
        let err = match final_state {
            State::Failed(err) => {
                if agent_program::runtime::is_user_blocker(&err) {
                    let question = err["question"]
                        .as_str()
                        .or_else(|| err["message"].as_str())
                        .map(str::trim)
                        .filter(|q| !q.is_empty())
                        .unwrap_or("需要你的确认后才能继续。")
                        .to_owned();
                    w.context_doc.record_paused_for_user(
                        source,
                        &runtime,
                        pre_fps,
                        logs,
                        hints,
                        assistant_msg,
                        call_id,
                    );
                    if fixed_resource.is_some() {
                        w.context_doc.mark_last_segment_host_program();
                    }
                    let options = err["options"].as_array();
                    let mut event =
                        json!({"actor":actor,"turn":s.turn,"step":step,"question":question});
                    let mut reply = question.clone();
                    if let Some(options) = options {
                        event["options"] = json!(options);
                        reply.push('\n');
                        for (index, option) in options.iter().enumerate() {
                            let label = option["label"].as_str().unwrap_or_default();
                            let description = option["description"].as_str().unwrap_or_default();
                            let badge = if option["recommended"] == true {
                                "（推荐）"
                            } else {
                                ""
                            };
                            reply.push_str(&format!("\n{}. {label}{badge}", index + 1));
                            if !description.is_empty() {
                                reply.push_str(&format!("：{description}"));
                            }
                        }
                    }
                    append_event(s, "agent/needs_user", event, false).await?;
                    let card = options.map(|options| json!({"question":question,"options":options}));
                    context
                        .finish_turn_with_question(w, step, reply, card)
                        .await?;
                    return Ok(StepFlow::Stop);
                }
                err
            }
            State::Action(_) | State::Waiting => json!({
                "code": "UNEXPECTED_VM_SUSPEND",
                "name": "Error",
                "message": suspend_message,
            }),
            State::Returned(_) => unreachable!("non-return handler called on State::Returned"),
        };

        let mut error_event = json!({
            "actor": actor,
            "turn": s.turn,
            "step": step,
            "error": err,
        });
        if let Some(resource) = fixed_resource {
            error_event["fixed_program"] = json!(true);
            error_event["resource"] = json!(resource);
        }
        append_event(s, "program/error", error_event, false).await?;
        w.context_doc.record_failed_segment(
            source,
            &runtime,
            pre_fps,
            logs,
            hints,
            &err,
            assistant_msg,
            call_id,
        );
        if fixed_resource.is_some() {
            w.context_doc.mark_last_segment_host_program();
        }
        w.program = Some(runtime);
        step_obs.failed = true;
        w.nudges.observe_step(&step_obs, libs);
        context.save_window(w).await?;
        Ok(StepFlow::Continue)
    }

    /// Execute one JS step (with optional trailing `return <<<` reply).
    /// Returns `StepFlow::Stop` if the turn finished and delivered the final reply.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn execute_js_step(
        &self,
        context: &ContextEngine<'_, '_>,
        tools: &ToolExecutor<'_, '_>,
        w: &mut Window,
        libs: &Libraries,
        step: usize,
        allow_shell: bool,
        llm_ms: u64,
        turn_started: std::time::Instant,
        source: String,
        buffers: BTreeMap<String, String>,
        pending_reply: Option<String>,
        assistant_msg: Option<Value>,
        call_id: Option<String>,
    ) -> Result<StepFlow> {
        let s = self.session;
        let Some(mut runtime) = w.program.take() else {
            bail!("turn VM missing");
        };
        runtime.install_static_libraries(libs)?;
        let buf_receipt = if buffers.is_empty() {
            None
        } else {
            let mounted = runtime.mount_buffers(buffers);
            model_call::format_mounted_buffers_receipt(&mounted)
        };
        let pre_fps = runtime.user_binding_fingerprints();
        let log_start = runtime.logs_len();

        // Main turn allows declaring top-level `@virtual` functions (`is_virtual_leaf = false`).
        if let Err(compile_err) = runtime.prepare_segment(&source, libs.clone(), false) {
            let mut msg = format!("{compile_err:#}");
            if let Some(receipt) = &buf_receipt {
                msg.push('\n');
                msg.push_str(receipt);
            }
            append_event(
                s,
                "program/source_invalid",
                json!({
                    "actor": "agent",
                    "turn": s.turn,
                    "step": step,
                    "code": "COMPILE_ERROR",
                    "error": msg,
                    "diagnostic": {"error": msg},
                    "source": source,
                }),
                false,
            )
            .await?;
            w.program = Some(runtime);
            w.context_doc
                .record_rejection(assistant_msg, call_id, "COMPILE_ERROR", &msg);
            let mut fail_obs = runtime_nudges::StepObservation::new(step);
            fail_obs.failed = true;
            fail_obs.llm_ms = llm_ms;
            record_step_nudge(w, &fail_obs, libs);
            context.save_window(w).await?;
            return Ok(StepFlow::Continue);
        }

        let node = format!("step_{}_{}", s.turn, step);
        append_event(
            s,
            "program/start",
            json!({
                "actor": "agent",
                "turn": s.turn,
                "step": step,
                "source": source,
                "lines": source.lines().count(),
            }),
            false,
        )
        .await?;
        if w.next_ref_id == 0 {
            w.next_ref_id = 1;
        }
        let mut fallback_file_refs = std::collections::BTreeMap::new();
        let file_refs = w
            .context_doc
            .active_turn_mut()
            .map(|turn| &mut turn.file_handle_refs)
            .unwrap_or(&mut fallback_file_refs);
        let mut step_obs = runtime_nudges::StepObservation::new(step);
        step_obs.llm_ms = llm_ms;
        let exec_started = std::time::Instant::now();
        let (final_state, external_tool_calls, mut hints) = vm_driver::drive_vm_segment(
            s,
            tools,
            &mut runtime,
            libs,
            &node,
            step,
            allow_shell,
            &mut w.next_ref_id,
            file_refs,
            &mut step_obs,
        )
        .await?;
        step_obs.tools_ms = exec_started.elapsed().as_millis() as u64;
        let turn_elapsed_ms = turn_started.elapsed().as_millis() as u64;
        hints.buf_receipt = buf_receipt;
        hints.timing_footer = Some(step_obs.format_timing_footer(turn_elapsed_ms));
        let logs = runtime.logs_since(log_start);

        match final_state {
            State::Returned(_) => {
                if let Some(reply_md) = pending_reply {
                    if external_tool_calls == 0 {
                        // Pure in-memory JS projection + final reply: record tool output and finish!
                        w.context_doc.record_completed_segment(
                            source,
                            &runtime,
                            &pre_fps,
                            &logs,
                            None,
                            &hints,
                            assistant_msg,
                            call_id,
                        );
                        w.program = Some(runtime);
                        if context.deliver_before_finish(w, Some(&reply_md)).await? {
                            return Ok(StepFlow::Continue);
                        }
                        context.finish_turn_with_reply(w, step, reply_md).await?;
                        return Ok(StepFlow::Stop);
                    }
                    // First-Trap Truncation: external host tools/virtual calls ran, so the trailing
                    // `return <<<` was written before observing real results — discard it!
                    let note = format!(
                        "// [Host note: executed your JS above ({external_tool_calls} host/virtual call(s)) and discarded the premature `return <<<` so you can inspect the real result below before replying.]"
                    );
                    w.context_doc.record_completed_segment(
                        source,
                        &runtime,
                        &pre_fps,
                        &logs,
                        Some(note),
                        &hints,
                        assistant_msg,
                        call_id,
                    );
                    w.program = Some(runtime);
                    record_step_nudge(w, &step_obs, libs);
                    context.save_window(w).await?;
                    return Ok(StepFlow::Continue);
                }
                let note = (runtime.segment_returned_explicitly() && external_tool_calls > 0).then(|| {
                    format!(
                        "// [Host note: executed your JS above ({external_tool_calls} host/virtual call(s)); inspect the real output below before returning your final answer.]"
                    )
                });
                w.context_doc.record_completed_segment(
                    source,
                    &runtime,
                    &pre_fps,
                    &logs,
                    note,
                    &hints,
                    assistant_msg,
                    call_id,
                );
                w.program = Some(runtime);
                record_step_nudge(w, &step_obs, libs);
                context.save_window(w).await?;
                Ok(StepFlow::Continue)
            }
            State::Failed(_) | State::Action(_) | State::Waiting => {
                self.finish_non_return_outcome(
                    context,
                    w,
                    libs,
                    runtime,
                    &pre_fps,
                    &logs,
                    &hints,
                    step_obs,
                    step,
                    "agent",
                    None,
                    source,
                    assistant_msg,
                    call_id,
                    final_state,
                    "JS segment suspended in an unexpected waiting state with no runnable action; recover by simplifying or re-running the step.",
                )
                .await
            }
        }
    }
}

/// Observe step metrics and permanently append any triggered advisory nudge onto the
/// step's immutable tool output rather than inserting/deleting an ephemeral trailing
/// `developer` block across steps (keeps KV-cache prefix strictly append-only).
fn record_step_nudge(
    w: &mut Window,
    obs: &runtime_nudges::StepObservation,
    libs: &Libraries,
) {
    w.nudges.observe_step(obs, libs);
    if let Some(nudge) = w.nudges.take_pending_tail() {
        w.context_doc.append_note_to_last_segment(nudge);
    }
}

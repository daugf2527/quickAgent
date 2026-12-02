//! React-UI-aligned tool call categorization, one-line smart summaries, and
//! Pure-Paper structured result formatters (Terminal, Diff, Code Read,
//! Search Matches, Directory Explorer, Key-Value Cards, and Syntax-Colored JSON).

use crate::icons::{ToolIcon, chevron_icon, tool_icon_badge};
use crate::kernel::compute_diff_render_lines;
use crate::state::Message;
use crate::theme::{
    Palette, capsule_cut_radius, flat_surface, ghost_button, paper_scroll, rgba,
};
use crate::views::{bold_font, mono_font, semibold_font};
use crate::widgets::leaf_dot;
use iced::widget::{button, column, container, row, space, text};
use iced::{Alignment, Color, Element, Length, Padding};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

// =========================================================================
// 1. TOOL CLASSIFICATION & SMART SUMMARY (PORTED FROM toolVisuals.tsx + toolSummary.ts)
// =========================================================================

#[derive(Debug, Clone)]
pub struct ToolDisplayMeta {
    pub icon: ToolIcon,
    pub title: String,
    pub summary: String,
    pub shell_badge: Option<(String, bool)>,
    pub diff_stats: Option<(usize, usize)>,
    pub duration_label: Option<String>,
}

pub fn format_duration(ms: u64) -> String {
    if ms >= 1000 {
        format!("{:.1} s", ms as f64 / 1000.0)
    } else {
        format!("{ms} ms")
    }
}

pub fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

fn clean_inline(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn str_field<'a>(obj: &'a Value, key: &str) -> String {
    obj.get(key)
        .and_then(|v| v.as_str())
        .map(clean_inline)
        .unwrap_or_default()
}

fn arr_len(obj: &Value, key: &str) -> usize {
    obj.get(key)
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0)
}

fn short_session(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("shell_") {
        let head: String = rest.chars().take(6).collect();
        return format!("shell_{head}");
    }
    trimmed.to_string()
}

fn truncate_str(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max).collect();
        out.push('…');
        out
    }
}

fn is_shell_tool(name: &str) -> bool {
    matches!(
        name,
        "exec_command"
            | "write_stdin"
            | "kill_session"
            | "run_readonly_command"
            | "run_command"
            | "run_program"
            | "ssh__exec"
            | "ssh_exec"
            | "ssh_run"
    )
}

fn base_icon_and_title(name: &str, args: &Value, result: &Value) -> (ToolIcon, String) {
    if name == "return_task" {
        let status = str_field(args, "status");
        let (icon, mut title) = match status.as_str() {
            "done" => (ToolIcon::Task, "完成了子任务".to_string()),
            "failed" => (ToolIcon::Danger, "子任务未完成".to_string()),
            "blocked" => (ToolIcon::Danger, "子任务受阻".to_string()),
            "needs_user" => (ToolIcon::Read, "等待你的决定".to_string()),
            _ => (ToolIcon::Task, "返回了结果".to_string()),
        };
        if result.get("returned").and_then(|v| v.as_str()) == Some("n0") {
            title = title.replace("子任务", "主任务");
        }
        return (icon, title);
    }

    if name == "write_stdin" {
        let has_chars = args
            .get("chars")
            .and_then(|v| v.as_str())
            .map(|s| !s.is_empty())
            .unwrap_or(false);
        return (
            ToolIcon::Run,
            if has_chars {
                "写入了命令输入"
            } else {
                "读取了命令输出"
            }
            .into(),
        );
    }

    let exact: Option<(ToolIcon, &str)> = match name {
        // Task graph & Plan
        "create_task" => Some((ToolIcon::Task, "创建了任务")),
        "create_step" => Some((ToolIcon::Task, "进入下一步")),
        "handoff_step" => Some((ToolIcon::Task, "交接阶段步骤")),
        "set_next_step" => Some((ToolIcon::Task, "规划下一步")),
        "plan_tasks" => Some((ToolIcon::Task, "规划了子任务")),
        "start_task" => Some((ToolIcon::Task, "开始子任务")),
        "branch_task" => Some((ToolIcon::Task, "插入分支任务")),
        "split_task" => Some((ToolIcon::Task, "拆分了任务")),
        "scope_message" => Some((ToolIcon::Task, "确定了指令范围")),
        "read_task_board" => Some((ToolIcon::Task, "查看了任务面板")),
        "update_task_definition" => Some((ToolIcon::Task, "提议了任务定义")),
        "plan_set" | "update_plan" | "todo_write" => Some((ToolIcon::Task, "设定了任务计划")),
        "plan_update" => Some((ToolIcon::Task, "更新了任务进度")),
        "plan_add_substeps" => Some((ToolIcon::Task, "补充了子步骤")),

        // Subagents
        "spawn_agent" | "spawn_subagent" | "delegate" | "call_agent" => {
            Some((ToolIcon::Agent, "派发了子代理"))
        }
        "wait_agents" => Some((ToolIcon::Agent, "等待子代理")),
        "review_agent_result" => Some((ToolIcon::Agent, "验收了子代理结果")),
        "inspect_agent_changes" => Some((ToolIcon::Agent, "检查了子代理改动")),
        "merge_agent_result" => Some((ToolIcon::Agent, "合并了子代理结果")),
        "cancel_agent" => Some((ToolIcon::Danger, "取消了子代理")),

        // Context, assets, memory & skills
        "compress_context" => Some((ToolIcon::Context, "整理了上下文")),
        "release_assets" => Some((ToolIcon::Context, "释放了资产")),
        "list_context_assets" => Some((ToolIcon::Context, "查看了上下文资产")),
        "read_session_history" => Some((ToolIcon::Context, "查阅了历史记录")),
        "list_skills" => Some((ToolIcon::Context, "列出了技能")),
        "read_skill" => Some((ToolIcon::Context, "读取了技能")),
        "unload_skill" => Some((ToolIcon::Context, "卸载了技能")),
        "propose_project_note" | "note_proposal" | "propose_note" => {
            Some((ToolIcon::Context, "建议了项目笔记"))
        }
        "read_tool_contracts" => Some((ToolIcon::Context, "查看了库方法说明")),
        "find_library_methods" => Some((ToolIcon::Context, "查找了库方法")),
        "read_program_guide" => Some((ToolIcon::Context, "查看了编程指南")),
        "memory_save" | "memory_search" | "memory_list" => {
            Some((ToolIcon::Context, "操作了长期记忆"))
        }

        // Read & Assets
        "read_file" | "view_file" | "cat" => Some((ToolIcon::Read, "读取了文件")),
        "parallel_read_batch" => Some((ToolIcon::Read, "并行读取了文件")),
        "read_asset" => Some((ToolIcon::Read, "读取了资产")),
        "refresh_asset" => Some((ToolIcon::Read, "刷新了资产")),
        "read_attachment" => Some((ToolIcon::Read, "读取了附件")),
        "ask_user" | "request_input" => Some((ToolIcon::Read, "向你提问")),

        // Edit & FS
        "apply_edits" => Some((ToolIcon::Edit, "批量编辑了文件")),
        "edit_file" | "replace_range" | "replace_in_file" | "patch_file" | "apply_patch" => {
            Some((ToolIcon::Edit, "编辑了文件"))
        }
        "write_file" | "create_file" => Some((ToolIcon::Edit, "写入了文件")),
        "create_dir" => Some((ToolIcon::Dir, "创建了目录")),
        "copy_path" => Some((ToolIcon::Edit, "复制了路径")),
        "rename_path" => Some((ToolIcon::Edit, "移动了路径")),
        "delete_path" => Some((ToolIcon::Danger, "删除了路径")),

        // Search & Workspace
        "search_text" | "grep" | "grep_search" | "find_in_files" => {
            Some((ToolIcon::Search, "搜索了代码"))
        }
        "workspace_info" => Some((ToolIcon::Dir, "查看了工作区")),
        "list_dir" | "find_files" | "glob" => Some((ToolIcon::Dir, "浏览了目录")),
        "stat_paths" => Some((ToolIcon::Search, "查看了文件属性")),
        "sys_disk_space" => Some((ToolIcon::Search, "查看了磁盘空间")),
        "sys_which" => Some((ToolIcon::Search, "查找了可执行文件")),
        "sys_listening_ports" => Some((ToolIcon::Search, "查看了监听端口")),
        "sys_processes" => Some((ToolIcon::Search, "查看了进程")),

        // Git
        "git_status" => Some((ToolIcon::Git, "查看了 Git 状态")),
        "git_diff" => Some((ToolIcon::Git, "查看了 Git 变更")),
        "git_log" => Some((ToolIcon::Git, "查看了 Git 提交历史")),
        "git_blame" => Some((ToolIcon::Git, "查看了行历史")),
        "git_commit" => Some((ToolIcon::Git, "提交了指定文件")),
        "git_restore" => Some((ToolIcon::Danger, "恢复了指定文件")),
        "read_git" => Some((ToolIcon::Git, "读取了 Git 证据")),

        // Commands & Verification
        "exec_command" | "run_command" | "bash" | "shell" => Some((ToolIcon::Run, "运行了命令")),
        "run_readonly_command" => Some((ToolIcon::Run, "运行了只读命令")),
        "run_program" => Some((ToolIcon::Run, "运行了程序")),
        "kill_session" => Some((ToolIcon::Danger, "终止了命令会话")),
        "verify_check" => Some((ToolIcon::Run, "检查了项目")),
        "verify_test" => Some((ToolIcon::Run, "运行了测试")),
        "install_dependencies" => Some((ToolIcon::Run, "安装了依赖")),

        // SSH & Remote
        "ssh__exec" | "ssh_exec" | "ssh_run" | "ssh_command" => {
            Some((ToolIcon::Ssh, "远程 SSH 执行"))
        }
        "ssh__list_servers" => Some((ToolIcon::Ssh, "列出了 SSH 服务器")),
        "ssh__upload" | "ssh_sftp_upload" => Some((ToolIcon::Ssh, "上传了远端文件")),
        "ssh__download" | "ssh_sftp_download" => Some((ToolIcon::Ssh, "下载了远端文件")),
        "ssh__list" | "ssh__list_dir" | "ssh_sftp_list" => Some((ToolIcon::Ssh, "浏览了远端目录")),
        "ssh__read" | "ssh__read_file" | "ssh_sftp_read" => {
            Some((ToolIcon::Ssh, "读取了远端文件"))
        }
        "ssh__edit_file" | "ssh__write_file" => Some((ToolIcon::Edit, "编辑了远端文件")),

        // Media & Visual
        "analyze_images" => Some((ToolIcon::Media, "分析了图片")),
        "generate_image" => Some((ToolIcon::Media, "生成了图片")),
        "image_analysis_results" => Some((ToolIcon::Media, "获取了图片分析")),
        "view_image" => Some((ToolIcon::Media, "查看了图片")),
        "browser_screenshot" => Some((ToolIcon::Media, "截取了页面")),

        // Web & HTTP & Browser
        "web__search" | "web_search" | "search_web" => Some((ToolIcon::Web, "搜索了网页")),
        "web__fetch" | "web_fetch" | "fetch_url" => Some((ToolIcon::Web, "读取了网页")),
        "http_probe" => Some((ToolIcon::Web, "探测了接口")),
        "http_request" | "http_get" => Some((ToolIcon::Web, "发送了 HTTP 请求")),
        "browser_fill" => Some((ToolIcon::Web, "填写了网页表单")),
        "browser_set_viewport" => Some((ToolIcon::Web, "调整了浏览器视口")),
        "browser_scroll" => Some((ToolIcon::Web, "滚动了页面")),

        _ => None,
    };

    if let Some((icon, title)) = exact {
        return (icon, title.to_string());
    }

    // Fallback rules matching React's `toolVisuals.tsx::fallback`
    if name.starts_with("ssh__") || name.starts_with("ssh_") {
        return (ToolIcon::Ssh, format!("远程 SSH · {}", name.trim_start_matches("ssh__")));
    }
    if name.starts_with("git_") {
        return (ToolIcon::Git, "Git 版本操作".into());
    }
    if name.starts_with("browser_") {
        return (ToolIcon::Web, "操作了浏览器".into());
    }
    if name.contains("bash") || name.contains("shell") || name.contains("exec") || name.contains("command") {
        return (ToolIcon::Run, "运行了命令".into());
    }
    if name.contains("project_script") {
        return (ToolIcon::Run, "运行了项目脚本".into());
    }
    if name.contains("write")
        || name.contains("edit")
        || name.contains("replace")
        || name.contains("apply")
        || name.contains("patch")
        || name.contains("create")
        || name.contains("delete")
    {
        return (ToolIcon::Edit, "编辑了文件".into());
    }
    if name.contains("search") || name.contains("grep") {
        return (ToolIcon::Search, "搜索了代码".into());
    }
    if name.contains("symbol") || name.contains("index") || name.contains("code_map") || name.contains("blueprint") {
        return (ToolIcon::Search, "检索了符号".into());
    }
    if name.contains("list") || name.contains("find") {
        return (ToolIcon::Dir, "浏览了目录".into());
    }
    if name.contains("memory") || name.contains("architecture") || name.contains("business") {
        return (ToolIcon::Context, "读取了工作区记忆".into());
    }
    if name.contains("read") || name.contains("view") || name.contains("open") {
        return (ToolIcon::Read, "读取了文件".into());
    }
    if name.contains("web") || name.contains("http") || name.contains("fetch") {
        return (ToolIcon::Web, "网络请求".into());
    }
    (ToolIcon::Neutral, name.to_string())
}

fn summary_for(name: &str, args: &Value, result: &Value, is_running: bool) -> String {
    let specific = match name {
        "web__search" | "web_search" | "search_web" => str_field(args, "query"),
        "web__fetch" | "web_fetch" | "fetch_url" => {
            let prefix = if args.get("cursor").is_some() {
                "续读 · "
            } else {
                ""
            };
            format!("{prefix}{}", str_field(args, "url"))
        }
        "http_request" | "http_probe" => {
            let m = str_field(args, "method");
            let method = if m.is_empty() { "GET" } else { m.as_str() };
            let url = str_field(args, "url");
            if url.is_empty() {
                String::new()
            } else {
                format!("{method} · {url}")
            }
        }
        "plan_set" => format!("{} 项步骤", arr_len(args, "steps")),
        "plan_update" => {
            let id = str_field(args, "id");
            let raw_st = str_field(args, "status");
            let st = match raw_st.as_str() {
                "pending" => "待开始",
                "in_progress" | "running" => "进行中",
                "done" | "completed" => "完成",
                "blocked" => "受阻",
                other => other,
            };
            let note = str_field(args, "note");
            [id.as_str(), st, note.as_str()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ")
        }
        "plan_add_substeps" => {
            let pid = str_field(args, "parent_id");
            let n = arr_len(args, "steps");
            if pid.is_empty() {
                format!("{n} 项子步骤")
            } else {
                format!("{pid} · {n} 项子步骤")
            }
        }
        "exec_command" | "run_readonly_command" | "run_command" => {
            let cmd = str_field(args, "cmd");
            if !cmd.is_empty() {
                cmd
            } else {
                str_field(args, "command")
            }
        }
        "write_stdin" => {
            let sid = short_session(&str_field(args, "session_id"));
            let chars = args
                .get("chars")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| format!("{s:?}"));
            let tail = chars.unwrap_or_else(|| {
                if is_running {
                    "等待输出".into()
                } else {
                    "拉取输出".into()
                }
            });
            if sid.is_empty() {
                tail
            } else {
                format!("会话 {sid} · {tail}")
            }
        }
        "kill_session" => format!("会话 {}", short_session(&str_field(args, "session_id"))),
        "ssh__exec" | "ssh_exec" | "ssh_run" => {
            let server = str_field(args, "server");
            let host = str_field(args, "host");
            let cmd = str_field(args, "command");
            let cmd2 = if cmd.is_empty() {
                str_field(args, "cmd")
            } else {
                cmd
            };
            let target = if !server.is_empty() { server } else { host };
            [target.as_str(), cmd2.as_str()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ")
        }
        "ssh__upload" | "ssh__download" => {
            let l = str_field(args, "local_path");
            let r = str_field(args, "remote_path");
            if !l.is_empty() && !r.is_empty() {
                format!("{l} → {r}")
            } else if !r.is_empty() {
                r
            } else {
                l
            }
        }
        "apply_edits" => {
            let n = arr_len(args, "files");
            if n > 0 {
                format!("{n} 个文件")
            } else {
                str_field(args, "path")
            }
        }
        "verify_check" | "verify_test" => {
            let p = str_field(args, "path");
            let eco = str_field(args, "ecosystem");
            let filt = str_field(args, "filter");
            let tgt = str_field(args, "target");
            [
                if p.is_empty() { "." } else { p.as_str() },
                eco.as_str(),
                filt.as_str(),
                tgt.as_str(),
            ]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
        }
        "git_commit" => {
            let n = arr_len(args, "paths");
            let msg = str_field(args, "message");
            if n > 0 {
                format!("{n} 个文件 · {msg}")
            } else {
                msg
            }
        }
        "git_status" => {
            let r = str_field(args, "repo");
            if r.is_empty() {
                "工作区状态".into()
            } else {
                format!("{r} · 工作区状态")
            }
        }
        "search_text" | "grep" | "grep_search" => {
            let q = str_field(args, "query");
            let pat = if q.is_empty() {
                str_field(args, "pattern")
            } else {
                q
            };
            let hit_count = result
                .get("matches")
                .and_then(|v| v.as_array())
                .map(|a| a.len());
            match (pat.is_empty(), hit_count) {
                (false, Some(n)) => format!("「{pat}」· {n} 处匹配"),
                (false, None) => format!("「{pat}」"),
                (true, Some(n)) => format!("{n} 处匹配"),
                (true, None) => String::new(),
            }
        }
        "workspace_info" => {
            let root = result
                .get("root")
                .or_else(|| result.get("workspace"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if !root.is_empty() {
                root.to_string()
            } else {
                str_field(args, "path")
            }
        }
        "ask_user" | "request_input" => {
            let q = str_field(args, "question");
            if !q.is_empty() {
                q
            } else {
                result
                    .get("question")
                    .or_else(|| result.get("message"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string()
            }
        }
        "spawn_agent" | "spawn_subagent" => {
            let n = str_field(args, "name");
            if !n.is_empty() {
                n
            } else {
                str_field(args, "task")
            }
        }
        _ => String::new(),
    };

    if !specific.is_empty() {
        return specific;
    }

    // Generic summary fields from React `ToolRow.tsx::SUMMARY_FIELDS`
    for key in [
        "path",
        "file_path",
        "TargetFile",
        "AbsolutePath",
        "query",
        "pattern",
        "cmd",
        "command",
        "CommandLine",
        "program",
        "symbol",
        "symbol_id",
        "name",
        "url",
        "prompt",
        "area",
    ] {
        let v = str_field(args, key);
        if !v.is_empty() {
            return v;
        }
    }
    String::new()
}

pub fn classify_tool(
    name: &str,
    args: &Value,
    result: &Value,
    status: &str,
    duration_ms: Option<u64>,
) -> ToolDisplayMeta {
    let is_running = status == "running";
    let (icon, title) = base_icon_and_title(name, args, result);
    let summary = summary_for(name, args, result, is_running);

    let is_ask_user_pause = matches!(name, "ask_user" | "request_input")
        && result.get("code").and_then(|v| v.as_str()) == Some("NEEDS_USER");

    // Shell exit code / status badge
    let shell_badge = if is_ask_user_pause {
        Some(("等待回复".into(), false))
    } else if is_shell_tool(name) {
        if is_running || result.get("running").and_then(|v| v.as_bool()) == Some(true) {
            Some(("运行中".into(), false))
        } else if let Some(code) = result
            .get("exit_code")
            .or_else(|| result.get("process_exit_code"))
            .and_then(|v| v.as_i64())
        {
            Some((format!("退出码 {code}"), code != 0))
        } else if status == "error" {
            Some(("失败".into(), true))
        } else if !result.is_null() {
            Some(("已完成".into(), false))
        } else {
            None
        }
    } else if status == "error" {
        Some(("失败".into(), true))
    } else {
        None
    };

    // Diff add/del stats when editing
    let diff_stats = extract_diff_pair(name, args).map(|(_, old_t, new_t)| {
        let lines = compute_diff_render_lines(&old_t, &new_t);
        let added = lines
            .iter()
            .filter(|l| l.kind == crate::kernel::DiffLineKind::Added)
            .count();
        let deleted = lines
            .iter()
            .filter(|l| l.kind == crate::kernel::DiffLineKind::Deleted)
            .count();
        (added, deleted)
    });

    let effective_ms = duration_ms.or_else(|| result.get("duration_ms").and_then(|v| v.as_u64()));
    let duration_label = effective_ms.map(format_duration);

    ToolDisplayMeta {
        icon,
        title,
        summary,
        shell_badge,
        diff_stats,
        duration_label,
    }
}

// =========================================================================
// 2. STRUCTURED RESULT EXTRACTION (TERMINAL / DIFF / READ / SEARCH / DIR / KV / JSON)
// =========================================================================

#[derive(Debug, Clone)]
pub struct ParamBadge {
    pub label: &'static str,
    pub value: String,
}

pub fn extract_param_badges(args: &Value) -> Vec<ParamBadge> {
    let Some(obj) = args.as_object() else {
        return Vec::new();
    };
    let mut out = Vec::new();

    let first_str = |keys: &[&str]| -> Option<String> {
        for k in keys {
            if let Some(s) = obj.get(*k).and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
                return Some(truncate_str(&clean_inline(s), 64));
            }
        }
        None
    };

    if let Some(v) = first_str(&["path", "file_path", "TargetFile", "AbsolutePath", "remote_path"]) {
        out.push(ParamBadge { label: "路径", value: v });
    }
    if let Some(v) = first_str(&["workdir", "cwd", "Cwd", "project_path"]) {
        out.push(ParamBadge { label: "目录", value: v });
    }
    if let Some(v) = first_str(&["query", "pattern"]) {
        out.push(ParamBadge { label: "关键词", value: v });
    }
    if let Some(v) = first_str(&["server", "host"]) {
        out.push(ParamBadge { label: "主机", value: v });
    }
    if let Some(v) = first_str(&["url"]) {
        out.push(ParamBadge { label: "地址", value: v });
    }
    if let Some(v) = first_str(&["session_id"]) {
        out.push(ParamBadge {
            label: "会话",
            value: short_session(&v),
        });
    }
    if let Some(b) = obj.get("recursive").and_then(|v| v.as_bool()) {
        out.push(ParamBadge {
            label: "递归",
            value: if b { "开启" } else { "关闭" }.into(),
        });
    }
    if let Some(n) = obj.get("max_matches").and_then(|v| v.as_u64()) {
        out.push(ParamBadge {
            label: "上限",
            value: n.to_string(),
        });
    }
    out
}

fn extract_diff_pair(name: &str, args: &Value) -> Option<(String, String, String)> {
    let is_edit = name.contains("write")
        || name.contains("edit")
        || name.contains("replace")
        || name.contains("apply")
        || name.contains("patch");
    if !is_edit {
        return None;
    }
    let obj = args.as_object()?;
    let path = obj
        .get("path")
        .or_else(|| obj.get("file_path"))
        .or_else(|| obj.get("TargetFile"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if path.is_empty() {
        return None;
    }
    if let (Some(o), Some(n)) = (
        obj.get("expected_old_text").and_then(|v| v.as_str()),
        obj.get("replacement").and_then(|v| v.as_str()),
    ) {
        return Some((path, o.to_string(), n.to_string()));
    }
    if let (Some(o), Some(n)) = (
        obj.get("old_str").and_then(|v| v.as_str()),
        obj.get("new_str").and_then(|v| v.as_str()),
    ) {
        return Some((path, o.to_string(), n.to_string()));
    }
    if let (Some(o), Some(n)) = (
        obj.get("TargetContent").and_then(|v| v.as_str()),
        obj.get("ReplacementContent").and_then(|v| v.as_str()),
    ) {
        return Some((path, o.to_string(), n.to_string()));
    }
    None
}

#[derive(Debug, Clone)]
pub struct FolderEntry {
    pub path: String,
    pub is_dir: bool,
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct SearchHit {
    pub line: usize,
    pub preview: String,
}

#[derive(Debug, Clone)]
pub enum FormattedResult {
    Terminal {
        command: String,
        workdir: Option<String>,
        exit_code: Option<i64>,
        stdout: String,
        stderr: String,
    },
    Diff {
        path: String,
        old_text: String,
        new_text: String,
    },
    CodeRead {
        path: String,
        start_line: usize,
        lines: Vec<(usize, String)>,
    },
    SearchGroups {
        total: usize,
        groups: Vec<(String, Vec<SearchHit>)>,
    },
    FolderEntries {
        entries: Vec<FolderEntry>,
    },
    PlanSteps {
        steps: Vec<(String, String, String)>, // (id, status, title)
    },
    KvAndJson {
        pairs: Vec<(String, String, bool)>, // (key, formatted_value, is_bool_ok)
        pretty_json: Option<String>,
        raw_value: Option<Value>,
    },
    PlainText(String),
}

fn parse_maybe_json(val: &Value, raw: &str) -> Value {
    if !val.is_null() {
        if let Some(s) = val.as_str() {
            let t = s.trim();
            if (t.starts_with('{') && t.ends_with('}'))
                || (t.starts_with('[') && t.ends_with(']'))
            {
                if let Ok(parsed) = serde_json::from_str::<Value>(t) {
                    return parsed;
                }
            }
        }
        return val.clone();
    }
    let t = raw.trim();
    if (t.starts_with('{') && t.ends_with('}')) || (t.starts_with('[') && t.ends_with(']')) {
        if let Ok(parsed) = serde_json::from_str::<Value>(t) {
            return parsed;
        }
    }
    if t.is_empty() {
        Value::Null
    } else {
        Value::String(raw.to_string())
    }
}

pub fn format_tool_result(
    name: &str,
    args_val: &Value,
    result_val: &Value,
    full_result: &str,
) -> FormattedResult {
    let parsed = parse_maybe_json(result_val, full_result);

    // 1. Plan set / update structured steps
    if matches!(name, "plan_set" | "plan_update" | "plan_add_substeps" | "update_plan") {
        let steps_arr = parsed
            .get("steps")
            .or_else(|| parsed.get("plan").and_then(|p| p.get("steps")))
            .or_else(|| args_val.get("steps"))
            .and_then(|v| v.as_array());
        if let Some(arr) = steps_arr {
            let mut steps = Vec::new();
            for (i, item) in arr.iter().enumerate() {
                if let Some(s) = item.as_str() {
                    steps.push((format!("s{}", i + 1), "pending".into(), s.to_string()));
                } else if let Some(obj) = item.as_object() {
                    let id = obj
                        .get("id")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| format!("s{}", i + 1));
                    let st = obj
                        .get("status")
                        .and_then(|v| v.as_str())
                        .unwrap_or("pending")
                        .to_string();
                    let title = obj
                        .get("title")
                        .or_else(|| obj.get("step"))
                        .or_else(|| obj.get("text"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    if !title.is_empty() {
                        steps.push((id, st, title));
                    }
                }
            }
            if !steps.is_empty() {
                return FormattedResult::PlanSteps { steps };
            }
        }
    }

    // 2. Terminal / Shell / SSH exec
    if is_shell_tool(name) || name == "verify_check" || name == "verify_test" {
        let command = {
            let c = str_field(args_val, "cmd");
            if !c.is_empty() {
                c
            } else {
                let c2 = str_field(args_val, "command");
                if !c2.is_empty() {
                    c2
                } else {
                    str_field(args_val, "program")
                }
            }
        };
        let workdir = {
            let w = str_field(args_val, "workdir");
            if !w.is_empty() {
                Some(w)
            } else {
                let w2 = str_field(args_val, "cwd");
                if !w2.is_empty() {
                    Some(w2)
                } else {
                    None
                }
            }
        };
        let exit_code = parsed
            .get("exit_code")
            .or_else(|| parsed.get("process_exit_code"))
            .and_then(|v| v.as_i64());
        let stdout = parsed
            .get("stdout")
            .or_else(|| parsed.get("output"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| {
                if let Some(s) = parsed.as_str() {
                    s.to_string()
                } else if parsed.is_null() {
                    String::new()
                } else if parsed.get("stderr").is_some() {
                    String::new()
                } else {
                    serde_json::to_string_pretty(&parsed).unwrap_or_else(|_| full_result.to_string())
                }
            });
        let stderr = parsed
            .get("stderr")
            .or_else(|| parsed.get("error_message"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        return FormattedResult::Terminal {
            command,
            workdir,
            exit_code,
            stdout,
            stderr,
        };
    }

    // 3. Inline Diff
    if let Some((path, old_text, new_text)) = extract_diff_pair(name, args_val) {
        return FormattedResult::Diff {
            path,
            old_text,
            new_text,
        };
    }

    // 4. Search Matches grouped by file
    if let Some(matches) = parsed.get("matches").and_then(|v| v.as_array()) {
        if !matches.is_empty() {
            let mut by_file: BTreeMap<String, Vec<SearchHit>> = BTreeMap::new();
            let mut total = 0usize;
            for m in matches {
                if let Some(path) = m.get("path").and_then(|v| v.as_str()) {
                    let line = m.get("line").and_then(|v| v.as_u64()).unwrap_or(1) as usize;
                    let preview = m
                        .get("preview")
                        .or_else(|| m.get("text"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    by_file
                        .entry(path.to_string())
                        .or_default()
                        .push(SearchHit { line, preview });
                    total += 1;
                }
            }
            if total > 0 {
                return FormattedResult::SearchGroups {
                    total,
                    groups: by_file.into_iter().collect(),
                };
            }
        }
    }

    // 5. Code Read with line numbers
    if name.contains("read") || name.contains("view") || name.contains("cat") || name.contains("symbol") {
        let path = {
            let p = str_field(args_val, "path");
            if !p.is_empty() {
                p
            } else {
                str_field(args_val, "file_path")
            }
        };
        let content_opt = parsed
            .get("content")
            .or_else(|| parsed.get("code"))
            .or_else(|| parsed.get("text"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .or_else(|| parsed.as_str().map(|s| s.to_string()));
        if !path.is_empty() {
            if let Some(content) = content_opt {
                if !content.trim().is_empty() {
                    let start_line = parsed
                        .get("start_line")
                        .or_else(|| args_val.get("start_line"))
                        .and_then(|v| v.as_u64())
                        .unwrap_or(1) as usize;
                    let lines: Vec<(usize, String)> = content
                        .replace("\r\n", "\n")
                        .lines()
                        .enumerate()
                        .map(|(idx, l)| (start_line + idx, l.to_string()))
                        .collect();
                    return FormattedResult::CodeRead {
                        path,
                        start_line,
                        lines,
                    };
                }
            }
        }
    }

    // 6. Folder / File Explorer
    let entries_val = parsed
        .get("entries")
        .or_else(|| parsed.get("files"))
        .or_else(|| parsed.get("paths"))
        .or_else(|| if parsed.is_array() { Some(&parsed) } else { None });
    if let Some(arr) = entries_val.and_then(|v| v.as_array()) {
        if !arr.is_empty() {
            let mut entries = Vec::new();
            let mut valid = true;
            for item in arr {
                if let Some(s) = item.as_str() {
                    entries.push(FolderEntry {
                        is_dir: s.ends_with('/'),
                        path: s.to_string(),
                        size_bytes: None,
                    });
                } else if let Some(obj) = item.as_object() {
                    if let Some(p) = obj.get("path").or_else(|| obj.get("name")).and_then(|v| v.as_str()) {
                        let is_dir = obj.get("kind").and_then(|v| v.as_str()) == Some("dir")
                            || obj.get("is_dir").and_then(|v| v.as_bool()) == Some(true)
                            || p.ends_with('/');
                        let size_bytes = obj
                            .get("size_bytes")
                            .or_else(|| obj.get("size"))
                            .and_then(|v| v.as_u64());
                        entries.push(FolderEntry {
                            path: p.to_string(),
                            is_dir,
                            size_bytes,
                        });
                    } else {
                        valid = false;
                        break;
                    }
                } else {
                    valid = false;
                    break;
                }
            }
            if valid && !entries.is_empty() {
                return FormattedResult::FolderEntries { entries };
            }
        }
    }

    // 7. Structured Key-Value + Pretty JSON for objects/arrays
    if let Some(obj) = parsed.as_object() {
        let mut pairs = Vec::new();
        for (k, v) in obj {
            let (display, is_ok_bool) = match v {
                Value::Null => ("null".into(), false),
                Value::Bool(b) => (if *b { "true" } else { "false" }.into(), *b),
                Value::Number(n) => (n.to_string(), false),
                Value::String(s) => (truncate_str(&clean_inline(s), 140), false),
                Value::Array(a) => (format!("[{} 项]", a.len()), false),
                Value::Object(m) => (format!("{{{} 个字段}}", m.len()), false),
            };
            pairs.push((k.clone(), display, is_ok_bool));
        }
        let has_nested = obj.values().any(|v| v.is_array() || v.is_object());
        let pretty_json = if has_nested || obj.len() > 8 {
            serde_json::to_string_pretty(&parsed).ok()
        } else {
            None
        };
        let raw_value = if pretty_json.is_some() {
            Some(parsed)
        } else {
            None
        };
        return FormattedResult::KvAndJson {
            pairs,
            pretty_json,
            raw_value,
        };
    }

    if parsed.is_array() {
        let pretty = serde_json::to_string_pretty(&parsed).unwrap_or_else(|_| full_result.to_string());
        return FormattedResult::KvAndJson {
            pairs: Vec::new(),
            pretty_json: Some(pretty),
            raw_value: Some(parsed),
        };
    }

    FormattedResult::PlainText(full_result.to_string())
}

/// Returns `true` only when the tool actually produced meaningful output or
/// structured detail worth expanding (hides empty/trivial-ack disclosure arrows).
pub fn has_expandable_detail(formatted: &FormattedResult) -> bool {
    match formatted {
        FormattedResult::PlanSteps { steps } => !steps.is_empty(),
        FormattedResult::Diff {
            old_text, new_text, ..
        } => old_text != new_text,
        FormattedResult::CodeRead { lines, .. } => !lines.is_empty(),
        FormattedResult::SearchGroups { total, .. } => *total > 0,
        FormattedResult::FolderEntries { entries } => !entries.is_empty(),
        FormattedResult::Terminal { stdout, stderr, .. } => {
            !stdout.trim().is_empty() || !stderr.trim().is_empty()
        }
        FormattedResult::KvAndJson {
            pairs, pretty_json, ..
        } => {
            if pretty_json.is_some() {
                return true;
            }
            if pairs.is_empty() {
                return false;
            }
            // Skip trivial single-flag acks like `{"ok": true}` or `{"updated": true}`
            if pairs.len() == 1 {
                let (k, v, _) = &pairs[0];
                if matches!(k.as_str(), "ok" | "success" | "updated" | "status" | "changed")
                    && matches!(v.as_str(), "true" | "ok" | "done")
                {
                    return false;
                }
            }
            true
        }
        FormattedResult::PlainText(txt) => !txt.trim().is_empty(),
    }
}

// =========================================================================
// 3. PURE-PAPER FLAT TOOL ROW & EXPANDED RESULT RENDERER
// =========================================================================

#[allow(clippy::too_many_arguments)]
pub fn view_tool_block<'a>(
    seq: i64,
    name: &'a str,
    meta: &'a ToolDisplayMeta,
    status: &'a str,
    args_val: &'a Value,
    result_val: &'a Value,
    full_args: &'a str,
    full_result: &'a str,
    expanded: bool,
    toggled_json_paths: &'a HashSet<String>,
    content_w: f32,
    p: Palette,
    is_dark: bool,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let ink4 = rgba(p.ink_4);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let ochre = rgba(p.ochre);
    let is_error = status == "error";
    let is_running = status == "running";

    let formatted = format_tool_result(name, args_val, result_val, full_result);
    let can_expand = has_expandable_detail(&formatted);

    // Collapsed disclosure header: [Leaf-Stamp Icon] [Title] · [Smart Summary] [Badges] [Chevron]
    let mut header_row = row![
        tool_icon_badge(meta.icon, is_dark, is_error),
        text(meta.title.clone())
            .size(13.0)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(if is_error { coral } else { ink1 }),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if !meta.summary.is_empty() {
        let title_units: usize = meta
            .title
            .chars()
            .map(|c| if c.is_ascii() { 1 } else { 2 })
            .sum();
        let reserved = 170.0
            + title_units as f32 * 6.8
            + if is_running || meta.shell_badge.is_some() { 74.0 } else { 0.0 }
            + if meta.duration_label.is_some() { 48.0 } else { 0.0 };
        let max_summary_units = ((content_w - reserved) / 6.8).clamp(14.0, 72.0) as usize;
        let summary_clean: String = {
            let single = meta.summary.split_whitespace().collect::<Vec<_>>().join(" ");
            let mut used = 0usize;
            let mut out = String::new();
            for ch in single.chars() {
                let w = if ch.is_ascii() { 1 } else { 2 };
                if used + w > max_summary_units {
                    out.push('…');
                    break;
                }
                used += w;
                out.push(ch);
            }
            out
        };
        header_row = header_row.push(text("·").size(12.0).color(ink4));
        header_row = header_row.push(
            text(summary_clean)
                .size(12.0)
                .font(mono_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if is_error { coral } else { ink3 }),
        );
    }

    if is_running {
        header_row = header_row.push(
            container(
                row![
                    leaf_dot(5.5, ochre),
                    text("执行中")
                        .size(10.5)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            )
            .padding([2, 8])
            .style(move |_| flat_surface(p.ochre_soft, capsule_cut_radius())),
        );
    } else if let Some((badge_text, bad)) = &meta.shell_badge {
        let bg = if *bad { p.coral_soft } else { p.brand_soft };
        let fg = if *bad { coral } else { brand_deep };
        header_row = header_row.push(
            container(
                text(badge_text.clone())
                    .size(10.5)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(fg),
            )
            .padding([2, 8])
            .style(move |_| flat_surface(bg, capsule_cut_radius())),
        );
    }

    if let Some((add, del)) = meta.diff_stats {
        if add > 0 || del > 0 {
            let mut srow = row![].spacing(4);
            if add > 0 {
                srow = srow.push(
                    text(format!("+{add}"))
                        .size(11.0)
                        .font(mono_font())
                        .wrapping(text::Wrapping::None)
                        .color(brand),
                );
            }
            if del > 0 {
                srow = srow.push(
                    text(format!("-{del}"))
                        .size(11.0)
                        .font(mono_font())
                        .wrapping(text::Wrapping::None)
                        .color(coral),
                );
            }
            header_row = header_row.push(srow);
        }
    }

    if let Some(dur) = &meta.duration_label {
        header_row = header_row.push(
            text(dur.clone())
                .size(10.5)
                .font(mono_font())
                .wrapping(text::Wrapping::None)
                .color(ink4),
        );
    }

    header_row = header_row.push(space::horizontal());
    if can_expand {
        header_row = header_row.push(chevron_icon(expanded, is_dark));
    }

    let header_el: Element<'a, Message> = if can_expand {
        button(header_row)
            .width(Length::Fill)
            .padding([4, 2])
            .style(ghost_button(ink2, ink1))
            .on_press(Message::ToggleToolExpand(seq))
            .into()
    } else {
        container(header_row)
            .width(Length::Fill)
            .padding([4, 2])
            .into()
    };

    let mut root = column![header_el].spacing(8).width(Length::Fixed(content_w));

    if !can_expand || !expanded {
        return root.into();
    }

    // Expanded formatted Pure-Paper card
    let mut detail = column![].spacing(10).width(Length::Fill);

    // Parameter badges bar (zero raw JSON clutter)
    let badges = extract_param_badges(args_val);
    if !badges.is_empty() {
        let mut brow = row![].spacing(6).align_y(Alignment::Center);
        for b in badges.into_iter().take(4) {
            brow = brow.push(
                container(
                    row![
                        text(b.label)
                            .size(10.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                        text(b.value)
                            .size(11.0)
                            .font(mono_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .padding([3, 9])
                .style(move |_| flat_surface(p.bg_paper, capsule_cut_radius())),
            );
        }
        detail = detail.push(brow);
    }

    // Structured formatted output body
    match formatted {
        FormattedResult::Terminal {
            command,
            workdir,
            exit_code,
            stdout,
            stderr,
        } => {
            if !command.is_empty() {
                let mut cmd_bar = row![
                    text("$").size(12.0).font(bold_font()).color(brand),
                    text(truncate_str(&command, 160))
                        .size(12.0)
                        .font(mono_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                ]
                .spacing(6)
                .align_y(Alignment::Center);
                if let Some(code) = exit_code {
                    let ok = code == 0;
                    let bg = if ok { p.brand_soft } else { p.coral_soft };
                    let fg = if ok { brand_deep } else { coral };
                    cmd_bar = cmd_bar.push(space::horizontal()).push(
                        container(
                            text(format!("exit {code}"))
                                .size(10.5)
                                .font(mono_font())
                                .color(fg),
                        )
                        .padding([2, 7])
                        .style(move |_| flat_surface(bg, capsule_cut_radius())),
                    );
                }
                detail = detail.push(cmd_bar);
            }
            if let Some(wd) = workdir {
                detail = detail.push(
                    text(format!("工作目录 · {wd}"))
                        .size(10.5)
                        .font(mono_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                );
            }
            if !stdout.trim().is_empty() {
                let shown: String = stdout.lines().take(60).collect::<Vec<_>>().join("\n");
                let total_lines = stdout.lines().count();
                let mut out_col = column![
                    text(truncate_str(&shown, 4200))
                        .size(11.5)
                        .font(mono_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                ]
                .spacing(4);
                if total_lines > 60 {
                    out_col = out_col.push(
                        text(format!("… 已预览前 60 / 共 {total_lines} 行（点击下方复制完整输出）"))
                            .size(10.5)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    );
                }
                detail = detail.push(
                    container(paper_scroll(out_col, p).height(Length::Shrink))
                        .max_height(280.0)
                        .padding(Padding::from([10, 12]))
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
                );
            }
            if !stderr.trim().is_empty() {
                detail = detail.push(
                    container(
                        column![
                            text("标准错误 / 诊断")
                                .size(10.5)
                                .font(bold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(coral),
                            text(truncate_str(&stderr, 2200))
                                .size(11.5)
                                .font(mono_font())
                                .shaping(text::Shaping::Advanced)
                                .color(coral),
                        ]
                        .spacing(4),
                    )
                    .padding(Padding::from([9, 12]))
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.coral_soft, 12.0.into())),
                );
            }
            if stdout.trim().is_empty() && stderr.trim().is_empty() {
                detail = detail.push(
                    text("（无终端输出）")
                        .size(11.5)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                );
            }
        }

        FormattedResult::Diff {
            path,
            old_text,
            new_text,
        } => {
            let lines = compute_diff_render_lines(&old_text, &new_text);
            detail = detail.push(
                text(path)
                    .size(11.5)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            );
            let mut dcol = column![].spacing(2);
            for line in lines.iter().take(65) {
                let (prefix, fg, bg) = match line.kind {
                    crate::kernel::DiffLineKind::Added => ("+", brand_deep, Some(p.brand_mist)),
                    crate::kernel::DiffLineKind::Deleted => ("-", coral, Some(p.coral_soft)),
                    crate::kernel::DiffLineKind::HunkHeader => ("@@", brand, Some(p.bg_tint_hover)),
                    crate::kernel::DiffLineKind::Context => (" ", ink2, None),
                };
                let lrow = row![
                    text(prefix).size(11.0).font(mono_font()).color(fg),
                    text(line.text.clone())
                        .size(11.0)
                        .font(mono_font())
                        .shaping(text::Shaping::Advanced)
                        .color(fg),
                ]
                .spacing(6);
                if let Some(bg_c) = bg {
                    dcol = dcol.push(
                        container(lrow)
                            .width(Length::Fill)
                            .padding([1, 6])
                            .style(move |_| flat_surface(bg_c, 4.0.into())),
                    );
                } else {
                    dcol = dcol.push(container(lrow).padding([1, 6]));
                }
            }
            detail = detail.push(
                container(paper_scroll(dcol, p))
                    .max_height(280.0)
                    .padding(Padding::from([8, 8]))
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
            );
        }

        FormattedResult::CodeRead {
            path,
            start_line,
            lines,
        } => {
            let end_line = start_line + lines.len().saturating_sub(1);
            detail = detail.push(
                row![
                    text(path)
                        .size(11.5)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    space::horizontal(),
                    text(format!("L{start_line}–L{end_line} · {} 行", lines.len()))
                        .size(10.5)
                        .font(mono_font())
                        .color(ink3),
                ]
                .align_y(Alignment::Center),
            );
            let mut ccol = column![].spacing(1);
            for (ln, content) in lines.iter().take(60) {
                ccol = ccol.push(
                    row![
                        text(format!("{ln:>4}"))
                            .size(10.5)
                            .font(mono_font())
                            .color(ink4),
                        text(content.clone())
                            .size(11.0)
                            .font(mono_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                    ]
                    .spacing(10),
                );
            }
            detail = detail.push(
                container(paper_scroll(ccol, p))
                    .max_height(280.0)
                    .padding(Padding::from([9, 12]))
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
            );
        }

        FormattedResult::SearchGroups { total, groups } => {
            detail = detail.push(
                text(format!("找到 {total} 处匹配 · {} 个文件", groups.len()))
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            );
            let mut scol = column![].spacing(8);
            for (file_path, hits) in groups.into_iter().take(18) {
                let mut fcol = column![
                    row![
                        text(file_path)
                            .size(11.5)
                            .font(bold_font())
                            .color(ink1),
                        space::horizontal(),
                        text(format!("{} 处", hits.len()))
                            .size(10.5)
                            .color(ink3),
                    ]
                    .align_y(Alignment::Center),
                ]
                .spacing(3);
                for h in hits.into_iter().take(8) {
                    fcol = fcol.push(
                        row![
                            container(
                                text(format!("L{}", h.line))
                                    .size(10.0)
                                    .font(mono_font())
                                    .color(brand_deep),
                            )
                            .padding([1, 6])
                            .style(move |_| flat_surface(p.brand_soft, 6.0.into())),
                            text(truncate_str(&h.preview, 110))
                                .size(11.0)
                                .font(mono_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink2),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    );
                }
                scol = scol.push(
                    container(fcol)
                        .padding(Padding::from([8, 11]))
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_paper, 11.0.into())),
                );
            }
            detail = detail.push(
                container(paper_scroll(scol, p))
                    .max_height(280.0)
                    .width(Length::Fill),
            );
        }

        FormattedResult::FolderEntries { entries } => {
            let dirs = entries.iter().filter(|e| e.is_dir).count();
            let files = entries.len().saturating_sub(dirs);
            detail = detail.push(
                text(format!("{dirs} 个目录 · {files} 个文件"))
                    .size(11.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            );
            let mut ecol = column![].spacing(3);
            for e in entries.iter().take(50) {
                let norm = e.path.replace('\\', "/");
                let (prefix, fname) = match norm.trim_end_matches('/').rfind('/') {
                    Some(idx) => (&norm[..=idx], &norm[idx + 1..]),
                    None => ("", norm.as_str()),
                };
                let mut erow = row![
                    leaf_dot(5.5, if e.is_dir { brand } else { ink4 }),
                ]
                .spacing(7)
                .align_y(Alignment::Center);
                if !prefix.is_empty() {
                    erow = erow.push(text(prefix.to_string()).size(11.0).font(mono_font()).color(ink3));
                }
                erow = erow.push(
                    text(fname.to_string())
                        .size(11.5)
                        .font(if e.is_dir { bold_font() } else { mono_font() })
                        .shaping(text::Shaping::Advanced)
                        .color(if e.is_dir { brand_deep } else { ink1 }),
                );
                if let Some(sz) = e.size_bytes {
                    erow = erow.push(space::horizontal()).push(
                        text(format_bytes(sz))
                            .size(10.5)
                            .font(mono_font())
                            .color(ink4),
                    );
                }
                ecol = ecol.push(erow);
            }
            detail = detail.push(
                container(paper_scroll(ecol, p))
                    .max_height(260.0)
                    .padding(Padding::from([9, 12]))
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
            );
        }

        FormattedResult::PlanSteps { steps } => {
            let mut pcol = column![].spacing(5);
            for (id, st, title) in steps {
                let (glyph, col_c) = match st.as_str() {
                    "done" | "completed" => ("✓", brand),
                    "in_progress" | "running" => ("●", ochre),
                    "blocked" | "failed" => ("!", coral),
                    _ => ("○", ink3),
                };
                pcol = pcol.push(
                    row![
                        text(glyph).size(12.0).font(bold_font()).color(col_c),
                        text(id).size(10.5).font(mono_font()).color(ink4),
                        text(title)
                            .size(12.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                    ]
                    .spacing(7)
                    .align_y(Alignment::Center),
                );
            }
            detail = detail.push(
                container(pcol)
                    .padding(Padding::from([10, 13]))
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
            );
        }

        FormattedResult::KvAndJson {
            pairs,
            pretty_json,
            raw_value,
        } => {
            if let Some(val) = raw_value {
                let copy_str = pretty_json
                    .unwrap_or_else(|| serde_json::to_string_pretty(&val).unwrap_or_default());
                detail = detail.push(render_json_tree_card(
                    seq,
                    &val,
                    copy_str,
                    toggled_json_paths,
                    p,
                    is_dark,
                ));
            } else if !pairs.is_empty() {
                let mut kvcol = column![].spacing(5);
                for (k, v, is_ok_bool) in pairs.into_iter().take(14) {
                    let val_color = if v == "true" && is_ok_bool {
                        brand_deep
                    } else if v == "false" {
                        coral
                    } else if v == "null" {
                        ink4
                    } else if v.parse::<f64>().is_ok() {
                        if is_dark {
                            Color::from_rgb8(0xEB, 0xC6, 0x63)
                        } else {
                            Color::from_rgb8(0xA8, 0x6D, 0x10)
                        }
                    } else {
                        ink1
                    };
                    kvcol = kvcol.push(
                        row![
                            text(k)
                                .size(11.0)
                                .font(mono_font())
                                .color(brand_deep)
                                .width(Length::Fixed(130.0)),
                            text(v)
                                .size(11.5)
                                .font(mono_font())
                                .shaping(text::Shaping::Advanced)
                                .color(val_color),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Start),
                    );
                }
                detail = detail.push(
                    container(kvcol)
                        .padding(Padding::from([10, 12]))
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
                );
            } else if let Some(json_str) = pretty_json {
                detail = detail.push(
                    container(paper_scroll(
                        text(truncate_str(&json_str, 3600))
                            .size(11.0)
                            .font(mono_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink2),
                        p,
                    ))
                    .max_height(220.0)
                    .padding(Padding::from([9, 12]))
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
                );
            }
        }

        FormattedResult::PlainText(txt) => {
            let body = if txt.trim().is_empty() {
                if is_running {
                    "正在执行中，等待结果返回…"
                } else {
                    "（无返回输出）"
                }
                .to_string()
            } else {
                truncate_str(&txt, 3600)
            };
            detail = detail.push(
                container(paper_scroll(
                    text(body)
                        .size(11.5)
                        .font(mono_font())
                        .shaping(text::Shaping::Advanced)
                        .color(if is_error { coral } else { ink1 }),
                    p,
                ))
                .max_height(260.0)
                .padding(Padding::from([10, 12]))
                .width(Length::Fill)
                .style(move |_| {
                    flat_surface(if is_error { p.coral_soft } else { p.bg_paper }, 12.0.into())
                }),
            );
        }
    }

    // Quiet footer bar: raw tool identifier + copy actions
    let mut footer = row![
        text(name.to_string())
            .size(10.5)
            .font(mono_font())
            .color(ink4),
        space::horizontal(),
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    if !full_args.is_empty() {
        footer = footer.push(
            button(
                text("复制参数")
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .padding([2, 4])
            .style(ghost_button(ink3, ink1))
            .on_press(Message::CopyToClipboard(
                full_args.to_string(),
                "已复制工具参数".into(),
            )),
        );
    }
    if !full_result.is_empty() {
        footer = footer.push(
            button(
                text("复制完整输出")
                    .size(11.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand),
            )
            .padding([2, 4])
            .style(ghost_button(brand, ink1))
            .on_press(Message::CopyToClipboard(
                full_result.to_string(),
                "已复制工具输出".into(),
            )),
        );
    }
    detail = detail.push(footer);

    root = root.push(
        container(detail)
            .padding(Padding::from([12, 14]))
            .width(Length::Fixed(content_w))
            .style(move |_| flat_surface(p.bg_code, 16.0.into())),
    );
    root.into()
}

/// G09 · Collapsible syntax-colored `JsonTree` renderer (key = ink_1, string = emerald,
/// number = amber/ochre, bool/null = muted gray, plus one-click copy full JSON).
fn render_json_tree_card<'a>(
    seq: i64,
    val: &Value,
    pretty_json: String,
    toggled: &HashSet<String>,
    p: Palette,
    is_dark: bool,
) -> Element<'a, Message> {
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);

    let root_summary = match val {
        Value::Object(m) => format!("JSON Object · {} 字段", m.len()),
        Value::Array(a) => format!("JSON Array · {} 项", a.len()),
        _ => "JSON".to_string(),
    };

    let header = row![
        container(
            text(root_summary)
                .size(10.5)
                .font(mono_font())
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        )
        .padding([2, 7])
        .style(move |_| flat_surface(p.bg_tint_solid, 999.0.into())),
        space::horizontal(),
        button(
            text("复制 JSON")
                .size(11.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(brand_deep),
        )
        .padding([2, 8])
        .style(crate::theme::flat_button(
            p.brand_soft,
            p.bg_tint_hover,
            brand_deep,
            capsule_cut_radius(),
        ))
        .on_press(Message::CopyToClipboard(
            pretty_json,
            "已复制完整 JSON".into(),
        )),
    ]
    .align_y(Alignment::Center);

    let mut rows: Vec<Element<'a, Message>> = Vec::new();
    let mut budget = 64usize;
    match val {
        Value::Object(map) => {
            for (k, v) in map {
                if budget == 0 {
                    break;
                }
                push_json_node(
                    &mut rows,
                    &mut budget,
                    format!("{seq}.{k}"),
                    Some(k.clone()),
                    v,
                    0,
                    toggled,
                    p,
                    is_dark,
                );
            }
        }
        Value::Array(arr) => {
            for (idx, v) in arr.iter().enumerate() {
                if budget == 0 {
                    break;
                }
                push_json_node(
                    &mut rows,
                    &mut budget,
                    format!("{seq}[{idx}]"),
                    Some(format!("[{idx}]")),
                    v,
                    0,
                    toggled,
                    p,
                    is_dark,
                );
            }
        }
        other => {
            push_json_node(
                &mut rows,
                &mut budget,
                format!("{seq}.root"),
                None,
                other,
                0,
                toggled,
                p,
                is_dark,
            );
        }
    }

    if budget == 0 {
        rows.push(
            text("… 已省略更多节点（可点击右上角复制完整 JSON）")
                .size(10.5)
                .shaping(text::Shaping::Advanced)
                .color(ink3)
                .into(),
        );
    }

    let tree_col = column(rows).spacing(2);
    container(
        column![
            header,
            container(paper_scroll(tree_col, p))
                .max_height(210.0)
                .width(Length::Fill),
        ]
        .spacing(7),
    )
    .padding(Padding::from([10, 12]))
    .width(Length::Fill)
    .style(move |_| flat_surface(p.bg_paper, 12.0.into()))
    .into()
}

#[allow(clippy::too_many_arguments)]
fn push_json_node<'a>(
    out: &mut Vec<Element<'a, Message>>,
    budget: &mut usize,
    node_path: String,
    key_label: Option<String>,
    val: &Value,
    depth: usize,
    toggled: &HashSet<String>,
    p: Palette,
    is_dark: bool,
) {
    if *budget == 0 {
        return;
    }
    *budget -= 1;

    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);
    let num_color = if is_dark {
        Color::from_rgb8(0xEB, 0xC6, 0x63)
    } else {
        Color::from_rgb8(0xA8, 0x6D, 0x10)
    };
    let indent = (depth as f32) * 14.0;

    match val {
        Value::Object(map) => {
            let default_open = depth < 1;
            let is_open = default_open ^ toggled.contains(&node_path);
            let mut r = row![
                text(if is_open { "▾" } else { "▸" })
                    .size(11.0)
                    .font(mono_font())
                    .color(ink3),
            ]
            .spacing(5)
            .align_y(Alignment::Center);
            if let Some(k) = key_label {
                r = r.push(
                    text(format!("{k}:"))
                        .size(11.2)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                );
            }
            r = r.push(
                container(
                    text(if is_open {
                        format!("{{ {} }}", map.len())
                    } else {
                        format!("{{… {} keys}}", map.len())
                    })
                    .size(10.2)
                    .font(mono_font())
                    .color(ink3),
                )
                .padding([1, 6])
                .style(move |_| flat_surface(p.bg_tint_solid, 6.0.into())),
            );
            out.push(
                container(
                    button(r)
                        .padding([2, 4])
                        .style(ghost_button(ink1, brand_deep))
                        .on_press(Message::ToggleJsonNode(node_path.clone())),
                )
                .padding(Padding {
                    left: indent,
                    ..Padding::ZERO
                })
                .into(),
            );
            if is_open {
                for (ck, cv) in map {
                    if *budget == 0 {
                        break;
                    }
                    push_json_node(
                        out,
                        budget,
                        format!("{node_path}.{ck}"),
                        Some(ck.clone()),
                        cv,
                        depth + 1,
                        toggled,
                        p,
                        is_dark,
                    );
                }
            }
        }
        Value::Array(arr) => {
            let default_open = depth < 1;
            let is_open = default_open ^ toggled.contains(&node_path);
            let mut r = row![
                text(if is_open { "▾" } else { "▸" })
                    .size(11.0)
                    .font(mono_font())
                    .color(ink3),
            ]
            .spacing(5)
            .align_y(Alignment::Center);
            if let Some(k) = key_label {
                r = r.push(
                    text(format!("{k}:"))
                        .size(11.2)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                );
            }
            r = r.push(
                container(
                    text(if is_open {
                        format!("[ {} ]", arr.len())
                    } else {
                        format!("[… {} items]", arr.len())
                    })
                    .size(10.2)
                    .font(mono_font())
                    .color(ink3),
                )
                .padding([1, 6])
                .style(move |_| flat_surface(p.bg_tint_solid, 6.0.into())),
            );
            out.push(
                container(
                    button(r)
                        .padding([2, 4])
                        .style(ghost_button(ink1, brand_deep))
                        .on_press(Message::ToggleJsonNode(node_path.clone())),
                )
                .padding(Padding {
                    left: indent,
                    ..Padding::ZERO
                })
                .into(),
            );
            if is_open {
                for (ci, cv) in arr.iter().enumerate() {
                    if *budget == 0 {
                        break;
                    }
                    push_json_node(
                        out,
                        budget,
                        format!("{node_path}[{ci}]"),
                        Some(format!("[{ci}]")),
                        cv,
                        depth + 1,
                        toggled,
                        p,
                        is_dark,
                    );
                }
            }
        }
        leaf => {
            let (val_txt, val_color) = match leaf {
                Value::String(s) => (
                    format!("\"{}\"", truncate_str(&clean_inline(s), 120)),
                    brand_deep,
                ),
                Value::Number(n) => (n.to_string(), num_color),
                Value::Bool(b) => (if *b { "true" } else { "false" }.to_string(), ink3),
                Value::Null => ("null".to_string(), ink3),
                _ => (String::new(), ink3),
            };
            let mut r = row![].spacing(6).align_y(Alignment::Start);
            if let Some(k) = key_label {
                r = r.push(
                    text(format!("{k}:"))
                        .size(11.2)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                );
            }
            r = r.push(
                text(val_txt)
                    .size(11.2)
                    .font(mono_font())
                    .shaping(text::Shaping::Advanced)
                    .color(val_color),
            );
            out.push(
                container(r)
                    .padding(Padding {
                        left: indent + 14.0,
                        ..Padding::ZERO
                    })
                    .into(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn classify_tool_matches_react_categories_and_summaries() {
        let meta = classify_tool(
            "plan_update",
            &json!({"id": "s2", "status": "done", "note": "监听已生效"}),
            &json!({"ok": true}),
            "done",
            Some(42),
        );
        assert_eq!(meta.icon, ToolIcon::Task);
        assert_eq!(meta.title, "更新了任务进度");
        assert!(meta.summary.contains("s2"));
        assert!(meta.summary.contains("完成"));
        assert_eq!(meta.duration_label.as_deref(), Some("42 ms"));

        let ssh = classify_tool(
            "ssh__exec",
            &json!({"server": "201", "command": "systemctl status rag"}),
            &json!({"exit_code": 0, "stdout": "active"}),
            "done",
            Some(1450),
        );
        assert_eq!(ssh.icon, ToolIcon::Ssh);
        assert_eq!(ssh.title, "远程 SSH 执行");
        assert_eq!(ssh.shell_badge, Some(("退出码 0".into(), false)));
        assert_eq!(ssh.duration_label.as_deref(), Some("1.4 s"));

        let stdin_poll = classify_tool(
            "write_stdin",
            &json!({"session_id": "shell_a1b2c3d4e5f6"}),
            &json!({"exit_code": 0}),
            "done",
            None,
        );
        assert_eq!(stdin_poll.title, "读取了命令输出");
        assert!(stdin_poll.summary.contains("shell_a1b2c3"));
    }

    #[test]
    fn format_tool_result_detects_terminal_search_folder_and_diff() {
        let term = format_tool_result(
            "exec_command",
            &json!({"cmd": "cargo test", "workdir": "/app"}),
            &json!({"exit_code": 0, "stdout": "ok 19 passed", "stderr": ""}),
            "",
        );
        assert!(matches!(
            term,
            FormattedResult::Terminal {
                exit_code: Some(0),
                ..
            }
        ));

        let search = format_tool_result(
            "search_text",
            &json!({"query": "ToolIcon"}),
            &json!({"matches": [{"path": "src/icons.rs", "line": 42, "preview": "pub enum ToolIcon"}]}),
            "",
        );
        assert!(matches!(search, FormattedResult::SearchGroups { total: 1, .. }));

        let folder = format_tool_result(
            "list_dir",
            &json!({"path": "src"}),
            &json!({"entries": [{"path": "src/views/", "kind": "dir"}, {"path": "src/main.rs", "kind": "file", "size_bytes": 2048}]}),
            "",
        );
        assert!(matches!(folder, FormattedResult::FolderEntries { .. }));

        let diff = format_tool_result(
            "replace_range",
            &json!({"path": "src/main.rs", "expected_old_text": "let a = 1;", "replacement": "let a = 2;"}),
            &json!({"changed": true}),
            "",
        );
        assert!(matches!(diff, FormattedResult::Diff { .. }));
        assert!(has_expandable_detail(&diff));

        let empty_term = format_tool_result(
            "exec_command",
            &json!({"cmd": "true"}),
            &json!({"exit_code": 0, "stdout": "", "stderr": ""}),
            "",
        );
        assert!(!has_expandable_detail(&empty_term));

        let trivial_ack = format_tool_result(
            "plan_update",
            &json!({"id": "s1", "status": "done"}),
            &json!({"ok": true}),
            "",
        );
        assert!(!has_expandable_detail(&trivial_ack));
    }

    #[test]
    fn ask_user_needs_user_is_not_classified_as_error() {
        let meta = classify_tool(
            "ask_user",
            &json!({"question": "请确认缩放比例？"}),
            &json!({"code": "NEEDS_USER", "question": "请确认缩放比例？", "message": "请确认缩放比例？"}),
            "done",
            Some(12),
        );
        assert_eq!(meta.title, "向你提问");
        assert_eq!(meta.summary, "请确认缩放比例？");
        assert_eq!(meta.shell_badge, Some(("等待回复".into(), false)));

        let invalid = classify_tool(
            "ask_user",
            &json!({"question": ""}),
            &json!({"error": "ask_user requires a non-empty question"}),
            "error",
            Some(5),
        );
        assert_eq!(invalid.shell_badge, Some(("失败".into(), true)));
    }
}

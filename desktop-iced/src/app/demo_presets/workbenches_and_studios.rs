//! Skill, Git, SSH, Office/DB Studio, plugin, and daily-report headless screenshot presets.

#[allow(unused_imports)]
use crate::QuickAgentApp;
#[allow(unused_imports)]
use crate::{tool_format, views};
#[allow(unused_imports)]
use crate::kernel::*;
#[allow(unused_imports)]
use crate::state::*;
#[allow(unused_imports)]
use crate::theme::PaperTone;
#[allow(unused_imports)]
use iced::widget::{operation, scrollable, text_editor};
use iced::Task;
#[allow(unused_imports)]
use serde_json::json;
#[allow(unused_imports)]
use std::path::Path;

impl QuickAgentApp {
    pub(super) fn try_apply_workbenches_and_studios_preset(
        &mut self,
        shot_state: Option<&str>,
        tasks_out: &mut Vec<Task<Message>>,
    ) -> bool {
        match shot_state {
                    Some("skill_workbench") => {
                        self.state.workbench_mode = WorkbenchMode::Flows;
                        tasks_out.push(self.update(Message::SelectDock(ActiveDock::Workbench)));
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            tasks_out.push(self.update(Message::SkillWbSelectTask(id)));
                        }
                    }
                    Some("skill_workbench_diff") => {
                        self.state.workbench_mode = WorkbenchMode::Flows;
                        self.state.active_dock = ActiveDock::Workbench;
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            self.state.skill_wb.selected_task_id = Some(id.clone());
                            let orig = "const status = await git.status();\nconst diff = await git.diff();\nreturn { status, diff };";
                            let next = "const status = await git.status({ includeUntracked: true });\nconst diff = await git.diff({ staged: false });\nconst summary = summarizeChanges(status, diff);\nreturn { status, diff, summary };";
                            self.state.skill_wb.programs = vec![(1, orig.into())];
                            self.state.skill_wb.drafts = vec![WorkflowDraftItem {
                                id: "draft-preview-01".into(),
                                title: "Git 变更巡检技能草稿".into(),
                                summary: "提炼自历史会话编排".into(),
                                source_task: id,
                                chat_task: None,
                            }];
                            self.state.skill_wb.active_draft_id = Some("draft-preview-01".into());
                            self.state.skill_wb.draft_files = vec![WorkflowDraftFile {
                                path: "programs/program-1.js".into(),
                                status: "modified".into(),
                                original: Some(orig.into()),
                                current: next.into(),
                            }];
                            self.state.skill_wb.code_tab = SkillCodeTab::Diff;
                        }
                    }
                    Some("git") => {
                        tasks_out.push(self.update(Message::SelectDock(ActiveDock::Git)));
                    }
                    Some("git_code_chat") => {
                        tasks_out.push(self.update(Message::SelectDock(ActiveDock::Git)));
                        self.state.code_chat.open = true;
                        self.state.right_panel_width = 390.0;
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            tasks_out.push(self.update(Message::CodeChatSelectTask(id)));
                        }
                    }
                    Some("git_code_chat_sessions") => {
                        tasks_out.push(self.update(Message::SelectDock(ActiveDock::Git)));
                        self.state.code_chat.open = true;
                        self.state.code_chat.sessions_open = true;
                        self.state.right_panel_width = 390.0;
                    }
                    Some("git_branches") => {
                        self.state.git.tab = Some(GitTab::BranchesAndStash);
                        tasks_out.push(self.update(Message::SelectDock(ActiveDock::Git)));
                    }
                    Some("ssh") => {
                        tasks_out.push(self.update(Message::SelectDock(ActiveDock::Ssh)));
                    }
                    Some("ssh_terminal" | "ssh_ai_terminal" | "ssh_server_modal") => {
                        let show_modal = shot_state.as_deref() == Some("ssh_server_modal");
                        self.state.active_dock = ActiveDock::Ssh;
                        self.state.ssh.tab = Some(SshTab::Terminal);
                        self.state.ssh.servers = vec![
                            SshServerItem {
                                id: "srv-prod-201".into(),
                                name: "prod-gpu-201".into(),
                                host: "10.0.12.201".into(),
                                port: 22,
                                username: "ops".into(),
                                auth_type: "key_file".into(),
                                env_tier: "prod".into(),
                                require_approval: true,
                                key_path: Some("~/.ssh/id_ed25519".into()),
                                default_dir: Some("/srv/rag-go".into()),
                                host_key_fingerprint: Some("SHA256:9xK2m...f8Q".into()),
                            },
                            SshServerItem {
                                id: "srv-dev-88".into(),
                                name: "dev-staging-88".into(),
                                host: "10.0.12.88".into(),
                                port: 2222,
                                username: "deploy".into(),
                                auth_type: "password".into(),
                                env_tier: "staging".into(),
                                require_approval: false,
                                key_path: None,
                                default_dir: Some("/opt/quickagent".into()),
                                host_key_fingerprint: None,
                            },
                        ];
                        self.state.ssh.selected_id = Some("srv-prod-201".into());
                        self.state.ssh.term_history = vec![
                            "uname -a".into(),
                            "systemctl status rag-api --no-pager".into(),
                        ];
                        self.state.ssh.term_lines = vec![
                            SshTermLine {
                                kind: SshTermLineKind::Info,
                                text: "已就绪 · prod-gpu-201 (ops@10.0.12.201:22 · key_file)".into(),
                            },
                            SshTermLine {
                                kind: SshTermLineKind::Prompt,
                                text: "ops@10.0.12.201:~$ uname -a".into(),
                            },
                            SshTermLine {
                                kind: SshTermLineKind::Output,
                                text: "Linux prod-gpu-201 6.8.0-49-generic #49-Ubuntu SMP x86_64 GNU/Linux".into(),
                            },
                            SshTermLine {
                                kind: SshTermLineKind::Prompt,
                                text: "ops@10.0.12.201:~$ systemctl status rag-api --no-pager".into(),
                            },
                            SshTermLine {
                                kind: SshTermLineKind::Output,
                                text: "● rag-api.service - QuickAgent RAG Go Backend\n   Loaded: loaded (/etc/systemd/system/rag-api.service; enabled)\n   Active: active (running) since Mon 2026-11-30 09:12:41 CST; 10h ago\n   Memory: 248.6M (peak: 312.0M)".into(),
                            },
                        ];
                        if shot_state == Some("ssh_ai_terminal") {
                            let task = "demo-ssh";
                            let server = "srv-prod-201";
                            let key = SshUiState::ai_tab_key(task, server);
                            self.state.ssh.ai_tab_order.push((key.clone(), task.into(), server.into()));
                            self.state.ssh.active_term_tab = Some(key.clone());
                            self.state.ssh.ai_cards_by_tab.insert(key, vec![SshCommandCard {
                                seq: 1, is_ai: true, tool_name: "ssh__exec".into(), server_id: server.into(),
                                host_label: "prod-gpu-201".into(), cwd: "/srv/rag-go".into(),
                                git_branch: Some("main".into()), git_dirty: true,
                                command: "target=notes.txt\nif [ -n \"$target\" ]; then\n    printf '%s\\n' \"$target\" # Print path\nfi".into(),
                                output_ansi: "\x1b[32m M src/main.rs\x1b[0m\n\n\x1b[36m?? notes.txt\x1b[0m\n".into(),
                                stderr_ansi: "warning: sample output\n".into(),
                                running: false, exit_code: Some(0), elapsed_ms: None,
                            }]);
                        }
                        if show_modal {
                            self.state.ssh.server_modal = Some(SshServerModalState {
                                editing_id: Some("srv-prod-201".into()),
                                name: "prod-gpu-201".into(),
                                host: "10.0.12.201".into(),
                                port: "22".into(),
                                username: "ops".into(),
                                auth_type: "key_file".into(),
                                key_path: "~/.ssh/id_ed25519".into(),
                                secret: String::new(),
                                env_tier: "prod".into(),
                                default_dir: "/srv/rag-go".into(),
                                notes: "华东生产 GPU 推理节点".into(),
                                saving: false,
                            });
                        }
                    }
                    Some("interrupted") => {
                        self.state.hero_mode = false;
                        self.state.active_dock = ActiveDock::Home;
                        let tid = "task-interrupted-demo".to_owned();
                        self.state.active_task_id = Some(tid.clone());
                        self.state.tasks = vec![TaskItem {
                            task_id: tid.clone(),
                            status: "interrupted".into(),
                            title: Some("实现原生 word-iced 编辑器与 A4 排版".into()),
                            prompt: "请实现 word-iced 原生编辑器".into(),
                            workspace: Some(
                                "/home/goodtime/Documents/project/codex-workspace-mcp".into(),
                            ),
                            model: "gpt-6.2-sol".into(),
                            created_at: 1_796_197_400_000,
                            updated_at: 1_796_198_383_000,
                            pinned: false,
                            ..Default::default()
                        }];
                        self.state.apply_chat_events(vec![
                            AgentEventItem {
                                seq: 1,
                                event_type: "user/message".into(),
                                time: 1_796_197_400_000,
                                data: json!({ "text": "实现原生 word-iced 编辑器，完成后跑单测和无头截图自检。" }),
                            },
                            AgentEventItem {
                                seq: 2,
                                event_type: "assistant/message".into(),
                                time: 1_796_198_383_000,
                                data: json!({ "text": "已完成 `backend.rs`、`model.rs`、`ui.rs` 编写，准备执行最终测试…" }),
                            },
                        ]);
                        self.state.external_studio_context = Some(ExternalStudioContext {
                            plugin_id: "word".into(),
                            badge: "Word Studio".into(),
                            detail: "Fieldwork Report.docx · p_summary".into(),
                            prompt_text: "当前选中段落 p_summary".into(),
                            updated_at_ms: 1_796_198_390_000,
                        });
                    }
                    Some("office") => {
                        if self.state.plugins_inventory.is_none() {
                            self.state.studio_catalog = build_studio_catalog(&demo_office_studio_packages());
                        }
                        tasks_out.push(self.update(Message::SelectDock(ActiveDock::Office)));
                    }
                    Some("office_g12") | Some("warm_cotton") => {
                        if shot_state.as_deref() == Some("warm_cotton") {
                            self.state.tone = PaperTone::WarmCotton;
                            self.text_cache
                                .sync_display(self.state.tone, self.state.scale_factor);
                        }
                        if self.state.plugins_inventory.is_none() {
                            self.state.studio_catalog = build_studio_catalog(&demo_office_studio_packages());
                        }
                        self.state.active_dock = ActiveDock::Office;
                        self.state.office_recents = vec![
                            OfficeRecentDoc {
                                path: "docs/PLAN_DESKTOP_ICED_REACT_PARITY.md".into(),
                                name: "PLAN_DESKTOP_ICED_REACT_PARITY.md".into(),
                                slot_id: "markdown".into(),
                                file_url: String::new(),
                            },
                            OfficeRecentDoc {
                                path: "docs/releases/QuickAgent-v2.0-Overview.pptx".into(),
                                name: "QuickAgent-v2.0-Overview.pptx".into(),
                                slot_id: "ppt".into(),
                                file_url: String::new(),
                            },
                            OfficeRecentDoc {
                                path: "docs/Q4-Architecture-Review.docx".into(),
                                name: "Q4-Architecture-Review.docx".into(),
                                slot_id: "word".into(),
                                file_url: String::new(),
                            },
                            OfficeRecentDoc {
                                path: "benchmarks/latency-matrix.xlsx".into(),
                                name: "latency-matrix.xlsx".into(),
                                slot_id: "excel".into(),
                                file_url: String::new(),
                            },
                        ];
                    }
                    Some("ppt_studio") => {
                        self.state.active_dock = ActiveDock::Ppt;
                        self.state.code_chat.open = false;
                        self.state.ppt_studio.files = vec![
                            PptFileEntry {
                                name: "QuickAgent-v2.0-Overview.pptx".into(),
                                rel_path: "docs/releases/QuickAgent-v2.0-Overview.pptx".into(),
                                abs_path: "docs/releases/QuickAgent-v2.0-Overview.pptx".into(),
                            },
                            PptFileEntry {
                                name: "Q3-Operating-Plan.pptx".into(),
                                rel_path: "decks/Q3-Operating-Plan.pptx".into(),
                                abs_path: "decks/Q3-Operating-Plan.pptx".into(),
                            },
                        ];
                        self.state.ppt_studio.apply_loaded(
                            LoadedPptPayload {
                                path: Some("docs/releases/QuickAgent-v2.0-Overview.pptx".into()),
                                deck: PptDeck::demo(),
                            },
                            false,
                        );
                    }
                    Some("pdf_studio") => {
                        self.state.active_dock = ActiveDock::Pdf;
                        self.state.code_chat.open = false;
                        self.state.pdf_studio.files = vec![
                            PdfFileEntry {
                                name: "Q4-Security-Audit.pdf".into(),
                                rel_path: "reports/Q4-Security-Audit.pdf".into(),
                                abs_path: "reports/Q4-Security-Audit.pdf".into(),
                            },
                            PdfFileEntry {
                                name: "Architecture-Whitepaper.pdf".into(),
                                rel_path: "docs/Architecture-Whitepaper.pdf".into(),
                                abs_path: "docs/Architecture-Whitepaper.pdf".into(),
                            },
                        ];
                        if let Ok(bytes) = rust_pdf::sample::generate()
                            && let Ok(payload) = inspect_pdf_bytes(
                                Some("reports/Q4-Security-Audit.pdf".into()),
                                bytes,
                                true,
                            )
                        {
                            self.state.pdf_studio.apply_loaded(payload, false);
                            self.state.pdf_studio.add_reading_note(
                                "第 1 页核心指标已核对，建议在季度评审会上同步。".into(),
                            );
                        }
                    }
                    Some("excel_studio") => {
                        self.state.active_dock = ActiveDock::Excel;
                        self.state.code_chat.open = false;
                        self.state.excel_studio.files = vec![
                            ExcelFileEntry {
                                name: "Q1-Revenue-Report.xlsx".into(),
                                rel_path: "finance/Q1-Revenue-Report.xlsx".into(),
                                abs_path: "finance/Q1-Revenue-Report.xlsx".into(),
                            },
                            ExcelFileEntry {
                                name: "latency-matrix.xlsx".into(),
                                rel_path: "benchmarks/latency-matrix.xlsx".into(),
                                abs_path: "benchmarks/latency-matrix.xlsx".into(),
                            },
                            ExcelFileEntry {
                                name: "2026-Roadmap-Hours.xlsx".into(),
                                rel_path: "pmo/2026-Roadmap-Hours.xlsx".into(),
                                abs_path: "pmo/2026-Roadmap-Hours.xlsx".into(),
                            },
                        ];
                        let wb = template_workbook(ExcelTemplate::RevenueReport);
                        self.state.excel_studio.load_workbook(
                            Some("finance/Q1-Revenue-Report.xlsx".into()),
                            wb,
                        );
                        self.state.excel_studio.selected =
                            excel_editor_engine::model::Coord { row: 4, col: 6 };
                        self.state.excel_studio.sync_formula_input();
                    }
                    Some("word_studio") => {
                        self.state.active_dock = ActiveDock::Word;
                        self.state.code_chat.open = false;
                        self.state.word_studio.files = vec![
                            WordFileEntry {
                                name: "Q4-Architecture-Review.docx".into(),
                                rel_path: "docs/Q4-Architecture-Review.docx".into(),
                                abs_path: "docs/Q4-Architecture-Review.docx".into(),
                            },
                            WordFileEntry {
                                name: "Product-Roadmap-2026.docx".into(),
                                rel_path: "docs/Product-Roadmap-2026.docx".into(),
                                abs_path: "docs/Product-Roadmap-2026.docx".into(),
                            },
                            WordFileEntry {
                                name: "Weekly-Sync-Notes.docx".into(),
                                rel_path: "notes/Weekly-Sync-Notes.docx".into(),
                                abs_path: "notes/Weekly-Sync-Notes.docx".into(),
                            },
                        ];
                        let doc = template_document(
                            WordTemplate::TechSpec,
                            "Q4 桌面端架构评审文档",
                        );
                        self.state.word_studio.load_document(
                            Some("docs/Q4-Architecture-Review.docx".into()),
                            doc,
                        );
                        self.state.word_studio.select_block(1);
                    }
                    Some("markdown_studio") => {
                        self.state.active_dock = ActiveDock::Markdown;
                        self.state.code_chat.open = false;
                        self.state.markdown_studio.workspace_files = vec![
                            "README.md".into(),
                            "AGENTS.md".into(),
                            "docs/PLAN_SUBSTEPS.md".into(),
                            "office/README.md".into(),
                            "prompts/single_agent.md".into(),
                        ];
                        let demo_md = "# QuickAgent 桌面端架构笔记\n\n本窗口内置 **Markdown 工作台**，支持三态视图切换、大纲导航与 GFM 表格实时渲染。\n\n## 核心模块\n\n| 模块 | 运行方式 | 状态 |\n| --- | --- | --- |\n| 数据库工作台 | 本窗口内置 | 已上线 |\n| Markdown 工作台 | 本窗口内置 | 已上线 |\n| Word / Excel / PDF / PPT | 本窗口重设计中 | 推进中 |\n\n## 待办清单\n\n- [x] Office 创作台升级为 3×2 卡片网格并去除 Web 入口\n- [x] Markdown 工作台收进本窗口\n- [ ] 重设计 Word / Excel / PDF / PPT 本窗口工作台\n\n```rust\npub fn hello_office() -> &'static str {\n    \"Pure Paper · In-Window First\"\n}\n```\n".to_owned();
                        self.state
                            .markdown_studio
                            .load_document(Some("docs/ARCHITECTURE_NOTES.md".into()), demo_md);
                    }
                    Some("db_studio_empty") => {
                        self.state.active_dock = ActiveDock::Database;
                        self.state.code_chat.open = false;
                        let db = &mut self.state.db;
                        *db = DbStudioState::default();
                        db.connections = vec![
                            DbConnection {
                                id: "demo-prod-long".into(),
                                name: "report_backend-prod-report-system".into(),
                                driver: "mysql".into(),
                                env: "prod".into(),
                                read_only: true,
                                database: "report_system".into(),
                            },
                            DbConnection {
                                id: "demo-dev-long".into(),
                                name: "report_backend-dev-report_system".into(),
                                driver: "mysql".into(),
                                env: "dev".into(),
                                read_only: true,
                                database: "report_system".into(),
                            },
                        ];
                        db.target = Some(DbTarget::Saved("demo-prod-long".into()));
                        db.selected_schema = "report_system".into();
                        db.schemas = vec!["report_system".into(), "information_schema".into()];
                        db.tables = [
                            "cmdb_server",
                            "cmdb_service",
                            "cmdb_service_access_url",
                            "cmdb_service_dependency",
                            "sj_retry_dead_letter",
                            "sj_retry_scene_config",
                            "sj_notify_recipient",
                        ]
                        .map(str::to_owned)
                        .into();
                    }
                    Some("db_studio" | "db_studio_context") => {
                        self.state.active_dock = ActiveDock::Database;
                        let context_preset = shot_state.as_deref() == Some("db_studio_context");
                        self.state.code_chat.open = context_preset;
                        if context_preset {
                            self.state.right_panel_width = 320.0;
                        }
                        let db = &mut self.state.db;
                        *db = DbStudioState::default();
                        db.connections = vec![
                            DbConnection {
                                id: "demo-prod".into(), name: "报表生产库".into(), driver: "postgres".into(),
                                env: "prod".into(), read_only: false, database: "report_system".into(),
                            },
                            DbConnection {
                                id: "demo-archive".into(), name: "归档数据库".into(), driver: "sqlite".into(),
                                env: "dev".into(), read_only: true, database: String::new(),
                            },
                        ];
                        db.target = Some(DbTarget::Saved("demo-prod".into()));
                        db.selected_schema = "report_system".into();
                        db.schemas = vec!["report_system".into(), "archive".into()];
                        db.tables = ["sys_config", "sys_user", "audit_log"].map(str::to_owned).into();
                        let columns: Vec<DbColumn> = serde_json::from_value(json!([
                            {"name":"config_id","type":"bigint","primary_key":true},
                            {"name":"config_name","type":"varchar"},
                            {"name":"config_value","type":"text","nullable":true},
                            {"name":"remark","type":"jsonb","nullable":true}
                        ])).unwrap();
                        let structure = DbStructure {
                            columns: columns.clone(),
                            ddl: Some(concat!(
                                "CREATE TABLE report_system.sys_config (\n",
                                "    config_id bigint PRIMARY KEY,\n    config_name varchar NOT NULL,\n",
                                "    config_value text,\n    remark jsonb\n);"
                            ).into()),
                            indexes: vec![json!({"name":"sys_config_pkey","columns":["config_id"],"unique":true})],
                        };
                        let table_name = if context_preset { "cmdb_server" } else { "sys_config" };
                        if context_preset {
                            db.tables.insert(0, table_name.into());
                        }
                        let table = db.open(DbTabKind::Table, table_name.into(), db.selected_schema.clone(), table_name.into());
                        db.open(DbTabKind::Sql, "SQL 查询".into(), String::new(), String::new());
                        db.tab_mut().unwrap().sql = text_editor::Content::with_text(
                            "SELECT config_name, config_value\nFROM report_system.sys_config\nORDER BY config_id;",
                        );
                        db.open(DbTabKind::Structure, format!("{table_name} · 结构"), db.selected_schema.clone(), table_name.into());
                        db.tab_mut().unwrap().structure = Some(structure.clone());
                        db.active_tab = Some(table);
                        let tab = db.tab_mut().unwrap();
                        tab.structure = Some(structure);
                        let mut rows = vec![
                            vec![json!(1), json!("主框架页-默认皮肤样式名称"), json!("清爽绿 — 默认主题配置"),
                                json!({"theme":"green","description":"中文与 JSON 示例"})],
                            vec![json!(2), json!("登录标题"), json!("QuickAgent"), json!({"locale":"zh-CN","active":true})],
                            vec![json!(3), json!("归档策略"), serde_json::Value::Null, json!({"retention_days":90})],
                            vec![json!(4), json!("通知文字"), json!("第一行：例行检查\n第二行：完成后发送通知"), serde_json::Value::Null],
                        ];
                        for n in 5..=16 {
                            rows.push(vec![json!(n), json!(format!("配置项 {n}")), json!("默认值"), serde_json::Value::Null]);
                        }
                        let total = Some(rows.len());
                        tab.grid.load(DbApiPage { columns, rows, next_offset: None, total }, None);
                        tab.grid.read_only_reason = None;
                        tab.grid.selection = Some(DbSelection::Cell(0, 3));
                    }
                    Some("plugins") => {
                        tasks_out.push(self.update(Message::SelectDock(ActiveDock::Plugins)));
                    }
                    Some("daily_report") => {
                        tasks_out.push(self.update(Message::SelectDock(ActiveDock::Plugins)));
                        self.state.active_plugin_page = Some("daily-report".into());
                    }
                    Some("daily_report_picker") | Some("daily_report_guide") => {
                        let is_guide = shot_state.as_deref() == Some("daily_report_guide");
                        self.state.active_dock = ActiveDock::Plugins;
                        self.state.active_plugin_page = Some("daily-report".into());
                        self.state.daily.tab = Some(if is_guide {
                            DailyReportTab::Guide
                        } else {
                            DailyReportTab::Compose
                        });
                        self.state.daily.project_picker_open = !is_guide;
                        self.state.daily.calendar_month = "2026-11".into();
                        self.state.daily.draft_date = "2026-11-30".into();
                        self.state.daily.draft_project = "QuickAgent 桌面端重构".into();
                        self.state.daily.project_filter = "Quick".into();
                        let work_txt = "1. 具体任务或功能：日报插件页面纯纸美学重绘与可搜索项目选择器\n2. 今日完成工作：完成顶栏统一、两栏表单+月历布局、可搜索项目下拉及写作规范实时预览\n3. 进度：100%";
                        self.state.daily.draft_work = work_txt.into();
                        self.state.daily.work_editor = text_editor::Content::with_text(work_txt);
                        let guide_txt = "# 日报写作规范\n\n- 按项目分段，每段写清 **任务 / 今日完成 / 进度%**\n- 仅记录已核实的提交与改动文件\n\n> 如当日整天请假（>= 8h），可直接跳过项目内容提交。";
                        self.state.daily.guide_text = guide_txt.into();
                        self.state.daily.guide_editor = text_editor::Content::with_text(guide_txt);
                        self.state.daily.snapshot = Some(DailyReportSnapshot {
                            logged_in: true,
                            nick_name: "研发工程师".into(),
                            base_url: "https://oa.internal.example".into(),
                            draft_date: "2026-11-30".into(),
                            draft_project: "QuickAgent 桌面端重构".into(),
                            draft_work: work_txt.into(),
                            sessions_count: 6,
                            files_count: 14,
                            commits_count: 3,
                            projects_catalog: vec![
                                DailyReportProjectOption { id: Some(101), name: "QuickAgent 桌面端重构".into() },
                                DailyReportProjectOption { id: Some(102), name: "QuickAgent 知识图谱蓝图".into() },
                                DailyReportProjectOption { id: Some(108), name: "QuickOffice 文档编辑引擎".into() },
                                DailyReportProjectOption { id: Some(215), name: "RAG 检索与评估平台".into() },
                            ],
                            reports: vec![
                                DailyReportHistoryRow {
                                    id: "r1".into(),
                                    report_date: "2026-11-27".into(),
                                    projects: vec![(Some(101), "QuickAgent 桌面端重构".into(), "完成侧边栏字重统一与滚动状态修复".into())],
                                    summary: "完成侧边栏字重统一与滚动状态修复".into(),
                                    ..Default::default()
                                },
                                DailyReportHistoryRow {
                                    id: "r2".into(),
                                    report_date: "2026-11-26".into(),
                                    projects: vec![(Some(102), "QuickAgent 知识图谱蓝图".into(), "补齐蓝图空态与实体检查抽屉".into())],
                                    summary: "补齐蓝图空态与实体检查抽屉".into(),
                                    ..Default::default()
                                },
                                DailyReportHistoryRow {
                                    id: "r3".into(),
                                    report_date: "2026-11-24".into(),
                                    projects: vec![(Some(108), "QuickOffice 文档编辑引擎".into(), "核对 WASM 预览与最近文件列表".into())],
                                    summary: "核对 WASM 预览与最近文件列表".into(),
                                    ..Default::default()
                                },
                            ],
                            guide_content: guide_txt.into(),
                            guide_path: "~/.codex-workspace/plugins/daily-report/guide.md".into(),
                            ..Default::default()
                        });
                    }
                    Some("collapsed") => {
                        self.state.sidebar_collapsed = true;
                        if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                            let id = first.task_id.clone();
                            tasks_out.push(self.update(Message::SelectTask(id)));
                        }
                    }
            _ => return false,
        }
        true
    }
}
use crate::{QuickAgentApp, state::*};
use RagAction::*;
use anyhow::{Context, Result, ensure};
use iced::Task;
fn message(a: RagAction) -> Message {
    Message::PreviewReview(NoteAction::Work(Work::Rag(a)))
}
impl QuickAgentApp {
    pub(super) fn rag_action(&mut self, action: RagAction) -> Result<Task<Message>> {
        let ws = self.state.active_workspace();
        let owner = self.state.main_draft_key();
        let d = &mut self.state.preview_review.ensure(&ws).desk;
        match action {
            List(focus) => {
                if let Some(n) = focus {
                    d.focus = Some(*n)
                }
                let blocks = self.state.transcript_blocks.clone();
                let client = self
                    .state
                    .client
                    .clone()
                    .zip(self.state.active_task_id.clone());
                let job = uuid::Uuid::new_v4().to_string();
                d.rag = RagState {
                    job: job.clone(),
                    owner: Some(owner),
                    loading: true,
                    ..Default::default()
                };
                d.panel = Panel::Links;
                return Ok(Task::perform(
                    async move {
                        let (hits, missing) = tokio::task::spawn_blocking(move || {
                            let mut hits = Vec::new();
                            let mut missing = false;
                            for block in blocks.iter().rev() {
                                if let TranscriptBlock::Tool {
                                    name,
                                    status,
                                    full_result,
                                    detail_seq,
                                    ..
                                } = block
                                    && status == "done"
                                    && ["rag_v2_search", "检索知识库"]
                                        .iter()
                                        .any(|key| name.ends_with(key))
                                {
                                    let data = if let Some(seq) = detail_seq {
                                        match client
                                            .as_ref()
                                            .and_then(|(c, t)| c.get_task_event(t, *seq).ok())
                                        {
                                            Some(e) => compact_tool_result(&e).value(),
                                            None => {
                                                missing = true;
                                                continue;
                                            }
                                        }
                                    } else {
                                        full_result.value()
                                    };
                                    for h in RagHit::from_tool(&data) {
                                        if !hits.contains(&h) {
                                            hits.push(h)
                                        }
                                    }
                                }
                            }
                            (hits, missing)
                        })
                        .await
                        .unwrap_or_else(|_| (vec![], true));
                        message(Candidates(job, hits, missing))
                    },
                    |m| m,
                ));
            }
            Candidates(job, hits, missing) => {
                if d.rag.job == job && d.rag.owner.as_ref() == Some(&owner) {
                    d.rag.hits = hits;
                    d.rag.loading = false;
                    d.rag.missing = missing
                }
            }
            Bind(i) => {
                ensure!(d.rag.owner.as_ref() == Some(&owner), "会话已切换");
                let h = d.rag.hits.get(i).context("检索记录已变化")?.clone();
                let n = d.focus.clone().context("请重新划选")?;
                super::work::checked(&ws, &n)?;
                d.change(|j| {
                    ensure!(
                        !j.citations
                            .iter()
                            .any(|(a, c)| a.anchor == n.anchor && a.quote == n.quote && h == *c),
                        "已关联此片段"
                    );
                    j.citations.push((n, h));
                    Ok(())
                })?;
            }
            Remove(i) => d.change(|j| {
                ensure!(i < j.citations.len(), "关联已变化");
                j.citations.remove(i);
                Ok(())
            })?,
            Open(n, hits, index) => {
                let hit = hits.get(index).context("缺少知识库片段")?.clone();
                let job = uuid::Uuid::new_v4().to_string();
                d.focus = Some(*n);
                d.rag = RagState {
                    job: job.clone(),
                    owner: Some(owner),
                    selected: hits,
                    index,
                    ..Default::default()
                };
                d.panel = Panel::Closed;
                self.state.right_open = true;
                self.state.inspector_tab = InspectorTab::Preview;
                self.state.preview_selection = None;
                return Ok(Task::perform(
                    async move {
                        let v = tokio::task::spawn_blocking(move || {
                            hit.current(&configured()).map_err(|e| e.to_string())
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()));
                        message(Loaded(job, v))
                    },
                    |m| m,
                ));
            }
            Loaded(job, res) => {
                if d.rag.job == job && d.rag.owner.as_ref() == Some(&owner) {
                    d.rag.now = Some(res)
                }
            }
            Back => {
                let n = d.focus.clone();
                d.rag.clear();
                if let Some(n) = n {
                    return Ok(
                        self.update(Message::PreviewReview(NoteAction::Work(Work::Jump(
                            Box::new(n),
                        )))),
                    );
                }
            }
            Page => {
                let mut hit = d
                    .rag
                    .selected
                    .get(d.rag.index)
                    .context("资料已切换")?
                    .clone();
                let now = d
                    .rag
                    .now
                    .as_ref()
                    .and_then(|r| r.as_ref().ok())
                    .context("原文尚未取回")?;
                hit.page = now.page;
                let job = d.rag.job.clone();
                d.rag.loading = true;
                return Ok(Task::perform(
                    async move {
                        let v = tokio::task::spawn_blocking(move || {
                            hit.image().map_err(|e| e.to_string())
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()));
                        message(Image(job, v))
                    },
                    |m| m,
                ));
            }
            Image(job, res) => {
                if d.rag.job == job && d.rag.owner.as_ref() == Some(&owner) {
                    d.rag.image = Some(res);
                    d.rag.loading = false
                }
            }
        }
        Ok(Task::none())
    }
}

//! KernelClient HTTP endpoints for SSH, blueprint graphs/playbooks/inbox, workflows, shell setup, and daily reports.

use super::*;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::path::PathBuf;

impl KernelClient {
    pub fn list_ssh_servers(&self) -> Result<Vec<SshServerItem>> {
        self.get_json("/agent/ssh/servers", true)
    }

    pub fn create_ssh_server(&self, payload: &Value) -> Result<SshServerItem> {
        self.send_json(reqwest::Method::POST, "/agent/ssh/servers", payload, true)
    }

    pub fn delete_ssh_server(&self, id: &str) -> Result<()> {
        let enc = urlencoding::encode(id);
        let resp = self
            .http()?
            .delete(format!("{}/agent/ssh/servers/{enc}", self.base_url))
            .header("Sec-Fetch-Site", "same-origin")
            .send()?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        Ok(())
    }

    pub fn list_ssh_history(&self, id: &str) -> Result<Vec<SshUsageItem>> {
        let enc = urlencoding::encode(id);
        let raw: Value = self.get_json(&format!("/agent/ssh/servers/{enc}/history"), true)?;
        let list = raw["history"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|u| SshUsageItem {
                        action: u["action"].as_str().unwrap_or("").to_owned(),
                        summary: u["summary"].as_str().unwrap_or("").to_owned(),
                        remote_path: u["remote_path"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned),
                        task_id: u["task_id"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned),
                        created_at: u["created_at"].as_str().unwrap_or("").to_owned(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(list)
    }

    pub fn list_ssh_ai_streams(&self) -> Result<Vec<SshAiStreamItem>> {
        let raw: Value = self.get_json("/agent/ssh/ai-streams", true)?;
        let mut list: Vec<SshAiStreamItem> = raw["streams"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|s| SshAiStreamItem {
                        task_id: s["task_id"].as_str().unwrap_or("").to_owned(),
                        server_id: s["server_id"].as_str().unwrap_or("").to_owned(),
                        touched: s["touched"].as_u64().unwrap_or(0),
                        buffered_bytes: s["buffered_bytes"].as_u64().unwrap_or(0) as usize,
                    })
                    .collect()
            })
            .unwrap_or_default();
        list.sort_by(|a, b| b.touched.cmp(&a.touched));
        Ok(list)
    }

    pub fn exec_ssh_command(
        &self,
        id: &str,
        command: &str,
        cwd: Option<&str>,
        approved: bool,
    ) -> Result<(i32, String, String)> {
        let enc = urlencoding::encode(id);
        let mut body = serde_json::json!({
            "command": command,
            "approved": approved,
            "keep_ansi": true,
        });
        if let Some(dir) = cwd.map(str::trim).filter(|s| !s.is_empty()) {
            body["cwd"] = Value::String(dir.to_owned());
        }
        let raw: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/agent/ssh/servers/{enc}/exec"),
            &body,
            true,
        )?;
        let code = raw["exit_code"].as_i64().unwrap_or(0) as i32;
        let stdout = raw["stdout"].as_str().unwrap_or("").to_owned();
        let stderr = raw["stderr"].as_str().unwrap_or("").to_owned();
        Ok((code, stdout, stderr))
    }

    pub fn get_ssh_ai_stream_tail(
        &self,
        task_id: &str,
        server_id: &str,
        max_lines: usize,
    ) -> Result<Vec<String>> {
        let enc_task = urlencoding::encode(task_id);
        let enc_srv = urlencoding::encode(server_id);
        let raw: Value = self.get_json(
            &format!("/agent/ssh/ai-streams/{enc_task}/{enc_srv}/tail?max_lines={max_lines}"),
            true,
        )?;
        Ok(raw["lines"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                    .collect()
            })
            .unwrap_or_default())
    }

    pub fn get_ssh_ai_stream_raw_tail(
        &self,
        task_id: &str,
        server_id: &str,
    ) -> Result<Option<String>> {
        let enc_task = urlencoding::encode(task_id);
        let enc_srv = urlencoding::encode(server_id);
        let raw: Value = self.get_json(
            &format!("/agent/ssh/ai-streams/{enc_task}/{enc_srv}/tail?max_lines=200&raw=1"),
            true,
        )?;
        Ok(raw["raw"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned))
    }

    pub fn list_ssh_sftp(&self, id: &str, path: &str) -> Result<(String, Vec<SshSftpEntry>)> {
        let enc = urlencoding::encode(id);
        let p = urlencoding::encode(path);
        let raw: Value =
            self.get_json(&format!("/agent/ssh/servers/{enc}/sftp/list?path={p}"), true)?;
        let resolved = raw["path"].as_str().unwrap_or(path).to_owned();
        let entries = raw["entries"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|e| SshSftpEntry {
                        name: e["name"].as_str().unwrap_or("").to_owned(),
                        kind: e["kind"].as_str().unwrap_or("file").to_owned(),
                        size: e["size"].as_u64(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok((resolved, entries))
    }

    pub fn preview_ssh_sftp(&self, id: &str, path: &str) -> Result<String> {
        let enc = urlencoding::encode(id);
        let p = urlencoding::encode(path);
        let raw: Value = self.get_json(
            &format!("/agent/ssh/servers/{enc}/sftp/preview?path={p}&approved=true"),
            true,
        )?;
        Ok(raw["text"].as_str().unwrap_or("").to_owned())
    }

    pub fn update_ssh_server(&self, id: &str, payload: &Value) -> Result<SshServerItem> {
        let enc = urlencoding::encode(id);
        self.send_json(
            reqwest::Method::PATCH,
            &format!("/agent/ssh/servers/{enc}"),
            payload,
            true,
        )
    }

    pub fn set_ssh_credential(&self, id: &str, value: &str) -> Result<()> {
        let enc = urlencoding::encode(id);
        let _: Value = self.send_json(
            reqwest::Method::PUT,
            &format!("/agent/ssh/servers/{enc}/credential"),
            &json!({ "value": value }),
            true,
        )?;
        Ok(())
    }

    pub fn ssh_sftp_mutate(
        &self,
        id: &str,
        operation: &str,
        path: &str,
        destination: Option<&str>,
    ) -> Result<()> {
        let enc = urlencoding::encode(id);
        let mut body = json!({
            "operation": operation,
            "path": path,
            "approved": true,
        });
        if let Some(dest) = destination {
            body["destination"] = json!(dest);
        }
        let _: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/agent/ssh/servers/{enc}/sftp/mutate"),
            &body,
            true,
        )?;
        Ok(())
    }

    pub fn ssh_sftp_upload(
        &self,
        id: &str,
        remote_path: &str,
        local_path: &std::path::Path,
    ) -> Result<()> {
        let enc = urlencoding::encode(id);
        let p = urlencoding::encode(remote_path);
        let bytes = std::fs::read(local_path)?;
        let resp = self
            .http()?
            .put(format!(
                "{}/agent/ssh/servers/{enc}/sftp/upload?path={p}&approved=true",
                self.base_url
            ))
            .header("Sec-Fetch-Site", "same-origin")
            .header("Content-Type", "application/octet-stream")
            .body(bytes)
            .send()?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().unwrap_or_default();
            bail!("HTTP {status}: {text}");
        }
        Ok(())
    }

    pub fn ssh_sftp_download(&self, id: &str, remote_path: &str) -> Result<Vec<u8>> {
        let enc = urlencoding::encode(id);
        let p = urlencoding::encode(remote_path);
        let resp = self
            .http()?
            .get(format!(
                "{}/agent/ssh/servers/{enc}/sftp/download?path={p}&approved=true",
                self.base_url
            ))
            .header("Sec-Fetch-Site", "same-origin")
            .send()?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        Ok(resp.bytes()?.to_vec())
    }

    pub fn trust_ssh_host_key(
        &self,
        id: &str,
        trusted: Option<&str>,
        received: &str,
    ) -> Result<()> {
        let enc = urlencoding::encode(id);
        let _: Value = self.send_json(
            reqwest::Method::PUT,
            &format!("/agent/ssh/servers/{enc}/host-key"),
            &json!({ "trusted": trusted, "received": received }),
            true,
        )?;
        Ok(())
    }

    pub fn test_ssh_server_checked(&self, id: &str) -> Result<Result<SshServerItem, (Option<String>, String)>> {
        let enc = urlencoding::encode(id);
        let resp = self
            .http()?
            .post(format!("{}/agent/ssh/servers/{enc}/test", self.base_url))
            .header("Sec-Fetch-Site", "same-origin")
            .json(&json!({}))
            .send()?;
        let status = resp.status();
        let text = resp.text().unwrap_or_default();
        if status.is_success() {
            let srv: SshServerItem = serde_json::from_str(&text)?;
            return Ok(Ok(srv));
        }
        if let Ok(v) = serde_json::from_str::<Value>(&text) {
            let received = v["received"]
                .as_str()
                .or_else(|| v["detail"]["received"].as_str())
                .map(str::to_owned);
            if let Some(rec) = received
                && !rec.is_empty()
            {
                let trusted = v["trusted"]
                    .as_str()
                    .or_else(|| v["detail"]["trusted"].as_str())
                    .map(str::to_owned);
                return Ok(Err((trusted, rec)));
            }
            let msg = v["error"]
                .as_str()
                .or_else(|| v["message"].as_str())
                .unwrap_or(&text);
            bail!("{msg}");
        }
        bail!("HTTP {status}: {text}")
    }

    pub fn get_blueprint_task_turns(&self, workspace_root: &str, task_id: &str) -> Result<Vec<BlueprintTurnStatus>> {
        let ws = urlencoding::encode(workspace_root);
        let task = urlencoding::encode(task_id);
        let raw: Value = self.get_json(
            &format!("/agent/blueprint/task-turns?workspace_root={ws}&task_id={task}"),
            true,
        )?;
        Ok(raw["turns"]
            .as_array()
            .map(|turns| {
                turns
                    .iter()
                    .filter_map(|turn| serde_json::from_value(turn.clone()).ok())
                    .collect()
            })
            .unwrap_or_default())
    }

    pub fn get_blueprint_state(&self, workspace_root: &str) -> Result<BlueprintStateSummary> {
        let ws = urlencoding::encode(workspace_root);
        let raw: Value = self.get_json(&format!("/api/blueprint/state?workspace_root={ws}"), true)?;
        let graphs = raw["graphs"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|g| {
                        let id = g["id"].as_str()?.to_owned();
                        let title = g["title"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .unwrap_or(&id)
                            .to_owned();
                        Some((id, title))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let drifted_playbooks = raw["verify"]["drifted_playbooks"].as_u64().unwrap_or(0) as usize;
        let drifted_ports = raw["verify"]["drifted_ports"].as_u64().unwrap_or(0) as usize;
        let playbooks = raw["playbooks"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|pb| BlueprintPlaybookSummary {
                        id: pb["id"].as_str().unwrap_or("").to_owned(),
                        title: pb["title"]
                            .as_str()
                            .or_else(|| pb["id"].as_str())
                            .unwrap_or("Playbook")
                            .to_owned(),
                        trigger: pb["trigger"].as_str().unwrap_or("").to_owned(),
                        summary: pb["summary"]
                            .as_str()
                            .or_else(|| pb["goal"].as_str())
                            .unwrap_or("")
                            .to_owned(),
                        anchor_count: pb["anchor_count"]
                            .as_u64()
                            .map(|v| v as usize)
                            .or_else(|| pb["anchor_files"].as_array().map(|a| a.len()))
                            .unwrap_or(0),
                        pinned: pb["pinned"].as_bool().unwrap_or(false),
                        steps_count: pb["steps"].as_array().map(|a| a.len()).unwrap_or(0),
                        steps: pb["steps"]
                            .as_array()
                            .map(|arr| {
                                arr.iter()
                                    .enumerate()
                                    .map(|(si, st)| {
                                        if let Some(s) = st.as_str() {
                                            format!("{}. {s}", si + 1)
                                        } else {
                                            let title = st["title"]
                                                .as_str()
                                                .or_else(|| st["action"].as_str())
                                                .or_else(|| st["description"].as_str())
                                                .or_else(|| st["name"].as_str())
                                                .unwrap_or("步骤");
                                            let detail = st["target"]
                                                .as_str()
                                                .or_else(|| st["anchor"].as_str())
                                                .or_else(|| st["detail"].as_str())
                                                .unwrap_or("");
                                            if detail.is_empty() {
                                                format!("{}. {title}", si + 1)
                                            } else {
                                                format!("{}. {title} — {detail}", si + 1)
                                            }
                                        }
                                    })
                                    .collect()
                            })
                            .unwrap_or_default(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let str_list = |v: &Value| -> Vec<String> {
            v.as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(ToOwned::to_owned))
                        .collect()
                })
                .unwrap_or_default()
        };
        let inbox = raw["inbox"]
            .as_array()
            .or_else(|| raw["observer_inbox"].as_array())
            .map(|arr| {
                arr.iter()
                    .map(|it| BlueprintInboxItem {
                        id: it["id"].as_str().unwrap_or("").to_owned(),
                        title: it["title"]
                            .as_str()
                            .or_else(|| it["summary"].as_str())
                            .unwrap_or("蓝图提案")
                            .to_owned(),
                        kind: it["kind"]
                            .as_str()
                            .or_else(|| it["category"].as_str())
                            .unwrap_or("blueprint")
                            .to_owned(),
                        trigger: it["trigger"]
                            .as_str()
                            .or_else(|| it["symptom"].as_str())
                            .unwrap_or("")
                            .to_owned(),
                        status: it["status"].as_str().unwrap_or("pending").to_owned(),
                        summary: it["summary"]
                            .as_str()
                            .or_else(|| it["reason"].as_str())
                            .unwrap_or("")
                            .to_owned(),
                        anchor_files: it["anchor_files"]
                            .as_array()
                            .or_else(|| it["files"].as_array())
                            .map(|a| {
                                a.iter()
                                    .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                                    .collect()
                            })
                            .unwrap_or_default(),
                        source_task_id: it["source_task_id"]
                            .as_str()
                            .or_else(|| it["observer_task_id"].as_str())
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned),
                        source_task_title: it["source_task_title"]
                            .as_str()
                            .unwrap_or("")
                            .to_owned(),
                        created_at: it["created_at"].as_str().unwrap_or("").to_owned(),
                        merged_playbook_id: it["merged_playbook_id"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(ToOwned::to_owned),
                        environment: str_list(&it["environment"]),
                        pitfalls: str_list(&it["pitfalls"]),
                        verify_commands: str_list(&it["verify_commands"]),
                        modules_count: it["modules"].as_array().map(|a| a.len()).unwrap_or(0),
                        relations_count: it["relations"].as_array().map(|a| a.len()).unwrap_or(0),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(BlueprintStateSummary {
            graphs,
            drifted_playbooks,
            drifted_ports,
            playbooks,
            inbox,
        })
    }

    pub fn create_blueprint_graph(&self, workspace_root: &str, id: &str, title: &str) -> Result<()> {
        let ws = urlencoding::encode(workspace_root);
        let _: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/api/blueprint/graph?workspace_root={ws}"),
            &json!({
                "id": id,
                "title": title,
                "entry_kind": "manual",
                "entry_summary": "",
                "nodes": [],
                "edges": []
            }),
            true,
        )?;
        Ok(())
    }

    pub fn delete_blueprint_graph(&self, workspace_root: &str, id: &str) -> Result<()> {
        let ws = urlencoding::encode(workspace_root);
        let gid = urlencoding::encode(id);
        let resp = self
            .http()?
            .delete(format!(
                "{}/api/blueprint/graph/{gid}?workspace_root={ws}",
                self.base_url
            ))
            .header("Sec-Fetch-Site", "same-origin")
            .header("Origin", &self.base_url)
            .send()?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        Ok(())
    }

    pub fn add_blueprint_edge(
        &self,
        workspace_root: &str,
        graph_id: &str,
        source_entity: &str,
        target_entity: &str,
        relation: &str,
    ) -> Result<()> {
        let ws = urlencoding::encode(workspace_root);
        let gid = urlencoding::encode(graph_id);
        let existing: Value = self
            .get_json(&format!("/api/blueprint/graph/{gid}?workspace_root={ws}"), true)
            .unwrap_or_else(|_| json!({}));
        let mut nodes = existing["graph"]["nodes"]
            .as_array()
            .cloned()
            .or_else(|| existing["nodes"].as_array().cloned())
            .unwrap_or_default();
        let ensure_node = |list: &mut Vec<Value>, eid: &str| {
            if !list.iter().any(|n| n["entity_id"].as_str() == Some(eid)) {
                list.push(json!({ "entity_id": eid }));
            }
        };
        ensure_node(&mut nodes, source_entity);
        ensure_node(&mut nodes, target_entity);
        let mut edges = existing["graph"]["edges"]
            .as_array()
            .cloned()
            .or_else(|| existing["edges"].as_array().cloned())
            .unwrap_or_default();
        let eid = format!("edge-{}-{}", source_entity, target_entity);
        edges.push(json!({
            "id": eid,
            "source_entity": source_entity,
            "source_port": "out",
            "target_entity": target_entity,
            "target_port": "in",
            "relation": if relation.trim().is_empty() { "calls" } else { relation.trim() },
            "label": relation.trim()
        }));
        let title = existing["graph"]["title"]
            .as_str()
            .or_else(|| existing["title"].as_str())
            .unwrap_or(graph_id)
            .to_owned();
        let _: Value = self.send_json(
            reqwest::Method::PUT,
            &format!("/api/blueprint/graph/{gid}?workspace_root={ws}"),
            &json!({
                "id": graph_id,
                "title": title,
                "nodes": nodes,
                "edges": edges
            }),
            true,
        )?;
        Ok(())
    }

    pub fn get_blueprint_graph(&self, workspace_root: &str, graph_id: &str) -> Result<KgGraph> {
        let ws = urlencoding::encode(workspace_root);
        let gid = urlencoding::encode(graph_id);
        let raw: Value = self.get_json(&format!("/api/blueprint/graph/{gid}?workspace_root={ws}"), true)?;
        let graph = if raw.get("graph").is_some() {
            &raw["graph"]
        } else {
            &raw
        };
        let entities_map: std::collections::HashMap<String, &Value> = raw["entities"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|e| e["id"].as_str().map(|id| (id.to_owned(), e)))
                    .collect()
            })
            .unwrap_or_default();
        let nodes: Vec<KgNode> = graph["nodes"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|n| {
                        let eid = n["entity_id"]
                            .as_str()
                            .or_else(|| n["id"].as_str())?
                            .to_owned();
                        let ent = entities_map.get(&eid).copied();
                        let name = ent
                            .and_then(|e| e["name"].as_str())
                            .unwrap_or(&eid)
                            .to_owned();
                        let namespace = ent
                            .and_then(|e| e["kind"].as_str())
                            .unwrap_or("graph")
                            .to_owned();
                        let anchors = ent
                            .and_then(|e| e["file_path"].as_str())
                            .map(|fp| vec![fp.to_owned()])
                            .unwrap_or_default();
                        let summary_text = ent
                            .and_then(|e| e["summary"].as_str())
                            .unwrap_or("")
                            .to_owned();
                        let rules = if summary_text.is_empty() {
                            Vec::new()
                        } else {
                            vec![summary_text.clone()]
                        };
                        Some(KgNode {
                            id: eid,
                            name,
                            namespace: namespace.clone(),
                            kind: namespace,
                            entity_kind: ent.and_then(|e| e["kind"].as_str()).map(ToOwned::to_owned),
                            tags: ent.and_then(|e| e["tags"].as_array()).map(|values| values.iter().filter_map(Value::as_str).map(ToOwned::to_owned).collect()).unwrap_or_default(),
                            domain: ent.and_then(|e| e["domain"].as_str()).unwrap_or("").to_owned(),
                            source_kind: "entity".to_owned(),
                            module_file: None,
                            extends: None,
                            summary: summary_text,
                            anchors,
                            rules,
                            properties: Vec::new(),
                            ports: Vec::new(),
                            provenance: serde_json::from_value(ent.unwrap_or(&Value::Null)["provenance"].clone()).unwrap_or_default(),
                            x: n["x"].as_f64().map(|v| v as f32),
                            y: n["y"].as_f64().map(|v| v as f32),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let edges: Vec<KgEdge> = graph["edges"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|e| {
                        Some(KgEdge {
                            id: e["id"].as_str().unwrap_or("").to_owned(),
                            source_entity: e["source_entity"].as_str()?.to_owned(),
                            source_port: e["source_port"].as_str().unwrap_or("out").to_owned(),
                            target_entity: e["target_entity"].as_str()?.to_owned(),
                            target_port: e["target_port"].as_str().unwrap_or("in").to_owned(),
                            relation: e["relation"].as_str().unwrap_or("calls").to_owned(),
                            label: e["label"].as_str().unwrap_or("").to_owned(),
                            invariant: e["invariant"].as_str().map(ToOwned::to_owned),
                            severity: e["severity"].as_str().unwrap_or("info").to_owned(),
                            origin: "graph".to_owned(),
                            provenance: serde_json::from_value(e["provenance"].clone()).unwrap_or_default(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(KgGraph {
            namespaces: Vec::new(),
            nodes,
            edges,
            similar_pairs: Vec::new(),
            module_count: 0,
            playbook_count: 0,
        })
    }

    pub fn remove_blueprint_edge(
        &self,
        workspace_root: &str,
        graph_id: &str,
        source_entity: &str,
        target_entity: &str,
    ) -> Result<()> {
        let ws = urlencoding::encode(workspace_root);
        let gid = urlencoding::encode(graph_id);
        let existing: Value = self
            .get_json(&format!("/api/blueprint/graph/{gid}?workspace_root={ws}"), true)
            .unwrap_or_else(|_| json!({}));
        let nodes = existing["graph"]["nodes"]
            .as_array()
            .cloned()
            .or_else(|| existing["nodes"].as_array().cloned())
            .unwrap_or_default();
        let mut edges = existing["graph"]["edges"]
            .as_array()
            .cloned()
            .or_else(|| existing["edges"].as_array().cloned())
            .unwrap_or_default();
        edges.retain(|e| {
            !(e["source_entity"].as_str() == Some(source_entity)
                && e["target_entity"].as_str() == Some(target_entity))
        });
        let title = existing["graph"]["title"]
            .as_str()
            .or_else(|| existing["title"].as_str())
            .unwrap_or(graph_id)
            .to_owned();
        let _: Value = self.send_json(
            reqwest::Method::PUT,
            &format!("/api/blueprint/graph/{gid}?workspace_root={ws}"),
            &json!({
                "id": graph_id,
                "title": title,
                "nodes": nodes,
                "edges": edges
            }),
            true,
        )?;
        Ok(())
    }

    pub fn upsert_blueprint_playbook(
        &self,
        workspace_root: &str,
        id: &str,
        title: &str,
        trigger: &str,
        summary: &str,
        code: &str,
    ) -> Result<()> {
        let ws = urlencoding::encode(workspace_root);
        let pid = urlencoding::encode(id);
        let _: Value = self.send_json(
            reqwest::Method::PUT,
            &format!("/api/blueprint/playbook/{pid}?workspace_root={ws}"),
            &json!({
                "id": id,
                "title": title,
                "trigger": trigger,
                "summary": summary,
                "code": code
            }),
            true,
        )?;
        Ok(())
    }

    pub fn delete_blueprint_playbook(&self, workspace_root: &str, id: &str) -> Result<()> {
        let ws = urlencoding::encode(workspace_root);
        let pid = urlencoding::encode(id);
        let resp = self
            .http()?
            .delete(format!(
                "{}/api/blueprint/playbook/{pid}?workspace_root={ws}",
                self.base_url
            ))
            .header("Sec-Fetch-Site", "same-origin")
            .header("Origin", &self.base_url)
            .send()?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        Ok(())
    }

    pub fn apply_all_blueprint_inbox(&self, workspace_root: &str) -> Result<usize> {
        let ws = urlencoding::encode(workspace_root);
        let res: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/api/blueprint/inbox/apply-all?workspace_root={ws}"),
            &json!({}),
            true,
        )?;
        Ok(res["applied"].as_u64().unwrap_or(0) as usize)
    }

    pub fn undo_blueprint_inbox(&self, workspace_root: &str, id: &str) -> Result<()> {
        let ws = urlencoding::encode(workspace_root);
        let eid = urlencoding::encode(id);
        let _: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/api/blueprint/inbox/{eid}/undo?workspace_root={ws}"),
            &json!({}),
            true,
        )?;
        Ok(())
    }

    pub fn update_blueprint_inbox_status(
        &self,
        workspace_root: &str,
        id: &str,
        status: &str,
    ) -> Result<()> {
        let ws = urlencoding::encode(workspace_root);
        let eid = urlencoding::encode(id);
        let _: Value = self.send_json(
            reqwest::Method::PUT,
            &format!("/api/blueprint/inbox/{eid}?workspace_root={ws}"),
            &json!({ "status": status }),
            true,
        )?;
        Ok(())
    }

    pub fn save_inbox_as_playbook(
        &self,
        workspace_root: &str,
        item: &BlueprintInboxItem,
    ) -> Result<String> {
        let ws = urlencoding::encode(workspace_root);
        let pb_id = format!(
            "pb-{}",
            item.id
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .take(28)
                .collect::<String>()
        );
        let _: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/api/blueprint/playbook?workspace_root={ws}"),
            &json!({
                "id": pb_id,
                "title": item.title,
                "trigger": item.trigger,
                "summary": item.summary,
                "anchor_files": item.anchor_files,
                "environment": item.environment,
                "pitfalls": item.pitfalls,
                "verify_commands": item.verify_commands,
            }),
            true,
        )?;
        let eid = urlencoding::encode(&item.id);
        let _ = self.send_json::<Value>(
            reqwest::Method::PUT,
            &format!("/api/blueprint/inbox/{eid}?workspace_root={ws}"),
            &json!({ "status": "merged", "merged_playbook_id": pb_id }),
            true,
        );
        Ok(pb_id)
    }

    pub fn delete_blueprint_inbox(&self, workspace_root: &str, id: &str) -> Result<()> {
        let ws = urlencoding::encode(workspace_root);
        let eid = urlencoding::encode(id);
        let resp = self
            .http()?
            .delete(format!(
                "{}/api/blueprint/inbox/{eid}?workspace_root={ws}",
                self.base_url
            ))
            .header("Sec-Fetch-Site", "same-origin")
            .send()?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        Ok(())
    }

    pub fn create_workflow_draft(&self, task_id: &str) -> Result<String> {
        let id = urlencoding::encode(task_id);
        let res: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/agent/tasks/{id}/workflow-drafts"),
            &json!({}),
            false,
        )?;
        Ok(res["title"]
            .as_str()
            .or_else(|| res["id"].as_str())
            .unwrap_or("草稿")
            .to_owned())
    }

    pub fn list_workflow_drafts(&self) -> Result<Vec<WorkflowDraftItem>> {
        let raw: Value = self.get_json("/agent/workflow-drafts", false)?;
        let list = raw["drafts"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|d| WorkflowDraftItem {
                        id: d["id"].as_str().unwrap_or("").to_owned(),
                        title: d["title"]
                            .as_str()
                            .or_else(|| d["name"].as_str())
                            .or_else(|| d["id"].as_str())
                            .unwrap_or("工作流草稿")
                            .to_owned(),
                        summary: d["summary"]
                            .as_str()
                            .or_else(|| d["goal"].as_str())
                            .unwrap_or("")
                            .to_owned(),
                        source_task: d["source_task"].as_str().unwrap_or("").to_owned(),
                        chat_task: d["chat_task"].as_str().map(str::to_owned),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(list)
    }

    pub fn get_workflow_draft_files(&self, draft_id: &str) -> Result<Vec<WorkflowDraftFile>> {
        let id = urlencoding::encode(draft_id);
        let raw: Value = self.get_json(&format!("/agent/workflow-drafts/{id}"), false)?;
        let files = raw["files"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|f| WorkflowDraftFile {
                        path: f["path"].as_str().unwrap_or("").to_owned(),
                        status: f["status"].as_str().unwrap_or("unchanged").to_owned(),
                        original: f["original"].as_str().map(str::to_owned),
                        current: f["current"].as_str().unwrap_or("").to_owned(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(files)
    }

    pub fn get_context_debug(&self, task_id: &str) -> Result<bool> {
        let id = urlencoding::encode(task_id);
        let raw: Value = self.get_json(&format!("/agent/tasks/{id}/context-debug"), false)?;
        Ok(raw["enabled"].as_bool().unwrap_or(false))
    }

    pub fn set_context_debug(&self, task_id: &str, enabled: bool) -> Result<bool> {
        let id = urlencoding::encode(task_id);
        let raw: Value = self.send_json(
            reqwest::Method::PUT,
            &format!("/agent/tasks/{id}/context-debug"),
            &json!({ "enabled": enabled }),
            false,
        )?;
        Ok(raw["enabled"].as_bool().unwrap_or(enabled))
    }

    pub fn list_request_contexts(&self, task_id: &str) -> Result<Vec<RequestContextMeta>> {
        let id = urlencoding::encode(task_id);
        let raw: Value = self.get_json(&format!("/agent/tasks/{id}/request-contexts"), false)?;
        let items = raw["items"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|it| RequestContextMeta {
                        id: it["id"]
                            .as_i64()
                            .or_else(|| it["request_id"].as_i64())
                            .unwrap_or(0),
                        model: it["model"].as_str().unwrap_or("").to_owned(),
                        message_count: it["message_count"].as_u64().unwrap_or(0) as usize,
                        estimated_tokens: it["estimated_input_tokens"]
                            .as_u64()
                            .or_else(|| it["tokens"].as_u64())
                            .unwrap_or(0),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(items)
    }

    pub fn get_request_context(&self, task_id: &str, req_id: i64) -> Result<String> {
        let id = urlencoding::encode(task_id);
        let raw: Value =
            self.get_json(&format!("/agent/tasks/{id}/request-contexts/{req_id}"), false)?;
        Ok(serde_json::to_string_pretty(&raw).unwrap_or_default())
    }

    pub fn get_session_programs(&self, task_id: &str) -> Result<Vec<(usize, String)>> {
        let id = urlencoding::encode(task_id);
        let raw: Value = self.get_json(&format!("/agent/tasks/{id}/programs"), false)?;
        let mut out = Vec::new();
        if let Some(turns) = raw["turns"].as_array() {
            for (idx, t) in turns.iter().enumerate() {
                let turn_no = t["turn"].as_u64().map(|n| n as usize).unwrap_or(idx + 1);
                let mut code_parts = Vec::new();
                if let Some(runs) = t["programs"].as_array().or_else(|| t["runs"].as_array()) {
                    for r in runs {
                        if let Some(src) = r["source"].as_str().or_else(|| r["code"].as_str())
                            && !src.trim().is_empty()
                        {
                            code_parts.push(src.to_owned());
                        }
                    }
                } else if let Some(src) = t["source"].as_str().or_else(|| t["code"].as_str()) {
                    code_parts.push(src.to_owned());
                }
                if !code_parts.is_empty() {
                    out.push((turn_no, code_parts.join("\n\n// ---\n\n")));
                }
            }
        }
        Ok(out)
    }

    pub fn open_workflow_draft_chat(&self, draft_id: &str) -> Result<String> {
        let id = urlencoding::encode(draft_id);
        let raw: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/agent/workflow-drafts/{id}/chat"),
            &json!({}),
            false,
        )?;
        raw["task_id"]
            .as_str()
            .map(str::to_owned)
            .context("missing task_id")
    }

    pub fn get_blueprint_impact(&self, workspace_root: &str, entity_id: &str) -> Result<String> {
        let ws = urlencoding::encode(workspace_root);
        let eid = urlencoding::encode(entity_id);
        let raw: Value = self.get_json(
            &format!("/api/blueprint/impact?workspace_root={ws}&entity_id={eid}"),
            true,
        )?;
        Ok(serde_json::to_string_pretty(&raw).unwrap_or_default())
    }

    pub fn verify_blueprint(&self, workspace_root: &str) -> Result<String> {
        let ws = urlencoding::encode(workspace_root);
        let raw: Value =
            self.get_json(&format!("/api/blueprint/verify?workspace_root={ws}"), true)?;
        Ok(serde_json::to_string_pretty(&raw).unwrap_or_default())
    }

    pub fn get_shell_status(&self) -> Result<ShellEnvStatus> {
        let raw: Value = self.get_json("/agent/settings/shell", false)?;
        Ok(parse_shell_status(&raw))
    }

    pub fn detect_shell(&self, path: Option<&str>) -> Result<ShellEnvStatus> {
        let body = match path.filter(|s| !s.trim().is_empty()) {
            Some(p) => json!({ "path": p }),
            None => json!({}),
        };
        let raw: Value = self.send_json(
            reqwest::Method::POST,
            "/agent/settings/shell/detect",
            &body,
            false,
        )?;
        Ok(parse_shell_status(&raw))
    }

    pub fn start_shell_install(&self) -> Result<String> {
        let raw: Value = self.send_json(
            reqwest::Method::POST,
            "/agent/settings/shell/install",
            &json!({}),
            false,
        )?;
        Ok(raw["status"].as_str().unwrap_or("已触发安装").to_owned())
    }

    pub fn get_shell_install_status(&self) -> Result<ShellInstallState> {
        let raw: Value = self.get_json("/agent/settings/shell/install", false)?;
        Ok(parse_shell_install_state(&raw))
    }

    pub fn cancel_shell_install(&self) -> Result<()> {
        let resp = self
            .http()?
            .delete(format!("{}/agent/settings/shell/install", self.base_url))
            .send()?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        Ok(())
    }

    pub fn save_session_as_skill(&self, task_id: &str) -> Result<(String, String)> {
        let id = urlencoding::encode(task_id);
        let draft: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/agent/tasks/{id}/skill-draft"),
            &json!({}),
            false,
        )?;
        let mut save_payload = draft.clone();
        if let Some(obj) = save_payload.as_object_mut() {
            obj.insert("overwrite".into(), json!(true));
        }
        let saved: Value = self.send_json(
            reqwest::Method::POST,
            &format!("/agent/tasks/{id}/skills"),
            &save_payload,
            false,
        )?;
        let name = saved["name"]
            .as_str()
            .or_else(|| draft["name"].as_str())
            .unwrap_or("project-skill")
            .to_owned();
        let path = saved["path"].as_str().unwrap_or(".agents/skills").to_owned();
        Ok((name, path))
    }

    pub fn get_daily_report_snapshot(&self, workspace_root: &str) -> Result<DailyReportSnapshot> {
        let status: Value = self
            .get_json("/api/daily-report/status", false)
            .context("无法读取当前内核的日报状态")?;
        let ws = urlencoding::encode(workspace_root);
        let today_act: Value = self
            .get_json(
                &format!("/api/daily-report/today-activity?workspace_root={ws}"),
                false,
            )
            .unwrap_or_default();
        let reports_raw: Value = self
            .get_json("/api/daily-report/reports", false)
            .unwrap_or_default();
        let projects_raw: Value = self
            .get_json("/api/daily-report/projects", false)
            .unwrap_or_default();
        let guide_raw: Value = self
            .get_json("/api/daily-report/guide", false)
            .unwrap_or_default();

        let sess = &status["session"];
        let draft = &status["draft"];
        let first_proj = &draft["projects"][0];
        let today_items = today_act["projects"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .map(|p| {
                        let name = p["project"].as_str().unwrap_or("项目");
                        let sc = p["sessions"].as_array().map(|a| a.len()).unwrap_or(0);
                        let fc = p["files"].as_array().map(|a| a.len()).unwrap_or(0);
                        let cc = p["commits"].as_array().map(|a| a.len()).unwrap_or(0);
                        format!("{name} · {sc} 会话 · {fc} 文件 · {cc} 提交")
                    })
                    .collect()
            })
            .unwrap_or_default();

        let projects_catalog = projects_raw["projects"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|p| {
                        let name = p["project_name"]
                            .as_str()
                            .or_else(|| p["name"].as_str())?
                            .trim()
                            .to_owned();
                        if name.is_empty() {
                            return None;
                        }
                        let id = p["project_id"]
                            .as_i64()
                            .or_else(|| p["project_id"].as_str().and_then(|s| s.parse().ok()));
                        Some(DailyReportProjectOption { id, name })
                    })
                    .collect()
            })
            .unwrap_or_default();

        let reports: Vec<DailyReportHistoryRow> = reports_raw["rows"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .take(60)
                    .map(|r| {
                        let id = r["id"]
                            .as_str()
                            .map(str::to_owned)
                            .or_else(|| r["id"].as_i64().map(|n| n.to_string()))
                            .unwrap_or_default();
                        let report_date = r["reportDate"]
                            .as_str()
                            .or_else(|| r["report_date"].as_str())
                            .unwrap_or("")
                            .to_owned();
                        let projects: Vec<(Option<i64>, String, String)> = r["projects"]
                            .as_array()
                            .map(|ps| {
                                ps.iter()
                                    .map(|p| {
                                        let pid = p["projectId"]
                                            .as_i64()
                                            .or_else(|| p["project_id"].as_i64())
                                            .or_else(|| {
                                                p["projectId"]
                                                    .as_str()
                                                    .and_then(|s| s.parse().ok())
                                            });
                                        let pname = p["projectName"]
                                            .as_str()
                                            .or_else(|| p["project_name"].as_str())
                                            .unwrap_or("")
                                            .to_owned();
                                        let work = p["workContent"]
                                            .as_str()
                                            .or_else(|| p["work_content"].as_str())
                                            .unwrap_or("")
                                            .to_owned();
                                        (pid, pname, work)
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        let summary = projects
                            .first()
                            .map(|(_, _, w)| w.clone())
                            .filter(|s| !s.trim().is_empty())
                            .or_else(|| r["remark"].as_str().map(str::to_owned))
                            .unwrap_or_default();
                        DailyReportHistoryRow {
                            id,
                            report_date,
                            projects,
                            problems: r["problems"].as_str().unwrap_or("").to_owned(),
                            remark: r["remark"].as_str().unwrap_or("").to_owned(),
                            overtime_hours: r["overtimeHours"]
                                .as_u64()
                                .or_else(|| r["overtime_hours"].as_u64())
                                .unwrap_or(0) as u32,
                            leave_hours: r["leaveHours"]
                                .as_u64()
                                .or_else(|| r["leave_hours"].as_u64())
                                .unwrap_or(0) as u32,
                            reimbursement: r["reimbursement"].as_f64().unwrap_or(0.0),
                            reimbursement_reason: r["reimbursementReason"]
                                .as_str()
                                .or_else(|| r["reimbursement_reason"].as_str())
                                .unwrap_or("")
                                .to_owned(),
                            summary,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();

        let history_rows = reports
            .iter()
            .map(|r| (r.report_date.clone(), r.summary.clone()))
            .collect();

        Ok(DailyReportSnapshot {
            logged_in: sess["logged_in"].as_bool().unwrap_or(false),
            nick_name: sess["nick_name"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| sess["user_name"].as_str())
                .unwrap_or("未登录")
                .to_owned(),
            base_url: sess["base_url"].as_str().unwrap_or("").to_owned(),
            draft_date: draft["report_date"]
                .as_str()
                .or_else(|| today_act["date"].as_str())
                .unwrap_or("")
                .to_owned(),
            draft_project: first_proj["project_name"].as_str().unwrap_or("").to_owned(),
            draft_work: first_proj["work_content"].as_str().unwrap_or("").to_owned(),
            draft_problems: draft["problems"].as_str().unwrap_or("").to_owned(),
            draft_remark: draft["remark"].as_str().unwrap_or("").to_owned(),
            draft_reimbursement: draft["reimbursement"].as_f64().unwrap_or(0.0),
            draft_reimbursement_reason: draft["reimbursement_reason"]
                .as_str()
                .unwrap_or("")
                .to_owned(),
            draft_action: draft["action"].as_str().unwrap_or("create").to_owned(),
            draft_report_id: draft["report_id"].as_str().map(str::to_owned),
            overtime_hours: draft["overtime_hours"].as_u64().unwrap_or(0) as u32,
            leave_hours: draft["leave_hours"].as_u64().unwrap_or(0) as u32,
            sessions_count: today_act["totals"]["sessions"].as_u64().unwrap_or(0) as usize,
            files_count: today_act["totals"]["files"].as_u64().unwrap_or(0) as usize,
            commits_count: today_act["totals"]["commits"].as_u64().unwrap_or(0) as usize,
            today_items,
            history_rows,
            reports,
            projects_catalog,
            guide_content: guide_raw["content"].as_str().unwrap_or("").to_owned(),
            guide_path: guide_raw["path"].as_str().unwrap_or("guide.md").to_owned(),
        })
    }

    pub fn daily_report_login(&self, base_url: &str, username: &str, password: &str) -> Result<()> {
        let _: Value = self.send_json(
            reqwest::Method::POST,
            "/api/daily-report/login",
            &json!({ "base_url": base_url, "username": username, "password": password }),
            false,
        )?;
        Ok(())
    }

    pub fn daily_report_login_token(&self, base_url: &str, token: &str) -> Result<()> {
        let _: Value = self.send_json(
            reqwest::Method::POST,
            "/api/daily-report/login",
            &json!({ "base_url": base_url, "token": token }),
            false,
        )?;
        Ok(())
    }

    pub fn daily_report_logout(&self) -> Result<()> {
        let _: Value = self.send_json(
            reqwest::Method::POST,
            "/api/daily-report/logout",
            &json!({}),
            false,
        )?;
        Ok(())
    }

    pub fn daily_report_save_draft(&self, payload: &Value) -> Result<()> {
        let _: Value = self.send_json(
            reqwest::Method::PUT,
            "/api/daily-report/draft",
            payload,
            false,
        )?;
        Ok(())
    }

    pub fn daily_report_submit(&self, payload: &Value) -> Result<()> {
        let is_update = payload["action"].as_str() == Some("update");
        let (method, path) = if is_update {
            (reqwest::Method::PUT, "/api/daily-report/reports/update")
        } else {
            (reqwest::Method::POST, "/api/daily-report/reports")
        };
        let _: Value = self.send_json(method, path, payload, false)?;
        Ok(())
    }

    pub fn daily_report_delete(&self, id: &str) -> Result<()> {
        let eid = urlencoding::encode(id);
        let resp = self
            .http()?
            .delete(format!("{}/api/daily-report/reports/{eid}", self.base_url))
            .send()?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        Ok(())
    }

    pub fn daily_report_save_guide(&self, content: &str) -> Result<()> {
        let _: Value = self.send_json(
            reqwest::Method::PUT,
            "/api/daily-report/guide",
            &json!({ "content": content }),
            false,
        )?;
        Ok(())
    }

    pub fn fetch_attachment_cached(
        &self,
        task_id: &str,
        attachment_id: &str,
        filename: &str,
    ) -> Result<PathBuf> {
        let tid = urlencoding::encode(task_id);
        let aid = urlencoding::encode(attachment_id);
        let resp = self
            .http()?
            .get(format!(
                "{}/agent/tasks/{tid}/attachments/{aid}",
                self.base_url
            ))
            .send()?;
        if !resp.status().is_success() {
            bail!("HTTP {}", resp.status());
        }
        let bytes = resp.bytes()?;
        let dir = std::env::temp_dir().join("quickagent-iced-att-cache");
        let _ = std::fs::create_dir_all(&dir);
        let safe_name = filename.replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "_");
        let safe_id = attachment_id.replace(['/', '\\', ':'], "_");
        let out_path = dir.join(format!("{safe_id}_{safe_name}"));
        std::fs::write(&out_path, &bytes)?;
        Ok(out_path)
    }
}

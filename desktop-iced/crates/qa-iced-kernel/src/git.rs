//! Cross-platform Git CLI wrappers, commit graph layout, stash management, and diff reading.

use anyhow::{Context, Result, bail};
use std::process::Stdio;

#[derive(Clone, Debug, Default)]
pub struct GitStatusEntry {
    pub code: String,
    pub path: String,
    pub staged: bool,
    pub unstaged: bool,
}

#[derive(Clone, Debug, Default)]
pub struct GitCommitEntry {
    pub full_hash: String,
    pub hash: String,
    pub parents: Vec<String>,
    pub refs: Vec<String>,
    pub subject: String,
    pub relative_time: String,
    pub message: String,
    pub on_upstream: bool,
    pub author: String,
}

#[derive(Clone, Debug, Default)]
pub struct GitGraphRow {
    pub column: usize,
    pub width: usize,
    pub top: Vec<(usize, usize)>,
    pub bottom: Vec<(usize, usize)>,
}

#[derive(Clone, Debug, Default)]
pub struct GitCommitDetail {
    pub hash: String,
    pub author: String,
    pub date: String,
    pub message: String,
    pub files: Vec<(String, usize, usize)>,
}

/// 1:1 Rust port of `layoutGraph` from `frontend/src/builtin_plugins/git/graph.ts`.
pub fn layout_git_graph(commits: &[GitCommitEntry]) -> Vec<GitGraphRow> {
    let mut lanes: Vec<Option<String>> = Vec::new();
    commits
        .iter()
        .map(|commit| {
            let key = if commit.full_hash.is_empty() {
                commit.hash.as_str()
            } else {
                commit.full_hash.as_str()
            };
            let column = if let Some(idx) = lanes.iter().position(|w| w.as_deref() == Some(key)) {
                idx
            } else if let Some(empty) = lanes.iter().position(|w| w.is_none()) {
                empty
            } else {
                lanes.push(None);
                lanes.len() - 1
            };

            let mut top = Vec::new();
            for (lane, waiting) in lanes.iter().enumerate() {
                if let Some(w) = waiting {
                    top.push((lane, if w == key { column } else { lane }));
                }
            }
            for waiting in lanes.iter_mut() {
                if waiting.as_deref() == Some(key) {
                    *waiting = None;
                }
            }

            let mut origin = std::collections::HashMap::<usize, usize>::new();
            if let Some((first, others)) = commit.parents.split_first() {
                if let Some(existing) = lanes.iter().position(|w| w.as_deref() == Some(first.as_str()))
                {
                    origin.insert(existing, column);
                } else {
                    if column >= lanes.len() {
                        lanes.resize(column + 1, None);
                    }
                    lanes[column] = Some(first.clone());
                    origin.insert(column, column);
                }
                for parent in others {
                    let lane = if let Some(existing) =
                        lanes.iter().position(|w| w.as_deref() == Some(parent.as_str()))
                    {
                        existing
                    } else if let Some(empty) =
                        lanes.iter().enumerate().find_map(|(i, w)| (w.is_none() && i != column).then_some(i))
                    {
                        lanes[empty] = Some(parent.clone());
                        empty
                    } else {
                        lanes.push(Some(parent.clone()));
                        lanes.len() - 1
                    };
                    origin.insert(lane, column);
                }
            }

            let mut bottom = Vec::new();
            for (lane, waiting) in lanes.iter().enumerate() {
                if waiting.is_some() {
                    bottom.push((*origin.get(&lane).unwrap_or(&lane), lane));
                }
            }
            while lanes.last().is_some_and(|w| w.is_none()) {
                lanes.pop();
            }
            let max_top = top.iter().flat_map(|(a, b)| [*a + 1, *b + 1]).max().unwrap_or(1);
            let max_bot = bottom.iter().flat_map(|(a, b)| [*a + 1, *b + 1]).max().unwrap_or(1);
            let width = (column + 1).max(max_top).max(max_bot);
            GitGraphRow {
                column,
                width,
                top,
                bottom,
            }
        })
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitStashEntry {
    pub index: String,
    pub message: String,
}

#[derive(Clone, Debug, Default)]
pub struct GitSnapshot {
    pub branch: String,
    pub ahead: usize,
    pub behind: usize,
    pub branches: Vec<String>,
    pub status: Vec<GitStatusEntry>,
    pub commits: Vec<GitCommitEntry>,
    pub stashes: Vec<GitStashEntry>,
}

pub fn parse_ahead_behind(raw: &str) -> (usize, usize) {
    let mut parts = raw.split_whitespace();
    let behind = parts
        .next()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    let ahead = parts
        .next()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    (ahead, behind)
}

pub fn parse_git_stash_list(raw: &str) -> Vec<GitStashEntry> {
    raw.lines()
        .filter_map(|line| {
            let (idx, msg) = line.split_once('\t')?;
            let index = idx.trim().to_owned();
            if index.is_empty() {
                return None;
            }
            Some(GitStashEntry {
                index,
                message: msg.trim().to_owned(),
            })
        })
        .collect()
}

/// Cross-platform `git` command helper with Windows `CREATE_NO_WINDOW`.
fn run_git_result(workspace: &str, args: &[&str]) -> Result<String> {
    let clean_ws = quickagent_bridge::platform::strip_verbatim_prefix_str(workspace);
    let mut cmd = quickagent_bridge::platform::bg_command("git");
    cmd.args(args)
        .current_dir(clean_ws)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = cmd.output().context("无法启动 git 命令")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        let detail = if !err.is_empty() { err } else { stdout };
        bail!(
            "{}",
            if detail.is_empty() {
                format!("git 退出码 {}", out.status)
            } else {
                detail
            }
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub(super) fn run_git_text(workspace: &str, args: &[&str]) -> Option<String> {
    run_git_result(workspace, args).ok()
}

pub fn git_stage_file(workspace: &str, rel_path: &str) -> Result<()> {
    run_git_result(workspace, &["add", "--", rel_path])?;
    Ok(())
}

pub fn git_unstage_file(workspace: &str, rel_path: &str) -> Result<()> {
    run_git_result(workspace, &["reset", "HEAD", "--", rel_path])?;
    Ok(())
}

pub fn git_stage_all(workspace: &str) -> Result<()> {
    run_git_result(workspace, &["add", "-A"])?;
    Ok(())
}

pub fn git_commit(workspace: &str, message: &str) -> Result<String> {
    run_git_result(workspace, &["commit", "-m", message])
}

pub fn git_checkout_branch(workspace: &str, branch: &str) -> Result<()> {
    run_git_result(workspace, &["checkout", branch])?;
    Ok(())
}

pub fn git_fetch(workspace: &str) -> Result<String> {
    run_git_result(workspace, &["fetch", "--prune"])
}

pub fn git_push(workspace: &str) -> Result<String> {
    run_git_result(workspace, &["push"])
}

pub fn git_pull(workspace: &str) -> Result<String> {
    run_git_result(workspace, &["pull", "--ff-only"])
}

pub fn git_stash_push(workspace: &str, message: &str) -> Result<String> {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        run_git_result(workspace, &["stash", "push", "-u"])
    } else {
        run_git_result(workspace, &["stash", "push", "-u", "-m", trimmed])
    }
}

pub fn git_stash_apply(workspace: &str, stash_ref: &str) -> Result<String> {
    run_git_result(workspace, &["stash", "apply", stash_ref])
}

pub fn git_stash_pop(workspace: &str, stash_ref: &str) -> Result<String> {
    run_git_result(workspace, &["stash", "pop", stash_ref])
}

pub fn git_stash_drop(workspace: &str, stash_ref: &str) -> Result<String> {
    run_git_result(workspace, &["stash", "drop", stash_ref])
}

pub fn read_git_commit_detail(workspace: &str, hash: &str) -> Result<GitCommitDetail> {
    let meta = run_git_result(
        workspace,
        &["show", "-s", "--pretty=format:%H%x1f%an%x1f%ci%x1f%B", hash],
    )?;
    let mut parts = meta.split('\x1f');
    let full_hash = parts.next().unwrap_or(hash).trim().to_owned();
    let author = parts.next().unwrap_or("").trim().to_owned();
    let date = parts.next().unwrap_or("").trim().to_owned();
    let message = parts.next().unwrap_or("").trim().to_owned();
    let numstat = run_git_text(workspace, &["show", "--numstat", "--pretty=format:", hash])
        .unwrap_or_default();
    let files = numstat
        .lines()
        .filter_map(|line| {
            let mut cols = line.split('\t');
            let added = cols.next()?.trim().parse::<usize>().unwrap_or(0);
            let deleted = cols.next()?.trim().parse::<usize>().unwrap_or(0);
            let path = cols.next()?.trim().to_owned();
            (!path.is_empty()).then_some((path, added, deleted))
        })
        .collect();
    Ok(GitCommitDetail {
        hash: full_hash,
        author,
        date,
        message,
        files,
    })
}

pub fn read_git_commit_file_diff(workspace: &str, hash: &str, rel_path: &str) -> String {
    run_git_text(workspace, &["show", "--format=", hash, "--", rel_path])
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "(该提交下此文件无文本 Diff)".to_owned())
}

pub fn read_git_file_diff_scoped(workspace: &str, rel_path: &str, staged: bool) -> String {
    if staged {
        run_git_text(workspace, &["diff", "--cached", "--", rel_path])
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "(该文件暂无已暂存 Diff)".to_owned())
    } else {
        run_git_text(workspace, &["diff", "--", rel_path])
            .filter(|s| !s.trim().is_empty())
            .or_else(|| run_git_text(workspace, &["diff", "--cached", "--", rel_path]))
            .unwrap_or_else(|| "(无工作区未暂存 Diff 或为未跟踪新文件)".to_owned())
    }
}

fn parse_git_commit_log(output: &str) -> Vec<GitCommitEntry> {
    let mut commits = Vec::new();
    let mut fields = output.split_terminator('\0');
    while let Some(full_hash) = fields.next() {
        let [Some(hash), Some(parents), Some(refs), Some(subject), Some(relative_time),
            Some(author), Some(message)] = std::array::from_fn(|_| fields.next()) else { break };
        commits.push(GitCommitEntry {
            full_hash: full_hash.to_owned(),
            hash: hash.to_owned(),
            parents: parents.split_whitespace().map(str::to_owned).collect(),
            refs: refs.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect(),
            subject: subject.to_owned(),
            relative_time: relative_time.to_owned(),
            author: author.to_owned(),
            message: message.trim_end().to_owned(),
            on_upstream: false,
        });
    }
    commits
}

pub fn read_git_snapshot(workspace: &str) -> GitSnapshot {
    let branch = run_git_text(workspace, &["rev-parse", "--abbrev-ref", "HEAD"])
        .map(|s| s.trim().to_owned())
        .unwrap_or_else(|| "非 Git 仓库".to_owned());

    let branches = run_git_text(workspace, &["branch", "--format=%(refname:short)"])
        .map(|out| {
            out.lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .take(40)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();

    let (ahead, behind) = run_git_text(
        workspace,
        &["rev-list", "--left-right", "--count", "@{u}...HEAD"],
    )
    .map(|raw| parse_ahead_behind(&raw))
    .unwrap_or((0, 0));

    let stashes = run_git_text(workspace, &["stash", "list", "--format=%gd%x09%gs"])
        .map(|raw| parse_git_stash_list(&raw))
        .unwrap_or_default();

    let status = run_git_text(workspace, &["status", "--porcelain"])
        .map(|out| {
            out.lines()
                .filter(|l| l.len() >= 4)
                .map(|l| {
                    let bytes = l.as_bytes();
                    let x = bytes[0] as char;
                    let y = bytes[1] as char;
                    let staged = x != ' ' && x != '?';
                    let unstaged = y != ' ' || x == '?';
                    GitStatusEntry {
                        code: l[..2].trim().to_owned(),
                        path: l[3..].trim().to_owned(),
                        staged,
                        unstaged,
                    }
                })
                .collect()
        })
        .unwrap_or_default();

    let mut commits = run_git_text(
        workspace,
        &[
            "log", "-n", "40", "--topo-order", "-z",
            "--format=%H%x00%h%x00%P%x00%D%x00%s%x00%cr%x00%an%x00%B",
        ],
    )
    .map(|out| parse_git_commit_log(&out))
    .unwrap_or_default();

    // Only show a cloud if the commit is reachable from the locally known remote upstream.
    if !commits.is_empty()
        && let Some(upstream) = run_git_text(workspace, &[
            "rev-parse", "--symbolic-full-name", "@{upstream}",
        ])
        && upstream.trim().starts_with("refs/remotes/")
        && let Some(local_only) = run_git_text(workspace, &[
            "rev-list", "HEAD", "--not", upstream.trim(), "--",
        ])
    {
        let local_only: std::collections::HashSet<_> = local_only.lines().collect();
        for commit in &mut commits {
            commit.on_upstream = !local_only.contains(commit.full_hash.as_str());
        }
    }

    GitSnapshot {
        branch,
        ahead,
        behind,
        branches,
        status,
        commits,
        stashes,
    }
}

pub fn read_git_file_diff(workspace: &str, rel_path: &str) -> String {
    run_git_text(workspace, &["diff", "--", rel_path])
        .filter(|s| !s.trim().is_empty())
        .or_else(|| run_git_text(workspace, &["diff", "--cached", "--", rel_path]))
        .unwrap_or_else(|| "(无工作区 diff 或为未跟踪新文件)".to_owned())
}

/// Parse `git diff -U0` hunk headers into `(1-based line, kind)` gutter marks:
/// `0 = Added`, `1 = Modified`, `2 = Deleted`.
pub fn parse_git_gutter_hunks(diff: &str) -> Vec<(usize, u8)> {
    let mut marks = Vec::new();
    for line in diff.lines() {
        let Some(rest) = line.strip_prefix("@@ -") else {
            continue;
        };
        let Some((old_part, after_plus)) = rest.split_once(" +") else {
            continue;
        };
        let Some((new_part, _)) = after_plus.split_once(" @@") else {
            continue;
        };
        let old_cnt: usize = old_part
            .split_once(',')
            .map_or(1, |(_, c)| c.parse::<usize>().unwrap_or(1));
        let (new_start, new_cnt): (usize, usize) = match new_part.split_once(',') {
            Some((s, c)) => (
                s.parse::<usize>().unwrap_or(1),
                c.parse::<usize>().unwrap_or(1),
            ),
            None => (new_part.parse::<usize>().unwrap_or(1), 1),
        };
        if new_cnt == 0 {
            marks.push((new_start.max(1), 2)); // Deleted
        } else {
            let kind = if old_cnt == 0 { 0 } else { 1 }; // Added vs Modified
            for ln in new_start..new_start.saturating_add(new_cnt).min(new_start + 2000) {
                marks.push((ln, kind));
            }
        }
    }
    marks
}

/// Compute live line-level Git gutter marks for `rel_path` against `HEAD` (`git diff -U0 HEAD -- <path>`).
pub fn compute_git_gutter_marks(workspace: &str, rel_path: &str) -> Vec<(usize, u8)> {
    let norm = rel_path.trim().replace('\\', "/");
    if workspace.trim().is_empty() || norm.is_empty() {
        return Vec::new();
    }
    run_git_text(workspace, &["diff", "-U0", "HEAD", "--", &norm])
        .or_else(|| run_git_text(workspace, &["diff", "-U0", "--", &norm]))
        .map(|raw| parse_git_gutter_hunks(&raw))
        .unwrap_or_default()
}

#[cfg(test)]
mod workbench_tests {
    use super::*;

    #[test]
    fn git_workbench_preserves_message_and_marks_only_upstream_commits() {
        struct Repo(std::path::PathBuf);
        impl Drop for Repo {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let id = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let repo = Repo(std::env::temp_dir().join(format!("qa-iced-git-{}-{id}", std::process::id())));
        std::fs::create_dir(&repo.0).unwrap();
        let ws = repo.0.to_str().unwrap();
        let run = |args: &[&str]| run_git_result(ws, args).unwrap();
        run(&["init", "-b", "main"]);
        let commit = |subject: &str, body: &str| run(&[
            "-c", "user.name=Test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false",
            "commit", "--allow-empty", "-m", subject, "-m", body,
        ]);
        commit("远端提交", "完整说明\n第二行\t有制表符");
        run(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        run(&["config", "remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"]);
        run(&["config", "branch.main.remote", "origin"]);
        run(&["config", "branch.main.merge", "refs/heads/main"]);
        commit("本地提交", "还未推送");

        let history = read_git_snapshot(ws).commits;
        assert_eq!(history.len(), 2);
        assert!(!history[0].on_upstream);
        assert!(history[1].on_upstream);
        assert_eq!(history[1].message, "远端提交\n\n完整说明\n第二行\t有制表符");
        run(&["branch", "--unset-upstream"]);
        assert!(read_git_snapshot(ws).commits.iter().all(|c| !c.on_upstream));
    }

    #[test]
    fn parse_git_gutter_hunks_classifies_added_modified_and_deleted() {
        let diff = "\
@@ -5,0 +6,2 @@
+added 1
+added 2
@@ -10,2 +12,2 @@
-old a
-old b
+mod a
+mod b
@@ -20,3 +22,0 @@
-del 1
-del 2
-del 3
";
        let marks = parse_git_gutter_hunks(diff);
        assert_eq!(marks, vec![(6, 0), (7, 0), (12, 1), (13, 1), (22, 2)]);
    }
}

use super::*;
use iced::widget::{column, rule};
pub(super) fn view<'a>(app: &AppRuntime, d: &'a Desk, p: Palette) -> Element<'a, Message> {
    let f = &d.filing;
    let a = &f.data;
    let ws = app.active_workspace();
    let btn = |txt: &str, w, active| cmd(txt, NoteAction::Work(w), active, p);
    let mut list = column![].spacing(7);
    if f.job.is_empty() {
        list = list.push(
            row![
                btn("扫描当前项目", Scan(ws.clone(), Some(ws.clone())), true),
                btn("选择子目录", ScanFolder, false),
                btn("参数台账", Ledger, false)
            ]
            .spacing(5)
            .wrap(),
        );
    } else {
        list = list.push(btn("取消建档", CancelScan, false));
    }
    list = list.push(line(&ws, 11.5, p.ink_2));
    if !f.status.is_empty() {
        list = list.push(line(
            &f.status,
            12.,
            if f.status == "建档完成" {
                p.brand_deep
            } else {
                p.ochre
            },
        ));
    }
    if a.files.is_empty() && a.issues.is_empty() {
        return list.into();
    }
    let count = a.files.iter().filter(|v| v.kind == "图纸").count();
    let mut tabs = row![].spacing(4);
    for (i, label) in [
        format!("关联参数 {}", a.links.len()),
        format!("图纸 {}", count),
        format!("资料 {}", a.files.len()),
        format!("待核 {}", a.issues.len()),
    ]
    .iter()
    .enumerate()
    {
        tabs = tabs.push(btn(label, ArchiveTab(i), f.mode == i));
    }
    list = list.push(tabs.wrap()).push(
        text_input("搜索图号、部位、参数或文件", &d.ledger_query)
            .size(13.)
            .on_input(|v| Message::PreviewReview(NoteAction::Work(LedgerQuery(v)))),
    );
    let q = d.ledger_query.trim();
    let mut seen = 0;
    let open = |i: usize| btn("查看文件", ArchiveOpen(i, a.files[i].sha256.clone()), false);
    if f.mode == 0 {
        for g in &a.links {
            if !g.part.contains(q)
                && !g.name.contains(q)
                && !g.members.iter().any(|&(i, _)| a.files[i].matches(q))
            {
                continue;
            }
            seen += 1;
            if seen > f.limit {
                break;
            }
            list = list.push(line(
                format!(
                    "{} · {}　{}",
                    g.part,
                    g.name,
                    if g.mismatch {
                        "取值或单位不同"
                    } else {
                        "待核实"
                    }
                ),
                14.,
                if g.mismatch { p.ochre } else { p.brand_deep },
            ));
            for &(i, j) in &g.members {
                let file = &a.files[i];
                let v = &file.facts[j];
                list = list
                    .push(
                        row![
                            container(line(
                                format!(
                                    "{}　{}{}　{} {}",
                                    file.kind, v.value, v.unit, file.number, file.revision
                                ),
                                13.,
                                p.ink_1
                            ))
                            .width(Length::Fill),
                            open(i)
                        ]
                        .align_y(Alignment::Center),
                    )
                    .push(line(format!("{} · {}", file.path, v.locator), 12., p.ink_2))
                    .push(line(truncate_display_units(&v.quote, 140), 12., p.ink_1));
            }
            list = list.push(rule::horizontal(1));
        }
    } else if f.mode == 3 {
        for s in a.issues.iter().filter(|s| s.contains(q)) {
            seen += 1;
            if seen > f.limit {
                break;
            }
            list = list.push(line(s, 13., p.ochre)).push(rule::horizontal(1));
        }
    } else {
        for (i, file) in a
            .files
            .iter()
            .enumerate()
            .filter(|(_, v)| (f.mode != 1 || v.kind == "图纸") && v.matches(q))
        {
            seen += 1;
            if seen > f.limit {
                break;
            }
            let mut title = row![
                container(line(
                    format!(
                        "{}　{} {}　{} 项参数",
                        file.kind,
                        file.number,
                        file.revision,
                        file.facts.len()
                    ),
                    13.,
                    p.brand_deep
                ))
                .width(Length::Fill)
            ]
            .align_y(Alignment::Center);
            if !file.sha256.is_empty() {
                title = title.push(open(i));
            }
            list = list.push(title).push(line(&file.path, 12., p.ink_1));
            if !file.duplicate.is_empty() {
                list = list.push(line(format!("相同内容 · {}", file.duplicate), 12., p.ink_2));
            }
            for w in &file.warnings {
                list = list.push(line(w, 12., p.ochre));
            }
            for v in file.facts.iter().filter(|v| v.part.is_empty()) {
                list = list.push(line(
                    format!("{} · {}", v.locator, truncate_display_units(&v.quote, 120)),
                    12.,
                    p.ink_2,
                ));
            }
            list = list.push(rule::horizontal(1));
        }
    }
    if seen == 0 {
        list = list.push(line("没有符合条件的记录", 13., p.ink_2));
    }
    if seen > f.limit {
        list = list.push(btn("显示更多", ArchiveMore, false));
    }
    list.into()
}

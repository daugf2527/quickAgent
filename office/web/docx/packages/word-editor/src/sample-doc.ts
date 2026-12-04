import { blank, paragraph, type Block, type DocxDocument, type TableBlock } from './ast'
export function sampleDocument(): DocxDocument {
  const head = (id: string, text: string, level: 1|2|3): Block => ({ id, type: 'heading', level, align: 'left', runs: [{ text }] })
  const item = (id: string, label: string, text: string, ordered = false): Block => ({ id, type: 'list_item', ordered, level: 0,
    runs: [{ text: label, bold: true }, { text }] })
  const table: TableBlock = { id: 'milestones', type: 'table', rows: [
    ['阶段', '主要交付物', '计划时间'], ['调研与访谈', '需求摘要、问题清单', '05.15 – 05.22'],
    ['原型与评审', '交互原型、评审记录', '05.23 – 06.05'], ['上线与复盘', '发布说明、回访记录', '06.06 – 06.19'],
  ].map((row, r) => ({ id: 'r' + r, cells: row.map((text,c) => ({ id: 'c' + r + c, blocks: [paragraph(text, 'p' + r + c)] })) })) }
  return { ...blank(), title: '产品项目计划', blocks: [
    head('title', '产品项目计划', 1),
    { ...paragraph('', 'edition'), runs: [{ text: '项目文档  ·  2026 年 5 月 14 日  ·  v1.0', color: '#64748b', fontSizePt: 10 }] },
    head('overview', '01  项目概览', 2),
    { ...paragraph('', 'intro'), runs: [{ text: '本项目聚焦于优化团队的文档协作流程，将分散的需求、反馈与里程碑整合到同一工作空间。我们将在本周期内完成' },
      { text: '需求梳理、方案验证与首版上线', bold: true }, { text: '，并通过真实用户反馈迭代体验。' }] },
    head('goals', '02  目标与范围', 2),
    item('scope', '核心目标：', '把从需求到交付的关键流程标准化，缩短信息同步时间。'),
    item('access', '交付范围：', '项目概览、协作任务列表及关键节点追踪。'),
    item('measure', '验收标准：', '三个试点团队顺利试用，关键流程无阻塞。'),
    head('timeline', '03  里程碑计划', 2), table,
    head('followup', '04  风险与跟进', 2),
    head('rhythm', '沟通节奏', 3),
    item('sync', '每周二：', '同步进展并更新里程碑。', true),
    item('retro', '每周五：', '记录风险、决策和待办事项。', true),
  ] }
}

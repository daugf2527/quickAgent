import type { AgentEvent } from './api.ts'

const stages: Record<string, string> = {
  find_library_methods: '正在查找可用工具',
  read_tool_contracts: '正在确认工具参数',
  plan_set: '正在制定计划',
  plan_update: '正在更新计划',
  cad_annotate: '正在绘制 CAD 图纸',
  cad_render: '正在渲染图纸',
  analyze_images: '正在核对图像',
  register_image: '正在准备预览',
  list_dir: '正在查找文件',
  stat_paths: '正在检查文件',
  read_file: '正在读取文件',
  '检索知识库': '正在检索知识库',
  '查询知识图谱': '正在查询知识图谱',
}
function record(value: unknown): Record<string, unknown> {
  return value && typeof value === 'object' ? value as Record<string, unknown> : {}
}

// Only display receipts from the current turn. A tool request alone is never
// evidence that a file exists. Registered images are served by the task API.
export function currentActivity(events: readonly AgentEvent[]) {
  const start = Math.max(0, events.findLastIndex(e => e.type === 'turn/start' || e.type === 'user/message'))
  const calls = new Map<string, string>()
  let phase = '正在等待任务进度'
  let preview: {id: string; name: string} | undefined
  let problem = ''
  let ended = false
  for (let i = start; i < events.length; i++) {
    const e = events[i]!
    const data = e.data
    if (e.type === 'turn/end') { ended = true; phase = '正在同步结果'; continue }
    if (ended) continue
    if (e.type === 'step/start') phase = '正在等待模型输出'
    if (e.type === 'program/start') phase = '正在执行任务'
    if (e.type === 'assistant/delta' || e.type === 'assistant/message') phase = '正在生成回复'
    if (e.type === 'tool/call') {
      const name = String(data.name ?? '').split('__').at(-1) ?? ''
      if (typeof data.callId === 'string') calls.set(data.callId, name)
      phase = stages[name] ?? '正在调用工具'
      problem = ''
    }
    if (e.type !== 'tool/result') continue
    const message = record(data.message)
    const id = String(message.toolCallId ?? data.callId ?? '')
    const name = calls.get(id)
    if (!name) continue
    calls.delete(id)
    const result = record(record(data.meta).result)
    if (message.isError === true || result.isError === true || result.ok === false || result.error) {
      problem = name === 'analyze_images' ? '本次图像核对未完成' : '上一步工具执行未成功'
    } else if (name === 'register_image' && typeof result.artifact_id === 'string'
      && /^[\w-]+$/.test(result.artifact_id) && typeof result.path === 'string') {
      const file = result.path.split(/[\\/]/).at(-1)
      if (file) preview = { id: result.artifact_id, name: file }
    }
    const next = [...calls.values()].at(-1)
    phase = next ? stages[next] ?? '正在调用工具' : '正在整理工具结果'
  }
  return {phase, problem, preview, ended}
}

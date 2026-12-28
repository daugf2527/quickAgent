import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import clsx from 'clsx'
import {
  api,
  type CurrencyCost,
  type UsageRange,
  type UsageStatsReport,
} from '../api.ts'
import modelsCss from '../dsh/settings/ModelsSection.module.css'
import css from './UsageStatsTab.module.css'

const RANGES: readonly { readonly id: UsageRange; readonly label: string }[] = [
  { id: 'today', label: '今天' },
  { id: '7d', label: '近 7 天' },
  { id: '30d', label: '近 30 天' },
  { id: 'all', label: '全部' },
]

const DONUT_COLORS = ['#2563eb', '#10b981', '#f59e0b', '#8b5cf6', '#ec4899', '#06b6d4', '#64748b'] as const

function formatCompact(n: number): string {
  if (!Number.isFinite(n) || n <= 0) return '0'
  if (n >= 1_000_000_000) return `${(n / 1_000_000_000).toFixed(2)}B`
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(2)}M`
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}K`
  return String(Math.round(n))
}

function formatCommas(n: number): string {
  return Math.round(n || 0).toLocaleString('en-US')
}

function formatCurrency(c: CurrencyCost): string {
  const sym = c.currency === 'CNY' || c.currency === 'RMB' ? '¥' : c.currency === 'USD' ? '$' : `${c.currency} `
  const digits = c.amount >= 10 ? 2 : c.amount >= 0.1 ? 4 : 6
  return `${sym}${c.amount.toFixed(digits)}`
}

function formatCostsJoined(costs: readonly CurrencyCost[]): string {
  if (!costs.length) return '—'
  return costs.map(formatCurrency).join(' + ')
}

function formatHms(ms: number): string {
  if (!ms) return '—'
  return new Date(ms).toLocaleTimeString('zh-CN', { hour12: false })
}

type PieMode = 'tokens' | 'cost' | 'requests'
type BarMode = 'tokens' | 'cache'

export function UsageStatsTab({ open }: { readonly open: boolean }) {
  const [range, setRange] = useState<UsageRange>('7d')
  const [report, setReport] = useState<UsageStatsReport | null>(null)
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [pieMode, setPieMode] = useState<PieMode>('tokens')
  const [barMode, setBarMode] = useState<BarMode>('tokens')

  const requestSeq = useRef(0)

  const refresh = useCallback(async (targetRange: UsageRange) => {
    const seq = ++requestSeq.current
    setLoading(true)
    setError(null)
    try {
      const data = await api.usageStats(targetRange)
      if (seq !== requestSeq.current) return
      setReport(data)
    } catch (err) {
      if (seq !== requestSeq.current) return
      setError(err instanceof Error ? err.message : String(err))
    } finally {
      if (seq === requestSeq.current) setLoading(false)
    }
  }, [])

  useEffect(() => {
    if (!open) return
    void refresh(range)
    return () => { requestSeq.current += 1 }
  }, [open, range, refresh])

  const donutSlices = useMemo(() => {
    if (!report || !report.models.length) return []
    const currencies = new Set(report.models.flatMap(m => m.costs.map(c => c.currency)))
    const mixedCurrencies = pieMode === 'cost' && currencies.size > 1
    const raw = report.models.map((m, idx) => {
      const primaryCurrency = m.costs[0]?.currency
      const costSum = mixedCurrencies
        ? 0
        : m.costs.filter(item => item.currency === primaryCurrency).reduce((acc, item) => acc + item.amount, 0)
      const val = pieMode === 'tokens' ? m.total_tokens : pieMode === 'cost' ? costSum : m.request_count
      return {
        label: m.model,
        sub: m.provider,
        value: val,
        display: pieMode === 'tokens' ? formatCompact(m.total_tokens) : pieMode === 'cost' ? formatCostsJoined(m.costs) : `${formatCommas(m.request_count)} 次`,
        color: DONUT_COLORS[idx % DONUT_COLORS.length],
      }
    }).filter(item => item.value > 0)
    if (mixedCurrencies) return []
    const top = raw.slice(0, 7)
    const rest = raw.slice(7)
    const grouped = rest.length > 0
      ? [...top, {
          label: `其余 ${rest.length} 个模型`,
          sub: '汇总',
          value: rest.reduce((acc, item) => acc + item.value, 0),
          display: pieMode === 'tokens'
            ? formatCompact(rest.reduce((acc, item) => acc + item.value, 0))
            : pieMode === 'cost'
              ? rest.reduce((acc, item) => acc + item.value, 0).toFixed(4)
              : `${formatCommas(rest.reduce((acc, item) => acc + item.value, 0))} 次`,
          color: '#94a3b8',
        }]
      : top
    const total = grouped.reduce((acc, item) => acc + item.value, 0)
    if (total <= 0) return []
    let acc = 0
    return grouped.map(item => {
      const frac = item.value / total
      const start = acc
      acc += frac
      return { ...item, frac, start }
    })
  }, [report, pieMode])

  const seriesMaxTokens = useMemo(() => {
    if (!report || !report.series.length) return 1
    return Math.max(1, ...report.series.map(b => b.total_tokens))
  }, [report])

  return (
    <div className={clsx(modelsCss.section, css.wrap)}>
      <div className={css.header}>
        <div>
          <h2 className={modelsCss.title}>模型用量与费用统计</h2>
          <p className={modelsCss.intro}>按真实模型回执汇总各模型 Token 消耗、费用支出与全局 KV 缓存命中率。</p>
        </div>
        <div className={css.controls}>
          <div className={css.rangePill} role="tablist" aria-label="统计时间范围">
            {RANGES.map(item => (
              <button
                key={item.id}
                type="button"
                role="tab"
                aria-selected={range === item.id}
                className={clsx(css.rangeBtn, range === item.id && css.rangeBtnActive)}
                disabled={loading && range === item.id}
                onClick={() => { setRange(item.id) }}
              >
                {item.label}
              </button>
            ))}
          </div>
          <button
            type="button"
            className={modelsCss.secondaryButton}
            disabled={loading}
            onClick={() => { void refresh(range) }}
          >
            {loading ? '统计中…' : '刷新'}
          </button>
        </div>
      </div>

      {error && <p className={modelsCss.error}>加载用量统计失败：{error}</p>}
      {!report && !error && <p className={modelsCss.intro}>正在加载用量统计…</p>}

      {report && (
        <>
          <div className={css.kpiGrid}>
            <div className={css.kpiCard}>
              <span className={css.kpiLabel}>预估总费用</span>
              <span className={css.kpiValue}>{formatCostsJoined(report.costs)}</span>
              <span className={css.kpiSub}>
                {report.unpriced_requests > 0
                  ? `${formatCommas(report.unpriced_requests)} 次未配置单价`
                  : `${formatCommas(report.request_count)} 次已计价请求`}
              </span>
            </div>
            <div className={css.kpiCard}>
              <span className={css.kpiLabel}>总消耗 Tokens</span>
              <span className={css.kpiValue}>{formatCompact(report.total_tokens)}</span>
              <span className={css.kpiSub}>
                入 {formatCompact(report.input_tokens)} · 出 {formatCompact(report.output_tokens)}
                {report.reasoning_tokens > 0 ? ` · 思 ${formatCompact(report.reasoning_tokens)}` : ''}
              </span>
            </div>
            <div className={css.kpiCard}>
              <span className={css.kpiLabel}>KV 缓存命中率</span>
              <span className={css.kpiValue}>{report.cache_hit_pct.toFixed(1)}%</span>
              <span className={css.kpiSub}>
                命中 {formatCompact(report.cached_tokens)} · 未命中 {formatCompact(report.uncached_input_tokens)}
              </span>
            </div>
            <div className={css.kpiCard}>
              <span className={css.kpiLabel}>请求与会话</span>
              <span className={css.kpiValue}>{formatCommas(report.request_count)}</span>
              <span className={css.kpiSub}>
                {formatCommas(report.session_count)} 个会话 · {report.models.length} 个模型
              </span>
            </div>
          </div>

          <div className={css.chartsRow}>
            <div className={css.card}>
              <div className={css.cardHead}>
                <span className={css.cardTitle}>模型分布</span>
                <div className={css.miniTabs}>
                  {([
                    { id: 'tokens', label: 'Token' },
                    { id: 'cost', label: '费用' },
                    { id: 'requests', label: '请求' },
                  ] as const).map(opt => (
                    <button
                      key={opt.id}
                      type="button"
                      className={clsx(css.miniTab, pieMode === opt.id && css.miniTabActive)}
                      onClick={() => { setPieMode(opt.id) }}
                    >
                      {opt.label}
                    </button>
                  ))}
                </div>
              </div>
              {donutSlices.length === 0 ? (
                <div className={css.empty}>当前时间范围暂无模型用量记录</div>
              ) : (
                <div className={css.donutWrap}>
                  <svg width="124" height="124" viewBox="0 0 120 120" aria-label="模型占比环形图">
                    <circle cx="60" cy="60" r="42" fill="none" stroke="rgba(127,127,127,0.14)" strokeWidth="18" />
                    {donutSlices.map(s => {
                      const circ = 2 * Math.PI * 42
                      const dash = Math.max(1, s.frac * circ)
                      const offset = -s.start * circ
                      return (
                        <circle
                          key={`${s.sub}:${s.label}`}
                          cx="60"
                          cy="60"
                          r="42"
                          fill="none"
                          stroke={s.color}
                          strokeWidth="18"
                          strokeDasharray={`${dash} ${circ - dash}`}
                          strokeDashoffset={offset}
                          transform="rotate(-90 60 60)"
                        >
                          <title>{`${s.label}: ${s.display} (${(s.frac * 100).toFixed(1)}%)`}</title>
                        </circle>
                      )
                    })}
                    <text x="60" y="57" textAnchor="middle" fontSize="13" fontWeight="700" fill="currentColor">
                      {donutSlices.length}
                    </text>
                    <text x="60" y="72" textAnchor="middle" fontSize="9.5" fill="var(--text-secondary, #6b7280)">
                      模型
                    </text>
                  </svg>
                  <div className={css.donutLegend}>
                    {donutSlices.map(s => (
                      <div key={`${s.sub}:${s.label}`} className={css.legendItem} title={`${s.sub} / ${s.label}`}>
                        <span className={css.legendName}>
                          <span className={css.dot} style={{ background: s.color }} />
                          <span>{s.label}</span>
                        </span>
                        <span className={css.legendVal}>{s.display} · {(s.frac * 100).toFixed(0)}%</span>
                      </div>
                    ))}
                  </div>
                </div>
              )}
            </div>

            <div className={css.card}>
              <div className={css.cardHead}>
                <span className={css.cardTitle}>
                  时段趋势（{report.bucket_granularity === 'hour' ? '按小时' : report.bucket_granularity === 'week' ? '按周' : report.bucket_granularity === 'month' ? '按月' : '按日'}）
                </span>
                <div className={css.miniTabs}>
                  <button
                    type="button"
                    className={clsx(css.miniTab, barMode === 'tokens' && css.miniTabActive)}
                    onClick={() => { setBarMode('tokens') }}
                  >
                    Token 构成
                  </button>
                  <button
                    type="button"
                    className={clsx(css.miniTab, barMode === 'cache' && css.miniTabActive)}
                    onClick={() => { setBarMode('cache') }}
                  >
                    缓存命中率
                  </button>
                </div>
              </div>
              {report.series.length === 0 ? (
                <div className={css.empty}>当前时间范围暂无时段趋势数据</div>
              ) : (
                <>
                  <svg className={css.svgChart} viewBox="0 0 420 152" preserveAspectRatio="xMidYMid meet" aria-label="时段趋势图">
                    {[0.25, 0.5, 0.75, 1].map(ratio => (
                      <line
                        key={ratio}
                        x1="4"
                        x2="416"
                        y1={128 - ratio * 116}
                        y2={128 - ratio * 116}
                        stroke="rgba(127,127,127,0.12)"
                        strokeWidth="1"
                      />
                    ))}
                    {report.series.map((bucket, idx) => {
                      const count = report.series.length
                      const slot = 412 / Math.max(1, count)
                      const barW = Math.max(4, Math.min(26, slot * 0.64))
                      const x = 4 + idx * slot + (slot - barW) / 2
                      const showLabel = count <= 10 || idx === 0 || idx === count - 1 || idx % Math.ceil(count / 7) === 0
                      if (barMode === 'cache') {
                        const h = Math.max(bucket.request_count > 0 ? 2 : 0, (Math.min(100, bucket.cache_hit_pct) / 100) * 116)
                        return (
                          <g key={bucket.key}>
                            <rect x={x} y={128 - h} width={barW} height={h} rx="2" fill="#10b981">
                              <title>{`${bucket.label}: 缓存命中 ${bucket.cache_hit_pct.toFixed(1)}% (${bucket.request_count} 次请求)`}</title>
                            </rect>
                            {showLabel && (
                              <text x={x + barW / 2} y="145" textAnchor="middle" fontSize="9.5" fill="var(--text-secondary, #6b7280)">
                                {bucket.short_label}
                              </text>
                            )}
                          </g>
                        )
                      }
                      const uncached = Math.max(0, bucket.input_tokens - bucket.cached_tokens)
                      const totalH = (bucket.total_tokens / seriesMaxTokens) * 116
                      const cachedH = bucket.total_tokens > 0 ? (bucket.cached_tokens / bucket.total_tokens) * totalH : 0
                      const uncachedH = bucket.total_tokens > 0 ? (uncached / bucket.total_tokens) * totalH : 0
                      const outputH = Math.max(0, totalH - cachedH - uncachedH)
                      const yOut = 128 - outputH
                      const yCached = yOut - cachedH
                      const yUncached = yCached - uncachedH
                      return (
                        <g key={bucket.key}>
                          <title>{`${bucket.label}\n总计: ${formatCommas(bucket.total_tokens)}\n缓存命中: ${formatCommas(bucket.cached_tokens)}\n未命中输入: ${formatCommas(uncached)}\n输出: ${formatCommas(bucket.output_tokens)}`}</title>
                          {outputH > 0 && <rect x={x} y={yOut} width={barW} height={outputH} fill="#f59e0b" />}
                          {cachedH > 0 && <rect x={x} y={yCached} width={barW} height={cachedH} fill="#10b981" />}
                          {uncachedH > 0 && <rect x={x} y={yUncached} width={barW} height={uncachedH} rx="2" fill="#2563eb" />}
                          {showLabel && (
                            <text x={x + barW / 2} y="145" textAnchor="middle" fontSize="9.5" fill="var(--text-secondary, #6b7280)">
                              {bucket.short_label}
                            </text>
                          )}
                        </g>
                      )
                    })}
                  </svg>
                  <div className={css.barLegend}>
                    {barMode === 'tokens' ? (
                      <>
                        <span className={css.barLegendItem}><span className={css.dot} style={{ background: '#2563eb' }} />未命中输入</span>
                        <span className={css.barLegendItem}><span className={css.dot} style={{ background: '#10b981' }} />KV 缓存命中</span>
                        <span className={css.barLegendItem}><span className={css.dot} style={{ background: '#f59e0b' }} />模型输出</span>
                      </>
                    ) : (
                      <span className={css.barLegendItem}><span className={css.dot} style={{ background: '#10b981' }} />各时段 KV 缓存命中率（0%–100%）</span>
                    )}
                  </div>
                </>
              )}
            </div>
          </div>

          <div className={css.card}>
            <div className={css.cardHead}>
              <span className={css.cardTitle}>按模型明细（{report.models.length}）</span>
            </div>
            {report.models.length === 0 ? (
              <div className={css.empty}>暂无按模型统计记录</div>
            ) : (
              <div className={css.tableWrap}>
                <table className={css.table}>
                  <thead>
                    <tr>
                      <th>模型 / 提供商</th>
                      <th className={css.num}>请求</th>
                      <th className={css.num}>输入</th>
                      <th className={css.num}>缓存命中</th>
                      <th className={css.num}>输出</th>
                      <th className={css.num}>总 Token</th>
                      <th className={css.num}>命中率</th>
                      <th className={css.num}>费用</th>
                    </tr>
                  </thead>
                  <tbody>
                    {report.models.map(row => (
                      <tr key={`${row.provider}:${row.model}`}>
                        <td>
                          <div className={css.modelCell}>
                            <span className={css.modelName}>{row.model}</span>
                            <span className={css.providerSub}>{row.provider} · {row.session_count} 会话</span>
                          </div>
                        </td>
                        <td className={css.num}>{formatCommas(row.request_count)}</td>
                        <td className={css.num}>{formatCompact(row.input_tokens)}</td>
                        <td className={css.num}>{formatCompact(row.cached_tokens)}</td>
                        <td className={css.num}>{formatCompact(row.output_tokens)}</td>
                        <td className={css.num}><strong>{formatCompact(row.total_tokens)}</strong></td>
                        <td className={css.num}>
                          <span className={css.cacheBarTrack}>
                            <span className={css.cacheBar}>
                              <span className={css.cacheBarFill} style={{ width: `${Math.min(100, Math.max(0, row.cache_hit_pct))}%` }} />
                            </span>
                            <span>{row.cache_hit_pct.toFixed(1)}%</span>
                          </span>
                        </td>
                        <td className={css.num}>{formatCostsJoined(row.costs)}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </div>

          <div className={css.footer}>
            <span>统计时间 {formatHms(report.generated_at_ms)}</span>
            {report.unpriced_requests > 0 && (
              <span>其中 {formatCommas(report.unpriced_requests)} 次请求未配置单价，未计入费用</span>
            )}
          </div>
        </>
      )}
    </div>
  )
}

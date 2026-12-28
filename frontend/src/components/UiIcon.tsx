// Same grids, paths and stroke weights as qa-iced-core/src/icons.rs (ui_icon_svg).
const icons = {
  ChevronDown: { grid: 16, stroke: 1.8, shape: <polyline points="4 6 8 10 12 6"/> },
  Search: { grid: 24, stroke: 1.85, shape: <><circle cx="10.5" cy="10.5" r="7.2"/><path d="m16 16 4.8 4.8"/></> },
  SidebarToggle: { grid: 24, stroke: 1.8, shape: <><rect x="3.5" y="4" width="17" height="16" rx="3.5"/><path d="M9.5 4v16"/></> },
  Plus: { grid: 24, stroke: 2.1, shape: <path d="M12 5v14M5 12h14"/> },
  Code: { grid: 24, stroke: 1.9, shape: <><polyline points="16 18 22 12 16 6"/><polyline points="8 6 2 12 8 18"/></> },
  Chat: { grid: 24, stroke: 1.85, shape: <path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/> },
  Archive: { grid: 24, stroke: 1.85, shape: <><rect x="3" y="4" width="18" height="4.5" rx="1.5"/><path d="M5 8.5V18a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8.5M10 13h4"/></> },
  Unarchive: { grid: 24, stroke: 1.85, shape: <><rect x="3" y="4" width="18" height="4.5" rx="1.5"/><path d="M5 8.5V18a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8.5M12 16.5v-5M9.5 14l2.5-2.5 2.5 2.5"/></> },
  MoreDots: { grid: 24, stroke: 2.2, shape: <><circle cx="6" cy="12" r="1.2"/><circle cx="12" cy="12" r="1.2"/><circle cx="18" cy="12" r="1.2"/></> },
  Pin: { grid: 24, stroke: 1.85, shape: <><path d="M12 17v5"/><path d="M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1z"/></> },
  Doc: { grid: 24, stroke: 1.85, shape: <><path d="M14.5 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7.5L14.5 2z"/><polyline points="14 2 14 8 20 8"/></> },
  RightPanel: { grid: 24, stroke: 1.85, shape: <><rect width="18" height="18" x="3" y="3" rx="2.5"/><line x1="15" x2="15" y1="3" y2="21"/></> },
  ArrowUp: { grid: 16, stroke: 1.7, shape: <><path d="M3.3 7.5 8 2.6l4.7 4.9"/><path d="M8 13.6V3.8"/></> },
  ShieldAsk: { grid: 16, stroke: 1.55, shape: <><path d="M6.6 2.15c.9-.34 1.9-.34 2.8 0L13.92 3.84v3.28c0 4.49-3.37 6.48-5.92 7.46-2.56-.98-5.92-2.97-5.92-7.46V3.84z"/><path d="M6.5 6.2a1.5 1.5 0 1 1 2.46 1.15c-.45.42-.96.6-.96.85"/><circle cx="8" cy="10.45" r="0.55"/></> },
  ShieldCheck: { grid: 16, stroke: 1.55, shape: <><path d="M6.6 2.15c.9-.34 1.9-.34 2.8 0L13.92 3.84v3.28c0 4.49-3.37 6.48-5.92 7.46-2.56-.98-5.92-2.97-5.92-7.46V3.84z"/><path d="M5.55 8.2 7.32 9.97 10.45 6.15"/></> },
  Bolt: { grid: 16, stroke: 1.6, shape: <path d="M9 1.5 3.5 9H8l-1 5.5L12.5 7H8l1-5.5Z"/> },
  StopSquare: { grid: 16, stroke: 1.8, shape: <rect x="4" y="4" width="8" height="8" rx="1.6"/> },
} as const

export function UiIcon({ name, size = 16 }: { name: keyof typeof icons; size?: number }) {
  const { grid, stroke, shape } = icons[name]
  return (
    <svg width={size} height={size} viewBox={`0 0 ${grid} ${grid}`} fill="none" stroke="currentColor"
      strokeWidth={stroke} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      {shape}
    </svg>
  )
}

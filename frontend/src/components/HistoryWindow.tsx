import { Component, useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import type { HistoryPager } from '../useSession.ts'

type Props = { history?: HistoryPager | undefined; first?: number | undefined; children: ReactNode }
function scrollBox(el: HTMLElement) {
  return el.closest<HTMLElement>('[data-conversation-scroll]') ?? el.closest<HTMLElement>('[data-chat-scroll]') ?? el
}

// Capture the position immediately before React inserts older rows, even if the
// reader moved while the request was pending or live replies arrived meanwhile.
export class HistoryStart extends Component<Props> {
  private node: HTMLDivElement | null = null
  private box?: HTMLElement
  private last = 0
  private onScroll = () => {
    const box = this.box
    const pager = this.props.history
    if (!box) return
    const up = box.scrollTop < this.last
    this.last = box.scrollTop
    if (up && box.scrollTop < 140 && pager?.more && !pager.failed && !pager.loading) pager.load()
  }
  override componentDidMount() {
    if (!this.node) return
    this.box = scrollBox(this.node)
    this.last = this.box.scrollTop
    this.box.addEventListener('scroll', this.onScroll, {passive:true})
  }
  override componentWillUnmount() { this.box?.removeEventListener('scroll', this.onScroll) }
  override getSnapshotBeforeUpdate(prev: Props) {
    if ((this.props.first ?? 0) >= (prev.first ?? 0)) return null
    const anchor = this.node?.nextElementSibling
    return anchor ? {anchor, top:anchor.getBoundingClientRect().top} : null
  }
  override componentDidUpdate(_prev: Props, _state: unknown, snap: {anchor:Element; top:number} | null) {
    if (this.box && snap?.anchor.isConnected) {
      this.box.scrollTop += snap.anchor.getBoundingClientRect().top - snap.top
      this.last = this.box.scrollTop
    }
  }
  override render() {
    const pager = this.props.history
    return <>
      <div ref={node => { this.node = node }} hidden={!pager?.more} style={{textAlign:'center'}}>
        {pager?.more && <button type="button" data-history-more disabled={pager.loading} onClick={pager.load}
          style={{cursor:'pointer',font:'inherit',fontSize:13,color:'inherit',background:'transparent',border:0,padding:10}}>
          {pager.loading ? '正在加载历史消息…' : pager.failed ? '加载失败，点击重试' : '加载更早的消息'}
        </button>}
      </div>
      {this.props.children}
    </>
  }
}

// Rows keep their measured footprint and jump targets while the expensive
// markdown, tool cards and media outside the viewport are unmounted.
export function HistoryRow({children, pinned, turn, eventKey}: {
  children: ReactNode; pinned: boolean; turn?: number | undefined; eventKey: string
}) {
  const ref = useRef<HTMLDivElement>(null)
  const [height, setHeight] = useState<number>()
  useLayoutEffect(() => {
    const el = ref.current
    if (!el || pinned || typeof IntersectionObserver === 'undefined') return
    const observer = new IntersectionObserver(([entry]) => {
      if (!entry || !el.isConnected) return
      if (entry.isIntersecting) setHeight(undefined)
      else if (!el.contains(document.activeElement) && !el.querySelector('dialog[open],details[open],[aria-expanded=true]')) {
        const measured = el.getBoundingClientRect().height
        if (measured > 0) setHeight(measured)
      }
    }, {root:scrollBox(el),rootMargin:'900px 0px'})
    observer.observe(el)
    return () => observer.disconnect()
  }, [pinned])
  const hidden = !pinned && height !== undefined
  return <div ref={ref} data-history-row={eventKey} data-history-turn={turn}
    data-history-spacer={hidden ? '' : undefined}
    style={{display:'flow-root',minWidth:0,flex:'none',height:hidden ? height : undefined}}>
    {!hidden && children}
  </div>
}

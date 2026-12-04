export function createWorkbench(root: HTMLElement) {
  const make = (tag: string, part: string) => {
    const el = root.ownerDocument.createElement(tag); el.className = 'wb-' + part; return el
  }
  const header = make('header', 'header'), body = make('div', 'body'), sidebar = make('aside', 'sidebar')
  const canvas = make('main', 'canvas'), status = make('footer', 'status')
  root.classList.add('wb'); body.append(sidebar, canvas); root.replaceChildren(header, body, status)
  return { header, body, sidebar, canvas, status }
}

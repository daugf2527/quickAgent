import type { DocxDocument } from './ast'
export const DOCX = 'application/vnd.openxmlformats-officedocument.wordprocessingml.document'
export function apiPath(path: string, pathname = window.location.pathname) {
  const owner = pathname.match(/^(.*\/agent\/skill-packages\/[^/]+)\/pages\/[^/]+(?:\/|$)/)
  return (owner ? owner[1] + '/local-api' : '') + '/api/' + path
}
async function request(path: string, options?: RequestInit) {
  const response = await fetch(apiPath(path), options)
  if (!response.ok) {
    let message = '请求失败（' + response.status + '）'
    if (response.headers.get('content-type')?.includes('application/json')) {
      const data = await response.json(); if (typeof data.error === 'string') message = data.error
    }
    throw new Error(message)
  }
  return response
}
export const api = {
  health: async () => (await request('health')).json() as Promise<{ok: boolean}>,
  parse: async (file: File) => (await request('docx/parse',{ method:'POST',headers:{ 'Content-Type': DOCX },body:file })).json() as Promise<DocxDocument>,
  export: async (doc: DocxDocument) => (await request('docx/export',{ method:'POST',headers:{ 'Content-Type':'application/json' }, body:JSON.stringify(doc) })).blob(),
  fonts: async () => (await request('fonts')).json() as Promise<string[]>,
}


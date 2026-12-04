const hosted = location.pathname.match(/^(.*\/agent\/skill-packages\/[^/]+)\/pages\/[^/]+\//);
export const apiBase = new URL(hosted ? hosted[1] + '/local-api/api/' : './api/', document.baseURI);
const pdfApi = (action: string) => new URL('pdf/' + action, apiBase);
const uploadApi = (id: string) => pdfApi('uploads/' + encodeURIComponent(id));
const CHUNK = 8 * 1024 * 1024;

class RequestError extends Error {
  constructor(readonly status: number, message: string, readonly docId?: string) {
    super(status + (message ? ' · ' + message.slice(0, 300) : ''));
  }
}
async function request(url: URL, init?: RequestInit) {
  const response = await fetch(url, init);
  if (!response.ok) {
    const body = await response.text(); let message = body, docId: string | undefined;
    try { const json = JSON.parse(body); message = json.error || body; docId = json.docId; } catch { /* Non-JSON proxy errors. */ }
    throw new RequestError(response.status, message, docId);
  }
  return response;
}
export async function samplePdf() { return (await request(pdfApi('sample'))).blob(); }
export interface UploadSource { blob: Blob; docId?: string; uploadedSize?: number }
export function releaseUpload(source: UploadSource) {
  const id = source.docId;
  source.docId = undefined; source.uploadedSize = undefined;
  if (id) void fetch(uploadApi(id), { method: 'DELETE', keepalive: true }).catch(() => {});
}
export async function ensureUploaded(source: UploadSource, onProgress: (done: number, size: number) => void) {
  if (source.docId && source.uploadedSize === source.blob.size) return source.docId;
  for (let attempt = 0; ; attempt++) {
    const created = await request(pdfApi('uploads'), { method: 'POST' });
    const { docId } = await created.json() as { docId: string };
    source.docId = docId; source.uploadedSize = 0;
    try {
      onProgress(0, source.blob.size);
      for (let offset = 0; offset < source.blob.size;) {
        const end = Math.min(offset + CHUNK, source.blob.size);
        const response = await request(uploadApi(docId), {
          method: 'PUT', headers: { 'Content-Type': 'application/octet-stream', 'X-Chunk-Offset': String(offset) },
          body: source.blob.slice(offset, end),
        });
        const saved = await response.json() as { docId: string; size: number };
        if (saved.docId !== docId || saved.size !== end) throw new Error('PDF 上传偏移不匹配');
        offset = saved.size; source.uploadedSize = offset; onProgress(offset, source.blob.size);
      }
      return docId;
    } catch (error) {
      if (error instanceof RequestError && error.status === 404) {
        source.docId = undefined; source.uploadedSize = undefined;
        if (attempt === 0) continue;
      } else releaseUpload(source);
      throw error;
    }
  }
}
export async function withUploads<T>(sources: readonly UploadSource[], perform: (ids: string[]) => Promise<T>, onProgress: (done: number, total: number) => void) {
  const total = sources.reduce((sum, source) => sum + source.blob.size, 0);
  for (let attempt = 0; ; attempt++) {
    let prior = 0;
    const ids = [];
    for (const source of sources) {
      ids.push(await ensureUploaded(source, done => onProgress(prior + done, total)));
      prior += source.blob.size;
    }
    try { return await perform(ids); }
    catch (error) {
      if (attempt >= sources.length || !(error instanceof RequestError) || error.status !== 404 || !error.docId) throw error;
      const expired = sources.find(source => source.docId === error.docId);
      if (!expired) throw error;
      expired.docId = undefined; expired.uploadedSize = undefined;
    }
  }
}
export async function pdfRequest(action: 'export' | 'merge' | 'split', body: unknown) {
  return (await request(pdfApi(action), { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) })).blob();
}
export function download(blob: Blob, filename: string) {
  const url = URL.createObjectURL(blob);
  const link = document.createElement('a'); link.href = url; link.download = filename; link.click();
  window.setTimeout(() => URL.revokeObjectURL(url), 30_000);
}

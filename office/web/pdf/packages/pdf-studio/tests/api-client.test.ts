import { afterEach, expect, it, vi } from 'vitest';

afterEach(() => vi.unstubAllGlobals());

it('recovers an expired primary upload without retransmitting the other document', async () => {
  vi.stubGlobal('location', { pathname: '/' });
  vi.stubGlobal('document', { baseURI: 'http://localhost/' });
  const block = 8 * 1024 * 1024;
  const primary = { blob: new Blob([new Uint8Array(block + 2)]), docId: 'expired', uploadedSize: block + 2 };
  const extra = { blob: new Blob(['extra']), docId: 'reuse', uploadedSize: 5 };
  const calls: Array<{ path: string; method?: string; offset?: string; bytes?: number }> = [];
  vi.stubGlobal('fetch', async (url: URL, init?: RequestInit) => {
    const headers = init?.headers as Record<string, string> | undefined;
    const bytes = (init?.body as Blob | undefined)?.size;
    const offset = headers?.['X-Chunk-Offset'];
    calls.push({ path: url.pathname, method: init?.method, offset, bytes });
    if (url.pathname.endsWith('/merge')) {
      const { primary: { docId } } = JSON.parse(String(init?.body));
      return docId === 'expired' ? Response.json({ docId, error: 'expired' }, { status: 404 }) : new Response('pdf');
    }
    if (init?.method === 'PUT') return Response.json({ docId: 'replacement', size: Number(offset) + bytes! });
    if (init?.method === 'DELETE') return new Response(null, { status: 204 });
    return Response.json({ docId: 'replacement' }, { status: 201 });
  });
  const { withUploads, pdfRequest, releaseUpload } = await import('../src/api-client');
  const data = await withUploads([primary, extra], ([docId, ...extraDocIds]) => pdfRequest('merge', { primary: { docId }, extraDocIds }), () => {});
  expect(await data.text()).toBe('pdf');
  expect(primary.docId).toBe('replacement');
  expect(extra.docId).toBe('reuse');
  expect(calls.filter(c => c.method === 'PUT').map(c => [c.path, c.offset, c.bytes])).toEqual([
    ['/api/pdf/uploads/replacement', '0', block],
    ['/api/pdf/uploads/replacement', String(block), 2],
  ]);
  expect(calls.filter(c => c.path.endsWith('/merge'))).toHaveLength(2);
  releaseUpload(primary);
  expect(primary.docId).toBeUndefined();
  expect(calls.at(-1)?.method).toBe('DELETE');
});

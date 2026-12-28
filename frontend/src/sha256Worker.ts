import { sha256BlobStream } from './sha256.ts'

interface HashRequest {
  id: number
  file: Blob
}

self.onmessage = async (event: MessageEvent<HashRequest>) => {
  const { id, file } = event.data
  try {
    const hash = await sha256BlobStream(file, undefined, bytes => {
      self.postMessage({ id, bytes })
    })
    self.postMessage({ id, hash })
  } catch (err) {
    self.postMessage({ id, error: err instanceof Error ? err.message : String(err) })
  }
}

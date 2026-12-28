/**
 * Pure TypeScript streaming SHA-256 (FIPS 180-4).
 *
 * Works identically on insecure plain-HTTP origins (`http://10.83.252.3:9002` over VPN,
 * where `window.crypto.subtle` is `undefined`) and in Node.js unit tests without any
 * external dependency. Processes files in 4 MiB slices so even a 500 MiB PDF uses ~4 MiB RAM.
 */

const K = new Uint32Array([
  0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
  0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
  0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
  0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
  0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
  0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
  0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
  0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
])

const HEX = '0123456789abcdef'
const HASH_SLICE_BYTES = 4 * 1024 * 1024

export class Sha256 {
  private readonly h = new Uint32Array([
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
    0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
  ])
  private readonly w = new Uint32Array(64)
  private readonly block = new Uint8Array(64)
  private blockLen = 0
  private bytesLow = 0
  private bytesHigh = 0

  update(data: Uint8Array): this {
    const total = data.length
    if (total === 0) return this
    const nextLow = this.bytesLow + total
    if (nextLow >= 0x100000000) {
      this.bytesHigh += Math.floor(nextLow / 0x100000000)
      this.bytesLow = nextLow >>> 0
    } else {
      this.bytesLow = nextLow
    }

    let offset = 0
    if (this.blockLen > 0) {
      const take = Math.min(64 - this.blockLen, total)
      this.block.set(data.subarray(0, take), this.blockLen)
      this.blockLen += take
      offset += take
      if (this.blockLen === 64) {
        this.compress(this.block, 0)
        this.blockLen = 0
      }
    }

    while (offset + 64 <= total) {
      this.compress(data, offset)
      offset += 64
    }

    if (offset < total) {
      this.block.set(data.subarray(offset), 0)
      this.blockLen = total - offset
    }
    return this
  }

  digestHex(): string {
    const bitLow = (this.bytesLow << 3) >>> 0
    const bitHigh = ((this.bytesHigh << 3) | (this.bytesLow >>> 29)) >>> 0

    const padLen = this.blockLen < 56 ? 56 - this.blockLen : 120 - this.blockLen
    const pad = new Uint8Array(padLen + 8)
    pad[0] = 0x80
    const dv = new DataView(pad.buffer)
    dv.setUint32(padLen, bitHigh, false)
    dv.setUint32(padLen + 4, bitLow, false)

    // Process padding without altering recorded message length
    let offset = 0
    if (this.blockLen > 0) {
      const take = Math.min(64 - this.blockLen, pad.length)
      this.block.set(pad.subarray(0, take), this.blockLen)
      this.blockLen += take
      offset += take
      if (this.blockLen === 64) {
        this.compress(this.block, 0)
        this.blockLen = 0
      }
    }
    while (offset + 64 <= pad.length) {
      this.compress(pad, offset)
      offset += 64
    }

    let out = ''
    for (let i = 0; i < 8; i++) {
      const v = this.h[i]!
      for (let shift = 28; shift >= 0; shift -= 4) {
        out += HEX[(v >>> shift) & 0x0f]
      }
    }
    return out
  }

  private compress(buf: Uint8Array, off: number): void {
    const w = this.w
    for (let i = 0; i < 16; i++) {
      const j = off + i * 4
      w[i] = ((buf[j]! << 24) | (buf[j + 1]! << 16) | (buf[j + 2]! << 8) | buf[j + 3]!) >>> 0
    }
    for (let i = 16; i < 64; i++) {
      const x = w[i - 15]!
      const y = w[i - 2]!
      const s0 = ((x >>> 7) | (x << 25)) ^ ((x >>> 18) | (x << 14)) ^ (x >>> 3)
      const s1 = ((y >>> 17) | (y << 15)) ^ ((y >>> 19) | (y << 13)) ^ (y >>> 10)
      w[i] = (w[i - 16]! + s0 + w[i - 7]! + s1) >>> 0
    }

    const h = this.h
    let a = h[0]!, b = h[1]!, c = h[2]!, d = h[3]!
    let e = h[4]!, f = h[5]!, g = h[6]!, hh = h[7]!

    for (let i = 0; i < 64; i++) {
      const S1 = ((e >>> 6) | (e << 26)) ^ ((e >>> 11) | (e << 21)) ^ ((e >>> 25) | (e << 7))
      const ch = (e & f) ^ (~e & g)
      const temp1 = (hh + S1 + ch + K[i]! + w[i]!) >>> 0
      const S0 = ((a >>> 2) | (a << 30)) ^ ((a >>> 13) | (a << 19)) ^ ((a >>> 22) | (a << 10))
      const maj = (a & b) ^ (a & c) ^ (b & c)
      const temp2 = (S0 + maj) >>> 0

      hh = g
      g = f
      f = e
      e = (d + temp1) >>> 0
      d = c
      c = b
      b = a
      a = (temp1 + temp2) >>> 0
    }

    h[0] = (h[0]! + a) >>> 0
    h[1] = (h[1]! + b) >>> 0
    h[2] = (h[2]! + c) >>> 0
    h[3] = (h[3]! + d) >>> 0
    h[4] = (h[4]! + e) >>> 0
    h[5] = (h[5]! + f) >>> 0
    h[6] = (h[6]! + g) >>> 0
    h[7] = (h[7]! + hh) >>> 0
  }
}

export async function sha256BlobStream(
  blob: Blob,
  signal?: AbortSignal,
  onBytes?: (bytesRead: number) => void,
): Promise<string> {
  const hasher = new Sha256()
  let offset = 0
  while (offset < blob.size) {
    if (signal?.aborted) throw new Error('计算指纹已取消')
    const end = Math.min(offset + HASH_SLICE_BYTES, blob.size)
    const buf = await blob.slice(offset, end).arrayBuffer()
    hasher.update(new Uint8Array(buf))
    offset = end
    onBytes?.(offset)
  }
  return hasher.digestHex()
}

export function sha256Bytes(bytes: Uint8Array): string {
  return new Sha256().update(bytes).digestHex()
}

interface WorkerRequest {
  id: number
  file: Blob
}

interface WorkerResponse {
  id: number
  hash?: string
  bytes?: number
  error?: string
}

let sharedWorker: Worker | null | undefined
let nextReqId = 1
const pending = new Map<number, {
  resolve: (hash: string) => void
  reject: (err: Error) => void
  onBytes?: ((bytes: number) => void) | undefined
}>()

function getSha256Worker(): Worker | null {
  if (sharedWorker !== undefined) return sharedWorker
  if (typeof Worker === 'undefined' || typeof window === 'undefined') {
    sharedWorker = null
    return null
  }
  try {
    const worker = new Worker(new URL('./sha256Worker.ts', import.meta.url), { type: 'module' })
    worker.onmessage = (event: MessageEvent<WorkerResponse>) => {
      const msg = event.data
      const entry = pending.get(msg.id)
      if (!entry) return
      if (typeof msg.bytes === 'number') {
        entry.onBytes?.(msg.bytes)
        return
      }
      pending.delete(msg.id)
      if (msg.error) entry.reject(new Error(msg.error))
      else entry.resolve(msg.hash ?? '')
    }
    worker.onerror = () => {
      for (const entry of pending.values()) entry.reject(new Error('SHA-256 worker failed'))
      pending.clear()
      sharedWorker = null
    }
    sharedWorker = worker
    return worker
  } catch {
    sharedWorker = null
    return null
  }
}

/**
 * Compute SHA-256 of a File off the main thread when Web Workers are available,
 * falling back seamlessly to main-thread sliced hashing.
 */
export function sha256File(
  file: Blob,
  signal?: AbortSignal,
  onBytes?: (bytesRead: number) => void,
): Promise<string> {
  if (signal?.aborted) return Promise.reject(new Error('计算指纹已取消'))
  const worker = getSha256Worker()
  if (!worker) return sha256BlobStream(file, signal, onBytes)
  return new Promise<string>((resolve, reject) => {
    const id = nextReqId++
    const onAbort = () => {
      pending.delete(id)
      reject(new Error('计算指纹已取消'))
    }
    signal?.addEventListener('abort', onAbort, { once: true })
    pending.set(id, {
      resolve: hash => { signal?.removeEventListener('abort', onAbort); resolve(hash) },
      reject: () => {
        signal?.removeEventListener('abort', onAbort)
        if (signal?.aborted) {
          reject(new Error('计算指纹已取消'))
          return
        }
        // Fallback to main thread once if worker crashed
        void sha256BlobStream(file, signal, onBytes).then(resolve, reject)
      },
      onBytes,
    })
    const req: WorkerRequest = { id, file }
    worker.postMessage(req)
  })
}

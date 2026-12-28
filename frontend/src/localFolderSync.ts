/**
 * Local engineering folder synchronization engine tailored for remote VPN access.
 *
 * Strategy:
 * 1. Filter out temp/lock/OS junk files upfront so zero wasted bytes cross VPN.
 * 2. Compute streaming SHA-256 purely client-side (`sha256.ts`, works on plain HTTP).
 * 3. Negotiate `POST /agent/workspaces/sync-manifest` so shared station-level docs
 *    (geology, EPC contract, general specs, master DWGs) hit the server CAS pool
 *    with 0 bytes uploaded and <100ms hardlink mounting.
 * 4. Upload only truly missing original binary files (100% server-side Stage 0 fidelity!)
 *    via 8 MiB chunking, smart gzip (for compressible formats), 3-way concurrency,
 *    exponential backoff retry, and chunk-level resume (`received_chunks`).
 */
import { useCallback, useSyncExternalStore } from 'react'
import { api, type SyncManifestTarget } from './api.ts'
import { sha256File } from './sha256.ts'

export const PROJECT_MAX_FILE_BYTES = 1024 * 1024 * 1024 // 1 GiB
export const UPLOAD_CHUNK_BYTES = 8 * 1024 * 1024 // 8 MiB
const UPLOAD_CONCURRENCY = 3
const CHUNK_RETRIES = 3

const IGNORED_EXTS = new Set(['.dwl', '.dwl2', '.bak', '.err', '.log', '.tmp', '.swp', '.part'])
const IGNORED_NAMES = new Set(['thumbs.db', '.ds_store', 'desktop.ini'])
const IGNORED_DIRS = new Set(['__macosx', '__pycache__', '.git', 'node_modules'])
const COMPRESSIBLE_EXTS = new Set(['.dwg', '.dxf', '.pdf', '.txt', '.md', '.csv', '.json', '.doc', '.xls', '.xml', '.html', '.svg'])

export interface LocalFolderEntry {
  readonly relative: string
  readonly file: File
}

export interface FolderSyncProgress {
  readonly phase: 'scanning' | 'hashing' | 'negotiating' | 'uploading' | 'ready' | 'error'
  readonly folderName: string
  readonly totalFiles: number
  readonly totalBytes: number
  readonly hashedFiles: number
  readonly casHits: number
  readonly alreadyPresent: number
  readonly savedBytes: number
  readonly missingFiles: number
  readonly uploadedFiles: number
  readonly uploadedBytes: number
  readonly missingBytes: number
  readonly speedBytesPerSec: number
  readonly currentFile?: string | undefined
  readonly mountedDir?: string | undefined
  readonly error?: string | undefined
}

export interface FolderSyncResult {
  readonly mountedDir: string
  readonly totalFiles: number
  readonly totalBytes: number
  readonly casHits: number
  readonly alreadyPresent: number
  readonly savedBytes: number
  readonly uploadedBytes: number
}

export function shouldIncludeEngineeringFile(relativePath: string, size: number): boolean {
  if (size <= 0 || size > PROJECT_MAX_FILE_BYTES) return false
  const norm = relativePath.replace(/\\/g, '/').replace(/^\/+/, '')
  const parts = norm.split('/').filter(Boolean)
  if (parts.length === 0) return false
  for (let i = 0; i < parts.length; i++) {
    const part = parts[i]!
    if (!part || part.startsWith('.') || part.startsWith('~$')) return false
    if (part.includes(':') || /[\x00-\x1f]/.test(part)) return false
    if (i < parts.length - 1 && IGNORED_DIRS.has(part.toLowerCase())) return false
  }
  const fileName = parts[parts.length - 1]!.toLowerCase()
  if (IGNORED_NAMES.has(fileName)) return false
  const dot = fileName.lastIndexOf('.')
  if (dot >= 0 && IGNORED_EXTS.has(fileName.slice(dot))) return false
  return true
}

export function formatBytesCompact(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`
}

export function filesFromDirectoryInput(list: FileList | null): {
  folderName: string
  files: LocalFolderEntry[]
  skippedCount: number
} {
  if (!list || list.length === 0) return { folderName: '', files: [], skippedCount: 0 }
  const firstRel = list[0]?.webkitRelativePath || ''
  const folderName = firstRel.split('/')[0]?.trim() || '本地资料夹'
  const files: LocalFolderEntry[] = []
  let skippedCount = 0
  for (const file of Array.from(list)) {
    const parts = (file.webkitRelativePath || file.name).replace(/\\/g, '/').split('/').filter(Boolean)
    const rel = parts.length > 1 ? parts.slice(1).join('/') : file.name
    if (shouldIncludeEngineeringFile(rel, file.size)) {
      files.push({ relative: rel, file })
    } else {
      skippedCount++
    }
  }
  return { folderName, files, skippedCount }
}

interface LegacyFileSystemEntry {
  readonly isFile: boolean
  readonly isDirectory: boolean
  readonly name: string
}
interface LegacyFileEntry extends LegacyFileSystemEntry {
  file(success: (f: File) => void, error?: (err: unknown) => void): void
}
interface LegacyDirReader {
  readEntries(success: (entries: LegacyFileSystemEntry[]) => void, error?: (err: unknown) => void): void
}
interface LegacyDirEntry extends LegacyFileSystemEntry {
  createReader(): LegacyDirReader
}

function readAllEntries(reader: LegacyDirReader): Promise<LegacyFileSystemEntry[]> {
  return new Promise((resolve, reject) => {
    const all: LegacyFileSystemEntry[] = []
    const step = () => {
      reader.readEntries(batch => {
        if (batch.length === 0) resolve(all)
        else { all.push(...batch); step() }
      }, reject)
    }
    step()
  })
}

function readEntryFile(entry: LegacyFileEntry): Promise<File> {
  return new Promise((resolve, reject) => { entry.file(resolve, reject) })
}

async function walkEntry(
  entry: LegacyFileSystemEntry,
  prefix: string,
  out: LocalFolderEntry[],
  skipped: { n: number },
): Promise<void> {
  if (entry.name.startsWith('.') || entry.name.startsWith('~$')) {
    skipped.n++
    return
  }
  if (entry.isDirectory) {
    if (IGNORED_DIRS.has(entry.name.toLowerCase())) {
      skipped.n++
      return
    }
    const dir = entry as LegacyDirEntry
    const children = await readAllEntries(dir.createReader())
    const nextPrefix = prefix ? `${prefix}/${entry.name}` : entry.name
    for (const child of children) {
      await walkEntry(child, nextPrefix, out, skipped)
    }
    return
  }
  if (entry.isFile) {
    try {
      const file = await readEntryFile(entry as LegacyFileEntry)
      const rel = prefix ? `${prefix}/${file.name}` : file.name
      if (shouldIncludeEngineeringFile(rel, file.size)) out.push({ relative: rel, file })
      else skipped.n++
    } catch {
      skipped.n++
    }
  }
}

export async function collectDroppedFolderOrFiles(dt: DataTransfer): Promise<{
  isFolder: boolean
  folderName: string
  files: LocalFolderEntry[]
  skippedCount: number
}> {
  const items = Array.from(dt.items ?? [])
  const withEntry: LegacyFileSystemEntry[] = []
  for (const it of items) {
    const fn = (it as DataTransferItem & { webkitGetAsEntry?: () => unknown }).webkitGetAsEntry
    if (typeof fn !== 'function') continue
    const raw = fn.call(it)
    if (raw && typeof raw === 'object' && 'isDirectory' in raw && 'isFile' in raw && 'name' in raw) {
      withEntry.push(raw as LegacyFileSystemEntry)
    }
  }

  const hasDir = withEntry.some(e => e.isDirectory)
  if (!hasDir) {
    const rawFiles = Array.from(dt.files ?? [])
    return {
      isFolder: false,
      folderName: '',
      files: rawFiles.map(f => ({ relative: f.name, file: f })),
      skippedCount: 0,
    }
  }

  const out: LocalFolderEntry[] = []
  const skipped = { n: 0 }
  const firstDir = withEntry.find(e => e.isDirectory)
  const folderName = firstDir?.name || '本地资料夹'
  for (const entry of withEntry) {
    // Strip the single top-level folder name when exactly one root dir was dropped
    if (entry.isDirectory && withEntry.filter(e => e.isDirectory).length === 1 && withEntry.length === 1) {
      const children = await readAllEntries((entry as LegacyDirEntry).createReader())
      for (const child of children) {
        await walkEntry(child, '', out, skipped)
      }
    } else {
      await walkEntry(entry, '', out, skipped)
    }
  }
  return { isFolder: true, folderName, files: out, skippedCount: skipped.n }
}

function shouldTryGzip(relative: string): boolean {
  if (typeof CompressionStream !== 'function') return false
  const dot = relative.lastIndexOf('.')
  if (dot < 0) return false
  return COMPRESSIBLE_EXTS.has(relative.slice(dot).toLowerCase())
}

async function maybeGzipChunk(raw: Blob, relative: string): Promise<{ body: Blob; gzip: boolean }> {
  if (!shouldTryGzip(relative) || raw.size < 4096) return { body: raw, gzip: false }
  try {
    const stream = raw.stream().pipeThrough(new CompressionStream('gzip'))
    const gzBlob = await new Response(stream).blob()
    if (gzBlob.size > 0 && gzBlob.size < raw.size * 0.92) {
      return { body: gzBlob, gzip: true }
    }
  } catch {
    // Fall back to raw uncompressed chunk on any CompressionStream quirk
  }
  return { body: raw, gzip: false }
}

function sleep(ms: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    const timer = window.setTimeout(resolve, ms)
    const onAbort = () => { window.clearTimeout(timer); reject(new Error('同步已取消')) }
    signal.addEventListener('abort', onAbort, { once: true })
  })
}

export async function syncLocalFolder(opts: {
  target: SyncManifestTarget
  folderName: string
  entries: readonly LocalFolderEntry[]
  signal: AbortSignal
  onProgress: (p: FolderSyncProgress) => void
  uploader?: typeof api
}): Promise<FolderSyncResult> {
  const client = opts.uploader ?? api
  const entries = opts.entries
  const totalFiles = entries.length
  const totalBytes = entries.reduce((s, e) => s + e.file.size, 0)
  if (totalFiles === 0) throw new Error('未找到可同步的有效工程文件')

  let hashedFiles = 0
  const emit = (patch: Partial<FolderSyncProgress>) => {
    opts.onProgress({
      phase: 'hashing',
      folderName: opts.folderName,
      totalFiles,
      totalBytes,
      hashedFiles,
      casHits: 0,
      alreadyPresent: 0,
      savedBytes: 0,
      missingFiles: 0,
      uploadedFiles: 0,
      uploadedBytes: 0,
      missingBytes: 0,
      speedBytesPerSec: 0,
      ...patch,
    })
  }

  emit({ phase: 'hashing', currentFile: entries[0]?.file.name })
  const manifestFiles: { relative: string; size: number; sha256: string; file: File }[] = []
  for (const entry of entries) {
    if (opts.signal.aborted) throw new Error('同步已取消')
    emit({ phase: 'hashing', hashedFiles, currentFile: entry.relative })
    const sha256 = await sha256File(entry.file, opts.signal)
    manifestFiles.push({ relative: entry.relative, size: entry.file.size, sha256, file: entry.file })
    hashedFiles++
  }

  emit({ phase: 'negotiating', hashedFiles })
  const manifestRes = await client.syncWorkspaceManifest(
    {
      ...opts.target,
      files: manifestFiles.map(f => ({ relative: f.relative, size: f.size, sha256: f.sha256 })),
    },
    opts.signal,
  )

  const casHits = manifestRes.cas_hits
  const alreadyPresent = manifestRes.already_present
  const savedBytes = manifestRes.saved_bytes
  const mountedDir = manifestRes.mounted_dir

  if (manifestRes.missing.length === 0) {
    emit({
      phase: 'ready',
      hashedFiles,
      casHits,
      alreadyPresent,
      savedBytes,
      missingFiles: 0,
      uploadedFiles: 0,
      uploadedBytes: 0,
      missingBytes: 0,
      mountedDir,
    })
    return {
      mountedDir,
      totalFiles,
      totalBytes,
      casHits,
      alreadyPresent,
      savedBytes,
      uploadedBytes: 0,
    }
  }

  // Sort small drawings/specs first so critical files arrive earliest over slow VPN
  const byRel = new Map(manifestFiles.map(f => [f.relative, f]))
  const missingSorted = [...manifestRes.missing].sort((a, b) => a.size - b.size)
  const missingBytes = missingSorted.reduce((s, m) => s + m.size, 0)

  interface ChunkTask {
    relative: string
    sha256: string
    file: File
    chunkIndex: number
    totalChunks: number
    totalSize: number
    rawSize: number
    start: number
    end: number
  }

  const tasks: ChunkTask[] = []
  let resumedBytes = 0
  const remainingByFile = new Map<string, number>()

  for (const m of missingSorted) {
    const src = byRel.get(m.relative)
    if (!src) continue
    const totalChunks = Math.max(1, Math.ceil(m.size / UPLOAD_CHUNK_BYTES))
    const doneSet = new Set(m.received_chunks ?? [])
    let rem = 0
    for (let idx = 0; idx < totalChunks; idx++) {
      const start = idx * UPLOAD_CHUNK_BYTES
      const end = Math.min(start + UPLOAD_CHUNK_BYTES, m.size)
      if (doneSet.has(idx)) {
        resumedBytes += end - start
        continue
      }
      rem++
      tasks.push({
        relative: m.relative,
        sha256: m.sha256,
        file: src.file,
        chunkIndex: idx,
        totalChunks,
        totalSize: m.size,
        rawSize: end - start,
        start,
        end,
      })
    }
    remainingByFile.set(m.relative, rem)
  }

  let uploadedFiles = missingSorted.filter(m => (remainingByFile.get(m.relative) ?? 0) === 0).length
  let completedRawBytes = resumedBytes
  const inflightBytes = new Map<string, number>()
  const startedAt = Date.now()
  let cursor = 0

  const reportUpload = (currentFile?: string) => {
    let liveInflight = 0
    for (const v of inflightBytes.values()) liveInflight += v
    const totalDone = Math.min(missingBytes, completedRawBytes + liveInflight)
    const elapsedSec = Math.max(0.2, (Date.now() - startedAt) / 1000)
    const speedBytesPerSec = Math.max(0, (totalDone - resumedBytes) / elapsedSec)
    emit({
      phase: 'uploading',
      hashedFiles,
      casHits,
      alreadyPresent,
      savedBytes,
      missingFiles: missingSorted.length,
      uploadedFiles,
      uploadedBytes: totalDone,
      missingBytes,
      speedBytesPerSec,
      currentFile,
      mountedDir,
    })
  }

  reportUpload(tasks[0]?.relative)

  const worker = async () => {
    while (true) {
      if (opts.signal.aborted) throw new Error('同步已取消')
      const idx = cursor++
      if (idx >= tasks.length) return
      const task = tasks[idx]!
      const key = `${task.sha256}:${task.chunkIndex}`
      const slice = task.file.slice(task.start, task.end)
      const { body, gzip } = await maybeGzipChunk(slice, task.relative)

      let lastErr: unknown
      for (let attempt = 0; attempt < CHUNK_RETRIES; attempt++) {
        try {
          await client.uploadWorkspaceChunk(
            {
              ...opts.target,
              relative: task.relative,
              sha256: task.sha256,
              chunk_index: task.chunkIndex,
              total_chunks: task.totalChunks,
              total_size: task.totalSize,
              gzip,
            },
            body,
            opts.signal,
            loaded => {
              const frac = body.size > 0 ? Math.min(1, loaded / body.size) : 1
              inflightBytes.set(key, Math.round(frac * task.rawSize))
              reportUpload(task.relative)
            },
          )
          lastErr = undefined
          break
        } catch (err) {
          inflightBytes.delete(key)
          if (opts.signal.aborted) throw err
          lastErr = err
          if (attempt + 1 < CHUNK_RETRIES) {
            await sleep(500 * Math.pow(3, attempt), opts.signal)
          }
        }
      }
      inflightBytes.delete(key)
      if (lastErr !== undefined) throw lastErr

      completedRawBytes += task.rawSize
      const left = (remainingByFile.get(task.relative) ?? 1) - 1
      remainingByFile.set(task.relative, left)
      if (left <= 0) uploadedFiles++
      reportUpload(task.relative)
    }
  }

  const workers = Array.from({ length: Math.min(UPLOAD_CONCURRENCY, tasks.length) }, () => worker())
  await Promise.all(workers)

  emit({
    phase: 'ready',
    hashedFiles,
    casHits,
    alreadyPresent,
    savedBytes,
    missingFiles: missingSorted.length,
    uploadedFiles: missingSorted.length,
    uploadedBytes: missingBytes,
    missingBytes,
    speedBytesPerSec: 0,
    mountedDir,
  })
  return {
    mountedDir,
    totalFiles,
    totalBytes,
    casHits,
    alreadyPresent,
    savedBytes,
    uploadedBytes: missingBytes - resumedBytes,
  }
}

// --- Session-scoped background folder mount store (survives chat switches) ---

export interface ActiveFolderMount {
  readonly progress: FolderSyncProgress
  readonly promise: Promise<FolderSyncResult>
  readonly abort: () => void
  result?: FolderSyncResult | undefined
}

const mounts = new Map<string, ActiveFolderMount>()
const mountListeners = new Set<() => void>()

function emitMountChange() {
  for (const l of mountListeners) l()
}

export function subscribeFolderMounts(listener: () => void): () => void {
  mountListeners.add(listener)
  return () => { mountListeners.delete(listener) }
}

export function getFolderMount(key: string): FolderSyncProgress | undefined {
  return mounts.get(key)?.progress
}

export function startFolderMount(
  key: string,
  folderName: string,
  entries: readonly LocalFolderEntry[],
  resolveTarget: () => Promise<SyncManifestTarget>,
): void {
  const prev = mounts.get(key)
  prev?.abort()
  const controller = new AbortController()
  const totalBytes = entries.reduce((s, e) => s + e.file.size, 0)
  const initialProgress: FolderSyncProgress = {
    phase: 'scanning',
    folderName,
    totalFiles: entries.length,
    totalBytes,
    hashedFiles: 0,
    casHits: 0,
    alreadyPresent: 0,
    savedBytes: 0,
    missingFiles: 0,
    uploadedFiles: 0,
    uploadedBytes: 0,
    missingBytes: 0,
    speedBytesPerSec: 0,
  }

  const entry: ActiveFolderMount = {
    progress: initialProgress,
    abort: () => controller.abort(),
    promise: (async () => {
      const target = await resolveTarget()
      return syncLocalFolder({
        target,
        folderName,
        entries,
        signal: controller.signal,
        onProgress: p => {
          const cur = mounts.get(key)
          if (cur !== entry) return
          mounts.set(key, { ...entry, progress: p })
          emitMountChange()
        },
      })
    })(),
  }
  mounts.set(key, entry)
  emitMountChange()

  entry.promise.then(
    res => {
      const cur = mounts.get(key)
      if (cur === entry) {
        mounts.set(key, { ...entry, result: res, progress: { ...cur.progress, phase: 'ready', mountedDir: res.mountedDir } })
        emitMountChange()
      }
    },
    err => {
      const cur = mounts.get(key)
      if (cur === entry) {
        mounts.set(key, {
          ...entry,
          progress: { ...cur.progress, phase: 'error', error: err instanceof Error ? err.message : String(err) },
        })
        emitMountChange()
      }
    },
  )
}

export function clearFolderMount(key: string): void {
  const cur = mounts.get(key)
  if (!cur) return
  if (cur.progress.phase !== 'ready' && cur.progress.phase !== 'error') cur.abort()
  mounts.delete(key)
  emitMountChange()
}

export function migrateFolderMount(fromKey: string, toKey: string): void {
  if (fromKey === toKey) return
  const cur = mounts.get(fromKey)
  if (!cur) return
  mounts.delete(fromKey)
  mounts.set(toKey, cur)
  emitMountChange()
}

export async function waitFolderMountReady(key: string, signal?: AbortSignal): Promise<FolderSyncResult | undefined> {
  const cur = mounts.get(key)
  if (!cur) return undefined
  if (cur.result) return cur.result
  if (signal) {
    return Promise.race([
      cur.promise,
      new Promise<never>((_, reject) => {
        if (signal.aborted) reject(new Error('同步已取消'))
        signal.addEventListener('abort', () => reject(new Error('同步已取消')), { once: true })
      }),
    ])
  }
  return cur.promise
}

export function formatMountedFolderPrefix(res: FolderSyncResult): string {
  return `[已挂载本地工程资料目录: ${res.mountedDir}（共 ${res.totalFiles} 份有效文件，子目录层级已完整保留；请直接按此目录运行 Stage 0 解析）]\n`
}

export function useLocalFolderMount(key: string) {
  const progress = useSyncExternalStore(
    subscribeFolderMounts,
    () => getFolderMount(key),
    () => getFolderMount(key),
  )
  const remove = useCallback(() => { clearFolderMount(key) }, [key])
  return { progress, remove }
}

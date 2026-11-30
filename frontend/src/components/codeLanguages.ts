import { LanguageSupport, StreamLanguage, type StreamParser } from '@codemirror/language'

export interface CodeLanguageInfo {
  readonly id: string
  readonly label: string
  readonly load?: () => Promise<LanguageSupport>
}

async function legacy(loadParser: () => Promise<StreamParser<unknown>>): Promise<LanguageSupport> {
  const parser = await loadParser()
  return new LanguageSupport(StreamLanguage.define(parser))
}

const LOADERS: Readonly<Record<string, { label: string; load: () => Promise<LanguageSupport> }>> = {
  ts: {
    label: 'TypeScript',
    load: async () => (await import('@codemirror/lang-javascript')).javascript({ typescript: true }),
  },
  tsx: {
    label: 'TSX',
    load: async () => (await import('@codemirror/lang-javascript')).javascript({ typescript: true, jsx: true }),
  },
  js: {
    label: 'JavaScript',
    load: async () => (await import('@codemirror/lang-javascript')).javascript(),
  },
  jsx: {
    label: 'JSX',
    load: async () => (await import('@codemirror/lang-javascript')).javascript({ jsx: true }),
  },
  rust: {
    label: 'Rust',
    load: async () => (await import('@codemirror/lang-rust')).rust(),
  },
  go: {
    label: 'Go',
    load: async () => (await import('@codemirror/lang-go')).go(),
  },
  python: {
    label: 'Python',
    load: async () => (await import('@codemirror/lang-python')).python(),
  },
  java: {
    label: 'Java',
    load: async () => (await import('@codemirror/lang-java')).java(),
  },
  cpp: {
    label: 'C/C++',
    load: async () => (await import('@codemirror/lang-cpp')).cpp(),
  },
  json: {
    label: 'JSON',
    load: async () => (await import('@codemirror/lang-json')).json(),
  },
  html: {
    label: 'HTML',
    load: async () => (await import('@codemirror/lang-html')).html(),
  },
  css: {
    label: 'CSS',
    load: async () => (await import('@codemirror/lang-css')).css(),
  },
  sql: {
    label: 'SQL',
    load: async () => (await import('@codemirror/lang-sql')).sql(),
  },
  xml: {
    label: 'XML',
    load: async () => (await import('@codemirror/lang-xml')).xml(),
  },
  yaml: {
    label: 'YAML',
    load: async () => (await import('@codemirror/lang-yaml')).yaml(),
  },
  markdown: {
    label: 'Markdown',
    load: async () => (await import('@codemirror/lang-markdown')).markdown(),
  },
  php: {
    label: 'PHP',
    load: async () => (await import('@codemirror/lang-php')).php(),
  },
  shell: {
    label: 'Shell',
    load: () => legacy(async () => (await import('@codemirror/legacy-modes/mode/shell')).shell),
  },
  powershell: {
    label: 'PowerShell',
    load: () => legacy(async () => (await import('@codemirror/legacy-modes/mode/powershell')).powerShell),
  },
  toml: {
    label: 'TOML',
    load: () => legacy(async () => (await import('@codemirror/legacy-modes/mode/toml')).toml),
  },
  properties: {
    label: 'Config',
    load: () => legacy(async () => (await import('@codemirror/legacy-modes/mode/properties')).properties),
  },
  dockerfile: {
    label: 'Dockerfile',
    load: () => legacy(async () => (await import('@codemirror/legacy-modes/mode/dockerfile')).dockerFile),
  },
  lua: {
    label: 'Lua',
    load: () => legacy(async () => (await import('@codemirror/legacy-modes/mode/lua')).lua),
  },
  ruby: {
    label: 'Ruby',
    load: () => legacy(async () => (await import('@codemirror/legacy-modes/mode/ruby')).ruby),
  },
  csharp: {
    label: 'C#',
    load: () => legacy(async () => (await import('@codemirror/legacy-modes/mode/clike')).csharp),
  },
  kotlin: {
    label: 'Kotlin',
    load: () => legacy(async () => (await import('@codemirror/legacy-modes/mode/clike')).kotlin),
  },
  scala: {
    label: 'Scala',
    load: () => legacy(async () => (await import('@codemirror/legacy-modes/mode/clike')).scala),
  },
  swift: {
    label: 'Swift',
    load: () => legacy(async () => (await import('@codemirror/legacy-modes/mode/swift')).swift),
  },
  groovy: {
    label: 'Groovy',
    load: () => legacy(async () => (await import('@codemirror/legacy-modes/mode/groovy')).groovy),
  },
  r: {
    label: 'R',
    load: () => legacy(async () => (await import('@codemirror/legacy-modes/mode/r')).r),
  },
  diff: {
    label: 'Diff',
    load: () => legacy(async () => (await import('@codemirror/legacy-modes/mode/diff')).diff),
  },
  cmake: {
    label: 'CMake',
    load: () => legacy(async () => (await import('@codemirror/legacy-modes/mode/cmake')).cmake),
  },
  nginx: {
    label: 'Nginx',
    load: () => legacy(async () => (await import('@codemirror/legacy-modes/mode/nginx')).nginx),
  },
}

const EXT_TO_LANG: Readonly<Record<string, string>> = {
  ts: 'ts',
  mts: 'ts',
  cts: 'ts',
  tsx: 'tsx',
  js: 'js',
  mjs: 'js',
  cjs: 'js',
  jsx: 'jsx',
  rs: 'rust',
  go: 'go',
  py: 'python',
  pyw: 'python',
  pyi: 'python',
  java: 'java',
  c: 'cpp',
  h: 'cpp',
  cc: 'cpp',
  cpp: 'cpp',
  cxx: 'cpp',
  hh: 'cpp',
  hpp: 'cpp',
  hxx: 'cpp',
  json: 'json',
  jsonc: 'json',
  jsonl: 'json',
  ndjson: 'json',
  html: 'html',
  htm: 'html',
  xhtml: 'html',
  vue: 'html',
  svelte: 'html',
  astro: 'html',
  jsp: 'html',
  ftl: 'html',
  css: 'css',
  scss: 'css',
  sass: 'css',
  less: 'css',
  sql: 'sql',
  xml: 'xml',
  xsd: 'xml',
  xsl: 'xml',
  xslt: 'xml',
  svg: 'xml',
  yaml: 'yaml',
  yml: 'yaml',
  md: 'markdown',
  markdown: 'markdown',
  mdx: 'markdown',
  php: 'php',
  sh: 'shell',
  bash: 'shell',
  zsh: 'shell',
  fish: 'shell',
  ps1: 'powershell',
  toml: 'toml',
  ini: 'properties',
  cfg: 'properties',
  conf: 'properties',
  properties: 'properties',
  env: 'properties',
  editorconfig: 'properties',
  gitignore: 'properties',
  dockerignore: 'properties',
  gitattributes: 'properties',
  npmrc: 'properties',
  dockerfile: 'dockerfile',
  lua: 'lua',
  rb: 'ruby',
  rake: 'ruby',
  gemspec: 'ruby',
  gemfile: 'ruby',
  rakefile: 'ruby',
  cs: 'csharp',
  kt: 'kotlin',
  kts: 'kotlin',
  scala: 'scala',
  swift: 'swift',
  groovy: 'groovy',
  gradle: 'groovy',
  r: 'r',
  diff: 'diff',
  patch: 'diff',
  cmake: 'cmake',
}

export function resolveCodeLanguage(filename: string): CodeLanguageInfo {
  const base = filename.split(/[\\/]/u).pop() ?? filename
  const lower = base.toLowerCase()
  if (lower === 'dockerfile' || lower.startsWith('dockerfile.')) {
    return { id: 'dockerfile', ...LOADERS.dockerfile! }
  }
  if (lower === 'cmakelists.txt') {
    return { id: 'cmake', ...LOADERS.cmake! }
  }
  if (lower === 'makefile' || lower === 'gnumakefile') {
    return { id: 'shell', label: 'Makefile', load: LOADERS.shell!.load }
  }
  if (lower.startsWith('.env')) {
    return { id: 'properties', label: 'Env', load: LOADERS.properties!.load }
  }
  const dot = lower.lastIndexOf('.')
  const ext = dot > 0 ? lower.slice(dot + 1) : lower
  const langId = EXT_TO_LANG[ext]
  if (langId && LOADERS[langId]) {
    return { id: langId, ...LOADERS[langId]! }
  }
  return { id: 'plain', label: ext && ext !== lower ? ext.toUpperCase() : '纯文本' }
}

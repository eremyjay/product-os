export type RuntimeId = string
export type Capability = boolean | null

export interface Asset { location: string; role: string; size_bytes?: number | null; integrity?: { algorithm: string; value: string } | null; content_type?: string | null }
export interface Capabilities { text_generation?: Capability; embeddings?: Capability; streaming?: Capability; structured_output?: Capability; tool_calling?: Capability; cancellation?: Capability; extensions?: string[] }
export interface Requirements { webgpu?: boolean | null; execution_providers?: string[]; minimum_memory_bytes?: number | null; context_length?: number | null; browser_versions?: Record<string, string>; notes?: string | null }
export interface Variant { id: string; runtime: RuntimeId; format: string; assets: Asset[]; capabilities?: Capabilities; runtime_version?: string | null; requirements?: Requirements; options?: Record<string, unknown> }
export interface ModelManifest { schema_version: number; id: string; name: string; task: string; license?: string | null; source?: string | null; text?: { tokenizer?: Asset | null; chat_template?: string | null; default_system_prompt?: string | null } | null; capabilities?: Capabilities; variants: Variant[]; metadata?: Record<string, unknown> }

export type SupportStatus = 'supported' | 'unsupported' | 'unknown'
export interface SupportResult { status: SupportStatus; runtime: RuntimeId; variantId: string; reason?: string; warnings?: string[] }
export interface LoadProgress { phase: 'initializing' | 'downloading' | 'compiling' | 'ready'; progress?: number; message?: string; bytesLoaded?: number; bytesTotal?: number }
export interface GenerationRequest { messages: Array<{ role: 'system' | 'user' | 'assistant'; content: string }>; maxTokens?: number; temperature?: number; topP?: number; topK?: number; repetitionPenalty?: number; repetitionPenaltyContextLength?: number; requestId?: string; responseSchema?: Record<string, unknown> }
export type GenerationEvent = { type: 'token'; text: string } | { type: 'done'; text?: string } | { type: 'error'; message: string }
export interface AdapterOptions { onProgress?: (progress: LoadProgress) => void; signal?: AbortSignal }
export interface BrowserModelSession {
  readonly variantId: string
  generate(request: GenerationRequest, options?: { signal?: AbortSignal }): AsyncIterable<GenerationEvent>
  /** Run a non-generative task when supported by the runtime adapter. */
  run?(inputs: Record<string, unknown>): Promise<Record<string, unknown>>
  cancel(requestId?: string): Promise<void>
  dispose(): Promise<void>
}
export interface BrowserModelAdapter {
  readonly runtime: RuntimeId
  supports(manifest: ModelManifest, variant: Variant): Promise<SupportResult>
  load(manifest: ModelManifest, variant: Variant, options?: AdapterOptions): Promise<BrowserModelSession>
}

export function validateManifest(manifest: ModelManifest): string[] {
  const issues: string[] = []
  if (manifest.schema_version !== 1) issues.push('schema_version must be 1')
  if (!manifest.id?.trim()) issues.push('id must not be empty')
  if (!manifest.name?.trim()) issues.push('name must not be empty')
  if (!manifest.task?.trim()) issues.push('task must not be empty')
  if (!manifest.variants?.length) issues.push('variants must contain at least one runtime variant')
  const ids = new Set<string>()
  manifest.variants?.forEach((variant, index) => {
    const p = `variants[${index}]`
    if (!variant.id?.trim()) issues.push(`${p}.id must not be empty`)
    else if (ids.has(variant.id)) issues.push(`${p}.id must be unique`)
    ids.add(variant.id)
    if (!variant.runtime?.trim()) issues.push(`${p}.runtime must not be empty`)
    if (!variant.format?.trim()) issues.push(`${p}.format must not be empty`)
    if (!variant.assets?.length) issues.push(`${p}.assets must contain at least one asset`)
    variant.assets?.forEach((asset, assetIndex) => {
      if (!asset.location?.trim()) issues.push(`${p}.assets[${assetIndex}].location must not be empty`)
      else if (!isSafeAssetLocation(asset.location)) issues.push(`${p}.assets[${assetIndex}].location must be an http(s) URL or a safe package-relative path without credentials or parent-directory segments`)
      if (!asset.role?.trim()) issues.push(`${p}.assets[${assetIndex}].role must not be empty`)
      if (asset.integrity?.algorithm.toLowerCase() === 'sha256' && !/^[a-f\d]{64}$/i.test(asset.integrity.value)) issues.push(`${p}.assets[${assetIndex}].integrity.value must be a 64-character sha256 digest`)
    })
    if (variant.requirements?.webgpu === true && variant.requirements.execution_providers?.length && !variant.requirements.execution_providers.includes('webgpu')) issues.push(`${p}.requirements.execution_providers must include webgpu`)
  })
  return issues
}

/** Select a declared variant by runtime and client-reported providers; does not inspect hardware. */
export function selectVariant(manifest: ModelManifest, runtime: RuntimeId, availableProviders: string[]): Variant | undefined {
  return manifest.variants.find(variant => {
    if (variant.runtime !== runtime) return false
    if (variant.requirements?.webgpu === true && !availableProviders.includes('webgpu')) return false
    return !variant.requirements?.execution_providers?.length || variant.requirements.execution_providers.some(provider => availableProviders.includes(provider))
  })
}

function isSafeAssetLocation(input: string): boolean {
  const location = input.trim()
  if (/\s/.test(location)) return false
  if (location.includes('://')) {
    try {
      const url = new URL(location)
      if (!['http:', 'https:'].includes(url.protocol) || !url.hostname || url.username || url.password) return false
      const secretKeys = new Set(['token', 'access_token', 'api_key', 'signature', 'sig'])
      let containsSecret = false
      url.searchParams.forEach((_value, key) => { if (secretKeys.has(key.toLowerCase())) containsSecret = true })
      return !containsSecret
    } catch { return false }
  }
  return !location.includes(':') && !location.startsWith('//') && !location.includes('\\') && !location.split('/').includes('..')
}

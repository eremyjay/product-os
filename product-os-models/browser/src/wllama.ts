import type { AdapterOptions, BrowserModelAdapter, BrowserModelSession, GenerationEvent, GenerationRequest, ModelManifest, SupportResult, Variant } from './types.js'

export interface WllamaEngine {
  createChatCompletion(options: any): Promise<any>
  exit(): Promise<void>
}

export type WllamaEngineFactory = (options: {
  modelUrl: string
  runtimeOptions: Record<string, unknown>
  onProgress?: AdapterOptions['onProgress']
  signal?: AbortSignal
}) => Promise<WllamaEngine>

/** Wllama adapter for GGUF assets. Instantiate it inside a Worker. */
export class WllamaAdapter implements BrowserModelAdapter {
  readonly runtime = 'wllama'
  constructor(private readonly engineFactory: WllamaEngineFactory) {}

  async supports(_manifest: ModelManifest, variant: Variant): Promise<SupportResult> {
    const base = { runtime: this.runtime, variantId: variant.id }
    if (variant.runtime !== this.runtime || variant.format !== 'gguf') return { ...base, status: 'unsupported', reason: 'Wllama requires a GGUF variant.' }
    if (variant.requirements?.webgpu === true && (typeof navigator === 'undefined' || !('gpu' in navigator))) return { ...base, status: 'unsupported', reason: 'This GGUF variant requires WebGPU.' }
    if (variant.requirements?.execution_providers?.length && !variant.requirements.execution_providers.includes('webgpu')) return { ...base, status: 'unsupported', reason: 'This GGUF variant does not allow the WebGPU execution provider.' }
    return { ...base, status: 'supported' }
  }

  async load(manifest: ModelManifest, variant: Variant, options: AdapterOptions = {}): Promise<BrowserModelSession> {
    const support = await this.supports(manifest, variant)
    if (support.status !== 'supported') throw new Error(support.reason ?? 'GGUF model is not supported here.')
    const modelUrl = String(variant.options?.model_url ?? variant.assets.find(asset => asset.role === 'model-weights')?.location ?? '')
    if (!modelUrl) throw new Error('Wllama variant must declare a model_url or a model-weights asset.')
    options.onProgress?.({ phase: 'initializing', message: `Loading ${manifest.name}` })
    const engine = await this.engineFactory({ modelUrl, runtimeOptions: variant.options ?? {}, onProgress: options.onProgress, signal: options.signal })
    options.onProgress?.({ phase: 'ready', progress: 1 })
    return new WllamaSession(variant.id, engine)
  }
}

class WllamaSession implements BrowserModelSession {
  private activeController?: AbortController
  constructor(readonly variantId: string, private readonly engine: WllamaEngine) {}

  async *generate(request: GenerationRequest, options: { signal?: AbortSignal } = {}): AsyncIterable<GenerationEvent> {
    if (options.signal?.aborted) { yield { type: 'done' }; return }
    this.activeController = new AbortController()
    const abort = () => this.activeController?.abort()
    options.signal?.addEventListener('abort', abort, { once: true })
    try {
      const response = await this.engine.createChatCompletion({
        messages: request.messages,
        max_tokens: request.maxTokens ?? 128,
        temp: request.temperature ?? 0.2,
        top_k: 50,
        penalty_repeat: request.repetitionPenalty ?? 1.05,
        ...(request.repetitionPenaltyContextLength !== undefined ? { penalty_last_n: request.repetitionPenaltyContextLength } : {}),
        ...(request.responseSchema ? {
          response_format: {
            type: 'json_schema',
            json_schema: { name: 'response', schema: request.responseSchema, strict: true },
          },
        } : {}),
        abortSignal: this.activeController.signal,
        stream: true,
      })
      if (this.activeController.signal.aborted) { yield { type: 'done' }; return }
      let text = ''
      for await (const chunk of response) {
        const token = chunk.choices[0]?.delta.content
        if (token) {
          text += token
          yield { type: 'token', text: token }
        }
      }
      yield { type: 'done', text }
    } catch (error) {
      if (this.activeController.signal.aborted || options.signal?.aborted) yield { type: 'done' }
      else yield { type: 'error', message: error instanceof Error ? error.message : 'Wllama generation failed.' }
    } finally {
      options.signal?.removeEventListener('abort', abort)
      this.activeController = undefined
    }
  }

  async cancel(): Promise<void> { this.activeController?.abort() }
  async dispose(): Promise<void> { this.activeController?.abort(); this.activeController = undefined; await this.engine.exit() }
}

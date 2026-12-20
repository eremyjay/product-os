import type { AdapterOptions, BrowserModelAdapter, BrowserModelSession, GenerationEvent, GenerationRequest, ModelManifest, SupportResult, Variant } from './types.js'

export interface WebLLMEngine {
  chat: { completions: { create(args: Record<string, unknown>): Promise<AsyncIterable<{ choices?: Array<{ delta?: { content?: string }; finish_reason?: string }> }>> } }
  interruptGenerate?(): void
  unload?(): Promise<void>
}
export type WebLLMFactory = (worker: Worker, modelId: string, config: { initProgressCallback?: (report: { progress?: number; text?: string }) => void }) => Promise<WebLLMEngine>

/** WebLLM adapter. Pass a Worker whose entry installs WebLLM's EngineWorkerHandler. */
export class WebLLMAdapter implements BrowserModelAdapter {
  readonly runtime = 'webllm'
  constructor(private readonly workerFactory: () => Worker, private readonly engineFactory: WebLLMFactory) {}
  async supports(_manifest: ModelManifest, variant: Variant): Promise<SupportResult> {
    const base = { runtime: this.runtime, variantId: variant.id }
    if (variant.runtime !== this.runtime || variant.format !== 'mlc') return { ...base, status: 'unsupported', reason: 'WebLLM requires an MLC package variant.' }
    if (typeof navigator === 'undefined' || !('gpu' in navigator)) return { ...base, status: 'unsupported', reason: 'WebGPU is unavailable in this browser.' }
    try {
      const adapter = await (navigator as Navigator & { gpu: { requestAdapter(): Promise<{ features?: Set<string> } | null> } }).gpu.requestAdapter()
      if (!adapter) return { ...base, status: 'unsupported', reason: 'No compatible WebGPU adapter is available.' }
      if (variant.requirements?.execution_providers?.length && !variant.requirements.execution_providers.includes('webgpu')) return { ...base, status: 'unsupported', reason: 'This model variant does not allow the WebGPU execution provider.' }
      return { ...base, status: 'supported' }
    } catch (error) { return { ...base, status: 'unknown', reason: error instanceof Error ? error.message : 'WebGPU capability check failed.' } }
  }
  async load(manifest: ModelManifest, variant: Variant, options: AdapterOptions = {}): Promise<BrowserModelSession> {
    const support = await this.supports(manifest, variant)
    if (support.status !== 'supported') throw new Error(support.reason ?? 'WebLLM model is not supported here.')
    const modelId = String(variant.options?.model_id ?? '')
    if (!modelId) throw new Error('WebLLM variant must declare options.model_id.')
    const worker = this.workerFactory()
    try {
      const engine = await this.engineFactory(worker, modelId, { initProgressCallback: report => options.onProgress?.({ phase: report.progress === 1 ? 'ready' : 'downloading', progress: report.progress, message: report.text }) })
      return new WebLLMSession(variant.id, worker, engine)
    } catch (error) { worker.terminate(); throw error }
  }
}

class WebLLMSession implements BrowserModelSession {
  constructor(readonly variantId: string, private readonly worker: Worker, private readonly engine: WebLLMEngine) {}
  async *generate(request: GenerationRequest, options: { signal?: AbortSignal } = {}): AsyncIterable<GenerationEvent> {
    if (options.signal?.aborted) { yield { type: 'error', message: 'Generation cancelled.' }; return }
    const chunks = await this.engine.chat.completions.create({ messages: request.messages, stream: true, max_tokens: request.maxTokens ?? 128, temperature: request.temperature ?? 0.2 })
    let text = ''
    try {
      for await (const chunk of chunks) {
        if (options.signal?.aborted) { this.engine.interruptGenerate?.(); yield { type: 'done', text }; return }
        const token = chunk.choices?.[0]?.delta?.content
        if (token) { text += token; yield { type: 'token', text: token } }
      }
      yield { type: 'done', text }
    } catch (error) { yield { type: 'error', message: error instanceof Error ? error.message : 'WebLLM generation failed.' } }
  }
  async cancel(): Promise<void> { this.engine.interruptGenerate?.() }
  async dispose(): Promise<void> { await this.engine.unload?.(); this.worker.terminate() }
}

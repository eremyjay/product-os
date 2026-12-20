import type { AdapterOptions, BrowserModelAdapter, BrowserModelSession, GenerationEvent, GenerationRequest, ModelManifest, SupportResult, Variant } from './types.js'

export interface TransformersPipeline {
  (input: unknown, options?: Record<string, unknown>): Promise<unknown>
  tokenizer?: unknown
  createInterruptableStoppingCriteria?: () => { interrupt(): void }
  createStructuredOutputProcessor?: (schema: Record<string, unknown>) => unknown
}
export type TransformersPipelineFactory = (task: string, model: string, options: Record<string, unknown>) => Promise<TransformersPipeline>

/** Transformers.js adapter. Instantiate it inside a dedicated Worker for off-main-thread inference. */
export class TransformersJsAdapter implements BrowserModelAdapter {
  readonly runtime = 'transformers.js'
  constructor(private readonly pipelineFactory: TransformersPipelineFactory, private readonly device: 'webgpu' | 'wasm' = 'webgpu') {}
  async supports(_manifest: ModelManifest, variant: Variant): Promise<SupportResult> {
    const base = { runtime: this.runtime, variantId: variant.id }
    if (variant.runtime !== this.runtime || !variant.format.startsWith('transformers')) return { ...base, status: 'unsupported', reason: 'Variant is not a Transformers.js model package.' }
    if (variant.requirements?.webgpu === true && this.device !== 'webgpu') return { ...base, status: 'unsupported', reason: 'This model variant requires WebGPU.' }
    if (variant.requirements?.execution_providers?.length && !variant.requirements.execution_providers.includes(this.device)) return { ...base, status: 'unsupported', reason: `The variant does not support the ${this.device} execution provider.` }
    if (this.device === 'webgpu' && (typeof navigator === 'undefined' || !('gpu' in navigator))) return { ...base, status: 'unsupported', reason: 'WebGPU is unavailable; construct the adapter with the wasm backend to use CPU inference.' }
    return { ...base, status: 'supported', warnings: variant.capabilities?.streaming === true ? ['This adapter emits the completed response as one event; token streaming is not implemented for Transformers.js yet.'] : undefined }
  }
  async load(manifest: ModelManifest, variant: Variant, options: AdapterOptions = {}): Promise<BrowserModelSession> {
    const support = await this.supports(manifest, variant)
    if (support.status !== 'supported') throw new Error(support.reason ?? 'Transformers.js model is not supported here.')
    const model = String(variant.options?.model_id ?? manifest.source ?? '')
    const task = String(variant.options?.pipeline ?? manifest.task)
    if (!model) throw new Error('Transformers.js variant must declare options.model_id or a manifest source.')
    options.onProgress?.({ phase: 'initializing', message: `Loading ${model}` })
    const files = new Map<string, { loaded: number; total: number }>()
    const expectedModelBytes = variant.assets
      .filter(asset => asset.role === 'model-weights' && typeof asset.size_bytes === 'number')
      .reduce((sum, asset) => sum + (asset.size_bytes ?? 0), 0)
    let lastProgress = 0
    const pipeline = await this.pipelineFactory(task, model, {
      device: this.device,
      dtype: variant.options?.dtype ?? 'q4',
      signal: options.signal,
      progress_callback: (report: { status?: string; progress?: number; loaded?: number; total?: number; file?: string }) => {
        // Do not treat a per-file "ready" event as the whole pipeline being
        // ready. The model is only complete once pipelineFactory resolves.
        if (report.status === 'ready') return
        const file = report.file ?? '__unspecified_file__'
        const previous = files.get(file) ?? { loaded: 0, total: 0 }
        const total = Math.max(previous.total, Number.isFinite(report.total) ? report.total ?? 0 : 0)
        const reportedLoaded = Number.isFinite(report.loaded)
          ? report.loaded ?? 0
          : report.progress !== undefined && total > 0
            ? (report.progress > 1 ? report.progress / 100 : report.progress) * total
            : previous.loaded
        const loaded = Math.min(total || reportedLoaded, Math.max(previous.loaded, reportedLoaded))
        files.set(file, { loaded, total })
        const downloadedBytes = [...files.values()].reduce((sum, item) => sum + item.loaded, 0)
        const totalBytes = expectedModelBytes || [...files.values()].reduce((sum, item) => sum + item.total, 0)
        const estimatedProgress = totalBytes > 0
          ? downloadedBytes / totalBytes
          : report.progress === undefined ? 0 : report.progress > 1 ? report.progress / 100 : report.progress
        lastProgress = Math.max(lastProgress, Math.min(0.98, estimatedProgress))
        if (report.progress !== undefined || report.loaded !== undefined || report.status === 'progress' || report.status === 'done') {
          options.onProgress?.({
            phase: 'downloading',
            progress: lastProgress,
            bytesLoaded: Math.min(downloadedBytes, totalBytes || downloadedBytes),
            bytesTotal: totalBytes || undefined,
            message: report.file ?? report.status,
          })
        }
      },
    })
    options.onProgress?.({ phase: 'ready', progress: 1 })
    return new TransformersSession(variant.id, pipeline)
  }
}

class TransformersSession implements BrowserModelSession {
  private activeController?: AbortController
  constructor(readonly variantId: string, private readonly pipeline: TransformersPipeline) {}
  async *generate(request: GenerationRequest, options: { signal?: AbortSignal } = {}): AsyncIterable<GenerationEvent> {
    if (options.signal?.aborted) { yield { type: 'error', message: 'Generation cancelled.' }; return }
    let removeAbortListener: (() => void) | undefined
    try {
      this.activeController = new AbortController()
      const stoppingCriteria = this.pipeline.createInterruptableStoppingCriteria?.()
      const abort = () => {
        this.activeController?.abort()
        stoppingCriteria?.interrupt()
      }
      options.signal?.addEventListener('abort', abort, { once: true })
      removeAbortListener = () => options.signal?.removeEventListener('abort', abort)
      if (request.responseSchema && !this.pipeline.createStructuredOutputProcessor) {
        throw new Error('This Transformers.js pipeline cannot enforce the requested response schema.')
      }
      const structuredOutputProcessor = request.responseSchema
        ? this.pipeline.createStructuredOutputProcessor!(request.responseSchema)
        : undefined
      // Transformers.js text-generation pipelines accept chat messages and
      // apply the model's own chat template. Flattening them into role labels
      // bypasses that template and can produce poor or malformed responses.
      const result = await this.pipeline(request.messages, {
        max_new_tokens: request.maxTokens ?? 128,
        do_sample: (request.temperature ?? 0.2) > 0,
        temperature: request.temperature ?? 0.2,
        ...(request.topP === undefined ? {} : { top_p: request.topP }),
        ...(request.topK === undefined ? {} : { top_k: request.topK }),
        ...(structuredOutputProcessor ? { logits_processor: structuredOutputProcessor } : {}),
        ...(request.repetitionPenalty === undefined ? {} : { repetition_penalty: request.repetitionPenalty }),
        ...(stoppingCriteria ? { stopping_criteria: stoppingCriteria } : {}),
      })
      if (options.signal?.aborted) { yield { type: 'done' }; return }
      const output = Array.isArray(result) ? (result[0] as { generated_text?: unknown })?.generated_text : (result as { generated_text?: unknown })?.generated_text
      let text = ''
      if (typeof output === 'string') text = output.trim()
      else if (Array.isArray(output)) {
        const assistant = [...output].reverse().find(item => item && typeof item === 'object' && (item as { role?: unknown }).role === 'assistant') as { content?: unknown } | undefined
        text = typeof assistant?.content === 'string' ? assistant.content : ''
      }
      yield { type: 'token', text }
      yield { type: 'done', text }
    } catch (error) {
      if (options.signal?.aborted || this.activeController?.signal.aborted) yield { type: 'done' }
      else yield { type: 'error', message: error instanceof Error ? error.message : 'Transformers.js generation failed.' }
    } finally {
      removeAbortListener?.()
      this.activeController = undefined
    }
  }
  async cancel(): Promise<void> { this.activeController?.abort() }
  async dispose(): Promise<void> { this.activeController?.abort(); this.activeController = undefined /* Transformers.js exposes no stable pipeline dispose API. */ }
}

import type { AdapterOptions, BrowserModelAdapter, BrowserModelSession, GenerationEvent, GenerationRequest, ModelManifest, SupportResult, Variant } from './types.js'

export interface OrtTensorLike { data: ArrayLike<number>; dims: readonly number[]; type?: string }
export interface OrtInputValue { data: ArrayLike<number>; dims: number[]; type?: string }
export interface OrtSessionLike {
  inputNames: string[]
  outputNames: string[]
  run(inputs: Record<string, unknown>): Promise<Record<string, OrtTensorLike>>
  release?(): Promise<void>
}
export interface OrtRuntimeLike {
  InferenceSession: { create(model: string | ArrayBuffer, options?: Record<string, unknown>): Promise<OrtSessionLike> }
  Tensor?: new (type: string, data: ArrayLike<number>, dims: number[]) => unknown
}

/** Low-level ONNX Runtime Web adapter for graph/session tasks. Instantiate inside a Worker. */
export class OnnxRuntimeWebAdapter implements BrowserModelAdapter {
  readonly runtime = 'onnxruntime-web'
  constructor(private readonly ort: OrtRuntimeLike, private readonly provider: 'webgpu' | 'wasm' = 'webgpu') {}
  async supports(_manifest: ModelManifest, variant: Variant): Promise<SupportResult> {
    const base = { runtime: this.runtime, variantId: variant.id }
    if (variant.runtime !== this.runtime || variant.format !== 'onnx') return { ...base, status: 'unsupported', reason: 'ONNX Runtime Web requires an ONNX artifact variant.' }
    if (['chat', 'text-generation'].includes(_manifest.task)) return { ...base, status: 'unsupported', reason: 'This adapter handles ONNX graph inference; autoregressive text generation requires a model-specific generation driver.' }
    if (variant.requirements?.webgpu === true && this.provider !== 'webgpu') return { ...base, status: 'unsupported', reason: 'This model variant requires WebGPU.' }
    if (variant.requirements?.execution_providers?.length && !variant.requirements.execution_providers.includes(this.provider)) return { ...base, status: 'unsupported', reason: `The variant does not support the ${this.provider} execution provider.` }
    if (this.provider === 'webgpu' && (typeof navigator === 'undefined' || !('gpu' in navigator))) return { ...base, status: 'unsupported', reason: 'WebGPU is unavailable; use the wasm execution provider if the graph supports it.' }
    return { ...base, status: 'supported' }
  }
  async load(manifest: ModelManifest, variant: Variant, options: AdapterOptions = {}): Promise<BrowserModelSession> {
    const support = await this.supports(manifest, variant)
    if (support.status !== 'supported') throw new Error(support.reason ?? 'ONNX Runtime Web model is not supported here.')
    const weight = variant.assets.find(asset => asset.role === 'weights') ?? variant.assets[0]
    if (!weight) throw new Error('ONNX variant has no model asset.')
    options.onProgress?.({ phase: 'initializing', message: `Loading ${weight.location}` })
    const session = await this.ort.InferenceSession.create(weight.location, { executionProviders: [this.provider, ...(this.provider === 'webgpu' ? ['wasm'] : [])] })
    options.onProgress?.({ phase: 'ready', progress: 1 })
    return new OnnxSession(variant.id, session, this.ort)
  }
}

class OnnxSession implements BrowserModelSession {
  constructor(readonly variantId: string, private readonly session: OrtSessionLike, private readonly ort: OrtRuntimeLike) {}
  async run(inputs: Record<string, unknown>): Promise<Record<string, unknown>> {
    const ortInputs = Object.fromEntries(Object.entries(inputs).map(([name, value]) => {
      if (value && typeof value === 'object' && 'data' in value && 'dims' in value) {
        const tensor = value as OrtInputValue
        return [name, this.ort.Tensor ? new this.ort.Tensor(tensor.type ?? 'float32', tensor.data, tensor.dims) : value]
      }
      return [name, value]
    }))
    const outputs = await this.session.run(ortInputs)
    return Object.fromEntries(Object.entries(outputs).map(([name, tensor]) => [name, { data: Array.from(tensor.data), dims: [...tensor.dims], type: tensor.type }]))
  }
  async *generate(_request: GenerationRequest): AsyncIterable<GenerationEvent> {
    yield { type: 'error', message: 'Generic ONNX graphs do not define text generation. Provide a model-specific autoregressive generation driver or use Transformers.js.' }
  }
  async cancel(): Promise<void> { throw new Error('ONNX Runtime Web session cancellation is not supported by this adapter.') }
  async dispose(): Promise<void> { await this.session.release?.() }
}

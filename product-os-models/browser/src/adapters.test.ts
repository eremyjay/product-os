import { describe, expect, it } from 'vitest'
import { OnnxRuntimeWebAdapter, type OrtRuntimeLike } from './onnxruntime.js'
import { TransformersJsAdapter } from './transformers.js'
import type { ModelManifest, Variant } from './types.js'

const manifest: ModelManifest = { schema_version: 1, id: 'demo', name: 'Demo', task: 'text-generation', variants: [] }

describe('runtime adapters', () => {
  it('runs Transformers.js generation through the shared session interface', async () => {
    const adapter = new TransformersJsAdapter(async () => async () => [{ generated_text: [{ role: 'user', content: 'hello' }, { role: 'assistant', content: 'welcome' }] }], 'wasm')
    const variant: Variant = { id: 'tf-demo', runtime: 'transformers.js', format: 'transformers-onnx', assets: [{ location: 'model-id', role: 'model' }], options: { model_id: 'demo/model', pipeline: 'text-generation' } }
    manifest.variants = [variant]
    const support = await adapter.supports(manifest, variant)
    expect(support.status).toBe('supported')
    const session = await adapter.load(manifest, variant)
    const events = []
    for await (const event of session.generate({ messages: [{ role: 'user', content: 'hello' }] })) events.push(event)
    expect(events).toEqual([{ type: 'token', text: 'welcome' }, { type: 'done', text: 'welcome' }])
  })

  it('loads and runs a generic ONNX graph without claiming it can generate text', async () => {
    const fakeRuntime: OrtRuntimeLike = {
      InferenceSession: { create: async () => ({ inputNames: ['input'], outputNames: ['score'], run: async () => ({ score: { data: [0.2, 0.8], dims: [1, 2], type: 'float32' } }) }) },
    }
    const adapter = new OnnxRuntimeWebAdapter(fakeRuntime, 'wasm')
    const variant: Variant = { id: 'ort-demo', runtime: 'onnxruntime-web', format: 'onnx', assets: [{ location: './model.onnx', role: 'weights' }] }
    const chatManifest = { ...manifest, task: 'chat' }
    expect((await adapter.supports(chatManifest, variant)).status).toBe('unsupported')
    const classificationManifest = { ...manifest, task: 'classification' }
    const session = await adapter.load(classificationManifest, variant)
    expect(await session.run?.({ input: [1] })).toEqual({ score: { data: [0.2, 0.8], dims: [1, 2], type: 'float32' } })
    const events = []
    for await (const event of session.generate({ messages: [{ role: 'user', content: 'hello' }] })) events.push(event)
    expect(events[0]).toMatchObject({ type: 'error', message: expect.stringContaining('Generic ONNX graphs') })
    await session.dispose()
  })
})

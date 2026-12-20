import { afterEach, describe, expect, it, vi } from 'vitest'
import { WebLLMAdapter, type WebLLMEngine } from './webllm.js'
import type { ModelManifest, Variant } from './types.js'

describe('WebLLM worker adapter', () => {
  afterEach(() => vi.unstubAllGlobals())
  it('loads through the supplied worker, streams text, interrupts, and releases resources', async () => {
    vi.stubGlobal('navigator', { gpu: { requestAdapter: async () => ({}) } })
    const worker = { terminate: vi.fn() } as unknown as Worker
    const stream = (async function* () {
      yield { choices: [{ delta: { content: 'hello' } }] }
      yield { choices: [{ delta: { content: ' world' } }] }
    })()
    const engine: WebLLMEngine = {
      chat: { completions: { create: async () => stream } },
      interruptGenerate: vi.fn(),
      unload: vi.fn(),
    }
    const adapter = new WebLLMAdapter(() => worker, async () => engine)
    const variant: Variant = { id: 'smol', runtime: 'webllm', format: 'mlc', assets: [{ location: 'model', role: 'weights' }], options: { model_id: 'SmolLM' }, requirements: { webgpu: true, execution_providers: ['webgpu'] } }
    const manifest: ModelManifest = { schema_version: 1, id: 'smol', name: 'Smol', task: 'chat', variants: [variant] }
    expect((await adapter.supports(manifest, variant)).status).toBe('supported')
    const session = await adapter.load(manifest, variant)
    const events = []
    for await (const event of session.generate({ messages: [{ role: 'user', content: 'hi' }] })) events.push(event)
    expect(events).toEqual([{ type: 'token', text: 'hello' }, { type: 'token', text: ' world' }, { type: 'done', text: 'hello world' }])
    await session.cancel()
    expect(engine.interruptGenerate).toHaveBeenCalled()
    await session.dispose()
    expect(engine.unload).toHaveBeenCalled()
    expect(worker.terminate).toHaveBeenCalled()
  })
})

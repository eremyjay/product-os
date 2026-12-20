import { describe, expect, it, vi } from 'vitest'
import { installBrowserModelWorker, WorkerBrowserModelAdapter } from './worker.js'
import type { BrowserModelAdapter, BrowserModelSession, ModelManifest, Variant } from './types.js'

class LocalWorker {
  private clientListeners = new Set<(event: MessageEvent) => void>()
  private hostListener?: (event: MessageEvent<any>) => void
  terminated = false
  scope = {
    postMessage: (message: unknown) => queueMicrotask(() => this.clientListeners.forEach(listener => listener(new MessageEvent('message', { data: message })))),
    addEventListener: (_type: 'message', listener: (event: MessageEvent<any>) => void) => { this.hostListener = listener },
  }
  postMessage(message: unknown): void { queueMicrotask(() => this.hostListener?.(new MessageEvent('message', { data: message }))) }
  addEventListener(_type: string, listener: EventListener): void { this.clientListeners.add(listener as (event: MessageEvent) => void) }
  removeEventListener(_type: string, listener: EventListener): void { this.clientListeners.delete(listener as (event: MessageEvent) => void) }
  terminate(): void { this.terminated = true }
}

describe('worker adapter bridge', () => {
  it('proxies support, progress, generation, cancellation, and disposal', async () => {
    const worker = new LocalWorker()
    const cancel = vi.fn(), dispose = vi.fn()
    const runtimeAdapter: BrowserModelAdapter = {
      runtime: 'test-runtime',
      supports: async (_manifest, variant) => ({ runtime: 'test-runtime', variantId: variant.id, status: 'supported' }),
      load: async (manifest, variant, options): Promise<BrowserModelSession> => {
        options?.onProgress?.({ phase: 'ready', progress: 1 })
        return {
          variantId: variant.id,
          async *generate() { yield { type: 'token', text: manifest.name }; yield { type: 'done' } },
          cancel,
          dispose,
        }
      },
    }
    installBrowserModelWorker(worker.scope, runtimeAdapter)
    const adapter = new WorkerBrowserModelAdapter('test-runtime', worker)
    const variant: Variant = { id: 'test-variant', runtime: 'test-runtime', format: 'test', assets: [{ location: './model', role: 'weights' }] }
    const manifest: ModelManifest = { schema_version: 1, id: 'test', name: 'hello', task: 'chat', variants: [variant] }
    expect((await adapter.supports(manifest, variant)).status).toBe('supported')
    const progress: unknown[] = []
    const session = await adapter.load(manifest, variant, { onProgress: value => progress.push(value) })
    expect(progress).toEqual([{ phase: 'ready', progress: 1 }])
    const events = []
    for await (const event of session.generate({ messages: [{ role: 'user', content: 'Hi' }] })) events.push(event)
    expect(events).toEqual([{ type: 'token', text: 'hello' }, { type: 'done' }])
    await session.cancel()
    await session.dispose()
    expect(cancel).toHaveBeenCalled()
    expect(dispose).toHaveBeenCalled()
    await adapter.close()
    expect(worker.terminated).toBe(true)
  })
})

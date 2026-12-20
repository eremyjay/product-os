import type { AdapterOptions, BrowserModelAdapter, BrowserModelSession, GenerationEvent, GenerationRequest, ModelManifest, SupportResult, Variant } from './types.js'

type WorkerMessage = { id: string; type: string; sessionId?: string; payload?: any }
type WorkerReply = { id: string; type: 'reply' | 'progress' | 'stream-event' | 'stream-end'; value?: any; error?: string; sessionId?: string }
type WorkerLike = Pick<Worker, 'postMessage' | 'addEventListener' | 'removeEventListener' | 'terminate'>
type WorkerScopeLike = { postMessage(message: unknown): void; addEventListener(type: 'message', listener: (event: MessageEvent<WorkerMessage>) => void): void }

/** Install a runtime adapter inside a DedicatedWorkerGlobalScope. */
export function installBrowserModelWorker(scope: WorkerScopeLike, adapter: BrowserModelAdapter): void {
  const sessions = new Map<string, BrowserModelSession>()
  scope.addEventListener('message', event => {
    const message = event.data
    void (async () => {
      const reply = (value?: unknown) => scope.postMessage({ id: message.id, type: 'reply', value } satisfies WorkerReply)
      try {
        if (message.type === 'supports') {
          reply(await adapter.supports(message.payload.manifest, message.payload.variant))
        } else if (message.type === 'load') {
          const sessionId = crypto.randomUUID()
          const options: AdapterOptions = { onProgress: progress => scope.postMessage({ id: message.id, type: 'progress', value: progress } satisfies WorkerReply) }
          sessions.set(sessionId, await adapter.load(message.payload.manifest, message.payload.variant, options))
          reply({ sessionId })
        } else if (message.type === 'generate') {
          const session = sessions.get(message.sessionId ?? '')
          if (!session) throw new Error('Model session is unavailable.')
          for await (const result of session.generate(message.payload.request)) {
            scope.postMessage({ id: message.id, type: 'stream-event', value: result } satisfies WorkerReply)
          }
          scope.postMessage({ id: message.id, type: 'stream-end' } satisfies WorkerReply)
        } else if (message.type === 'cancel') {
          const session = sessions.get(message.sessionId ?? '')
          await session?.cancel(message.payload?.requestId)
          reply()
        } else if (message.type === 'dispose') {
          const session = sessions.get(message.sessionId ?? '')
          sessions.delete(message.sessionId ?? '')
          await session?.dispose()
          reply()
        } else throw new Error(`Unknown browser model worker request: ${message.type}`)
      } catch (error) {
        if (message.type === 'generate') {
          scope.postMessage({ id: message.id, type: 'stream-event', value: { type: 'error', message: error instanceof Error ? error.message : 'Worker inference failed.' } satisfies GenerationEvent } satisfies WorkerReply)
          scope.postMessage({ id: message.id, type: 'stream-end' } satisfies WorkerReply)
        } else {
          scope.postMessage({ id: message.id, type: 'reply', error: error instanceof Error ? error.message : 'Browser model worker failed.' } satisfies WorkerReply)
        }
      }
    })()
  })
}

/** Main-thread proxy for a runtime adapter hosted in a dedicated worker. */
export class WorkerBrowserModelAdapter implements BrowserModelAdapter {
  private pending = new Map<string, { resolve(value: any): void; reject(error: Error): void; onProgress?: AdapterOptions['onProgress'] }>()
  private streams = new Map<string, AsyncQueue<GenerationEvent>>()
  private onMessage = (event: MessageEvent<WorkerReply>) => {
    const message = event.data
    if (message.type === 'progress') { this.pending.get(message.id)?.onProgress?.(message.value); return }
    if (message.type === 'stream-event') { this.streams.get(message.id)?.push(message.value); return }
    if (message.type === 'stream-end') { this.streams.get(message.id)?.close(); return }
    const pending = this.pending.get(message.id)
    if (!pending) return
    this.pending.delete(message.id)
    if (message.error) pending.reject(new Error(message.error))
    else pending.resolve(message.value)
  }

  constructor(readonly runtime: string, private readonly worker: WorkerLike) {
    worker.addEventListener('message', this.onMessage as EventListener)
  }

  async supports(manifest: ModelManifest, variant: Variant): Promise<SupportResult> {
    if (variant.runtime !== this.runtime) return { runtime: this.runtime, variantId: variant.id, status: 'unsupported', reason: `This worker hosts ${this.runtime}, not ${variant.runtime}.` }
    return this.call('supports', { manifest, variant })
  }

  async load(manifest: ModelManifest, variant: Variant, options: AdapterOptions = {}): Promise<BrowserModelSession> {
    const result = await this.call('load', { manifest, variant }, options.onProgress)
    return new RemoteBrowserModelSession(variant.id, result.sessionId, this)
  }

  request(type: string, payload?: unknown, sessionId?: string): Promise<any> {
    const id = crypto.randomUUID()
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject })
      this.worker.postMessage({ id, type, sessionId, payload } satisfies WorkerMessage)
    })
  }

  async *generate(sessionId: string, request: GenerationRequest, signal?: AbortSignal): AsyncIterable<GenerationEvent> {
    const id = crypto.randomUUID()
    const queue = new AsyncQueue<GenerationEvent>()
    this.streams.set(id, queue)
    const abort = () => { void this.request('cancel', { requestId: id }, sessionId) }
    signal?.addEventListener('abort', abort, { once: true })
    this.worker.postMessage({ id, type: 'generate', sessionId, payload: { request } } satisfies WorkerMessage)
    try { for await (const event of queue) yield event }
    finally { signal?.removeEventListener('abort', abort); this.streams.delete(id) }
  }

  private call(type: string, payload: unknown, onProgress?: AdapterOptions['onProgress']): Promise<any> {
    const id = crypto.randomUUID()
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject, onProgress })
      this.worker.postMessage({ id, type, payload } satisfies WorkerMessage)
    })
  }

  async close(): Promise<void> {
    this.worker.removeEventListener('message', this.onMessage as EventListener)
    for (const pending of this.pending.values()) pending.reject(new Error('Browser model worker was closed.'))
    this.pending.clear()
    for (const queue of this.streams.values()) queue.close()
    this.streams.clear()
    this.worker.terminate()
  }
}

class RemoteBrowserModelSession implements BrowserModelSession {
  constructor(readonly variantId: string, private readonly sessionId: string, private readonly adapter: WorkerBrowserModelAdapter) {}
  generate(request: GenerationRequest, options: { signal?: AbortSignal } = {}): AsyncIterable<GenerationEvent> {
    return this.adapter.generate(this.sessionId, request, options.signal)
  }
  async cancel(requestId?: string): Promise<void> { await this.adapter.request('cancel', { requestId }, this.sessionId) }
  async dispose(): Promise<void> { await this.adapter.request('dispose', undefined, this.sessionId) }
}

class AsyncQueue<T> implements AsyncIterable<T> {
  private values: T[] = []
  private waiters: Array<(result: IteratorResult<T>) => void> = []
  private ended = false
  push(value: T): void {
    const waiter = this.waiters.shift()
    if (waiter) waiter({ value, done: false })
    else this.values.push(value)
  }
  close(): void {
    this.ended = true
    while (this.waiters.length) this.waiters.shift()!({ value: undefined, done: true })
  }
  [Symbol.asyncIterator](): AsyncIterator<T> {
    return { next: () => {
      if (this.values.length) return Promise.resolve({ value: this.values.shift()!, done: false })
      if (this.ended) return Promise.resolve({ value: undefined, done: true })
      return new Promise(resolve => this.waiters.push(resolve))
    } }
  }
}

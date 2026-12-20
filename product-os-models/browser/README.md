# `@product-os/models-web`

Browser adapter interfaces and runtime adapters for manifests produced by `product-os-models`' optional `web` feature. The package does not install or bundle any inference runtime; add only the peer dependency and adapter your application uses.

```sh
npm install @product-os/models-web @mlc-ai/web-llm
```

## Worker-backed WebLLM

Create the runtime worker in the consumer's app so its bundler can package WebLLM and its WebAssembly/WebGPU support correctly:

```ts
// webllm.worker.ts
import { WebWorkerMLCEngineHandler } from '@mlc-ai/web-llm'
const handler = new WebWorkerMLCEngineHandler()
self.onmessage = handler.onmessage.bind(handler)
```

Use `CreateWebWorkerMLCEngine` from `@mlc-ai/web-llm` or `WebLLMAdapter` with a worker factory and engine factory. Load only after user intent, report initialization/download progress, and dispose the engine and worker when the app no longer needs it.

## Other adapters

- `TransformersJsAdapter` wraps a task pipeline factory. Instantiate it in a module worker, select `webgpu` or `wasm`, and provide a compatible Transformers.js model variant.
- `OnnxRuntimeWebAdapter` wraps ONNX Runtime Web sessions for graph tasks. It exposes `session.run(inputs)`; generic ONNX graphs do not define chat generation. Text generation needs a model-specific autoregressive driver or the Transformers.js adapter.
- `WllamaAdapter` wraps GGUF chat models through an injected Wllama engine factory. Instantiate Wllama inside a dedicated worker, bundle its `wllama.wasm` asset with the app, and use its model manager/cache for persistent browser storage. GGUF is an inference-runtime artifact, not a Transformers.js or WebLLM model package.

All adapters expose the same manifest, compatibility result, generation events, cancellation, and disposal concepts. `GenerationRequest.responseSchema` carries a runtime-neutral JSON Schema for constrained output when the selected runtime supports it; Wllama maps it to llama.cpp's `response_format: json_schema`. Constrained decoding enforces response shape, not semantic quality or factuality. Use `WorkerBrowserModelAdapter` on the main thread and call `installBrowserModelWorker` in a module worker to host Transformers.js or ONNX Runtime Web off the UI thread. WebLLM can instead use its own `CreateWebWorkerMLCEngine` protocol. Unsupported runtime behavior is reported explicitly. `validateManifest` is a lightweight structural check; Rust's `validate_manifest` function additionally reports field-path errors and schema-version support.

## Development

```sh
npm install
npm run build
npm test
```

## License

Licensed under the Apache License 2.0. See [`LICENSE`](./LICENSE).

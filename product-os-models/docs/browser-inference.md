# Browser inference integration

`product_os_models::web` defines a stable JSON contract for describing models that browser applications can load. It deliberately has no WebGPU, WebAssembly, browser, or JavaScript runtime dependency. Add `web` to the Cargo features when producing or validating model manifests.

For a consumer that runs browser models, pair `web` with one or more runtime features: `web-webllm`, `web-transformers-js`, `web-onnxruntime-web`, or `web-wllama`. Each runtime feature includes `web`. `validate_manifest` checks the runtime-neutral manifest structure; `validate_manifest_for_enabled_runtimes` also checks that every declared backend is enabled in the crate build. These Cargo features do not bundle JavaScript runtimes. The browser application must include its own matching runtime package.

## Manifest and runtime variants

One logical model may have multiple `variants`. Each variant selects one `runtime`, `format`, artifact list, capabilities, and execution requirements. A WebLLM MLC package is not interchangeable with an ONNX graph or a Transformers.js model repository. Unknown runtime IDs are preserved as strings for forward compatibility; consumers should return an explicit unsupported-runtime result when no adapter is registered.

The manifest schema version is independent of the Rust crate version. Additive fields should be optional/defaulted. Introduce a new schema version for incompatible JSON changes. Do not put credentials, signed URLs, or user data into checked-in model manifests.

## Runtime adapters

The companion TypeScript package in `browser/` defines a common adapter/session contract. Applications select an adapter by its runtime ID and pass the selected manifest variant. An adapter can report `supported`, `unsupported`, or `unknown`; it must not claim support solely because WebGPU exists. It also owns model loading, runtime-specific execution, progress, generation events, cancellation, and disposal.

The WebLLM adapter uses WebLLM's worker-backed engine API. The app supplies a module Worker created from a worker entry that imports WebLLM's engine handler. Model downloads can be large: load only after a user asks to use local suggestions, show progress/size, and let the user cancel. Transformers.js and ONNX Runtime Web adapters should run inside a worker as well; the app can provide a worker factory or use the package's worker entry. Keep worker construction and teardown behind the adapter boundary.

### Runtime distinctions

- **WebLLM:** chat-focused MLC packages, with a worker engine and streaming chat completions. The `model_id` option identifies a prebuilt or configured MLC package.
- **Transformers.js:** task/pipeline-oriented, supports several browser execution options; artifacts must be in a Transformers.js-compatible layout. The adapter controls the pipeline and backend.
- **ONNX Runtime Web:** lower-level graph/session runtime. A variant must declare graph IO and any tokenizer/generation strategy needed for text generation. Generic ONNX graphs do not automatically implement autoregressive LLM generation. WebGPU has operator/provider constraints; WASM is an alternative for supported graphs.

## Common JavaScript contract

The TypeScript contract models runtime capabilities as optional and reports absent features rather than pretending all runtimes have the same behavior. The adapter surface contains `supports`, `load`, and a session with `generate`, `cancel`, and `dispose`. Load and generation can report progress/events. Runtime-specific options stay in the manifest variant's `options` map and in a typed adapter extension.

## Choosing a model

Choose a model whose license, task support, runtime format, memory use, and download size fit the application. Treat generated output as untrusted input: validate it in the application and require user confirmation before saving or performing actions. Provide a non-model path for browsers or devices that cannot run the selected runtime.

For broader consumer apps, validate the same manifest contract with each runtime's own package format and keep the runtime adapters separately optional. A tiny model's lower download and memory footprint does not guarantee good latency on every device; measure load time and generation speed on the target browser/device matrix.

## Hosting

- Host model assets outside the application JS bundle. Serve cross-origin assets with appropriate CORS headers; configure immutable caching for versioned artifacts.
- Use range requests when the hosting provider/runtime benefits from them, and test them against the exact model host.
- Report download progress and approximate size before first load. Keep cache location and cache-clearing behavior understandable to users.
- Cache the small manifest separately from large files and pin artifact revisions/checksums for production.
- Avoid runtime CDN imports in production builds; package and pin the runtime dependency with the application.

## Compatibility and safety

Local inference keeps prompts on the device only if the consuming adapter does not send them elsewhere. The web page's other scripts can still access in-memory prompt content. Do not use the generated suggestions as automatic writes: ask the user to select tasks and validate/deduplicate them before saving. Provide a useful non-model path where WebGPU or the runtime is unavailable.

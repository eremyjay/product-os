# Product OS : Models

[![Crates.io](https://img.shields.io/crates/v/product-os-models)](https://crates.io/crates/product-os-models)
[![Documentation](https://docs.rs/product-os-models/badge.svg)](https://docs.rs/product-os-models)
[![Rust 1.94+](https://img.shields.io/badge/rust-1.94%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-models)

Unified ML platform library: LLM inference, classical ML, deep learning training, and custom model building

## Feature Flags

- `default`: Enables `std`, `llm`, and `llm-api` features
- `std`: Standard library support
- `llm`: Local model execution with Candle (GGUF, GGML, SafeTensors)
- `llm-api`: API-based backends (Ollama, vLLM, SGLang, MAX)
- `web`: runtime-neutral browser model manifests and validation (no browser runtime dependency)
- `llm-ollama`, `llm-vllm`, `llm-sglang`, `llm-max`: Individual API backends
- `llm-cli`: Subprocess CLI backends (shared infrastructure)
- `llm-codex-cli`, `llm-claude-cli`, `llm-cursor-cli`: Codex, Claude Code, and Cursor agent CLIs
- `burn-backend`: Burn framework with Candle backend for inference
- `metal`: Apple Metal acceleration
- `accelerate`: Apple Accelerate framework
- `cuda`: NVIDIA CUDA acceleration
- Remote Hugging Face and URL model downloads are disabled until their clients can use the restricted hybrid-quantum TLS provider; local model loading remains available.
- `classical`: Classical ML algorithms
- `data`: Data loading and schema inference
- `preprocessing`: Feature engineering pipelines
- `dl-core`, `dl-mlp`, `dl-cnn`, `dl-rnn`, `dl-transformer`: Deep learning modules
- `experiments`: Experiment tracking
- `tuning`: Hyperparameter optimisation
- `custom-graph`: Custom computational graph builder
- `inference`, `onnx`: Inference runtime and ONNX support
- `tts`: Generic local TTS dispatcher module
- `tts-kokoro`: Kokoro embedded ONNX backend integration
- `tts-kokoro-embedded`: Kokoro embedded ONNX backend integration with local phonemization
- `tts-sherpa`: Sherpa-ONNX backend integration
- `tts-xtts`: XTTS v2 backend integration
- `tts-rhvoice`: RHVoice backend integration
- `interpretability`: Model explainability
- `eda`: Exploratory data analysis
- `ml-full`: All ML toolkit modules (no LLM)
- `all`: Everything (ML + LLM + all API backends)


## Installation

```toml
[dependencies]
product-os-models = "0.0.15"
```

Pin the version to match the crate `Cargo.toml` when using path or git dependencies.

## Documentation

Full API documentation is available at [docs.rs/product-os-models](https://docs.rs/product-os-models).


## Overview

Product OS : Models is a unified ML platform library providing LLM inference, classical ML, deep learning training, and custom model building — all behind feature flags for minimal dependency footprint.

Product OS : Models provides capabilities and tooling for running different models, including natural language models, classical machine learning, and deep learning architectures.


## Installation

Use the Rust crate package manager [cargo](https://www.rust-lang.org/tools/install) to install Product OS : Models.

```bash
cargo add product-os-models
```

or add Product OS : Models to your cargo.toml ```[dependencies]``` section.

```toml
product-os-models = { version = "0.0.15", features = [], default-features = true, optional = false }
```

## Features

The crate provides the following model APIs.

### LLM Inference
- Local model execution using SafeTensors, GGUF, or Burn with Candle backend
- Remote model execution via Ollama, vLLM, SGLang, and MAX (Module Max)
- CLI subprocess backends: Codex (`llm-codex-cli`), Claude Code (`llm-claude-cli`), Cursor agent (`llm-cursor-cli`)
- Token counter specific to models with a transformer-based approach
- Specific support for Qwen, Phi, and Llama models
- Streaming support for all API-based implementations

### ML Toolkit
- Classical ML: linear regression, logistic regression, SVM, decision trees, random forests, k-means, DBSCAN, KNN, PCA, and more
- Deep learning: MLP, CNN (Simple, VGG, ResNet), RNN (Vanilla, LSTM, GRU), and Transformer (text classifier, ViT)
- Data loading, schema inference, and preprocessing pipelines
- Experiment tracking and hyperparameter tuning (grid, random, Bayesian)
- Model interpretability (SHAP, LIME, PDP, permutation importance)
- Exploratory data analysis (statistics, distributions, correlations, outliers)
- Custom computational graph builder for research models
- Inference runtime and ONNX export
- Browser deployment manifests with runtime-specific variants for WebLLM, Transformers.js, and ONNX Runtime Web

### Local TTS Dispatcher
- Generic local TTS dispatcher (`product_os_models::tts`) with backend routing via load options and artifact detection
- Supported backend families: MioTTS, XTTS v2, Kokoro ONNX, Sherpa-ONNX, RHVoice
- Standardized output: `(Vec<f32>, sample_rate)` across backends

## Usage

### Browser model deployment metadata

Enable `web` to publish or consume a runtime-neutral manifest without enabling native inference:

```toml
product-os-models = { version = "0.0.15", default-features = false, features = ["web"] }
```

```rust
use product_os_models::web::{validate_manifest, WebModelManifest};

let manifest: WebModelManifest = serde_json::from_str(include_str!("examples/web/manifest-webllm.json"))?;
validate_manifest(&manifest)?;
# Ok::<(), Box<dyn std::error::Error>>(())
```

When this crate should use a particular browser runtime, pair `web` with that runtime's feature:

```toml
product-os-models = { version = "0.0.15", default-features = false, features = ["web", "web-transformers-js"] }
```

Available runtime features are `web-webllm`, `web-transformers-js`, `web-onnxruntime-web`, and `web-wllama`. Each one includes `web`. Use `validate_manifest_for_enabled_runtimes` to reject manifest variants that this build has not enabled. The `web` feature by itself still supports runtime-neutral manifest validation. These Cargo features do not install browser packages; the web application must also include the JavaScript runtime it uses.

Each manifest variant names exactly one runtime and its artifact format; model artifacts are not assumed to be portable between WebLLM, Transformers.js, and ONNX Runtime Web. This Rust feature only describes and validates metadata. Browser loading, WebGPU detection, worker lifecycle, and inference belong to JavaScript adapters. See [`docs/browser-inference.md`](https://github.com/eremyjay/product-os/blob/main/product-os-models/docs/browser-inference.md), the [JSON Schema](https://github.com/eremyjay/product-os/blob/main/product-os-models/schema/web-model-manifest.schema.json), and [example manifests](https://github.com/eremyjay/product-os/tree/main/product-os-models/examples/web).

### Using Ollama

```rust
use product_os_models::{parameters::Parameters, model_runner::ModelRunner};
use product_os_models::backends::ollama::Ollama;

let mut params = Parameters::new(model_definition);
params.root_url = Some("http://localhost:11434".to_string());
params.stream_response = true;

let ollama = Ollama::new(params);
let mut runner = ModelRunner::Ollama(ollama);

// Execute inference
let response = runner.execute("Your input here", &mut model, false).await?;
```

### Using Codex CLI

Enable `llm-cli` + `llm-codex-cli` on `product-os-models`, then:

```rust,ignore
use product_os_models::backends::codex_cli::CodexCli;
use product_os_models::cli::CliInvocationMode;
use product_os_models::{model_runner::ModelRunner, parameters::Parameters};

let mut params = Parameters::new(model_definition);
params.cli_mode = CliInvocationMode::InferenceOnly;
params.api_model_name = Some("gpt-5.3-codex".into());

let runner = ModelRunner::CodexCli(CodexCli::new(params));
// runner.execute_chat_ex(...) streams JSONL from `codex exec --json`
```

### Using vLLM

```rust
use product_os_models::{parameters::Parameters, model_runner::ModelRunner};
use product_os_models::backends::vllm::VLlm;

let mut params = Parameters::new(model_definition);
params.root_url = Some("http://localhost:8000".to_string());
params.api_endpoint = Some("/v1/completions".to_string());
params.stream_response = true;

let vllm = VLlm::new(params);
let mut runner = ModelRunner::VLlm(vllm);

// Execute inference
let response = runner.execute("Your input here", &mut model, false).await?;
```

### Using SGLang

```rust
use product_os_models::{parameters::Parameters, model_runner::ModelRunner};
use product_os_models::backends::sglang::SGLang;

let mut params = Parameters::new(model_definition);
params.root_url = Some("http://localhost:30000".to_string());
params.api_endpoint = Some("/v1/completions".to_string());
params.stream_response = true;

let sglang = SGLang::new(params);
let mut runner = ModelRunner::SGLang(sglang);

// Execute inference
let response = runner.execute("Your input here", &mut model, false).await?;
```

### Using MAX (Module Max)

```rust
use product_os_models::{parameters::Parameters, model_runner::ModelRunner};
use product_os_models::backends::max::Max;

let mut params = Parameters::new(model_definition);
params.root_url = Some("http://localhost:8000".to_string());
params.api_endpoint = Some("/v1/completions".to_string());
params.stream_response = true;

let max = Max::new(params);
let mut runner = ModelRunner::Max(max);

// Execute inference
let response = runner.execute("Your input here", &mut model, false).await?;
```

### Using Burn Backend (Experimental)

```rust
use product_os_models::{parameters::Parameters, model_runner::ModelRunner, model::ModelFormat};
use product_os_models::local::burn_backend::BurnBackend;
use burn_candle::Candle;

let mut params = Parameters::new(model_definition);
params.model_format = ModelFormat::Burn;

let burn_backend = BurnBackend::<Candle>::new(params)?;
let mut runner = ModelRunner::Burn(burn_backend);

// Execute inference using Burn
let response = runner.execute("Your input here", &mut model, false).await?;
```

**Note**: The Burn backend is currently experimental. It provides:
- Higher-level abstractions over Candle operations
- Better backend portability
- Inference-focused implementation
- Requires the `burn-backend` feature flag

To enable:
```toml
product-os-models = { version = "0.0.15", features = ["burn-backend"] }
```

### Default Ports

- **Ollama**: `http://localhost:11434`
- **vLLM**: `http://localhost:8000`
- **SGLang**: `http://localhost:30000`
- **MAX**: `http://localhost:8000`

### Model Configuration

All API-based implementations (Ollama, vLLM, SGLang, MAX) use the `external_model_name` field in `ModelDefinition` to specify the model identifier. This unified approach works across all backends:

```rust
use product_os_models::model::ModelDefinition;

let model_def = ModelDefinition {
    name: "my-model".to_string(),
    external_model_name: "llama3.1:8b".to_string(), // Works with Ollama, vLLM, SGLang, MAX
    // ... other fields
};
```

You can override the model name at runtime using `Parameters::api_model_name`:

```rust
params.api_model_name = Some("different-model-name".to_string());
```

## Testing

Run the crate checks from its directory:

```bash
cargo test --release
cargo check --release
```


## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

## Additional feature flags

- `core` exposes lightweight traits, types, and errors without model runtimes.
- `ort-runtime` and `ort-cuda` enable ONNX Runtime and its CUDA execution provider. A compatible ONNX Runtime library must be provisioned by the host; the crate does not download native binaries during builds.
- `gguf_llm` enables quantized GGUF/GGML local LLM loading.
- `dl-autoencoder`, `dl-embedding`, `dl-gan`, `dl-segmentation`, `dl-seq2seq`, `dl-detection`, `dl-gnn`, `dl-diffusion`, `dl-forecasting`, and `dl-multi-task` enable the corresponding deep-learning module surfaces.
- `rl` enables reinforcement-learning support.
- `store` enables persistent experiment storage through `product-os-store`.


### Experiment metric diagnostics

`ExperimentMetricLogger::new_with_log_trace` accepts the consuming host's event hook; `new` retains a no-op hook. Writes are best-effort tasks on the current Tokio runtime, not blocking writes or a shutdown flush. `with_event_context` carries approved request/trace identifiers into those tasks without exposing run IDs or metric names.

Events distinguish absent runtime, task submission return, store acknowledgment, typed store failure and queued/running task interruption. Epoch requests include batch size and explicitly identify empty batches. Fields include the stage, training step, elapsed duration and whether values are finite, but exclude values, names, free-form messages and raw errors. Store acknowledgment does not establish durable persistence for an in-memory backend; failed/dropped writes can have uncertain effects. Submission records may appear after terminal records on another thread.

The tracing adapter exports `product_os_models_default_policy`, also included in its server fallback. Frequent submissions, epoch requests and store acknowledgments use Debug; absent-runtime and interrupted writes use Warn; store errors use Error. Hosts remain responsible for injecting a hook, enabling the desired level and installing a sink. Provider, local inference and other model pathways require their own diagnostic coverage.


### API response diagnostics

With `llm-api`, `ModelResponse::with_log_trace` attaches a host hook and `with_event_context` supplies approved correlation identifiers. Events report typed body failures, skipped read errors, non-data frames, missing streams, HTTP/provider rejections, parser categories, incomplete generation, recognized completion markers, drain stops and dropped frame-read waits. Fields contain status, stage, frame/byte/error counts and elapsed time; prompts, output, reasoning content, tool arguments, URLs and error bodies are excluded from this structured path. Existing opt-in raw transport debugging is separate.

This instrumentation preserves parser behavior: the frame loop still skips body errors, the SSE parser can skip invalid or split chunks, and aggregate draining can stop after six empty token results. Logs make those limitations visible; they do not turn partial output into a successful response or authorize retries. EOF, completion markers, valid output and downstream tool effects are distinct. Dropping a read does not prove remote generation stopped, and abandoning a response between reads has no new drop event.

The tracing adapter's Models policy handles these events through the server fallback. AgentSession accepts a hook, and the agent runner passes its existing hook to the session and returned responses; other direct backend consumers must attach their own hook. CLI-only and pre-response transport paths require further instrumentation.

API backend hosts can call `ModelRunner::set_log_trace` (or the corresponding
Ollama, VLlm, SGLang or Max setter) before execution. The hook reaches the HTTP
client's configuration/transport diagnostics and returned `ModelResponse` objects.
Existing requests/responses retain their selected hook. Agents sessions propagate
their hook on initial setup and model configuration changes. This HTTP hook does
not instrument CLI or local inference backends, and default constructors remain
silent until a host supplies a hook.

# LLM checker setup

The LLM checker (feature `llm`) sends code context to an LLM and parses the response into findings (category `llm`). API keys are loaded from environment variables only; do not store them in config.

## Config: `[llm]`

| Key | Required | Description |
|-----|----------|-------------|
| `provider` | Yes | `openai`, `anthropic`, `ollama`, `vllm`, or `posagent` |
| `model` | Yes | Model name (e.g. `gpt-4`, `claude-3-sonnet`, `codellama`). For `posagent`, use the model name from your posagent config. |
| `base_url` | No | Override API base URL (required for Ollama/vLLM; default for OpenAI: `https://api.openai.com`). Ignored when `provider = "posagent"`. |
| `api_key_env` | No* | Environment variable name for API key (*required for OpenAI/Anthropic). Ignored when `provider = "posagent"`. |

## Providers

### posagent (product-os-agents-cli-experimental)

When `provider = "posagent"`, the checker does not use HTTP directly. It runs the `posagent` binary (product-os-agents-cli-experimental) with the prompt on stdin and reads stdout. Backend (Ollama, vLLM, SGLang, MAX) and API keys are configured in posagent (e.g. `~/.product-os-agents-experimental` or `posagent config set model ...`), not in code-fixer.

- **Requirement**: `posagent` must be on PATH and have a valid config (model and backend).
- **Config in code-fixer**: Only `model` is used (passed as `--model`); `base_url` and `api_key_env` are ignored.
- **Sandbox**: If you use the sandbox, allow the `posagent` command when using this provider.

Example:

```toml
[llm]
provider = "posagent"
model = "qwen3:8b"
```

### OpenAI

- **base_url**: default `https://api.openai.com`
- **api_key_env**: e.g. `OPENAI_API_KEY`
- Set `OPENAI_API_KEY` in the environment.

### Anthropic

- Uses `https://api.anthropic.com/v1/messages`.
- **api_key_env**: e.g. `ANTHROPIC_API_KEY`
- Set the key in the environment.

### Ollama (local)

- **base_url**: e.g. `http://127.0.0.1:11434`
- No API key; run `ollama serve` and pull a model (e.g. `ollama pull codellama`).
- Example config:

```toml
[llm]
provider = "ollama"
model = "codellama"
base_url = "http://127.0.0.1:11434"
```

### vLLM (OpenAI-compatible endpoint)

- **base_url**: your vLLM server URL (e.g. `http://localhost:8000`).
- **api_key_env**: optional if the endpoint does not require a key.

## Sandbox and network

When the LLM checker runs, it makes HTTP requests. If you use the sandbox feature, ensure the sandbox allows network access (e.g. `allow_network = true` in sandbox config) when the LLM checker is enabled.

## Response format

The checker asks the LLM to reply with one finding per line in the form:

```
path:line: message
```

Example: `src/lib.rs:10: possible panic on unwrap`. Lines that are empty, `OK`, or start with `#` are ignored.

## Limitations

- **Windows paths**: The parser expects lines in the form `path:line: message`. On Windows, paths like `C:\foo\bar.rs` contain colons; the parser may misparse such lines and produce an incorrect path (e.g. missing the `.rs` extension). Prefer Unix-style paths in LLM output or use paths relative to the crate root without a drive letter.

# Echo Dot Receiver — Rust

A local Echo Dot voice assistant built with **Axum, Tokio, Rig, SQLite, and MCP**.

**Echo Dot → encrypted ESPHome API → original WAV → local Gemma → optional MCP tools → Windows SAPI → Dot speaker**

The Python implementation and historical documentation are preserved in [legacy/python](legacy/python/README.original.md). Device setup and recovery notes remain in [docs/device-setup.md](docs/device-setup.md). This migration does not require flashing the Dot.

## Run on Windows

Requires Rust 1.90 or newer with MSVC C++ build tools, Windows PowerShell/SAPI, a working TECHO5 Dot, and local Ollama with `gemma4:e4b`. The ignored `config.local.json` is reused; keys and recordings stay in their original locations. Rust never loads Python or Whisper.

```powershell
# Fresh checkout only; do not overwrite an existing private config:
Copy-Item config.example.json config.local.json
# Edit dot_host and noise_psk privately. Install the model if needed:
ollama pull gemma4:e4b

cargo run --release
```

Open [the dashboard](http://127.0.0.1:8765). Use the wake word/action button, **Start voice conversation**, or a typed question. Uncheck **Speak the reply on the Dot** to use text chat without a connected device. Ctrl+C shuts down cleanly. Only one voice controller should subscribe to the Dot at a time; stop the old Python instance before starting Rust.

Builds use `Cargo.lock`. `cargo run --release` builds and runs the optimized server. Use `cargo run` for development. Start from the repository root to find private configuration and data. Set `device_enabled: false` for text-only development.

## Agent and tools

[Rig](https://docs.rs/rig-core/0.33.0/rig/) supplies Ollama agents, bounded tool loops, and MCP integration. Rig 0.33 and the official [RMCP SDK](https://github.com/modelcontextprotocol/rust-sdk) 0.16 are pinned as a compatible pair with a Rust 1.90 baseline. Upgrades should include the HTTP MCP integration tests.

Audio first goes to Gemma with the **exact original WAV in `messages[].images`**, structured `{heard, answer, needs_tools}` output, thinking disabled, context 4096, and a short reply limit. `heard` is Gemma's interpretation, not an independently verified transcript. Ordinary audio answers use this direct request. Questions needing tools enter a Rig agent with the original WAV attached again. Text questions enter Rig directly. `agent_model` can select a separate tool-capable Ollama model; it defaults to Gemma and must also support audio for voice tool questions.

The service exposes three tools over Streamable HTTP at `http://127.0.0.1:8765/mcp`. The agent is an MCP client of this endpoint: it discovers schemas and invokes tools through RMCP.

| Tool | Provider / behavior |
| --- | --- |
| `web_search` | [LangSearch](https://github.com/langsearch-ai/langsearch); up to five titles, URLs and snippets |
| `weather` | [Open-Meteo](https://open-meteo.com/en/docs) city lookup, current conditions and three day forecast; Celsius and km/h; ambiguous cities prompt clarification |
| `current_time` | Receiver UTC clock |


To enable web search, set the key in the process environment before starting:

```powershell
$env:LANGSEARCH_API_KEY = 'your-private-api-key'
cargo run --release
```

Without the key, search returns an unavailable result and the dashboard shows that configuration is needed. Open-Meteo's public noncommercial service needs no API key; follow its terms and attribution requirements for your usage. Search queries and weather locations leave the computer when tools are called. Inference and speech remain local. Tools cannot execute shell commands, modify files, or control devices. SAPI uses a fixed PowerShell script with text passed in a private file and spoken literally, never interpolated into commands.

Other MCP clients can connect to `/mcp` on localhost. Add tools in `src/tools.rs`; they are automatically discoverable by the agent. Arbitrary third-party MCP process launching and remote server configuration are not implemented.

## History and reliability

`data/history.sqlite3` stores turns, model interpretations, answers, recording basenames, status, and tool audit records. SQLite uses WAL, full synchronous commits, and a busy timeout. History survives restarts. The last three completed exchanges provide context; direct audio requests reload their original WAVs when available. Interrupted in-flight turns are marked on startup. Audio and speech remain in ignored `recordings/` and `replies/`. There is no automatic deletion; these files and the database may contain private conversations.

The receiver uses bounded queues, bounded recording memory and duration, silence termination, encrypted framing limits, connection/request deadlines, keepalive/reconnect handling, turn cancellation, a single-instance data lock, and graceful shutdown. A new wake cancels the old job before the next reply can play. A dedicated network reader prevents cancellation from consuming half a packet. PCM playback uses 1024-byte chunks over the existing encrypted connection; no incoming audio port is opened.

The HTTP listener is fixed to IPv4 localhost. Host and Origin checks block cross-origin requests and DNS rebinding; no CORS access is granted. Status serializes an explicit public view, never configuration or keys. Recording paths are canonicalized and checked against their directory. Request bodies are limited. Tool requests use fixed provider URLs, timeouts and no redirects; network errors omit credentials. Treat model output and web content as fallible, untrusted information.

This is a new implementation, not a claim of fault-free operation. See [HANDOFF.md](HANDOFF.md) for actual validation and limitations.

## HTTP API

| Endpoint | Behavior |
| --- | --- |
| `GET /healthz` | HTTP liveness, independent of device/model readiness |
| `GET /api/status` | Public receiver state, model names and tool configuration status |
| `GET /api/history` | Latest 100 persisted turns, newest first |
| `POST /api/ask` | `{"text":"What time is it in UTC?", "speak":true}`; 202 accepted, 409 busy/unavailable |
| `POST /api/wake` | Request a device microphone turn |
| `POST /api/stop` | Finish capture, or cancel processing/playback |
| `GET /recordings/{name}` | Local recording playback |
| `/mcp` | Streamable HTTP MCP tools |

The new dashboard and status schema replace their legacy equivalents. History states include `processing`, `answered`, `complete`, `failed`, `cancelled` and `interrupted`. An accepted speaker request waits up to ten seconds for the Dot's acknowledgement.

## Validate

```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
.\.venv\Scripts\python.exe -m pytest -q legacy/python
git diff --check
```

The legacy fallback is `start-legacy.ps1`. It uses the root venv/config/models and its archived dashboard. Optional Whisper mode remains available there. Never run both receivers simultaneously.

Never publish local configuration, keys, databases, recordings, replies, logs, models, firmware, device backups, or downloaded teardown photographs. Original upstream software retains its licenses.

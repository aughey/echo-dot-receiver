# Project handoff

Updated 2026-12-13 (America/Chicago). Recheck live state before diagnosing a problem.

## Current implementation

The default receiver is now Rust. Run `cargo run --release` from the repository root to build and run the optimized server; `cargo run` runs a development build. It reuses the root `config.local.json`, recordings, replies, local Ollama and installed SAPI voices. No device flashing or new model download is needed for this installation. The Dot is Echo Lab; its active wake word was Alexa during validation. Private installation paths and addresses remain in ignored `HANDOFF.local.md`.

The former Python implementation, tests, requirements, dashboard, and original README/handoff are in `legacy/python/`. `start-legacy.ps1` runs the fallback using the root venv and configuration. Its receiver and model-preparation paths were adjusted for the new location. Whisper transcription remains available only in that fallback. Do not subscribe two voice controllers to the Dot simultaneously.

## Code map

| File | Responsibility |
| --- | --- |
| `src/main.rs` | Startup, localhost listener, data lock, graceful shutdown |
| `src/config.rs` | Private config loading and validation; never serialized to HTTP |
| `src/protocol.rs` | Noise initiator, authenticated encrypted frames, dedicated bounded reader |
| `src/receiver.rs` | Reconnects, native API setup, capture, turn jobs/cancellation, paced speaker stream |
| `src/sapi.ps1` | Fixed SAPI COM helper called by Rust; text is read from a private file and spoken literally |
| `src/agent.rs` | Original WAV direct Gemma request; Rig agent and MCP client for tools/text |
| `src/tools.rs` | RMCP server: LangSearch web search, Open-Meteo weather, UTC time |
| `src/store.rs` | SQLite turns and tool audits, crash recovery, bounded context queries |
| `src/web.rs`, `web/index.html` | Axum API, dashboard, local-origin and recording-path checks |
| `tests/` | Agent/API/database/device integration and opt-in live checks |

## Model and tools

Audio goes directly to local Gemma in `messages[].images`, with the original WAV bytes. The structured `heard` field remains the model's interpretation, not verified ASR. Ordinary audio requests return a brief answer. If Gemma sets `needs_tools`, Rig receives the original audio again and can invoke MCP tools. Text requests use Rig immediately. Thinking is disabled, context is 4096, replies are short, and the agent loop is bounded. The last three completed turns provide context across restarts; direct requests reload original WAVs when available.

Rig 0.33 and RMCP 0.16 are pinned as a compatible pair targeting Rust 1.90+. The lockfile is tracked. `agent_model` defaults to `gemma4:e4b`; it must support tools, and audio for voice tool requests. The installed Gemma reported completion, vision, audio, tools and thinking capabilities.

The agent discovers and calls the local Streamable HTTP `/mcp` endpoint through RMCP. Other local MCP clients can use it too. Search needs the process environment variable `LANGSEARCH_API_KEY`; no key was supplied during migration. Weather uses Open-Meteo without a key; country code and region can narrow ambiguous city names. Tools use fixed provider URLs, timeouts and no redirects. Tool arguments/results are audited locally. Adding arbitrary external MCP servers is not yet configurable.

## Persistence and operation

`data/history.sqlite3` contains turns and tool audits, with WAL and full synchronous commits. Never publish it or its sidecar files. Pending inference/playback is marked interrupted on startup. Answers are saved before playback so a later speech failure preserves them. Recordings and synthesized WAVs remain private in root ignored directories. There is no automatic retention/deletion policy.

The receiver binds to `127.0.0.1:8765` by default. `/healthz` is HTTP liveness; `/api/status` reports actual device state without keys. `/api/history` returns the latest 100 turns. `/api/ask` accepts `text` and optional `speak` (default true); use false for device-independent text chat. `/api/wake` requests capture; `/api/stop` finishes capture or cancels the current job. See README for the endpoint table and new status schema.

The data-directory lock prevents two Rust instances using the same SQLite files. The port prevents two listeners there. Neither detects a Python receiver on a different port; stop that receiver explicitly. `stop.ps1` checks recorded process paths before force-stopping a background PID. Ctrl+C is the graceful shutdown path.

## Native protocol details to preserve

- TECHO5 supplies mono 16 kHz signed little-endian 16-bit PCM. `data2` is a separate alternate channel; never interleave it.
- Noise is `Noise_NNpsk0_25519_ChaChaPoly_SHA256`, with prologue `NoiseAPIInit\0\0`. Never fall back to plaintext.
- Successful password authentication can produce **no AuthenticationResponse**. Proceed after Hello over the already authenticated Noise connection; reject an explicit invalid-password response.
- `SubscribeVoiceAssistantRequest.flags` must include **API_AUDIO = 1 << 2**. A response with port zero selects audio over the encrypted native connection.
- Device audio end completes capture. A stop request aborts it. Silence and wall-clock recording limits also finish capture.
- A new wake cancels and joins the old job before starting another. Cancellation may interrupt inference, but must not interrupt a partially written encrypted packet. Timed-out writes invalidate the connection.
- Speech uses SAPI format 18 and Speak flag 16. Output events bracket 1024-byte PCM chunks and stream/run completion.
- A dedicated frame reader avoids partial-read cancellation in the actor's select loop; cipher nonce order is serialized with outgoing writes.

## Validation during migration

Automated Rust coverage includes encrypted Noise handshake and fragmented frames, cipher nonce ordering, a simulated Dot that omits authentication success, API-audio flags, capture/end handling, alternate-channel separation, capture memory/time/silence limits, cancellation of pending inference, WAV validation, exact original WAV payload, persisted history/crash recovery, MCP discovery and audited calls over HTTP, a complete Rig→MCP→Ollama tool loop with a mock model, host/origin rejection, key exclusion, recording traversal, and API input/conflict behavior. The six legacy Python tests also pass.

Live checks completed: Rust connected to Echo Lab and discovered its Wake button and Alexa configuration; a typed question produced a model answer, synthesized SAPI speech and completed PCM streaming to the Dot. Open-Meteo returned a Chicago forecast through MCP. A SAPI-generated WAV was passed through the Rust direct-audio path to local Gemma and returned nonempty interpretation/answer fields. Live test content and artifacts remain ignored. Search was not live-tested because no LangSearch key was configured. Fresh human speech capture has not been evaluated for recognition quality in this migration, and speaker streaming completion is not an independent acoustic recording of playback.

Run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `.venv\Scripts\python.exe -m pytest -q legacy/python`, and `git diff --check`. Optional live tests are in `tests/live.rs`; set `ECHO_TEST_WAV` to a WAV basename in recordings and run `cargo test --test live -- --ignored` with Ollama available.

## Remaining limits

This is a tested migration, not a guarantee of fault-free behavior. Gemma can misinterpret audio, skip needed tools, or form invalid tool arguments. Tool execution errors must remain visible rather than become invented facts. The initial audio interpretation and a subsequent tool answer can require two model calls. No latency promise is made on this host's integrated graphics. Weather city ambiguity may require clarification. There are no arbitrary model-generated device actions, shell tools, remote dashboard bindings, or automatic history pruning.

Original device setup, backups, bootloader and TECHO5 recovery instructions are separate from receiver development. See `docs/device-setup.md` and the archived original handoff; never repeat flashing as routine receiver setup.

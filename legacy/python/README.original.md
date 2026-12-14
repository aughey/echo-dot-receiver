# Echo Dot Receiver

A local voice assistant for a TECHO5 Echo Dot, with no Home Assistant server required.

**Echo Dot microphone → Gemma 4 E4B with direct audio input → offline speech → Echo Dot speaker**

The dashboard shows recordings, transcripts, model responses, and session events. Replies return over the same encrypted ESPHome API connection; the Dot does not fetch audio from a web server.

## Continuing this project in a new chat

Open this repository as the workspace and ask the assistant to read [HANDOFF.md](HANDOFF.md) and this README before making changes. [AGENTS.md](AGENTS.md) records development conventions. The handoff describes what was installed, what was verified, where private configuration and backups live, and the remaining limitations. A local-only `HANDOFF.local.md`, when present, contains this installation's addresses and paths without device keys.

The public project is [aughey/echo-dot-receiver](https://github.com/aughey/echo-dot-receiver). Hardware installation and recovery history are in [docs/device-setup.md](docs/device-setup.md). Start here rather than repeating the unlock or reinstalling firmware.

## Requirements

- An already unlocked Echo Dot running [TECHO5 Dot](https://github.com/HuskerMinion/techo5-dot). Tested on a 2018 D9N29T (`donut`) with TECHO5 v1.0.102.
- Windows with Python 3.12 and a locally installed SAPI speech voice.
- [Ollama](https://ollama.com/download) running locally, with [Gemma 4 E4B](https://ollama.com/library/gemma4:e4b) and audio-input support. Tested with Ollama 0.40.22.
- The Dot's Wi-Fi address and ESPHome encryption key, available from its TECHO5 installation backup.

This project does not unlock devices, distribute firmware, or include unlock kits. Follow the device project's own installation instructions.

## Setup

In PowerShell, inside this repository:

```powershell
python -m venv .venv
.\.venv\Scripts\python.exe -m pip install -r requirements.txt
ollama pull gemma4:e4b
Copy-Item config.example.json config.local.json
```

Edit `config.local.json`: set `dot_host` to the **Dot's** IP address and `noise_psk` to its encryption key. Keep this file private. Direct audio mode does not need a Whisper model; then start:

```powershell
.\start.ps1
```

Open **http://127.0.0.1:8765**. Say the active wake word shown on the dashboard, press the Dot's action button, or click **Start voice conversation**. Speak, then pause. You can also type a question and click **Ask & speak on Dot** to test the model and speaker without microphone input.

Only one voice controller should subscribe to the Dot at a time. Stop any other voice receiver before connecting this app. The dashboard binds to localhost, and device audio uses the receiver's outgoing encrypted connection to TCP port 6053 on the Dot. No incoming audio port is needed.

Ctrl+C stops a foreground instance. `stop.ps1` stops a background instance whose process ID was saved in `receiver.pid`.

## Local models and data

- **Direct audio (default):** `input_mode: "direct_audio"` sends the original WAV to `gemma4:e4b`. Whisper is bypassed. One Gemma request returns both its interpretation of the spoken words and an answer. The interpretation shown in the dashboard is model-generated and can be wrong; it is not a separate verified transcript.
- **Language model:** thinking is disabled, context is 4,096 tokens, and responses are kept short. The last three exchanges, including input audio in direct mode, stay in memory and clear on restart. The model stays loaded for 30 minutes after use.
- **Optional transcription mode:** use `input_mode: "transcribe"` with `ollama_model: "qwen3:0.6b"` to restore the Whisper-to-text pipeline. Run prepare_models.py once to cache its configured Whisper model; normal startup uses that local cache only.
- **Speech output:** Windows' offline SAPI voice, synthesized as 16 kHz mono signed 16-bit PCM and streamed back to the Dot.
- `recordings/` stores microphone WAV files; `replies/` stores synthesized speech. They remain on disk until removed. The app captures voice turns rather than continuously archiving the microphone.

Models can mishear speech or answer incorrectly. This test assistant does not control devices or execute model-generated commands. Set `assistant_enabled` to `false` for recording-only use. Keys, local configuration, recordings, downloaded models, and logs are excluded by .gitignore. Never publish device keys or Wi-Fi credentials.

## Extend

`local_assistant.py` contains direct-audio inference, optional transcription, and speech synthesis. `Receiver.respond()` in receiver.py handles the voice turn and speech stream. Ollama's Gemma media intake uses base64 WAV data in the `images` field; an `audios` field is deliberately not used because it can be silently ignored by some releases. Configure `speech_threshold`, `silence_seconds`, and `max_seconds` to tune recording; the Dot can also end its stream independently.

The localhost HTTP API includes:

| Endpoint | Purpose |
| --- | --- |
| `GET /api/status` | Connection, transcript, response, and events; excludes the key |
| `POST /api/wake` | Start a microphone turn |
| `POST /api/stop` | Finish recording and process it |
| `POST /api/ask` | Accept `{"text":"What is 25 plus 26?"}` and speak the reply on the Dot |

## Validation

```powershell
.\.venv\Scripts\python.exe -m pip install -r requirements-dev.txt
.\.venv\Scripts\python.exe -m pytest -q
```

Tests cover WAV framing and channel separation, recording limits and persistence, private-key exclusion from status, file traversal protection, and response-to-speaker streaming. Direct-audio tests verify the original WAV is included in the model request and that transcription is bypassed. Direct Gemma audio inference and the device speaker path are also tested with saved recordings.

Built using [aioesphomeapi](https://github.com/esphome/aioesphomeapi), [faster-whisper](https://github.com/SYSTRAN/faster-whisper), [Ollama](https://github.com/ollama/ollama), and [TECHO5](https://github.com/HuskerMinion/techo5-dot). Their software and models retain their respective licenses.

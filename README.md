# Echo Dot Receiver

A local voice assistant for a TECHO5 Echo Dot, with no Home Assistant server required.

**Echo Dot microphone → local Whisper → Ollama / Qwen → offline speech → Echo Dot speaker**

The dashboard shows recordings, transcripts, model responses, and session events. Replies return over the same encrypted ESPHome API connection; the Dot does not fetch audio from a web server.

## Requirements

- An already unlocked Echo Dot running [TECHO5 Dot](https://github.com/HuskerMinion/techo5-dot). Tested on a 2018 D9N29T (`donut`) with TECHO5 v1.0.102.
- Windows with Python 3.12 and a locally installed SAPI speech voice.
- [Ollama](https://ollama.com/download) running locally, with [Qwen3 0.6B](https://ollama.com/library/qwen3:0.6b).
- The Dot's Wi-Fi address and ESPHome encryption key, available from its TECHO5 installation backup.

This project does not unlock devices, distribute firmware, or include unlock kits. Follow the device project's own installation instructions.

## Setup

In PowerShell, inside this repository:

```powershell
python -m venv .venv
.\.venv\Scripts\python.exe -m pip install -r requirements.txt
ollama pull qwen3:0.6b
Copy-Item config.example.json config.local.json
```

Edit `config.local.json`: set `dot_host` to the **Dot's** IP address and `noise_psk` to its encryption key. Keep this file private. Download the speech model once, then start:

```powershell
.\.venv\Scripts\python.exe prepare_models.py
.\start.ps1
```

Open **http://127.0.0.1:8765**. Say the active wake word shown on the dashboard, press the Dot's action button, or click **Start voice conversation**. Speak, then pause. You can also type a question and click **Ask & speak on Dot** to test the model and speaker without microphone input.

Only one voice controller should subscribe to the Dot at a time. Stop any other voice receiver before connecting this app. The dashboard binds to localhost, and device audio uses the receiver's outgoing encrypted connection to TCP port 6053 on the Dot. No incoming audio port is needed.

Ctrl+C stops a foreground instance. `stop.ps1` stops a background instance whose process ID was saved in `receiver.pid`.

## Local models and data

- **Speech recognition:** faster-whisper `tiny.en`, CPU int8. Weights are downloaded by prepare_models.py; normal startup uses the local cache only.
- **Language model:** Ollama `qwen3:0.6b`, with thinking disabled, a 2,048-token context, and short spoken responses. The last three exchanges stay in memory and clear on restart. The model stays loaded for 30 minutes after use.
- **Speech output:** Windows' offline SAPI voice, synthesized as 16 kHz mono signed 16-bit PCM and streamed back to the Dot.
- `recordings/` stores microphone WAV files; `replies/` stores synthesized speech. They remain on disk until removed. The app captures voice turns rather than continuously archiving the microphone.

The small models can mishear speech or answer incorrectly. This test assistant does not control devices or execute model-generated commands. Set `assistant_enabled` to `false` for recording-only use. Keys, local configuration, recordings, downloaded models, and logs are excluded by .gitignore. Never publish device keys or Wi-Fi credentials.

## Extend

`local_assistant.py` contains transcription, the Ollama call, and speech synthesis. `Receiver.respond()` in receiver.py handles the voice turn and speech stream. Configure `speech_threshold`, `silence_seconds`, and `max_seconds` to tune recording; the Dot can also end its stream independently.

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

Tests cover WAV framing and channel separation, recording limits and persistence, private-key exclusion from status, file traversal protection, and response-to-speaker streaming with a simulated backend. Live microphone transcription, local Qwen inference, and completed Dot speaker playback were also verified.

Built using [aioesphomeapi](https://github.com/esphome/aioesphomeapi), [faster-whisper](https://github.com/SYSTRAN/faster-whisper), [Ollama](https://github.com/ollama/ollama), and [TECHO5](https://github.com/HuskerMinion/techo5-dot). Their software and models retain their respective licenses.

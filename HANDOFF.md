# Project handoff

Last updated: 2026-12-13. This document records the working installation and decisions made in the original development chat. Recheck live state before diagnosing a new problem.

## Goal and current behavior

Use an unlocked Echo Dot 3rd generation as a local microphone and speaker for a custom application. Home Assistant is not installed or required. The user chose direct audio understanding after finding the original Whisper tiny.en pipeline unreliable.

Current path: wake word/action button -> encrypted ESPHome native API -> 16 kHz mono WAV -> local Ollama `gemma4:e4b` -> `{heard, answer}` -> offline Windows SAPI speech -> 16 kHz PCM streamed through the same API to the Dot. Whisper is bypassed entirely in `direct_audio` mode. Wake word is Alexa; the device name is Echo Lab.

The receiver works on Windows with Python 3.12. Ollama 0.40.22 and Gemma 4 E4B were tested; the installed model occupied approximately 6.58 GB. The host has approximately 64 GB RAM and AMD Radeon 780M integrated graphics. No NVIDIA GPU is available. Do not assume GPU acceleration or promise a particular latency.

## Code map

| File | Responsibility |
| --- | --- |
| `receiver.py` | ESPHome connection, recording, turn lifecycle, HTTP API, PCM playback |
| `local_assistant.py` | Direct audio Gemma requests, optional Whisper, text prompts, SAPI synthesis |
| `index.html` | Local dashboard, recordings, model interpretation, replies, typed questions |
| `prepare_models.py` | Prepare models according to configured input mode |
| `config.example.json` | Public configuration template with placeholder key |
| `start.ps1`, `stop.ps1` | Foreground startup and background PID-based shutdown |
| `test_receiver.py` | Six regression tests for recording, API safety, streaming and direct audio |

`config.local.json` contains the actual Dot address and native API encryption key. `device.key` is another local copy of the key. Both are ignored. Read values only as needed; never print or commit them. The public template deliberately uses a sample address.

## Running and checking

Follow README.md for a fresh environment. On the existing host the venv and models are already installed. Avoid starting a second receiver while the background instance is connected.

```powershell
# Run from the repository directory.
Invoke-RestMethod http://127.0.0.1:8765/api/status
.\start.ps1
# Ctrl+C stops a foreground instance. For the recorded background PID:
.\stop.ps1
.\.venv\Scripts\python.exe -m pytest -q
git diff --check
```

The dashboard is http://127.0.0.1:8765. Its status endpoint excludes the key but can include personal utterances, so do not publish status dumps. The receiver initiates its encrypted connection to Dot TCP 6053; no inbound audio port or Home Assistant server is needed. Only one voice controller should subscribe at a time.

For a hidden background instance in PowerShell:

```powershell
$echoRoot = (Get-Location).Path
$echoProcess = Start-Process -FilePath "$echoRoot\.venv\Scripts\python.exe" -ArgumentList '-u','receiver.py' -WorkingDirectory $echoRoot -RedirectStandardOutput "$echoRoot\receiver.stdout.log" -RedirectStandardError "$echoRoot\receiver.stderr.log" -WindowStyle Hidden -PassThru
$echoProcess.Id | Set-Content -LiteralPath "$echoRoot\receiver.pid"
```

Use the dashboard's typed question feature to isolate LLM/speaker issues from microphone issues. `/api/ask` accepts a JSON `text` field; a busy receiver returns 409. `/api/wake` starts capture and `/api/stop` finishes it. WAVs and generated speech remain in ignored `recordings/` and `replies/`; conversation history is RAM-only and clears on restart.

## Important implementation details

- Send base64 of the original WAV in Ollama `messages[-1].images`. In the tested release an `audios` field could be silently ignored. Regression tests check the exact WAV payload.
- One audio request asks Gemma for structured strings `heard` and `answer`. This improved grounding compared with a plain answer prompt. It is still fallible and is not separate ASR.
- Thinking disabled, context 4096, maximum prediction 256, temperature zero, keep-alive 30 minutes. Last three exchanges retain their audio in RAM.
- Windows SAPI uses `SAPI.SpFileStream` format type 18 and `Speak(text, 16)` to treat speech as text rather than XML. Audio is mono 16 kHz signed 16-bit PCM.
- Input `data2` is a separate alternate channel, not interleaved stereo. Do not combine it as stereo samples.
- Output is bracketed by native voice assistant events, streamed in 1024-byte PCM chunks, followed by stream end and run end. Preserve cancellation/turn IDs so a new wake cannot play an older reply.
- `faster-whisper` remains available for `input_mode: "transcribe"` with `qwen3:0.6b`. The tested AV pin is 16.0.1; AV 19 caused a `metadata_errors` compatibility failure. Normal Whisper startup uses local cache only; prepare models explicitly when switching modes.

## What was verified

Six tests passed before this handoff: WAV framing/channel handling and recording persistence; capture duration limits; HTTP secret exclusion and traversal protection; text response PCM streaming; direct mode bypassing transcription; exact original WAV inclusion and structured Gemma response parsing.

Live direct audio answered a spoken 17 minus 8 question with nine. Separate saved-audio tests correctly interpreted two plus two and returned four. Native device logs confirmed playback completed, including a roughly 2.64 second reply with zero underruns, clipping, or dropped audio. These are historical observations, not a guarantee about future inputs.

## Speech reliability and diagnostics

Earlier recordings had peaks around -3 to -10 dBFS and RMS around -23 to -30 dBFS without clipping. The issue was not established to be insufficient gain. The Dot was configured with all microphones mixed, gain 20, leveling and echo cancellation. Both Dot endpoint detection and receiver silence termination can affect captured speech; Whisper VAD added another boundary in the old pipeline. Current receiver defaults: threshold 0.012, silence 1.5 seconds, maximum 20 seconds.

Inspect a saved recording before changing gain. Compare audio, model-generated `heard`, and answer independently. Some direct audio words were still misheard. The application does not execute model-generated device actions.

Ignored stdout/stderr logs provide receiver diagnostics. Dot native API `subscribe_logs` can replay recent INFO logs; playback messages report bytes, duration, gaps and underruns. This worked even when the installation laptop was unavailable. `subscribe_states` returns None in the tested client; do not treat it as an unsubscribe function.

## Device and private artifacts

See docs/device-setup.md for historical unlock, backups, dual-slot stock installation and TECHO5 details. The Linux laptop used for USB installation is separate from the Windows runtime host. Its last SSH attempt timed out; the Dot continued working over Wi-Fi. Check reachability before relying on laptop files.

Actual keys, Wi-Fi configuration, firmware and full backup images are intentionally absent from GitHub. Private local and laptop locations are recorded in HANDOFF.local.md on the original host. A fresh clone requires separately obtaining the device key and installing the model; GitHub alone is not a recovery backup.

## Suggested new-chat prompt

> Read README.md, HANDOFF.md, AGENTS.md, and HANDOFF.local.md if present. This is an already working TECHO5 Echo Dot receiver using direct Gemma audio and SAPI speech replies. Check git status and the live receiver status before changing anything. Continue from this installation; do not repeat device flashing as part of receiver setup.

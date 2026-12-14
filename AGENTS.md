# Working on this project

Read README.md and HANDOFF.md first. Read HANDOFF.local.md if present for installation-specific paths and addresses; it is intentionally ignored by Git.

- Current default: Rust/Axum receiver in `src/`, with Rig agents, SQLite history and MCP tools. Echo Dot audio goes directly to local Ollama Gemma 4 E4B, then Windows SAPI speech streams back to the Dot. Never load Whisper in direct-audio mode.
- Preserve Python fallback in `legacy/python/`. Use `.venv\Scripts\python.exe` on Windows for legacy work and run `python -m pytest -q legacy/python` with that interpreter when changing it.
- Run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test` for Rust changes. Check `git diff --check` before committing. Keep Cargo.lock tracked.
- Keep the dashboard bound to localhost. Preserve key exclusion from HTTP status and recording path traversal protection.
- Never commit actual device keys, Wi-Fi credentials, local configuration, recordings, speech replies, logs, models, firmware images, or device backups. Stage source and documentation explicitly and inspect the staged changes.
- The receiver is separate from the device's bootloader and TECHO5 installation. Routine receiver work does not require flashing the Dot. Historical setup notes are in docs/device-setup.md.
- Gemma's `heard` field is the model's interpretation of audio, not a verified transcript. Do not describe it as independent speech recognition.
- Do not publish downloaded teardown photographs or upstream firmware/unlock packages as project assets. Link their original sources instead.

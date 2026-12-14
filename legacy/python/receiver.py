"""Local ESPHome voice receiver. No Home Assistant or cloud service required."""
from __future__ import annotations

import argparse
import asyncio
from collections import deque
from datetime import datetime, timezone
import json
import logging
import math
import socket
from pathlib import Path
import struct
import time
import uuid
import wave

from aiohttp import web
from aioesphomeapi import APIClient
from aioesphomeapi.model import VoiceAssistantEventType as Event

ROOT = Path(__file__).resolve().parents[2]
SAMPLE_RATE = 16000


class Receiver:
    def __init__(self, config: dict, directory: Path):
        self.config = config
        self.directory = directory
        directory.mkdir(parents=True, exist_ok=True)
        self.client = None
        self.wake_button = None
        self.connected = False
        self.device_name = "Echo Dot"
        self.receiver_host = 'not connected'
        self.wake_words = []
        self.events = deque(maxlen=100)
        self.recordings = deque(maxlen=50)
        self.session = None
        self.guard = None
        self.assistant = None
        self.reply_task = None
        self.turn_id = 0
        self.pending_text = None
        self.processing = 'idle'
        self.last_transcript = ''
        self.last_reply = ''
        for path in sorted(directory.glob('*.wav'), reverse=True)[:50]:
            try:
                with wave.open(str(path), 'rb') as audio:
                    self.recordings.append({"file": path.name,
                                            "seconds": round(audio.getnframes()/audio.getframerate(), 2),
                                            "bytes": audio.getnframes()*audio.getnchannels()*audio.getsampwidth(),
                                            "reason": "saved recording", "wake_word": "previous session"})
            except (wave.Error, EOFError, OSError):
                continue
        self.event("ready", "Waiting for the Dot")

    def event(self, kind, message):
        item = {"time": datetime.now(timezone.utc).isoformat(), "kind": kind, "message": message}
        self.events.appendleft(item)
        logging.info("%s: %s", kind, message)

    def send(self, kind, data=None):
        if self.client is not None and self.connected:
            self.client.send_voice_assistant_event(kind, data)

    async def start(self, conversation_id, flags, audio_settings, wake_word_phrase):
        await self.cancel_reply()
        await self.finish("replaced", notify=False)
        self.turn_id += 1
        self.session = {
            "started": time.monotonic(), "pcm": bytearray(), "level": 0.0,
            "speech": False, "last_voice": time.monotonic(),
            "wake_word": wake_word_phrase or "action button", "conversation_id": conversation_id,
        }
        self.event("listening", f"Triggered by {self.session['wake_word']}")
        self.send(Event.VOICE_ASSISTANT_RUN_START)
        self.send(Event.VOICE_ASSISTANT_STT_START)
        self.guard = asyncio.create_task(self.limit_recording())
        if self.pending_text:
            text, self.pending_text = self.pending_text, None
            self.reply_task = asyncio.create_task(self.text_turn(text, self.turn_id))
        # Port zero selects audio over the existing encrypted API connection.
        return 0

    async def audio(self, data: bytes, data2: bytes | None = None):
        session = self.session
        if session is None:
            return
        # TECHO5 provides mono, little-endian, signed 16-bit PCM at 16 kHz.
        # data2, when present, is an alternate audio channel, not interleaved stereo PCM.
        data = data[:len(data) // 2 * 2]
        session["pcm"].extend(data)
        if data:
            samples = struct.unpack(f"<{len(data)//2}h", data)
            level = math.sqrt(sum(s*s for s in samples) / len(samples)) / 32768
            session["level"] = level
            if level > self.config.get("speech_threshold", 0.012):
                if not session["speech"]:
                    self.send(Event.VOICE_ASSISTANT_STT_VAD_START)
                session["speech"] = True
                session["last_voice"] = time.monotonic()
        if len(session["pcm"]) >= SAMPLE_RATE * 2 * self.config.get("max_seconds", 20):
            await self.finish("duration limit")

    async def limit_recording(self):
        try:
            while self.session is not None:
                await asyncio.sleep(0.1)
                session = self.session
                if session is None:
                    return
                now = time.monotonic()
                if now - session["started"] >= self.config.get("max_seconds", 20):
                    await self.finish("duration limit")
                    return
                if session["speech"] and now - session["last_voice"] > self.config.get("silence_seconds", 1.5):
                    await self.finish("silence")
                    return
        except asyncio.CancelledError:
            pass

    async def stop(self, abort: bool):
        if abort:
            await self.cancel_reply()
        await self.finish("device stopped" if abort else "audio ended", notify=not abort)
        if abort:
            self.send(Event.VOICE_ASSISTANT_RUN_END)

    async def finish(self, reason="manual stop", notify=True):
        session, self.session = self.session, None
        guard, self.guard = self.guard, None
        if guard is not None and guard is not asyncio.current_task():
            guard.cancel()
        if session is None:
            return
        pcm = bytes(session["pcm"])
        if pcm:
            filename = datetime.now().strftime("%Y%m%d-%H%M%S-") + uuid.uuid4().hex[:8] + ".wav"
            with wave.open(str(self.directory / filename), "wb") as out:
                out.setnchannels(1)
                out.setsampwidth(2)
                out.setframerate(SAMPLE_RATE)
                out.writeframes(pcm)
            item = {"file": filename, "seconds": round(len(pcm)/(SAMPLE_RATE*2), 2),
                    "bytes": len(pcm), "reason": reason, "wake_word": session["wake_word"]}
            self.recordings.appendleft(item)
            self.event("recorded", f"Saved {item['seconds']}s: {filename} ({reason})")
        else:
            self.event("empty", f"Session ended without audio ({reason})")
        if notify:
            self.send(Event.VOICE_ASSISTANT_STT_VAD_END)
            if pcm and self.assistant is not None:
                self.reply_task = asyncio.create_task(self.respond(self.turn_id, path=self.directory / filename))
            else:
                self.send(Event.VOICE_ASSISTANT_RUN_END)

    async def cancel_reply(self):
        task, self.reply_task = self.reply_task, None
        if task is not None and task is not asyncio.current_task():
            task.cancel()
            await asyncio.gather(task, return_exceptions=True)
        self.processing = 'idle'

    async def text_turn(self, text, turn):
        # Let aioesphomeapi acknowledge the turn before closing microphone input.
        await asyncio.sleep(0.2)
        self.session = None
        if self.guard:
            self.guard.cancel()
            self.guard = None
        self.send(Event.VOICE_ASSISTANT_STT_VAD_END)
        await self.respond(turn, text=text)

    async def respond(self, turn, path=None, text=None):
        try:
            if text is None and getattr(self.assistant, 'direct_audio', False):
                self.processing = 'Gemma listening to audio'
                self.last_transcript = ''
                self.event('direct audio', 'WAV sent directly to Gemma; Whisper bypassed')
                self.send(Event.VOICE_ASSISTANT_STT_END, {'text': ''})
                self.send(Event.VOICE_ASSISTANT_INTENT_START)
                reply = await self.assistant.chat_audio(path)
                self.last_transcript = getattr(self.assistant, 'last_heard', '')
                if self.last_transcript:
                    self.event('Gemma heard', self.last_transcript)
            else:
                self.processing = 'transcribing'
                if text is None:
                    text = await asyncio.to_thread(self.assistant.transcribe, path)
                if not text or not text.strip():
                    self.event('speech', 'No speech detected; no model request sent')
                    return
                self.last_transcript = text
                self.event('heard', text)
                self.send(Event.VOICE_ASSISTANT_STT_END, {'text': text})
                self.send(Event.VOICE_ASSISTANT_INTENT_START)
                self.processing = 'thinking'
                reply = await self.assistant.chat(text)
            if turn != self.turn_id or not self.connected:
                return
            self.last_reply = reply
            self.event('model reply', reply)
            self.send(Event.VOICE_ASSISTANT_INTENT_END)
            self.processing = 'creating speech'
            pcm = await asyncio.to_thread(self.assistant.synthesize, reply)
            if turn != self.turn_id or not self.connected:
                return
            self.send(Event.VOICE_ASSISTANT_TTS_START, {'text': reply})
            self.send(Event.VOICE_ASSISTANT_TTS_STREAM_START)
            self.processing = 'speaking on Dot'
            for offset in range(0, len(pcm), 1024):
                if turn != self.turn_id or not self.connected:
                    return
                chunk = pcm[offset:offset+1024]
                self.client.send_voice_assistant_audio(chunk)
                await asyncio.sleep(len(chunk) / 32000 * 0.8)
            self.send(Event.VOICE_ASSISTANT_TTS_STREAM_END)
            self.event('speaker', f'Sent {len(pcm)/32000:.1f}s of speech back to the Dot')
        except asyncio.CancelledError:
            raise
        except Exception as exc:
            self.event('assistant error', f'{type(exc).__name__}: {exc}')
            self.send(Event.VOICE_ASSISTANT_ERROR, {'code': 'local_assistant', 'message': 'Local assistant failed; check receiver events'})
        finally:
            if turn == self.turn_id:
                self.send(Event.VOICE_ASSISTANT_RUN_END)
                self.processing = 'idle'

    def status(self):
        s = self.session
        return {"connected": self.connected, "device": self.device_name,
                "dot_host": self.config.get("dot_host", ""), "receiver_host": self.receiver_host,
                "wake_words": self.wake_words,
                "can_start": self.connected and self.wake_button is not None,
                "assistant_enabled": self.assistant is not None,
                "model": self.config.get('ollama_model', 'qwen3:0.6b'),
                "input_mode": self.config.get('input_mode', 'transcribe'),
                "processing": self.processing,
                "transcript": self.last_transcript, "reply": self.last_reply,
                "listening": s is not None,
                "audio_bytes": len(s["pcm"]) if s else 0,
                "level": round(s["level"], 4) if s else 0,
                "recordings": list(self.recordings), "events": list(self.events)}

    async def connect_forever(self):
        while True:
            ended = asyncio.Event()
            try:
                config = dict(self.config)
                config_path = ROOT / "config.local.json"
                if config_path.exists():
                    config.update(json.loads(config_path.read_text(encoding="utf-8")))
                self.config.update(config)
                if config.get('assistant_enabled') and self.assistant is None:
                    from local_assistant import LocalAssistant
                    direct = config.get('input_mode') == 'direct_audio'
                    self.event('models', 'Preparing direct audio input' if direct else 'Loading local Whisper speech recognition')
                    assistant = LocalAssistant(config, ROOT)
                    await asyncio.to_thread(assistant.warmup)
                    self.assistant = assistant
                    self.event('models', f'{"Direct audio" if direct else "Whisper"} ready; Ollama model {assistant.model_name}')
                host, key = config.get("dot_host"), config.get("noise_psk")
                if not host or not key:
                    await asyncio.sleep(2)
                    continue
                self.client = APIClient(host, 6053, None, noise_psk=key,
                                        client_info="Echo Lab test receiver", keepalive=15)

                async def disconnected(expected):
                    ended.set()

                await self.client.connect(on_stop=disconnected, login=True)
                info = await self.client.device_info()
                with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as route:
                    route.connect((host, 6053))
                    self.receiver_host = route.getsockname()[0]
                self.device_name = info.friendly_name or info.name
                entities, _ = await self.client.list_entities_services()
                wake_buttons = [entity for entity in entities
                                if type(entity).__name__ == 'ButtonInfo' and entity.name == 'Wake']
                self.wake_button = min(wake_buttons, key=lambda entity: entity.device_id, default=None)
                self.connected = True
                self.event("connected", f"{self.device_name} at {host}:6053")
                self.client.subscribe_voice_assistant(handle_start=self.start,
                                                      handle_stop=self.stop, handle_audio=self.audio)
                try:
                    voice = await self.client.get_voice_assistant_configuration(timeout=5)
                    self.wake_words = [word.wake_word for word in voice.available_wake_words
                                       if word.id in voice.active_wake_words]
                    if self.wake_words:
                        self.event("wake words", ", ".join(self.wake_words))
                except Exception:
                    self.event("wake words", "Use the Dot's action button if the wake word is unknown")
                await ended.wait()
            except asyncio.CancelledError:
                raise
            except Exception as exc:
                # Do not emit exception strings that could include connection secrets.
                self.event("connection", f"Connection unavailable ({type(exc).__name__}); retrying")
            finally:
                self.connected = False
                self.wake_button = None
                self.pending_text = None
                await self.cancel_reply()
                await self.finish("disconnected", notify=False)
                if self.client is not None:
                    try:
                        await self.client.disconnect()
                    except Exception:
                        pass
                self.client = None
            await asyncio.sleep(3)


def make_app(receiver):
    app = web.Application()

    async def home(request):
        return web.FileResponse(Path(__file__).resolve().parent / "index.html")

    async def status(request):
        return web.json_response(receiver.status())

    async def stop(request):
        await receiver.finish()
        return web.json_response({"ok": True})

    async def wake(request):
        if not receiver.connected or receiver.wake_button is None:
            raise web.HTTPConflict(text='The Dot is not ready for a microphone test')
        button = receiver.wake_button
        receiver.client.button_command(button.key, device_id=button.device_id)
        return web.json_response({"ok": True})

    async def ask(request):
        if receiver.assistant is None or not receiver.connected or receiver.wake_button is None:
            raise web.HTTPConflict(text='The local assistant is not ready')
        if receiver.session is not None or receiver.processing != 'idle' or receiver.pending_text:
            raise web.HTTPConflict(text='Finish the current turn first')
        payload = await request.json()
        text = payload.get('text', '')
        if not isinstance(text, str) or not text.strip() or len(text) > 2000:
            raise web.HTTPBadRequest(text='Enter a question between 1 and 2000 characters')
        receiver.pending_text = text.strip()
        button = receiver.wake_button
        receiver.client.button_command(button.key, device_id=button.device_id)
        return web.json_response({'ok': True}, status=202)

    async def recording(request):
        name = request.match_info["name"]
        if Path(name).name != name or not name.endswith(".wav"):
            raise web.HTTPNotFound()
        path = (receiver.directory / name).resolve()
        if path.parent != receiver.directory.resolve() or not path.is_file():
            raise web.HTTPNotFound()
        return web.FileResponse(path)

    async def lifecycle(app):
        task = asyncio.create_task(receiver.connect_forever())
        yield
        task.cancel()
        await asyncio.gather(task, return_exceptions=True)

    app.router.add_get("/", home)
    app.router.add_get("/api/status", status)
    app.router.add_post("/api/stop", stop)
    app.router.add_post("/api/wake", wake)
    app.router.add_post("/api/ask", ask)
    app.router.add_get("/recordings/{name}", recording)
    app.cleanup_ctx.append(lifecycle)
    return app


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=8765)
    args = parser.parse_args()
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(message)s")
    logging.getLogger("aioesphomeapi").setLevel(logging.CRITICAL)
    receiver = Receiver({}, ROOT / "recordings")
    # Only the local browser can access recordings. Dot audio arrives on an outbound API connection.
    web.run_app(make_app(receiver), host="127.0.0.1", port=args.port, access_log=None)

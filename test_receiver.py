import asyncio
import struct
import wave

import pytest
from aioesphomeapi.model import VoiceAssistantEventType as Event
from aiohttp.test_utils import TestClient, TestServer
from receiver import Receiver, make_app


class Device:
    def __init__(self):
        self.events = []
        self.audio = bytearray()

    def send_voice_assistant_event(self, event_type, data):
        self.events.append((event_type, data))

    def send_voice_assistant_audio(self, data):
        self.audio.extend(data)


@pytest.mark.asyncio
async def test_audio_session_produces_playable_pcm_without_alternate_channel(tmp_path):
    r = Receiver({}, tmp_path)
    r.client = Device()
    r.connected = True
    assert await r.start('test', 0, None, 'Okay Nabu') == 0
    pcm = struct.pack('<1600h', *([2000, -2000] * 800))
    await r.audio(pcm, b'not the desired channel')
    await r.stop(False)
    await r.stop(False)  # A late duplicate end must not create another file.
    assert len(r.recordings) == 1
    with wave.open(str(tmp_path / r.recordings[0]['file']), 'rb') as wav:
        assert (wav.getnchannels(), wav.getsampwidth(), wav.getframerate()) == (1, 2, 16000)
        assert wav.readframes(10000) == pcm
    assert r.client.events[-1][0] == Event.VOICE_ASSISTANT_RUN_END
    assert not r.status()['listening']
    reopened = Receiver({}, tmp_path)
    assert reopened.recordings[0]['file'] == r.recordings[0]['file']
    assert reopened.recordings[0]['bytes'] == len(pcm)


@pytest.mark.asyncio
async def test_silent_microphone_cannot_record_indefinitely(tmp_path):
    r = Receiver({'max_seconds': 0.05}, tmp_path)
    await r.start('', 0, None, None)
    await r.audio(b'\x00\x00' * 160)
    await asyncio.sleep(0.2)
    assert r.session is None
    assert len(r.recordings) == 1
    assert r.recordings[0]['reason'] == 'duration limit'


@pytest.mark.asyncio
async def test_http_status_hides_secrets_and_recording_route_cannot_escape(tmp_path):
    secret = 'this-must-never-be-returned'
    r = Receiver({'noise_psk': secret}, tmp_path / 'audio')
    (tmp_path / 'private.wav').write_bytes(b'secret')
    app = make_app(r)
    # Avoid a real device connection in this HTTP security/format test.
    app.cleanup_ctx.clear()
    async with TestClient(TestServer(app)) as client:
        response = await client.get('/api/status')
        assert response.status == 200
        assert secret not in await response.text()
        response = await client.get('/recordings/..%2Fprivate.wav')
        assert response.status == 404
        assert (await client.get('/')).status == 200
        assert (await client.post('/api/wake')).status == 409


@pytest.mark.asyncio
async def test_local_answer_is_bracketed_and_streamed_as_pcm_to_dot(tmp_path):
    class Backend:
        def transcribe(self, path):
            return 'Say hello'

        async def chat(self, text):
            assert text == 'Say hello'
            return 'Hello from your local model.'

        def synthesize(self, text):
            assert text == 'Hello from your local model.'
            return b'\x10\x00' * 160

    r = Receiver({}, tmp_path)
    r.client = Device()
    r.connected = True
    r.assistant = Backend()
    await r.start('', 0, None, 'Alexa')
    await r.audio(b'\x01\x00' * 320)
    await r.stop(False)
    await r.reply_task
    kinds = [kind for kind, data in r.client.events]
    assert kinds.index(Event.VOICE_ASSISTANT_TTS_STREAM_START) < kinds.index(Event.VOICE_ASSISTANT_TTS_STREAM_END)
    assert kinds[-1] == Event.VOICE_ASSISTANT_RUN_END
    assert r.client.audio == b'\x10\x00' * 160
    assert r.status()['reply'] == 'Hello from your local model.'
    assert r.processing == 'idle'

"""Local audio/text inference through Ollama, with offline Windows speech output."""
import asyncio
import base64
import json
from pathlib import Path
import re
import uuid
import wave

from aiohttp import ClientSession, ClientTimeout


class LocalAssistant:
    def __init__(self, config, root: Path, base_url='http://127.0.0.1:11434'):
        self.config = config
        self.root = root
        self.direct_audio = config.get('input_mode', 'transcribe') == 'direct_audio'
        self.model_name = config.get('ollama_model', 'gemma4:e4b' if self.direct_audio else 'qwen3:0.6b')
        self.base_url = base_url.rstrip('/')
        self.whisper = None
        self.messages = []
        self.last_heard = ''

    def warmup(self):
        if self.direct_audio:
            return  # Voice questions go straight to Gemma; no speech recognizer is loaded.
        from faster_whisper import WhisperModel
        self.whisper = WhisperModel(
            self.config.get('whisper_model', 'tiny.en'), device='cpu', compute_type='int8',
            cpu_threads=4, download_root=str(self.root / 'models' / 'whisper'),
            local_files_only=True,
        )

    def transcribe(self, path):
        if self.whisper is None:
            self.warmup()
        segments, _ = self.whisper.transcribe(
            str(path), language='en', beam_size=1, vad_filter=True,
            condition_on_previous_text=False,
        )
        return ' '.join(segment.text.strip() for segment in segments).strip()

    async def chat(self, text):
        return await self._request({'role': 'user', 'content': text})

    async def chat_audio(self, path):
        with wave.open(str(path), 'rb') as audio:
            if (audio.getframerate(), audio.getnchannels(), audio.getsampwidth()) != (16000, 1, 2):
                raise ValueError('Direct audio requires a 16 kHz mono 16-bit WAV recording')
        # Ollama's Gemma audio intake accepts WAV bytes through its media/images field.
        # The audios field is not used: some versions silently ignore it.
        message = {'role': 'user', 'content': 'Listen and answer the spoken question.',
                   'images': [base64.b64encode(Path(path).read_bytes()).decode('ascii')]}
        self.last_heard = ''
        return await self._request(message, audio=True)

    async def _request(self, message, audio=False):
        system = ('You are a helpful local voice assistant speaking through a small speaker. '
                  'Answer in one or two short sentences, plain spoken English, with no Markdown. '
                  'Do not claim to control devices or perform actions. Do not include reasoning.')
        if audio:
            system += (' The audio is the user speaking to you. Listen carefully to the actual spoken words. '
                       'Return JSON with heard containing those words and answer containing a brief helpful '
                       'response to that exact question. If unclear, ask the user to repeat instead of guessing.')
        request = {
            'model': self.model_name, 'stream': False, 'think': False, 'keep_alive': '30m',
            'messages': [{'role': 'system', 'content': system}] + self.messages[-6:] + [message],
            'options': {'num_ctx': 4096 if self.direct_audio else 2048, 'num_predict': 256, 'temperature': 0},
        }
        if audio:
            request['format'] = {
                'type': 'object',
                'properties': {'heard': {'type': 'string'}, 'answer': {'type': 'string'}},
                'required': ['heard', 'answer'], 'additionalProperties': False,
            }
        async with ClientSession(timeout=ClientTimeout(total=90)) as session:
            async with session.post(self.base_url + '/api/chat', json=request) as response:
                response.raise_for_status()
                result = await response.json()
        content = result['message']['content']
        if audio:
            interpreted = json.loads(content)
            self.last_heard = interpreted['heard']
            content = interpreted['answer']
        reply = re.sub(r'<think>.*?</think>', '', content, flags=re.S)
        reply = re.sub(r'[*#`]', '', reply).strip()[:1000]
        if not reply:
            raise RuntimeError('Ollama returned an empty spoken response')
        self.messages.extend([message, {'role': 'assistant', 'content': result['message']['content'] if audio else reply}])
        self.messages = self.messages[-6:]
        return reply

    def synthesize(self, text):
        import pythoncom
        import win32com.client
        folder = self.root / 'replies'
        folder.mkdir(exist_ok=True)
        path = folder / (uuid.uuid4().hex + '.wav')
        pythoncom.CoInitialize()
        stream = voice = None
        try:
            voice = win32com.client.Dispatch('SAPI.SpVoice')
            voice.Rate = 0
            stream = win32com.client.Dispatch('SAPI.SpFileStream')
            stream.Format.Type = 18  # SAFT16kHz16BitMono: the Dot's API speech format.
            stream.Open(str(path), 3, False)
            voice.AudioOutputStream = stream
            voice.Speak(text, 16)  # SVSFIsNotXML: speak generated text literally.
            stream.Close()
            stream = None
        finally:
            if stream is not None:
                stream.Close()
            stream = voice = None
            pythoncom.CoUninitialize()
        with wave.open(str(path), 'rb') as audio:
            if (audio.getframerate(), audio.getnchannels(), audio.getsampwidth()) != (16000, 1, 2):
                raise RuntimeError('Unexpected TTS audio format')
            return audio.readframes(audio.getnframes())

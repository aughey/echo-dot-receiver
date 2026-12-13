"""Local Whisper -> Ollama -> Windows SAPI speech, with no cloud inference."""
import asyncio
from pathlib import Path
import re
import uuid
import wave

from aiohttp import ClientSession, ClientTimeout


class LocalAssistant:
    def __init__(self, config, root: Path):
        self.config = config
        self.root = root
        self.model_name = config.get('ollama_model', 'qwen3:0.6b')
        self.whisper = None
        self.messages = []

    def warmup(self):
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
        system = ('You are a helpful local voice assistant speaking through a small speaker. '
                  'Answer in one or two short sentences, plain spoken English, with no Markdown. '
                  'Do not claim to control devices or perform actions. Do not include reasoning. /no_think')
        request = {
            'model': self.model_name, 'stream': False, 'think': False, 'keep_alive': '30m',
            'messages': [{'role': 'system', 'content': system}] + self.messages[-6:] +
                        [{'role': 'user', 'content': text}],
            'options': {'num_ctx': 2048, 'num_predict': 128, 'temperature': 0.4},
        }
        async with ClientSession(timeout=ClientTimeout(total=90)) as session:
            async with session.post('http://127.0.0.1:11434/api/chat', json=request) as response:
                response.raise_for_status()
                result = await response.json()
        reply = re.sub(r'<think>.*?</think>', '', result['message']['content'], flags=re.S)
        reply = re.sub(r'[*#`]', '', reply).strip()[:1000]
        if not reply:
            raise RuntimeError('Ollama returned an empty spoken response')
        self.messages.extend([{'role': 'user', 'content': text}, {'role': 'assistant', 'content': reply}])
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

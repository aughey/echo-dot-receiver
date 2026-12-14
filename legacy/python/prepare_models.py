"""Download the local speech model once when setting up another computer."""
import json
from pathlib import Path

root = Path(__file__).resolve().parents[2]
config_path = root / 'config.local.json'
config = json.loads(config_path.read_text()) if config_path.exists() else {}
if config.get('input_mode', 'direct_audio') == 'direct_audio':
    print('Direct audio mode needs no Whisper model. Run: ollama pull gemma4:e4b')
else:
    from faster_whisper import WhisperModel
    WhisperModel(config.get('whisper_model', 'tiny.en'), device='cpu', compute_type='int8',
                 download_root=str(root / 'models' / 'whisper'))
    print('Speech model cached. Ollama model: ollama pull qwen3:0.6b')

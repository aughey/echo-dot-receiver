"""Download the local speech model once when setting up another computer."""
import json
from pathlib import Path
from faster_whisper import WhisperModel

root = Path(__file__).resolve().parent
config_path = root / 'config.local.json'
config = json.loads(config_path.read_text()) if config_path.exists() else {}
WhisperModel(config.get('whisper_model', 'tiny.en'), device='cpu', compute_type='int8',
             download_root=str(root / 'models' / 'whisper'))
print('Speech model cached. Ollama model: ollama pull qwen3:0.6b')

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{net::Ipv4Addr, path::Path};

#[derive(Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub port: u16,
    pub dot_host: String,
    pub dot_port: u16,
    pub noise_psk: String,
    pub ollama_url: String,
    pub ollama_model: String,
    pub agent_model: String,
    pub assistant_enabled: bool,
    pub device_enabled: bool,
    pub input_mode: String,
    pub speech_threshold: f32,
    pub silence_seconds: f32,
    pub max_seconds: u32,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            port: 8765,
            dot_host: String::new(),
            dot_port: 6053,
            noise_psk: String::new(),
            ollama_url: "http://127.0.0.1:11434".into(),
            ollama_model: "gemma4:e4b".into(),
            agent_model: "gemma4:e4b".into(),
            assistant_enabled: true,
            device_enabled: true,
            input_mode: "direct_audio".into(),
            speech_threshold: 0.012,
            silence_seconds: 1.5,
            max_seconds: 20,
        }
    }
}
impl Config {
    pub fn load(root: &Path) -> Result<Self> {
        let path = root.join("config.local.json");
        let config: Self = if path.exists() {
            serde_json::from_slice(&std::fs::read(path)?).context("Invalid local configuration")?
        } else {
            Self::default()
        };
        ensure!(
            (1..=120).contains(&config.max_seconds),
            "max_seconds must be 1..120"
        );
        ensure!(
            config.port != 0 && config.dot_port != 0,
            "ports must be nonzero"
        );
        ensure!(
            config.input_mode == "direct_audio",
            "Rust supports direct_audio; use legacy Python for transcribe mode"
        );
        ensure!(
            config.silence_seconds.is_finite() && (0.1..=30.).contains(&config.silence_seconds),
            "invalid silence_seconds"
        );
        ensure!(
            config.speech_threshold.is_finite() && (0.0..=1.0).contains(&config.speech_threshold),
            "invalid speech_threshold"
        );
        let url = reqwest::Url::parse(&config.ollama_url)?;
        ensure!(
            matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
                && url.scheme() == "http",
            "Ollama must use local HTTP"
        );
        Ok(config)
    }
    pub fn address(&self) -> (Ipv4Addr, u16) {
        (Ipv4Addr::LOCALHOST, self.port)
    }
}

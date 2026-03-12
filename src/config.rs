use crate::error::AppError;
use dirs::home_dir;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const DEFAULT_MODEL: &str = "grok-4.20-beta";
const DEFAULT_GUDA_BASE_URL: &str = "https://code.guda.studio";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct FileConfig {
    model: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Config {
    config_dir_override: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ConfigInfo {
    #[serde(rename = "GUDA_BASE_URL")]
    pub guda_base_url: String,
    #[serde(rename = "GUDA_API_KEY")]
    pub guda_api_key: String,
    #[serde(rename = "GROK_API_URL")]
    pub grok_api_url: String,
    #[serde(rename = "GROK_API_KEY")]
    pub grok_api_key: String,
    #[serde(rename = "GROK_MODEL")]
    pub grok_model: String,
    #[serde(rename = "GROK_DEBUG")]
    pub grok_debug: bool,
    #[serde(rename = "GROK_LOG_LEVEL")]
    pub grok_log_level: String,
    #[serde(rename = "GROK_LOG_DIR")]
    pub grok_log_dir: String,
    #[serde(rename = "TAVILY_API_URL")]
    pub tavily_api_url: String,
    #[serde(rename = "TAVILY_ENABLED")]
    pub tavily_enabled: bool,
    #[serde(rename = "TAVILY_API_KEY")]
    pub tavily_api_key: String,
    #[serde(rename = "FIRECRAWL_API_URL")]
    pub firecrawl_api_url: String,
    #[serde(rename = "FIRECRAWL_API_KEY")]
    pub firecrawl_api_key: String,
    pub config_status: String,
    pub using_deprecated_guda_env: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self { config_dir_override: None }
    }
}

impl Config {
    pub fn with_config_dir(config_dir_override: Option<PathBuf>) -> Self {
        Self { config_dir_override }
    }

    pub fn debug_enabled(&self) -> bool {
        env_bool("GROK_DEBUG", false)
    }

    pub fn retry_max_attempts(&self) -> u32 {
        env::var("GROK_RETRY_MAX_ATTEMPTS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(3)
    }

    pub fn retry_multiplier(&self) -> f64 {
        env::var("GROK_RETRY_MULTIPLIER")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1.0)
    }

    pub fn retry_max_wait(&self) -> u64 {
        env::var("GROK_RETRY_MAX_WAIT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(10)
    }

    pub fn config_dir(&self) -> PathBuf {
        if let Some(dir) = &self.config_dir_override {
            return dir.clone();
        }
        if let Some(home) = home_dir() {
            return home.join(".config").join("grok-search");
        }
        PathBuf::from(".grok-search")
    }

    pub fn config_file(&self) -> PathBuf {
        self.config_dir().join("config.json")
    }

    fn load_file_config(&self) -> FileConfig {
        let path = self.config_file();
        fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str::<FileConfig>(&raw).ok())
            .unwrap_or_default()
    }

    pub fn save_model(&self, model: &str) -> Result<(), AppError> {
        fs::create_dir_all(self.config_dir())?;
        let file = FileConfig { model: Some(model.to_string()) };
        fs::write(self.config_file(), serde_json::to_vec_pretty(&file)?)?;
        Ok(())
    }

    pub fn guda_base_url(&self) -> String {
        env::var("GUDA_BASE_URL").unwrap_or_else(|_| DEFAULT_GUDA_BASE_URL.to_string())
    }

    pub fn guda_api_key(&self) -> Option<String> {
        env::var("GUDA_API_KEY").ok().filter(|s| !s.is_empty())
    }

    pub fn using_deprecated_guda_env(&self) -> bool {
        self.guda_api_key().is_some()
            || env::var("GUDA_BASE_URL").ok().filter(|s| !s.is_empty()).is_some()
    }

    pub fn grok_api_url(&self) -> Result<String, AppError> {
        if let Some(url) = env::var("GROK_API_URL").ok().filter(|s| !s.is_empty()) {
            return Ok(url);
        }
        if self.guda_api_key().is_some() {
            return Ok(format!("{}/grok/v1", self.guda_base_url().trim_end_matches('/')));
        }
        Err(AppError::message("Grok API URL 未配置，请设置 GROK_API_URL"))
    }

    pub fn grok_api_key(&self) -> Result<String, AppError> {
        if let Some(key) = env::var("GROK_API_KEY").ok().filter(|s| !s.is_empty()) {
            return Ok(key);
        }
        if let Some(key) = self.guda_api_key() {
            return Ok(key);
        }
        Err(AppError::message("Grok API Key 未配置，请设置 GROK_API_KEY"))
    }

    pub fn tavily_enabled(&self) -> bool {
        env_bool("TAVILY_ENABLED", true)
    }

    pub fn tavily_api_url(&self) -> String {
        if let Some(url) = env::var("TAVILY_API_URL").ok().filter(|s| !s.is_empty()) {
            return url;
        }
        if self.guda_api_key().is_some() {
            return format!("{}/tavily", self.guda_base_url().trim_end_matches('/'));
        }
        "https://api.tavily.com".to_string()
    }

    pub fn tavily_api_key(&self) -> Option<String> {
        env::var("TAVILY_API_KEY")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| self.guda_api_key())
    }

    pub fn firecrawl_api_url(&self) -> String {
        if let Some(url) = env::var("FIRECRAWL_API_URL").ok().filter(|s| !s.is_empty()) {
            return url;
        }
        if self.guda_api_key().is_some() {
            return format!("{}/firecrawl", self.guda_base_url().trim_end_matches('/'));
        }
        "https://api.firecrawl.dev/v2".to_string()
    }

    pub fn firecrawl_api_key(&self) -> Option<String> {
        env::var("FIRECRAWL_API_KEY")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| self.guda_api_key())
    }

    pub fn log_level(&self) -> String {
        env::var("GROK_LOG_LEVEL")
            .unwrap_or_else(|_| "INFO".to_string())
            .to_uppercase()
    }

    pub fn log_dir(&self) -> PathBuf {
        let configured = env::var("GROK_LOG_DIR").unwrap_or_else(|_| "logs".to_string());
        let candidate = PathBuf::from(&configured);
        if candidate.is_absolute() {
            return candidate;
        }
        if let Some(home) = home_dir() {
            return home.join(".config").join("grok-search").join(&configured);
        }
        Path::new(".").join(configured)
    }

    pub fn grok_model(&self) -> String {
        let raw = env::var("GROK_MODEL")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| self.load_file_config().model)
            .unwrap_or_else(|| DEFAULT_MODEL.to_string());
        self.apply_model_suffix(&raw).unwrap_or(raw)
    }

    pub fn apply_model_suffix(&self, model: &str) -> Result<String, AppError> {
        let url = self.grok_api_url()?;
        if url.to_lowercase().contains("openrouter") && !model.ends_with(":online") {
            return Ok(format!("{model}:online"));
        }
        Ok(model.to_string())
    }

    pub fn mask_api_key(&self, key: Option<&str>) -> String {
        let Some(key) = key else {
            return "未配置".to_string();
        };
        if key.len() <= 8 {
            return "***".to_string();
        }
        format!("{}{}{}", &key[..4], "*".repeat(key.len() - 8), &key[key.len() - 4..])
    }

    pub fn get_config_info(&self) -> ConfigInfo {
        let grok_api_url = self.grok_api_url().unwrap_or_else(|_| "未配置".to_string());
        let grok_api_key = self.grok_api_key().ok();
        let config_status = if grok_api_key.is_some() && grok_api_url != "未配置" {
            "✅ 配置完整".to_string()
        } else {
            "❌ 配置错误".to_string()
        };

        ConfigInfo {
            guda_base_url: self.guda_base_url(),
            guda_api_key: self.mask_api_key(self.guda_api_key().as_deref()),
            grok_api_url,
            grok_api_key: self.mask_api_key(grok_api_key.as_deref()),
            grok_model: self.grok_model(),
            grok_debug: self.debug_enabled(),
            grok_log_level: self.log_level(),
            grok_log_dir: self.log_dir().display().to_string(),
            tavily_api_url: self.tavily_api_url(),
            tavily_enabled: self.tavily_enabled(),
            tavily_api_key: self.mask_api_key(self.tavily_api_key().as_deref()),
            firecrawl_api_url: self.firecrawl_api_url(),
            firecrawl_api_key: self.mask_api_key(self.firecrawl_api_key().as_deref()),
            config_status,
            using_deprecated_guda_env: self.using_deprecated_guda_env(),
        }
    }
}

fn env_bool(name: &str, default: bool) -> bool {
    env::var(name)
        .ok()
        .map(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(default)
}

#[cfg(test)]
mod tests {
    use super::Config;
    use std::path::PathBuf;

    #[test]
    fn mask_api_key_masks_middle() {
        let config = Config::default();
        assert_eq!(config.mask_api_key(Some("abcdefgh1234")), "abcd****1234");
    }

    #[test]
    fn config_dir_override_is_used() {
        let config = Config::with_config_dir(Some(PathBuf::from("/tmp/grok-search-test")));
        assert_eq!(config.config_file(), PathBuf::from("/tmp/grok-search-test/config.json"));
    }
}

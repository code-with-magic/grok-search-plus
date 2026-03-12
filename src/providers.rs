use crate::config::Config;
use crate::error::AppError;
use crate::utils::{FETCH_PROMPT, RANK_SOURCES_PROMPT, SEARCH_PROMPT, URL_DESCRIBE_PROMPT, local_time_context};
use chrono::{DateTime, Utc};
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, RETRY_AFTER};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::time::{Duration, sleep};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrokProvider {
    pub api_url: String,
    pub api_key: String,
    pub model: String,
    pub retry_max_attempts: u32,
    pub retry_multiplier: f64,
    pub retry_max_wait: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TavilySearchResult {
    pub title: String,
    pub url: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FirecrawlSearchResult {
    pub title: String,
    pub url: String,
    pub description: String,
}

impl GrokProvider {
    pub fn new(
        api_url: String,
        api_key: String,
        model: String,
        retry_max_attempts: u32,
        retry_multiplier: f64,
        retry_max_wait: u64,
    ) -> Self {
        Self {
            api_url,
            api_key,
            model,
            retry_max_attempts,
            retry_multiplier,
            retry_max_wait,
        }
    }

    pub async fn fetch_available_models(&self) -> Result<Vec<String>, AppError> {
        let client = reqwest::Client::new();
        let response = client
            .get(format!("{}/models", self.api_url.trim_end_matches('/')))
            .header(AUTHORIZATION, format!("Bearer {}", self.api_key))
            .header(CONTENT_TYPE, "application/json")
            .send()
            .await?;
        let data: serde_json::Value = response.error_for_status()?.json().await?;
        Ok(data
            .get("data")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .filter_map(|item| item.get("id").and_then(|v| v.as_str()).map(ToOwned::to_owned))
            .collect())
    }

    pub async fn search(&self, query: &str, platform: &str) -> Result<String, AppError> {
        self.chat_completion(
            SEARCH_PROMPT,
            &format!("{}\n{}{}", local_time_context(), query, platform_suffix(platform)),
        )
        .await
    }

    pub async fn fetch_url(&self, url: &str) -> Result<String, AppError> {
        self.chat_completion(FETCH_PROMPT, &format!("{url}\n获取该网页内容并返回其结构化Markdown格式"))
            .await
    }

    pub async fn describe_url(&self, url: &str) -> Result<String, AppError> {
        self.chat_completion(URL_DESCRIBE_PROMPT, url).await
    }

    pub async fn rank_sources(&self, query: &str, sources_text: &str) -> Result<String, AppError> {
        self.chat_completion(RANK_SOURCES_PROMPT, &format!("Query: {query}\n\n{sources_text}"))
            .await
    }

    async fn chat_completion(&self, system_prompt: &str, user_prompt: &str) -> Result<String, AppError> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(6))
            .timeout(Duration::from_secs(120))
            .build()?;

        let payload = json!({
            "model": self.model,
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": user_prompt }
            ],
            "stream": true
        });

        let max_attempts = (self.retry_max_attempts as usize).saturating_add(1);
        for attempt in 0..max_attempts {
            let response = client
                .post(format!("{}/chat/completions", self.api_url.trim_end_matches('/')))
                .header(AUTHORIZATION, format!("Bearer {}", self.api_key))
                .header(CONTENT_TYPE, "application/json")
                .json(&payload)
                .send()
                .await;

            match response {
                Ok(response) => {
                    if let Err(error) = response.error_for_status_ref() {
                        if attempt + 1 < max_attempts && is_retryable_status(error.status()) {
                            sleep(retry_delay(
                                response.headers().get(RETRY_AFTER),
                                attempt,
                                self.retry_multiplier,
                                self.retry_max_wait,
                            ))
                            .await;
                            continue;
                        }
                        return Err(AppError::Http(error));
                    }
                    let body = response.text().await?;
                    return Ok(parse_streaming_response(&body));
                }
                Err(error) => {
                    if attempt + 1 == max_attempts {
                        return Err(AppError::Http(error));
                    }
                    sleep(retry_delay(
                        None,
                        attempt,
                        self.retry_multiplier,
                        self.retry_max_wait,
                    ))
                    .await;
                }
            }
        }
        Err(AppError::message("Grok request exhausted retries"))
    }
}

pub async fn tavily_extract(config: &Config, url: &str) -> Result<Option<String>, AppError> {
    let Some(api_key) = config.tavily_api_key() else {
        return Ok(None);
    };
    let client = reqwest::Client::new();
    let response = client
        .post(format!("{}/extract", config.tavily_api_url().trim_end_matches('/')))
        .header(AUTHORIZATION, format!("Bearer {api_key}"))
        .header(CONTENT_TYPE, "application/json")
        .json(&json!({"urls": [url], "format": "markdown"}))
        .send()
        .await?;
    let data: serde_json::Value = response.error_for_status()?.json().await?;
    Ok(data
        .get("results")
        .and_then(|v| v.as_array())
        .and_then(|items| items.first())
        .and_then(|item| item.get("raw_content"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned))
}

pub async fn tavily_search(
    config: &Config,
    query: &str,
    max_results: usize,
) -> Result<Option<Vec<TavilySearchResult>>, AppError> {
    let Some(api_key) = config.tavily_api_key() else {
        return Ok(None);
    };
    let client = reqwest::Client::new();
    let response = client
        .post(format!("{}/search", config.tavily_api_url().trim_end_matches('/')))
        .header(AUTHORIZATION, format!("Bearer {api_key}"))
        .header(CONTENT_TYPE, "application/json")
        .json(&json!({
            "query": query,
            "max_results": max_results,
            "search_depth": "advanced",
            "include_raw_content": false,
            "include_answer": false
        }))
        .send()
        .await?;
    let data: serde_json::Value = response.error_for_status()?.json().await?;
    Ok(data
        .get("results")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .map(|item| TavilySearchResult {
                    title: item.get("title").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
                    url: item.get("url").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
                    content: item.get("content").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
                })
                .filter(|item| !item.url.is_empty())
                .collect::<Vec<_>>()
        })
        .filter(|items| !items.is_empty()))
}

pub async fn tavily_map(
    config: &Config,
    url: &str,
    instructions: &str,
    max_depth: i64,
    max_breadth: i64,
    limit: i64,
    timeout: i64,
) -> Result<serde_json::Value, AppError> {
    let Some(api_key) = config.tavily_api_key() else {
        return Err(AppError::message("配置错误: TAVILY_API_KEY 未配置，请设置环境变量 TAVILY_API_KEY"));
    };
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs((timeout.max(10) + 10) as u64))
        .build()?;
    let mut body = json!({
        "url": url,
        "max_depth": max_depth,
        "max_breadth": max_breadth,
        "limit": limit,
        "timeout": timeout,
    });
    if !instructions.trim().is_empty() {
        body["instructions"] = json!(instructions);
    }
    let response = client
        .post(format!("{}/map", config.tavily_api_url().trim_end_matches('/')))
        .header(AUTHORIZATION, format!("Bearer {api_key}"))
        .header(CONTENT_TYPE, "application/json")
        .json(&body)
        .send()
        .await?;
    Ok(response.error_for_status()?.json().await?)
}

pub async fn firecrawl_search(
    config: &Config,
    query: &str,
    limit: usize,
) -> Result<Option<Vec<FirecrawlSearchResult>>, AppError> {
    let Some(api_key) = config.firecrawl_api_key() else {
        return Ok(None);
    };
    let client = reqwest::Client::new();
    let response = client
        .post(format!("{}/search", config.firecrawl_api_url().trim_end_matches('/')))
        .header(AUTHORIZATION, format!("Bearer {api_key}"))
        .header(CONTENT_TYPE, "application/json")
        .json(&json!({"query": query, "limit": limit}))
        .send()
        .await?;
    let data: serde_json::Value = response.error_for_status()?.json().await?;
    Ok(data
        .get("data")
        .and_then(|v| v.get("web"))
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .map(|item| FirecrawlSearchResult {
                    title: item.get("title").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
                    url: item.get("url").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
                    description: item.get("description").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
                })
                .filter(|item| !item.url.is_empty())
                .collect::<Vec<_>>()
        })
        .filter(|items| !items.is_empty()))
}

pub async fn firecrawl_scrape(config: &Config, url: &str) -> Result<Option<String>, AppError> {
    let Some(api_key) = config.firecrawl_api_key() else {
        return Ok(None);
    };
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(90))
        .build()?;
    for attempt in 0..config.retry_max_attempts() {
        let response = client
            .post(format!("{}/scrape", config.firecrawl_api_url().trim_end_matches('/')))
            .header(AUTHORIZATION, format!("Bearer {api_key}"))
            .header(CONTENT_TYPE, "application/json")
            .json(&json!({
                "url": url,
                "formats": ["markdown"],
                "timeout": 60000,
                "waitFor": ((attempt + 1) * 1500) as i64
            }))
            .send()
            .await?;
        let data: serde_json::Value = response.error_for_status()?.json().await?;
        if let Some(markdown) = data
            .get("data")
            .and_then(|v| v.get("markdown"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Ok(Some(markdown.to_string()));
        }
    }
    Ok(None)
}

fn platform_suffix(platform: &str) -> String {
    if platform.trim().is_empty() {
        String::new()
    } else {
        format!(
            "\n\nYou should search the web for the information you need, and focus on these platform: {}\n",
            platform
        )
    }
}

fn parse_streaming_response(raw: &str) -> String {
    let mut content = String::new();
    let mut full_body_buffer = Vec::new();
    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        full_body_buffer.push(line.to_string());
        if !line.starts_with("data:") {
            continue;
        }
        if matches!(line, "data: [DONE]" | "data:[DONE]") {
            continue;
        }
        if let Ok(data) = serde_json::from_str::<serde_json::Value>(line.trim_start_matches("data:").trim()) {
            if let Some(chunk) = data
                .get("choices")
                .and_then(|v| v.as_array())
                .and_then(|items| items.first())
                .and_then(|item| item.get("delta"))
                .and_then(|delta| delta.get("content"))
                .and_then(|v| v.as_str())
            {
                content.push_str(chunk);
            }
        }
    }
    if content.is_empty() {
        if let Ok(data) = serde_json::from_str::<serde_json::Value>(&full_body_buffer.join("")) {
            if let Some(content_value) = data
                .get("choices")
                .and_then(|v| v.as_array())
                .and_then(|items| items.first())
                .and_then(|item| item.get("message"))
                .and_then(|message| message.get("content"))
                .and_then(|v| v.as_str())
            {
                return content_value.to_string();
            }
        }
    }
    content
}

fn is_retryable_status(status: Option<reqwest::StatusCode>) -> bool {
    matches!(
        status,
        Some(reqwest::StatusCode::REQUEST_TIMEOUT)
            | Some(reqwest::StatusCode::TOO_MANY_REQUESTS)
            | Some(reqwest::StatusCode::INTERNAL_SERVER_ERROR)
            | Some(reqwest::StatusCode::BAD_GATEWAY)
            | Some(reqwest::StatusCode::SERVICE_UNAVAILABLE)
            | Some(reqwest::StatusCode::GATEWAY_TIMEOUT)
    )
}

fn retry_delay(
    retry_after: Option<&reqwest::header::HeaderValue>,
    attempt: usize,
    retry_multiplier: f64,
    retry_max_wait: u64,
) -> Duration {
    if let Some(retry_after) = retry_after {
        if let Ok(text) = retry_after.to_str() {
            if let Ok(seconds) = text.parse::<u64>() {
                return Duration::from_secs(seconds.min(retry_max_wait.max(1)));
            }
            if let Ok(date) = DateTime::parse_from_rfc2822(text) {
                let diff = date.with_timezone(&Utc).signed_duration_since(Utc::now());
                if diff.num_seconds() > 0 {
                    return Duration::from_secs((diff.num_seconds() as u64).min(retry_max_wait.max(1)));
                }
            }
        }
    }
    let multiplier = if retry_multiplier.is_finite() && retry_multiplier > 0.0 {
        retry_multiplier
    } else {
        1.0
    };
    let base = multiplier * 2f64.powi(attempt as i32);
    let capped = base.ceil().max(1.0).min(retry_max_wait.max(1) as f64);
    Duration::from_secs(capped as u64)
}

#[cfg(test)]
mod tests {
    use super::retry_delay;
    use http::HeaderValue;
    use tokio::time::Duration;

    #[test]
    fn retry_delay_uses_multiplier_and_cap() {
        assert_eq!(retry_delay(None, 0, 1.0, 10), Duration::from_secs(1));
        assert_eq!(retry_delay(None, 1, 1.5, 10), Duration::from_secs(3));
        assert_eq!(retry_delay(None, 10, 2.0, 5), Duration::from_secs(5));
    }

    #[test]
    fn retry_delay_respects_retry_after_header() {
        let header = HeaderValue::from_static("7");
        assert_eq!(retry_delay(Some(&header), 0, 1.0, 10), Duration::from_secs(7));
        assert_eq!(retry_delay(Some(&header), 0, 1.0, 5), Duration::from_secs(5));
    }
}

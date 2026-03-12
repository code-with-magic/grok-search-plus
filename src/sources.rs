use lru::LruCache;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::num::NonZeroUsize;
use tokio::sync::Mutex;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SourceItem {
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
}

#[derive(Debug)]
pub struct SourcesCache {
    inner: Mutex<LruCache<String, Vec<SourceItem>>>,
}

impl SourcesCache {
    pub fn new(max_size: usize) -> Self {
        Self {
            inner: Mutex::new(LruCache::new(NonZeroUsize::new(max_size.max(1)).expect("non-zero"))),
        }
    }

    pub async fn set(&self, session_id: String, sources: Vec<SourceItem>) {
        self.inner.lock().await.put(session_id, sources);
    }

    pub async fn get(&self, session_id: &str) -> Option<Vec<SourceItem>> {
        self.inner.lock().await.get(session_id).cloned()
    }
}

pub fn new_session_id() -> String {
    Uuid::new_v4().simple().to_string()[..12].to_string()
}

pub fn merge_sources(lists: impl IntoIterator<Item = Vec<SourceItem>>) -> Vec<SourceItem> {
    let mut seen = std::collections::HashSet::new();
    let mut merged = Vec::new();
    for list in lists {
        for item in list {
            if item.url.trim().is_empty() {
                continue;
            }
            if seen.insert(item.url.clone()) {
                merged.push(item);
            }
        }
    }
    merged
}

pub fn json_values_to_sources(values: Vec<Value>) -> Vec<SourceItem> {
    values
        .into_iter()
        .filter_map(|value| {
            let url = value.get("url")?.as_str()?.trim().to_string();
            if url.is_empty() {
                return None;
            }
            Some(SourceItem {
                url,
                title: value.get("title").and_then(Value::as_str).map(ToOwned::to_owned),
                description: value
                    .get("description")
                    .or_else(|| value.get("content"))
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
                provider: value.get("provider").and_then(Value::as_str).map(ToOwned::to_owned),
            })
        })
        .collect()
}

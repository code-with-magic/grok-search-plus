use crate::config::Config;
use crate::planning::PlanningEngine;
use crate::sources::SourcesCache;
use std::sync::Arc;
use tokio::sync::Mutex;

#[derive(Debug, Clone)]
pub struct AppState {
    pub config: Config,
    pub sources_cache: Arc<SourcesCache>,
    pub planning_engine: Arc<PlanningEngine>,
    pub available_models: Arc<Mutex<std::collections::HashMap<(String, String), Vec<String>>>>,
}

impl AppState {
    pub fn new(config: Config) -> Self {
        Self {
            config,
            sources_cache: Arc::new(SourcesCache::new(256)),
            planning_engine: Arc::new(PlanningEngine::new()),
            available_models: Arc::new(Mutex::new(std::collections::HashMap::new())),
        }
    }
}

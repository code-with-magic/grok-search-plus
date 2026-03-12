use crate::app::AppState;
use crate::error::AppError;
use crate::planning::parse_parallel_groups;
use crate::providers::{
    FirecrawlSearchResult, GrokProvider, TavilySearchResult, firecrawl_scrape, firecrawl_search,
    tavily_extract, tavily_map, tavily_search,
};
use crate::sources::{SourceItem, json_values_to_sources, merge_sources, new_session_id};
use crate::utils::{split_answer_and_sources, split_csv};
use rmcp::{
    ErrorData as McpError,
    Json, ServerHandler,
    handler::server::{
        router::tool::ToolRouter,
        wrapper::Parameters,
    },
    model::*,
    tool, tool_handler, tool_router,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct GrokSearchServer {
    pub state: AppState,
    tool_router: ToolRouter<Self>,
}

impl GrokSearchServer {
    pub fn new(state: AppState) -> Self {
        Self {
            state,
            tool_router: Self::tool_router(),
        }
    }

    async fn provider(&self, explicit_model: Option<&str>) -> Result<GrokProvider, AppError> {
        let api_url = self.state.config.grok_api_url()?;
        let api_key = self.state.config.grok_api_key()?;
        let model = explicit_model
            .filter(|m| !m.trim().is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| self.state.config.grok_model());
        Ok(GrokProvider::new(
            api_url,
            api_key,
            model,
            self.state.config.retry_max_attempts(),
            self.state.config.retry_multiplier(),
            self.state.config.retry_max_wait(),
        ))
    }

    async fn cached_available_models(&self, api_url: &str, api_key: &str) -> Vec<String> {
        let key = (api_url.to_string(), api_key.to_string());
        if let Some(models) = self.state.available_models.lock().await.get(&key).cloned() {
            return models;
        }
        let provider = GrokProvider::new(
            api_url.to_string(),
            api_key.to_string(),
            self.state.config.grok_model(),
            self.state.config.retry_max_attempts(),
            self.state.config.retry_multiplier(),
            self.state.config.retry_max_wait(),
        );
        let models = provider.fetch_available_models().await.unwrap_or_default();
        self.state.available_models.lock().await.insert(key, models.clone());
        models
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WebSearchParams {
    pub query: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub extra_sources: i64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct WebSearchResult {
    pub session_id: String,
    pub content: String,
    pub sources_count: usize,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SessionIdParams {
    pub session_id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SourcesResult {
    pub session_id: String,
    pub sources: Vec<SourceItem>,
    pub sources_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WebFetchParams {
    pub url: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WebMapParams {
    pub url: String,
    #[serde(default)]
    pub instructions: String,
    #[serde(default = "default_one")]
    pub max_depth: i64,
    #[serde(default = "default_twenty")]
    pub max_breadth: i64,
    #[serde(default = "default_fifty")]
    pub limit: i64,
    #[serde(default = "default_timeout")]
    pub timeout: i64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ConnectionTest {
    pub status: String,
    pub message: String,
    pub response_time_ms: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub available_models: Option<Vec<String>>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ConfigInfoResult {
    #[serde(flatten)]
    pub config: crate::config::ConfigInfo,
    pub connection_test: ConnectionTest,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwitchModelParams {
    pub model: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SwitchModelResult {
    pub status: String,
    pub previous_model: String,
    pub current_model: String,
    pub message: String,
    pub config_file: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ToggleBuiltinToolsParams {
    #[serde(default = "default_status")]
    pub action: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ToggleBuiltinToolsResult {
    pub blocked: bool,
    pub deny_list: Vec<String>,
    pub file: String,
    pub message: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PlanIntentParams {
    pub thought: String,
    pub core_question: String,
    pub query_type: String,
    pub time_sensitivity: String,
    #[serde(default)]
    pub session_id: String,
    #[serde(default = "default_confidence")]
    pub confidence: f64,
    #[serde(default)]
    pub domain: String,
    #[serde(default)]
    pub premise_valid: Option<bool>,
    #[serde(default)]
    pub ambiguities: String,
    #[serde(default)]
    pub unverified_terms: String,
    #[serde(default)]
    pub is_revision: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PlanComplexityParams {
    pub session_id: String,
    pub thought: String,
    pub level: i64,
    pub estimated_sub_queries: i64,
    pub estimated_tool_calls: i64,
    pub justification: String,
    #[serde(default = "default_confidence")]
    pub confidence: f64,
    #[serde(default)]
    pub is_revision: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PlanSubQueryParams {
    pub session_id: String,
    pub thought: String,
    pub id: String,
    pub goal: String,
    pub expected_output: String,
    pub boundary: String,
    #[serde(default = "default_confidence")]
    pub confidence: f64,
    #[serde(default)]
    pub depends_on: String,
    #[serde(default)]
    pub tool_hint: String,
    #[serde(default)]
    pub is_revision: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PlanSearchTermParams {
    pub session_id: String,
    pub thought: String,
    pub term: String,
    pub purpose: String,
    pub round: i64,
    #[serde(default = "default_confidence")]
    pub confidence: f64,
    #[serde(default)]
    pub approach: String,
    #[serde(default)]
    pub fallback_plan: String,
    #[serde(default)]
    pub is_revision: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PlanToolMappingParams {
    pub session_id: String,
    pub thought: String,
    pub sub_query_id: String,
    pub tool: String,
    pub reason: String,
    #[serde(default = "default_confidence")]
    pub confidence: f64,
    #[serde(default)]
    pub params_json: String,
    #[serde(default)]
    pub is_revision: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PlanExecutionParams {
    pub session_id: String,
    pub thought: String,
    #[serde(default)]
    pub parallel_groups: String,
    #[serde(default)]
    pub sequential: String,
    pub estimated_rounds: i64,
    #[serde(default = "default_confidence")]
    pub confidence: f64,
    #[serde(default)]
    pub is_revision: bool,
}

#[tool_router]
impl GrokSearchServer {
    #[tool(description = "Perform a deep web search based on the given query and return Grok's answer directly.")]
    async fn web_search(
        &self,
        Parameters(params): Parameters<WebSearchParams>,
    ) -> Result<Json<WebSearchResult>, McpError> {
        let session_id = new_session_id();
        let provider = match self.provider(Some(&params.model)).await {
            Ok(provider) => provider,
            Err(error) => {
                self.state.sources_cache.set(session_id.clone(), Vec::new()).await;
                return Ok(Json(WebSearchResult {
                    session_id,
                    content: format!("配置错误: {}", error),
                    sources_count: 0,
                }));
            }
        };

        if !params.model.trim().is_empty() {
            let available = self.cached_available_models(&provider.api_url, &provider.api_key).await;
            if !available.is_empty() && !available.iter().any(|item| item == &params.model) {
                self.state.sources_cache.set(session_id.clone(), Vec::new()).await;
                return Ok(Json(WebSearchResult {
                    session_id,
                    content: format!("无效模型: {}", params.model),
                    sources_count: 0,
                }));
            }
        }

        let extra_sources = params.extra_sources.max(0) as usize;
        let has_tavily = self.state.config.tavily_api_key().is_some();
        let has_firecrawl = self.state.config.firecrawl_api_key().is_some();
        let (firecrawl_count, tavily_count) = if extra_sources == 0 {
            (0usize, 0usize)
        } else if has_tavily && has_firecrawl {
            (extra_sources, 0usize)
        } else if has_firecrawl {
            (extra_sources, 0usize)
        } else if has_tavily {
            (0usize, extra_sources)
        } else {
            (0usize, 0usize)
        };

        let grok_future = provider.search(&params.query, &params.platform);
        let tavily_future = async {
            if tavily_count == 0 {
                Ok::<_, AppError>(None)
            } else {
                tavily_search(&self.state.config, &params.query, tavily_count).await
            }
        };
        let firecrawl_future = async {
            if firecrawl_count == 0 {
                Ok::<_, AppError>(None)
            } else {
                firecrawl_search(&self.state.config, &params.query, firecrawl_count).await
            }
        };

        let (grok_result, tavily_results, firecrawl_results) =
            tokio::join!(grok_future, tavily_future, firecrawl_future);

        let answer = grok_result.unwrap_or_default();
        let (content, grok_sources) = split_answer_and_sources(&answer);
        let all_sources = merge_sources([
            json_values_to_sources(grok_sources),
            tavily_sources(tavily_results.unwrap_or(None)),
            firecrawl_sources(firecrawl_results.unwrap_or(None)),
        ]);
        self.state.sources_cache.set(session_id.clone(), all_sources.clone()).await;

        Ok(Json(WebSearchResult {
            session_id,
            content,
            sources_count: all_sources.len(),
        }))
    }

    #[tool(description = "Retrieve cached sources for a previous web_search call.")]
    async fn get_sources(
        &self,
        Parameters(params): Parameters<SessionIdParams>,
    ) -> Result<Json<SourcesResult>, McpError> {
        let sources = self.state.sources_cache.get(&params.session_id).await;
        Ok(Json(match sources {
            Some(sources) => SourcesResult {
                session_id: params.session_id,
                sources_count: sources.len(),
                sources,
                error: None,
            },
            None => SourcesResult {
                session_id: params.session_id,
                sources: Vec::new(),
                sources_count: 0,
                error: Some("session_id_not_found_or_expired".to_string()),
            },
        }))
    }

    #[tool(description = "Fetch and extract complete content from a URL as structured Markdown.")]
    async fn web_fetch(
        &self,
        Parameters(params): Parameters<WebFetchParams>,
    ) -> Result<String, McpError> {
        if let Some(result) = tavily_extract(&self.state.config, &params.url).await? {
            return Ok(result);
        }
        if let Some(result) = firecrawl_scrape(&self.state.config, &params.url).await? {
            return Ok(result);
        }
        if self.state.config.tavily_api_key().is_none() && self.state.config.firecrawl_api_key().is_none() {
            return Ok("配置错误: TAVILY_API_KEY 和 FIRECRAWL_API_KEY 均未配置".to_string());
        }
        Ok("提取失败: 所有提取服务均未能获取内容".to_string())
    }

    #[tool(description = "Map a website's structure by traversing links and returning the site map.")]
    async fn web_map(
        &self,
        Parameters(params): Parameters<WebMapParams>,
    ) -> Result<String, McpError> {
        let data = tavily_map(
            &self.state.config,
            &params.url,
            &params.instructions,
            params.max_depth.clamp(1, 5),
            params.max_breadth.clamp(1, 500),
            params.limit.clamp(1, 500),
            params.timeout.clamp(10, 150),
        )
        .await?;
        Ok(serde_json::to_string_pretty(&json!({
            "base_url": data.get("base_url").cloned().unwrap_or(Value::String(String::new())),
            "results": data.get("results").cloned().unwrap_or(Value::Array(Vec::new())),
            "response_time": data.get("response_time").cloned().unwrap_or(Value::Number(0.into()))
        }))
        .map_err(AppError::from)?)
    }

    #[tool(description = "Return current configuration and test API connectivity.")]
    async fn get_config_info(&self) -> Result<Json<ConfigInfoResult>, McpError> {
        let config_info = self.state.config.get_config_info();
        let started = std::time::Instant::now();
        let connection_test = match self.provider(None).await {
            Ok(provider) => match provider.fetch_available_models().await {
                Ok(models) => ConnectionTest {
                    status: "✅ 连接成功".to_string(),
                    message: format!("成功获取模型列表，共 {} 个模型", models.len()),
                    response_time_ms: started.elapsed().as_secs_f64() * 1000.0,
                    available_models: Some(models),
                },
                Err(error) => ConnectionTest {
                    status: "⚠️ 连接异常".to_string(),
                    message: error.to_string(),
                    response_time_ms: started.elapsed().as_secs_f64() * 1000.0,
                    available_models: None,
                },
            },
            Err(error) => ConnectionTest {
                status: "❌ 配置错误".to_string(),
                message: error.to_string(),
                response_time_ms: 0.0,
                available_models: None,
            },
        };

        Ok(Json(ConfigInfoResult { config: config_info, connection_test }))
    }

    #[tool(description = "Switch the default Grok model used for subsequent requests.")]
    async fn switch_model(
        &self,
        Parameters(params): Parameters<SwitchModelParams>,
    ) -> Result<Json<SwitchModelResult>, McpError> {
        let previous_model = self.state.config.grok_model();
        self.state.config.save_model(&params.model)?;
        let current_model = self.state.config.apply_model_suffix(&params.model)?;
        Ok(Json(SwitchModelResult {
            status: "✅ 成功".to_string(),
            previous_model: previous_model.clone(),
            current_model: current_model.clone(),
            message: format!("模型已从 {previous_model} 切换到 {current_model}"),
            config_file: self.state.config.config_file().display().to_string(),
        }))
    }

    #[tool(description = "Toggle Claude Code built-in WebSearch and WebFetch tools on or off.")]
    async fn toggle_builtin_tools(
        &self,
        Parameters(params): Parameters<ToggleBuiltinToolsParams>,
    ) -> Result<Json<ToggleBuiltinToolsResult>, McpError> {
        let root = find_project_root();
        let settings_path = root.join(".claude").join("settings.json");
        let mut settings: Value = if settings_path.exists() {
            serde_json::from_slice(&std::fs::read(&settings_path).map_err(AppError::from)?)
                .map_err(AppError::from)?
        } else {
            json!({"permissions": {"deny": []}})
        };

        let deny = settings
            .as_object_mut()
            .expect("settings object")
            .entry("permissions")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("permissions object")
            .entry("deny")
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .expect("deny array");

        let tools = ["WebFetch", "WebSearch"];
        let blocked_before = tools.iter().all(|tool| deny.iter().any(|item| item.as_str() == Some(tool)));
        let action = params.action.to_lowercase();
        let (blocked, message) = if matches!(action.as_str(), "on" | "enable") {
            for tool in tools {
                if !deny.iter().any(|item| item.as_str() == Some(tool)) {
                    deny.push(Value::String(tool.to_string()));
                }
            }
            (true, "官方工具已禁用".to_string())
        } else if matches!(action.as_str(), "off" | "disable") {
            deny.retain(|item| !tools.iter().any(|tool| item.as_str() == Some(tool)));
            (false, "官方工具已启用".to_string())
        } else {
            (
                blocked_before,
                format!("官方工具当前{}", if blocked_before { "已禁用" } else { "已启用" }),
            )
        };

        let deny_list = deny
            .iter()
            .filter_map(|item| item.as_str().map(ToOwned::to_owned))
            .collect::<Vec<_>>();

        if matches!(action.as_str(), "on" | "enable" | "off" | "disable") {
            std::fs::create_dir_all(settings_path.parent().unwrap_or(&root)).map_err(AppError::from)?;
            let settings_bytes = serde_json::to_vec_pretty(&settings).map_err(AppError::from)?;
            std::fs::write(&settings_path, settings_bytes).map_err(AppError::from)?;
        }

        Ok(Json(ToggleBuiltinToolsResult {
            blocked,
            deny_list,
            file: settings_path.display().to_string(),
            message,
        }))
    }

    #[tool(description = "Phase 1 of search planning: analyze user intent and create a planning session.")]
    async fn plan_intent(
        &self,
        Parameters(params): Parameters<PlanIntentParams>,
    ) -> Result<String, McpError> {
        let mut data = json!({
            "core_question": params.core_question,
            "query_type": params.query_type,
            "time_sensitivity": params.time_sensitivity,
        });
        if !params.domain.is_empty() {
            data["domain"] = json!(params.domain);
        }
        if let Some(premise_valid) = params.premise_valid {
            data["premise_valid"] = json!(premise_valid);
        }
        if !params.ambiguities.is_empty() {
            data["ambiguities"] = json!(split_csv(&params.ambiguities));
        }
        if !params.unverified_terms.is_empty() {
            data["unverified_terms"] = json!(split_csv(&params.unverified_terms));
        }
        Ok(serde_json::to_string_pretty(
            &self
                .state
                .planning_engine
                .process_phase(
                    "intent_analysis",
                    params.thought,
                    string_option(params.session_id),
                    params.is_revision,
                    None,
                    params.confidence,
                    data,
                )
                .await?,
        )
        .map_err(AppError::from)?)
    }

    #[tool(description = "Phase 2 of search planning: assess complexity.")]
    async fn plan_complexity(
        &self,
        Parameters(params): Parameters<PlanComplexityParams>,
    ) -> Result<String, McpError> {
        Ok(serde_json::to_string_pretty(
            &self
                .state
                .planning_engine
                .process_phase(
                    "complexity_assessment",
                    params.thought,
                    Some(params.session_id),
                    params.is_revision,
                    None,
                    params.confidence,
                    json!({
                        "level": params.level,
                        "estimated_sub_queries": params.estimated_sub_queries,
                        "estimated_tool_calls": params.estimated_tool_calls,
                        "justification": params.justification
                    }),
                )
                .await?,
        )
        .map_err(AppError::from)?)
    }

    #[tool(description = "Phase 3 of search planning: add one sub-query to the plan.")]
    async fn plan_sub_query(
        &self,
        Parameters(params): Parameters<PlanSubQueryParams>,
    ) -> Result<String, McpError> {
        let mut item = json!({
            "id": params.id,
            "goal": params.goal,
            "expected_output": params.expected_output,
            "boundary": params.boundary
        });
        if !params.depends_on.is_empty() {
            item["depends_on"] = json!(split_csv(&params.depends_on));
        }
        if !params.tool_hint.is_empty() {
            item["tool_hint"] = json!(params.tool_hint);
        }
        Ok(serde_json::to_string_pretty(
            &self
                .state
                .planning_engine
                .process_phase(
                    "query_decomposition",
                    params.thought,
                    Some(params.session_id),
                    params.is_revision,
                    None,
                    params.confidence,
                    item,
                )
                .await?,
        )
        .map_err(AppError::from)?)
    }

    #[tool(description = "Phase 4 of search planning: add one search term.")]
    async fn plan_search_term(
        &self,
        Parameters(params): Parameters<PlanSearchTermParams>,
    ) -> Result<String, McpError> {
        let mut data = json!({
            "search_terms": [{ "term": params.term, "purpose": params.purpose, "round": params.round }]
        });
        if !params.approach.is_empty() {
            data["approach"] = json!(params.approach);
        }
        if !params.fallback_plan.is_empty() {
            data["fallback_plan"] = json!(params.fallback_plan);
        }
        Ok(serde_json::to_string_pretty(
            &self
                .state
                .planning_engine
                .process_phase(
                    "search_strategy",
                    params.thought,
                    Some(params.session_id),
                    params.is_revision,
                    None,
                    params.confidence,
                    data,
                )
                .await?,
        )
        .map_err(AppError::from)?)
    }

    #[tool(description = "Phase 5 of search planning: map a sub-query to a tool.")]
    async fn plan_tool_mapping(
        &self,
        Parameters(params): Parameters<PlanToolMappingParams>,
    ) -> Result<String, McpError> {
        let mut item = json!({
            "sub_query_id": params.sub_query_id,
            "tool": params.tool,
            "reason": params.reason
        });
        if !params.params_json.is_empty() {
            if let Ok(value) = serde_json::from_str::<Value>(&params.params_json) {
                item["params"] = value;
            }
        }
        Ok(serde_json::to_string_pretty(
            &self
                .state
                .planning_engine
                .process_phase(
                    "tool_selection",
                    params.thought,
                    Some(params.session_id),
                    params.is_revision,
                    None,
                    params.confidence,
                    item,
                )
                .await?,
        )
        .map_err(AppError::from)?)
    }

    #[tool(description = "Phase 6 of search planning: define execution order and parallel groups.")]
    async fn plan_execution(
        &self,
        Parameters(params): Parameters<PlanExecutionParams>,
    ) -> Result<String, McpError> {
        Ok(serde_json::to_string_pretty(
            &self
                .state
                .planning_engine
                .process_phase(
                    "execution_order",
                    params.thought,
                    Some(params.session_id),
                    params.is_revision,
                    None,
                    params.confidence,
                    json!({
                        "parallel": parse_parallel_groups(&params.parallel_groups),
                        "sequential": split_csv(&params.sequential),
                        "estimated_rounds": params.estimated_rounds
                    }),
                )
                .await?,
        )
        .map_err(AppError::from)?)
    }
}

#[tool_handler]
impl ServerHandler for GrokSearchServer {
    fn get_info(&self) -> ServerInfo {
        let mut info = ServerInfo::default();
        info.protocol_version = ProtocolVersion::LATEST;
        info.capabilities = ServerCapabilities::builder().enable_tools().build();
        info.server_info = Implementation::from_build_env();
        info.instructions = Some("Grok Search MCP server rewritten in Rust using RMCP".into());
        info
    }
}

fn default_one() -> i64 {
    1
}

fn default_twenty() -> i64 {
    20
}

fn default_fifty() -> i64 {
    50
}

fn default_timeout() -> i64 {
    150
}

fn default_status() -> String {
    "status".to_string()
}

fn default_confidence() -> f64 {
    1.0
}

fn string_option(value: String) -> Option<String> {
    if value.trim().is_empty() {
        None
    } else {
        Some(value)
    }
}

fn tavily_sources(results: Option<Vec<TavilySearchResult>>) -> Vec<SourceItem> {
    results
        .unwrap_or_default()
        .into_iter()
        .map(|item| SourceItem {
            url: item.url,
            title: if item.title.is_empty() { None } else { Some(item.title) },
            description: if item.content.is_empty() { None } else { Some(item.content) },
            provider: Some("tavily".to_string()),
        })
        .collect()
}

fn firecrawl_sources(results: Option<Vec<FirecrawlSearchResult>>) -> Vec<SourceItem> {
    results
        .unwrap_or_default()
        .into_iter()
        .map(|item| SourceItem {
            url: item.url,
            title: if item.title.is_empty() { None } else { Some(item.title) },
            description: if item.description.is_empty() { None } else { Some(item.description) },
            provider: Some("firecrawl".to_string()),
        })
        .collect()
}

fn find_project_root() -> PathBuf {
    let mut root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    while root.parent().is_some() && !root.join(".git").exists() {
        root = root.parent().unwrap_or(&root).to_path_buf();
    }
    root
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, OnceLock};
    use tempfile::TempDir;

    fn cwd_lock() -> &'static Mutex<()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(()))
    }

    #[tokio::test]
    async fn toggle_builtin_tools_status_does_not_write_settings_file() {
        let _guard = cwd_lock().lock().expect("cwd lock");
        let original_cwd = std::env::current_dir().expect("current dir");
        let temp_dir = TempDir::new().expect("temp dir");
        let project_root = temp_dir.path();
        std::fs::create_dir(project_root.join(".git")).expect("git dir");
        std::env::set_current_dir(project_root).expect("set current dir");

        let server = GrokSearchServer::new(AppState::new(crate::config::Config::default()));
        let result = server
            .toggle_builtin_tools(Parameters(ToggleBuiltinToolsParams {
                action: "status".to_string(),
            }))
            .await
            .expect("status result");

        std::env::set_current_dir(original_cwd).expect("restore current dir");

        let Json(result) = result;
        assert!(!result.blocked);
        assert_eq!(result.message, "官方工具当前已启用");
        assert!(!project_root.join(".claude").join("settings.json").exists());
    }
}

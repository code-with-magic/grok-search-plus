use crate::utils::split_csv;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use tokio::sync::Mutex;
use crate::error::AppError;

pub const PHASE_NAMES: [&str; 6] = [
    "intent_analysis",
    "complexity_assessment",
    "query_decomposition",
    "search_strategy",
    "tool_selection",
    "execution_order",
];

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PhaseRecord {
    pub phase: String,
    pub thought: String,
    pub data: serde_json::Value,
    pub confidence: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
pub struct PlanningSession {
    pub session_id: String,
    pub phases: HashMap<String, PhaseRecord>,
    pub complexity_level: Option<u8>,
}

impl PlanningSession {
    pub fn completed_phases(&self) -> Vec<String> {
        PHASE_NAMES
            .iter()
            .filter(|name| self.phases.contains_key(**name))
            .map(|name| (*name).to_string())
            .collect()
    }

    pub fn required_phases(&self) -> Vec<&'static str> {
        match self.complexity_level.unwrap_or(3) {
            1 => vec!["intent_analysis", "complexity_assessment", "query_decomposition"],
            2 => vec![
                "intent_analysis",
                "complexity_assessment",
                "query_decomposition",
                "search_strategy",
                "tool_selection",
            ],
            _ => PHASE_NAMES.to_vec(),
        }
    }

    pub fn is_complete(&self) -> bool {
        self.required_phases().iter().all(|phase| self.phases.contains_key(*phase))
    }
}

#[derive(Debug, Default)]
pub struct PlanningEngine {
    sessions: Mutex<HashMap<String, PlanningSession>>,
}

impl PlanningEngine {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn get_session(&self, session_id: &str) -> Option<PlanningSession> {
        self.sessions.lock().await.get(session_id).cloned()
    }

    pub async fn process_phase(
        &self,
        phase: &str,
        thought: String,
        session_id: Option<String>,
        is_revision: bool,
        revises_phase: Option<String>,
        confidence: f64,
        phase_data: serde_json::Value,
    ) -> Result<serde_json::Value, AppError> {
        let mut sessions = self.sessions.lock().await;
        let target = revises_phase.unwrap_or_else(|| phase.to_string());
        let is_intent_phase = phase == "intent_analysis";
        let sid = session_id.unwrap_or_else(|| uuid::Uuid::new_v4().simple().to_string()[..12].to_string());

        let session = if is_intent_phase {
            if sessions.contains_key(&sid) {
                sessions.get_mut(&sid).expect("session exists")
            } else {
                sessions.entry(sid.clone()).or_insert_with(|| PlanningSession {
                    session_id: sid.clone(),
                    phases: HashMap::new(),
                    complexity_level: None,
                })
            }
        } else {
            sessions
                .get_mut(&sid)
                .ok_or_else(|| AppError::message(format!("Session '{sid}' not found. Call plan_intent first.")))?
        };

        if target == "complexity_assessment" {
            if let Some(level) = phase_data.get("level").and_then(|v| v.as_u64()) {
                session.complexity_level = Some(level as u8);
            }
        }

        if matches!(target.as_str(), "query_decomposition" | "tool_selection") {
            let entry = session.phases.entry(target.clone()).or_insert(PhaseRecord {
                phase: target.clone(),
                thought: thought.clone(),
                data: serde_json::json!([]),
                confidence,
            });
            if is_revision {
                entry.data = serde_json::json!([phase_data]);
            } else {
                let list = entry.data.as_array_mut().expect("list data");
                list.push(phase_data);
            }
            entry.thought = thought;
            entry.confidence = confidence;
        } else if target == "search_strategy" {
            let entry = session.phases.entry(target.clone()).or_insert(PhaseRecord {
                phase: target.clone(),
                thought: thought.clone(),
                data: serde_json::json!({}),
                confidence,
            });
            if is_revision {
                entry.data = phase_data;
            } else {
                if let Some(existing) = entry.data.as_object_mut() {
                    if let Some(terms) = phase_data.get("search_terms").and_then(|v| v.as_array()) {
                        existing
                            .entry("search_terms")
                            .or_insert_with(|| serde_json::json!([]))
                            .as_array_mut()
                            .expect("search terms array")
                            .extend(terms.iter().cloned());
                    }
                    if let Some(approach) = phase_data.get("approach") {
                        existing.insert("approach".to_string(), approach.clone());
                    }
                    if let Some(fallback_plan) = phase_data.get("fallback_plan") {
                        existing.insert("fallback_plan".to_string(), fallback_plan.clone());
                    }
                }
            }
            entry.thought = thought;
            entry.confidence = confidence;
        } else {
            session.phases.insert(
                target.clone(),
                PhaseRecord {
                    phase: target,
                    thought,
                    data: phase_data,
                    confidence,
                },
            );
        }

        let remaining: Vec<String> = session
            .required_phases()
            .into_iter()
            .filter(|phase_name| !session.phases.contains_key(*phase_name))
            .map(ToOwned::to_owned)
            .collect();

        Ok(serde_json::json!({
            "session_id": session.session_id,
            "completed_phases": session.completed_phases(),
            "complexity_level": session.complexity_level,
            "plan_complete": session.is_complete(),
            "phases_remaining": remaining,
            "executable_plan": if session.is_complete() {
                serde_json::Value::Object(
                    session.phases.iter().map(|(k, v)| (k.clone(), v.data.clone())).collect()
                )
            } else {
                serde_json::Value::Null
            },
        }))
    }
}

pub fn parse_parallel_groups(parallel_groups: &str) -> Vec<Vec<String>> {
    parallel_groups
        .split(';')
        .filter(|group| !group.trim().is_empty())
        .map(split_csv)
        .filter(|group| !group.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{PlanningEngine, parse_parallel_groups};
    use crate::error::AppError;
    use serde_json::json;

    #[tokio::test]
    async fn planning_session_marks_complete_for_level_one() {
        let engine = PlanningEngine::new();
        let session = engine
            .process_phase(
                "intent_analysis",
                "thought".to_string(),
                Some("abc123".to_string()),
                false,
                None,
                1.0,
                json!({"core_question":"q","query_type":"factual","time_sensitivity":"recent"}),
            )
            .await
            .expect("intent phase should succeed");
        assert_eq!(session["plan_complete"], json!(false));

        let _ = engine
            .process_phase(
                "complexity_assessment",
                "thought".to_string(),
                Some("abc123".to_string()),
                false,
                None,
                1.0,
                json!({"level":1,"estimated_sub_queries":1,"estimated_tool_calls":1,"justification":"simple"}),
            )
            .await
            .expect("complexity phase should succeed");
        let session = engine
            .process_phase(
                "query_decomposition",
                "thought".to_string(),
                Some("abc123".to_string()),
                false,
                None,
                1.0,
                json!({"id":"sq1","goal":"g","expected_output":"o","boundary":"b"}),
            )
            .await
            .expect("sub-query phase should succeed");
        assert_eq!(session["plan_complete"], json!(true));
    }

    #[tokio::test]
    async fn non_intent_phase_rejects_unknown_session() {
        let engine = PlanningEngine::new();
        let error = engine
            .process_phase(
                "complexity_assessment",
                "thought".to_string(),
                Some("missing".to_string()),
                false,
                None,
                1.0,
                json!({"level":1}),
            )
            .await
            .expect_err("unknown sessions should fail");
        assert!(matches!(error, AppError::Message(message) if message.contains("Session 'missing' not found")));
        assert!(engine.get_session("missing").await.is_none());
    }

    #[test]
    fn parses_parallel_groups() {
        assert_eq!(
            parse_parallel_groups("sq1,sq2;sq3"),
            vec![vec!["sq1".to_string(), "sq2".to_string()], vec!["sq3".to_string()]]
        );
    }
}

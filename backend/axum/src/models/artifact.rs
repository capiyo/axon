use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Distinguishes a provider's deliverable from an independent verifier record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    Output,
    Verdict,
}

impl Default for ArtifactKind {
    fn default() -> Self {
        Self::Output
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Artifact {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub title: String,
    pub content: String,
    pub source_agent_id: Option<Uuid>,
    pub captured_at: DateTime<Utc>,
    /// Nil for legacy artifacts that predate supervisor task outputs.
    #[serde(default = "Uuid::nil")]
    pub run_id: Uuid,
    /// Nil for legacy artifacts that predate supervisor task outputs.
    #[serde(default = "Uuid::nil")]
    pub node_id: Uuid,
    /// Provider configuration identifier (for example, "openrouter-1").
    #[serde(default)]
    pub provider_id: String,
    #[serde(default)]
    pub model_id: String,
    #[serde(default)]
    pub attempt_number: u8,
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    #[serde(default)]
    pub kind: ArtifactKind,
    /// Set only on verifier artifacts; None on ordinary output artifacts.
    #[serde(default)]
    pub verdict_passed: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct CreateArtifact {
    pub title: String,
    pub content: String,
    pub source_agent_id: Option<Uuid>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_artifacts_deserialize_with_output_defaults() {
        let legacy = serde_json::json!({
            "id": Uuid::new_v4(),
            "workspace_id": Uuid::new_v4(),
            "title": "Legacy",
            "content": "Previously stored content",
            "source_agent_id": null,
            "captured_at": Utc::now()
        });
        let artifact: Artifact = serde_json::from_value(legacy).unwrap();
        assert_eq!(artifact.run_id, Uuid::nil());
        assert_eq!(artifact.node_id, Uuid::nil());
        assert_eq!(artifact.provider_id, "");
        assert_eq!(artifact.model_id, "");
        assert_eq!(artifact.attempt_number, 0);
        assert_eq!(artifact.input_tokens, 0);
        assert_eq!(artifact.output_tokens, 0);
        assert_eq!(artifact.kind, ArtifactKind::Output);
        assert_eq!(artifact.verdict_passed, None);
    }

    #[test]
    fn verdict_artifacts_keep_structured_result_and_model_identity() {
        let artifact = Artifact {
            id: Uuid::new_v4(),
            workspace_id: Uuid::new_v4(),
            title: "Verification".into(),
            content: "All acceptance criteria satisfied.".into(),
            source_agent_id: Some(Uuid::new_v4()),
            captured_at: Utc::now(),
            run_id: Uuid::new_v4(),
            node_id: Uuid::new_v4(),
            provider_id: "groq-1".into(),
            model_id: "llama-3.3-70b".into(),
            attempt_number: 1,
            input_tokens: 100,
            output_tokens: 20,
            kind: ArtifactKind::Verdict,
            verdict_passed: Some(true),
        };
        let decoded: Artifact =
            serde_json::from_value(serde_json::to_value(artifact).unwrap()).unwrap();
        assert_eq!(decoded.kind, ArtifactKind::Verdict);
        assert_eq!(decoded.verdict_passed, Some(true));
        assert_eq!(decoded.provider_id, "groq-1");
        assert_eq!(decoded.model_id, "llama-3.3-70b");
    }
}

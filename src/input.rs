use crate::units::NanoAiu;
use serde::Deserialize;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct CopilotInput {
    pub session_id: Option<String>,
    /// The session's directory under Copilot's state dir, which holds its
    /// Event Log. `null` while the session has no id.
    #[serde(default)]
    pub transcript_path: Option<String>,
    #[serde(default)]
    pub context_window: ContextWindow,
    #[serde(default)]
    pub ai_used: AiUsed,
    #[serde(default)]
    pub model: Option<ModelInfo>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ContextWindow {
    #[serde(default)]
    pub current_context_tokens: Option<u64>,
    #[serde(default)]
    pub displayed_context_limit: Option<u64>,
    pub current_context_used_percentage: Option<f64>,
    #[serde(default)]
    pub total_input_tokens: Option<u64>,
    #[serde(default)]
    pub total_output_tokens: Option<u64>,
    #[serde(default)]
    pub total_cache_read_tokens: Option<u64>,
    #[serde(default)]
    pub total_cache_write_tokens: Option<u64>,
    #[serde(default)]
    pub total_reasoning_tokens: Option<u64>,
    #[serde(default)]
    pub total_tokens: Option<u64>,
    // Copilot CLI also sends `current_usage`, but despite its name it mirrors
    // the session totals above (verified on 1.0.93), so it is not parsed.
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AiUsed {
    #[serde(default)]
    pub total_nano_aiu: NanoAiu,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ModelInfo {
    #[serde(default)]
    pub id: Option<String>,
    /// Human-readable model name. When the `auto` model is selected and has
    /// routed a request, Copilot CLI renders it as `Auto → <resolved model>`.
    #[serde(default)]
    pub display_name: Option<String>,
}

impl ContextWindow {
    /// Cumulative session tokens: `total_tokens`, or input plus output when
    /// the payload lacks it. Moves on every model call.
    pub fn session_tokens(&self) -> u64 {
        self.total_tokens.unwrap_or_else(|| {
            self.total_input_tokens.unwrap_or(0) + self.total_output_tokens.unwrap_or(0)
        })
    }
}

impl CopilotInput {
    pub fn from_json(json_str: &str) -> Self {
        serde_json::from_str(json_str).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_full_payload() {
        let json = r#"{
            "session_id": "sess-123",
            "context_window": {
                "current_context_tokens": 1250,
                "displayed_context_limit": 200000,
                "current_context_used_percentage": 0.6,
                "total_input_tokens": 50000,
                "total_output_tokens": 12000,
                "total_cache_read_tokens": 35000,
                "total_cache_write_tokens": 8000,
                "total_reasoning_tokens": 3200,
                "total_tokens": 62000
            },
            "ai_used": {
                "total_nano_aiu": 500000000000
            },
            "model": {
                "id": "claude-3-7-sonnet",
                "display_name": "Claude 3.7 Sonnet"
            }
        }"#;

        let input = CopilotInput::from_json(json);
        assert_eq!(input.session_id.as_deref(), Some("sess-123"));
        assert_eq!(input.context_window.current_context_tokens, Some(1250));
        assert_eq!(input.context_window.displayed_context_limit, Some(200000));
        assert_eq!(
            input.context_window.current_context_used_percentage,
            Some(0.6)
        );
        assert_eq!(input.context_window.total_cache_read_tokens, Some(35000));
        assert_eq!(input.context_window.total_cache_write_tokens, Some(8000));
        assert_eq!(input.context_window.total_reasoning_tokens, Some(3200));
        assert_eq!(input.context_window.total_tokens, Some(62000));
        assert_eq!(input.ai_used.total_nano_aiu, NanoAiu::new(500000000000));
        assert_eq!(
            input.model.as_ref().and_then(|m| m.id.as_deref()),
            Some("claude-3-7-sonnet")
        );
        assert_eq!(
            input.model.as_ref().and_then(|m| m.display_name.as_deref()),
            Some("Claude 3.7 Sonnet")
        );
    }

    #[test]
    fn test_parse_empty_payload() {
        let input = CopilotInput::from_json("{}");
        assert_eq!(input.session_id, None);
        assert_eq!(input.context_window.current_context_tokens, None);
        assert_eq!(input.ai_used.total_nano_aiu, NanoAiu::new(0));
        assert!(input.model.is_none());
    }

    #[test]
    fn test_parse_transcript_path() {
        let input = CopilotInput::from_json(r#"{"transcript_path": "/state/sess-123"}"#);
        assert_eq!(input.transcript_path.as_deref(), Some("/state/sess-123"));
    }

    #[test]
    fn test_null_or_missing_transcript_path_is_none() {
        // Copilot CLI sends null when the session has no id yet.
        let null = CopilotInput::from_json(r#"{"transcript_path": null}"#);
        assert_eq!(null.transcript_path, None);
        assert_eq!(CopilotInput::from_json("{}").transcript_path, None);
    }

    #[test]
    fn test_session_tokens_prefers_total_then_input_plus_output() {
        let with_total = ContextWindow {
            total_tokens: Some(62_000),
            total_input_tokens: Some(50_000),
            total_output_tokens: Some(1_000),
            ..Default::default()
        };
        assert_eq!(with_total.session_tokens(), 62_000);

        let without_total = ContextWindow {
            total_tokens: None,
            ..with_total
        };
        assert_eq!(without_total.session_tokens(), 51_000);
        assert_eq!(ContextWindow::default().session_tokens(), 0);
    }

    #[test]
    fn test_parse_invalid_json_falls_back_to_default() {
        let input = CopilotInput::from_json("invalid json");
        assert_eq!(input.session_id, None);
        assert_eq!(input.ai_used.total_nano_aiu, NanoAiu::new(0));
    }
}

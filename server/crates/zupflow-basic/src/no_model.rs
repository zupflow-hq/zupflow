//! [`NoModelProvider`]: what answers runs when a deployment configured no
//! model provider. It answers none: every turn is `NotConfigured`, so a run
//! fails rather than being answered by something that isn't a model.

use async_trait::async_trait;
use zupflow_core::models::{Completion, ModelProvider, ProviderAccess, ProviderError, Turn};

/// Recorded with failures.
pub const NAME: &str = "none";

#[derive(Debug, Clone, Copy, Default)]
pub struct NoModelProvider;

#[async_trait]
impl ModelProvider for NoModelProvider {
    fn name(&self) -> &'static str {
        NAME
    }

    async fn complete(&self, _: &ProviderAccess<'_>, _: &Turn<'_>) -> Result<Completion, ProviderError> {
        Err(ProviderError::NotConfigured)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn answers_no_turn() {
        let messages = [zupflow_core::models::Message::User { text: "hi".to_owned() }];
        let turn = Turn {
            tool_choice: zupflow_core::models::ToolChoice::Auto,
            model: "model-a",
            instructions: "",
            messages: &messages,
            tools: &[],
            memory: None,
            cache_key: None,
        };
        let key = zupflow_core::model_providers::ProviderKey::new("sk-test-long-suite-0000-xx".to_owned());
        let access = ProviderAccess {
            kind: zupflow_core::model_providers::ProviderKind::OpenAi,
            key: &key,
        };
        assert_eq!(
            NoModelProvider.complete(&access, &turn).await,
            Err(ProviderError::NotConfigured)
        );
    }
}

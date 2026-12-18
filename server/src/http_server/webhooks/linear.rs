use axum::{
    extract::{rejection::BytesRejection, State},
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
};
use cja::color_eyre::eyre::Context;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use tracing::{info, warn};

use crate::{
    http_server::{ResponseResult, ServerError},
    jobs::linear_webhook_processor::ProcessLinearWebhook,
    AppState,
};
use cja::jobs::Job as JobTrait;

type HmacSha256 = Hmac<Sha256>;

// Generic webhook payload structure
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "type")]
pub enum LinearWebhookPayload {
    AgentSessionEvent(AgentSessionEventPayload),
}

// Agent session event specific payload
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AgentSessionEventPayload {
    pub action: String, // "created" or "prompted"
    #[serde(rename = "createdAt")]
    pub created_at: String,
    #[serde(rename = "organizationId")]
    pub organization_id: String,
    #[serde(rename = "oauthClientId")]
    pub oauth_client_id: String,
    #[serde(rename = "agentSession")]
    pub agent_session: AgentSession,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AgentSession {
    pub id: String,
    pub issue: Option<LinearIssueContext>,
    pub comment: Option<LinearCommentContext>,
    #[serde(rename = "previousComments")]
    pub previous_comments: Option<Vec<LinearCommentContext>>,
    #[serde(rename = "agentActivity")]
    pub agent_activity: Option<AgentActivityPrompt>, // Present when action is "prompted"
    pub creator: Option<LinearUserContext>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct LinearTeamContext {
    pub id: String,
    pub key: String,
    pub name: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct LinearIssueContext {
    pub description: String,
    pub id: String,
    pub identifier: String,
    pub team: LinearTeamContext,
    #[serde(rename = "teamId")]
    pub team_id: String,
    pub title: String,
    pub url: String,
}

// Minimal typing for comment context - add more fields as needed
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LinearCommentContext {
    pub id: String,
    pub body: String,
    #[serde(rename = "issueId")]
    pub issue_id: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AgentActivityPrompt {
    pub body: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LinearUserContext {
    #[serde(rename = "avatarUrl")]
    pub avatar_url: String,
    pub email: String,
    pub id: String,
    pub name: String,
    pub url: String,
}

// Fallback for other webhook types we haven't implemented yet
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct GenericWebhookPayload {
    pub action: String,
    #[serde(rename = "type")]
    pub event_type: String,
    pub data: serde_json::Value,
    pub url: Option<String>,
    #[serde(rename = "createdAt")]
    pub created_at: String,
}

async fn verify_webhook_signature(
    headers: &HeaderMap,
    body: &[u8],
    webhook_secret: &str,
) -> Result<(), ServerError> {
    let signature = headers
        .get("linear-signature")
        .ok_or_else(|| cja::color_eyre::eyre::eyre!("Missing Linear-Signature header"))?
        .to_str()
        .wrap_err("Invalid Linear-Signature header")?;

    let mut mac =
        HmacSha256::new_from_slice(webhook_secret.as_bytes()).wrap_err("Invalid webhook secret")?;
    mac.update(body);

    let signature_bytes =
        hex::decode(signature).wrap_err("Invalid Linear-Signature header: not valid hex")?;
    mac.verify_slice(&signature_bytes)
        .map_err(|_| cja::color_eyre::eyre::eyre!("Invalid webhook signature"))?;

    Ok(())
}

#[axum_macros::debug_handler(state = AppState)]
pub(crate) async fn linear_webhook(
    State(app_state): State<AppState>,
    headers: HeaderMap,
    body: Result<axum::body::Bytes, BytesRejection>,
) -> impl IntoResponse {
    let body = body?;

    if let Err(e) =
        verify_webhook_signature(&headers, &body, &app_state.linear.webhook_secret).await
    {
        warn!("Webhook signature verification failed: {e}");
        return Err(cja::color_eyre::eyre::eyre!("Unauthorized: Invalid webhook signature").into());
    }

    let generic_payload: serde_json::Value = serde_json::from_slice(&body)?;

    // Log the webhook based on its type
    let (event_type, action) = (
        generic_payload
            .get("type")
            .map_or(Default::default(), |v| v.as_str().unwrap_or_default())
            .to_string(),
        generic_payload
            .get("action")
            .map_or(Default::default(), |v| v.as_str().unwrap_or_default())
            .to_string(),
    );

    if let Ok(payload) = serde_json::from_slice(&body) {
        // Enqueue the job to process the webhook in the background
        ProcessLinearWebhook { payload }
            .enqueue(
                app_state.clone(),
                "Linear webhook processing".to_string(),
                None,
            )
            .await?;
    }

    info!(
        event_type,
        action, "Linear webhook enqueued for background processing"
    );

    ResponseResult::Ok(StatusCode::OK)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: &[u8] = b"{\"type\":\"AgentSessionEvent\"}";
    const SECRET: &str = "test-webhook-secret";

    fn headers_with_signature(sig: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert("linear-signature", sig.parse().unwrap());
        h
    }

    fn sign(body: &[u8], secret: &str) -> String {
        let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).unwrap();
        mac.update(body);
        hex::encode(mac.finalize().into_bytes())
    }

    #[tokio::test]
    async fn valid_signature_passes() {
        let headers = headers_with_signature(&sign(BODY, SECRET));
        assert!(verify_webhook_signature(&headers, BODY, SECRET)
            .await
            .is_ok());
    }

    #[tokio::test]
    async fn wrong_signature_fails() {
        // Signature computed over a DIFFERENT body: a well-formed lowercase
        // 64-char hex tag that decodes to 32 bytes and simply does not match.
        // (Do not tamper by case change — equivalent hex encodings pass by
        // design; see mixed_case_hex_signature_passes.)
        let headers = headers_with_signature(&sign(b"different body", SECRET));
        let result = verify_webhook_signature(&headers, BODY, SECRET).await;
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("Invalid webhook signature"));
    }

    #[tokio::test]
    async fn wrong_length_signature_fails() {
        // 32 hex chars decode to 16 bytes. verify_slice checks the tag
        // length first and returns Err — no panic.
        let headers = headers_with_signature(&"0".repeat(32));
        assert!(verify_webhook_signature(&headers, BODY, SECRET)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn invalid_hex_fails() {
        // 64 non-hex characters: the string would decode to 32 bytes if the
        // characters were hex digits, so length alone cannot explain the
        // rejection — the failure must come from the characters. No panic.
        let headers = headers_with_signature(&"z".repeat(64));
        assert!(verify_webhook_signature(&headers, BODY, SECRET)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn missing_header_fails() {
        assert!(verify_webhook_signature(&HeaderMap::new(), BODY, SECRET)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn mixed_case_hex_signature_passes() {
        // hex::decode accepts upper/lower/mixed case; equivalent encodings
        // decode to the same MAC bytes. The old exact-string comparison
        // required lowercase — this pins the deliberate new behavior.
        let uppercase = sign(BODY, SECRET).to_uppercase();
        let headers = headers_with_signature(&uppercase);
        assert!(verify_webhook_signature(&headers, BODY, SECRET)
            .await
            .is_ok());
    }
}

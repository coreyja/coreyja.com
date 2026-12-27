use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Type};
use std::fmt;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, Type, PartialEq, Eq)]
#[sqlx(type_name = "text")]
#[sqlx(rename_all = "snake_case")]
pub enum ToolSuggestionStatus {
    #[serde(rename = "pending")]
    Pending,
    #[serde(rename = "dismissed")]
    Dismissed,
    #[serde(rename = "skipped")]
    Skipped,
}

impl fmt::Display for ToolSuggestionStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ToolSuggestionStatus::Pending => write!(f, "pending"),
            ToolSuggestionStatus::Dismissed => write!(f, "dismissed"),
            ToolSuggestionStatus::Skipped => write!(f, "skipped"),
        }
    }
}

impl std::str::FromStr for ToolSuggestionStatus {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "pending" => Ok(ToolSuggestionStatus::Pending),
            "dismissed" => Ok(ToolSuggestionStatus::Dismissed),
            "skipped" => Ok(ToolSuggestionStatus::Skipped),
            _ => Err(format!("Unknown tool suggestion status: {s}")),
        }
    }
}

impl From<String> for ToolSuggestionStatus {
    fn from(s: String) -> Self {
        s.parse().expect("Invalid tool suggestion status")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct ToolSuggestion {
    pub suggestion_id: Uuid,
    pub name: String,
    pub description: String,
    pub examples: serde_json::Value,
    pub status: ToolSuggestionStatus,
    pub linear_ticket_id: Option<String>,
    pub previous_stitch_id: Uuid,
    #[sqlx(try_from = "cja::jiff_sqlx::Timestamp")]
    pub created_at: Timestamp,
    #[sqlx(try_from = "cja::jiff_sqlx::Timestamp")]
    pub updated_at: Timestamp,
}

impl ToolSuggestion {
    pub async fn create(
        pool: &PgPool,
        name: String,
        description: String,
        examples: serde_json::Value,
        previous_stitch_id: Uuid,
    ) -> color_eyre::Result<Self> {
        let suggestion = sqlx::query_as!(
            Self,
            r#"
            INSERT INTO tool_suggestions (name, description, examples, previous_stitch_id)
            VALUES ($1, $2, $3, $4)
            RETURNING *
            "#,
            name,
            description,
            examples,
            previous_stitch_id
        )
        .fetch_one(pool)
        .await?;

        Ok(suggestion)
    }

    pub async fn list_pending(pool: &PgPool) -> color_eyre::Result<Vec<Self>> {
        let suggestions = sqlx::query_as!(
            Self,
            r#"
            SELECT 
                suggestion_id, name, description, examples, 
                status as "status: ToolSuggestionStatus", 
                linear_ticket_id, previous_stitch_id, created_at, updated_at
            FROM tool_suggestions
            WHERE status = 'pending'
            ORDER BY created_at DESC
            "#
        )
        .fetch_all(pool)
        .await?;

        Ok(suggestions)
    }

    pub async fn get_by_id(pool: &PgPool, suggestion_id: Uuid) -> color_eyre::Result<Option<Self>> {
        let suggestion = sqlx::query_as!(
            Self,
            r#"
            SELECT * FROM tool_suggestions
            WHERE suggestion_id = $1
            "#,
            suggestion_id
        )
        .fetch_optional(pool)
        .await?;

        Ok(suggestion)
    }

    pub async fn dismiss(
        pool: &PgPool,
        suggestion_id: Uuid,
        linear_ticket_id: String,
    ) -> color_eyre::Result<Self> {
        let suggestion = sqlx::query_as!(
            Self,
            r#"
            UPDATE tool_suggestions
            SET status = 'dismissed', linear_ticket_id = $2
            WHERE suggestion_id = $1
            RETURNING 
                suggestion_id, name, description, examples, 
                status as "status: ToolSuggestionStatus", 
                linear_ticket_id, previous_stitch_id, created_at, updated_at
            "#,
            suggestion_id,
            linear_ticket_id
        )
        .fetch_one(pool)
        .await?;

        Ok(suggestion)
    }

    pub async fn skip(pool: &PgPool, suggestion_id: Uuid) -> color_eyre::Result<Self> {
        let suggestion = sqlx::query_as!(
            Self,
            r#"
            UPDATE tool_suggestions
            SET status = 'skipped'
            WHERE suggestion_id = $1
            RETURNING 
                suggestion_id, name, description, examples, 
                status as "status: ToolSuggestionStatus", 
                linear_ticket_id, previous_stitch_id, created_at, updated_at
            "#,
            suggestion_id
        )
        .fetch_one(pool)
        .await?;

        Ok(suggestion)
    }
}

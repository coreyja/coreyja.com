use jiff::Timestamp;
use sqlx::types::Uuid;

pub struct UserFromDB {
    pub user_id: Uuid,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

//! JSON column decoding helpers for relational row mapping.

use serde::de::DeserializeOwned;

#[cfg(feature = "postgres_relational_store")]
pub fn decode_postgres_json_column<T: DeserializeOwned>(
    row: &sqlx::postgres::PgRow,
    column: &str,
) -> Option<T> {
    use sqlx::Row;

    if let Ok(sqlx::types::Json(value)) =
        row.try_get::<sqlx::types::Json<serde_json::Value>, _>(column)
    {
        if let Ok(decoded) = serde_json::from_value(value) {
            return Some(decoded);
        }
    }

    if let Ok(value) = row.try_get::<serde_json::Value, _>(column) {
        if let Ok(decoded) = serde_json::from_value(value) {
            return Some(decoded);
        }
    }

    if let Ok(text) = row.try_get::<String, _>(column) {
        if let Ok(decoded) = serde_json::from_str(&text) {
            return Some(decoded);
        }
    }

    None
}

#[cfg(feature = "postgres_relational_store")]
pub fn decode_postgres_uuid_column(
    row: &sqlx::postgres::PgRow,
    column: &str,
) -> Option<uuid::Uuid> {
    use sqlx::Row;

    if let Ok(value) = row.try_get::<uuid::Uuid, _>(column) {
        return Some(value);
    }

    if let Ok(text) = row.try_get::<String, _>(column) {
        if let Ok(value) = uuid::Uuid::parse_str(&text) {
            return Some(value);
        }
    }

    None
}

#[cfg(feature = "sqlite_relational_store")]
pub fn decode_sqlite_uuid_column(
    row: &sqlx::sqlite::SqliteRow,
    column: &str,
) -> Option<uuid::Uuid> {
    use sqlx::Row;

    if let Ok(text) = row.try_get::<String, _>(column) {
        if let Ok(value) = uuid::Uuid::parse_str(&text) {
            return Some(value);
        }
    }

    if let Ok(value) = row.try_get::<uuid::Uuid, _>(column) {
        return Some(value);
    }

    None
}

#[cfg(feature = "sqlite_relational_store")]
pub fn decode_sqlite_json_column<T: DeserializeOwned>(
    row: &sqlx::sqlite::SqliteRow,
    column: &str,
) -> Option<T> {
    use sqlx::Row;

    if let Ok(text) = row.try_get::<String, _>(column) {
        if let Ok(decoded) = serde_json::from_str(&text) {
            return Some(decoded);
        }
    }

    if let Ok(sqlx::types::Json(value)) =
        row.try_get::<sqlx::types::Json<serde_json::Value>, _>(column)
    {
        if let Ok(decoded) = serde_json::from_value(value) {
            return Some(decoded);
        }
    }

    if let Ok(value) = row.try_get::<serde_json::Value, _>(column) {
        if let Ok(decoded) = serde_json::from_value(value) {
            return Some(decoded);
        }
    }

    None
}

#[cfg(all(test, feature = "sqlite_relational_store"))]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePool;

    #[derive(Debug, serde::Deserialize, PartialEq)]
    struct SampleStatus {
        status: String,
    }

    #[tokio::test]
    async fn decode_sqlite_json_text_column() {
        let pool = SqlitePool::connect("sqlite::memory:").await.expect("pool");
        sqlx::query("CREATE TABLE sample (status TEXT NOT NULL)")
            .execute(&pool)
            .await
            .expect("create");
        sqlx::query("INSERT INTO sample (status) VALUES ('{\"status\":\"Active\"}')")
            .execute(&pool)
            .await
            .expect("insert");

        let row = sqlx::query("SELECT status FROM sample")
            .fetch_one(&pool)
            .await
            .expect("select");

        let decoded: SampleStatus =
            decode_sqlite_json_column(&row, "status").expect("decode json text");
        assert_eq!(decoded.status, "Active");
    }
}

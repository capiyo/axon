use crate::{auth_middleware::AuthenticatedUser, AppState};
use axum::{
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    Json,
};
use chrono::{DateTime, Utc};
use futures_util::TryStreamExt;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use std::sync::Arc;
use uuid::Uuid;

#[derive(Clone)]
pub struct ExploreStore {
    pool: SqlitePool,
    mongo: Option<Arc<MongoExploreRepository>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExploreAgent {
    pub id: Uuid,
    pub agent_id: Uuid,
    pub workspace_id: Uuid,
    pub owner_id: Uuid,
    pub title: String,
    pub provider: String,
    pub description: String,
    pub category: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub like_count: i64,
    pub comment_count: i64,
    pub is_liked: bool,
    pub is_following: bool,
    pub is_owner: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExploreComment {
    pub id: Uuid,
    pub listing_id: Uuid,
    pub parent_comment_id: Option<Uuid>,
    pub author_id: Uuid,
    pub author_label: &'static str,
    pub body: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub like_count: i64,
    pub reply_count: i64,
    pub is_liked: bool,
    pub is_mine: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModerationReport {
    pub id: Uuid,
    pub listing_id: Uuid,
    pub comment_id: Option<Uuid>,
    pub reporter_id: Uuid,
    pub reason: String,
    pub status: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
pub struct ResolveReportInput {
    pub action: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Notification {
    pub id: Uuid,
    pub workspace_id: Option<Uuid>,
    pub event_type: String,
    pub entity_type: String,
    pub entity_id: Uuid,
    pub title: String,
    pub body: String,
    pub created_at: DateTime<Utc>,
    pub read_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy)]
pub struct PublishAgentRecord<'a> {
    pub agent_id: Uuid,
    pub workspace_id: Uuid,
    pub owner_id: Uuid,
    pub title: &'a str,
    pub provider: &'a str,
    pub description: &'a str,
    pub category: &'a str,
}

#[derive(Debug, Clone, Copy)]
pub struct NotificationInput<'a> {
    pub recipient_id: Uuid,
    pub workspace_id: Option<Uuid>,
    pub event_type: &'a str,
    pub entity_type: &'a str,
    pub entity_id: Uuid,
    pub title: &'a str,
    pub body: &'a str,
    pub actor_id: Uuid,
}

#[derive(Debug, Clone, Serialize)]
pub struct NotificationPage {
    pub items: Vec<Notification>,
    pub unread_count: i64,
}

#[derive(Debug, Deserialize)]
pub struct PublishAgentInput {
    pub description: String,
    pub category: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateCommentInput {
    pub body: String,
    pub parent_comment_id: Option<Uuid>,
}

#[derive(Debug, Deserialize)]
pub struct EditCommentInput {
    pub body: String,
}

#[derive(Debug, Deserialize)]
pub struct ReportInput {
    pub listing_id: Uuid,
    pub comment_id: Option<Uuid>,
    pub reason: String,
}

#[derive(Debug, Deserialize)]
pub struct ExploreQuery {
    pub sort: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct ExploreApiError {
    error: String,
}

type ApiResult<T> = Result<T, (StatusCode, Json<ExploreApiError>)>;

fn error(status: StatusCode, message: &str) -> (StatusCode, Json<ExploreApiError>) {
    (
        status,
        Json(ExploreApiError {
            error: message.into(),
        }),
    )
}

impl ExploreStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool, mongo: None }
    }

    pub fn new_with_mongo(pool: SqlitePool, backend: crate::mongo_backend::MongoBackend) -> Self {
        Self {
            pool,
            mongo: Some(Arc::new(MongoExploreRepository::new(backend))),
        }
    }

    pub async fn publish(
        &self,
        input: PublishAgentRecord<'_>,
    ) -> Result<Option<Uuid>, sqlx::Error> {
        if let Some(repository) = &self.mongo {
            return repository.publish(input).await;
        }
        let now = Utc::now();
        let listing_id = Uuid::new_v4();
        let result = sqlx::query(
            "INSERT INTO agent_listings (id, agent_id, workspace_id, owner_id, title, provider, description, category, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(agent_id) DO UPDATE SET title = excluded.title, provider = excluded.provider,
             description = excluded.description, category = excluded.category, updated_at = excluded.updated_at
             WHERE agent_listings.owner_id = excluded.owner_id AND agent_listings.workspace_id = excluded.workspace_id"
        )
        .bind(listing_id.to_string())
        .bind(input.agent_id.to_string())
        .bind(input.workspace_id.to_string())
        .bind(input.owner_id.to_string())
        .bind(input.title)
        .bind(input.provider)
        .bind(input.description)
        .bind(input.category)
        .bind(now.to_rfc3339())
        .bind(now.to_rfc3339())
        .execute(&self.pool)
        .await?;
        if result.rows_affected() == 0 {
            return Ok(None);
        }
        let id: String = sqlx::query_scalar("SELECT id FROM agent_listings WHERE agent_id = ?")
            .bind(input.agent_id.to_string())
            .fetch_one(&self.pool)
            .await?;
        Ok(Uuid::parse_str(&id).ok())
    }

    pub async fn unpublish(
        &self,
        agent_id: Uuid,
        workspace_id: Uuid,
        owner_id: Uuid,
    ) -> Result<bool, sqlx::Error> {
        if let Some(repository) = &self.mongo {
            return repository.unpublish(agent_id, workspace_id, owner_id).await;
        }
        let result = sqlx::query(
            "DELETE FROM agent_listings WHERE agent_id = ? AND workspace_id = ? AND owner_id = ?",
        )
        .bind(agent_id.to_string())
        .bind(workspace_id.to_string())
        .bind(owner_id.to_string())
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() == 1)
    }

    pub async fn list_agents(
        &self,
        user_id: Uuid,
        sort: &str,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<ExploreAgent>, sqlx::Error> {
        if let Some(repository) = &self.mongo {
            return repository.list_agents(user_id, sort, limit, offset).await;
        }
        let order = match sort {
            "popular" => "like_count DESC, comment_count DESC, updated_at DESC",
            "discussed" => "comment_count DESC, like_count DESC, updated_at DESC",
            _ => "updated_at DESC",
        };
        let sql = format!(
            "SELECT l.id, l.agent_id, l.workspace_id, l.owner_id, l.title, l.provider, l.description, l.category, l.created_at, l.updated_at,
             (SELECT COUNT(*) FROM agent_listing_likes x WHERE x.listing_id = l.id) AS like_count,
             (SELECT COUNT(*) FROM agent_comments c WHERE c.listing_id = l.id AND c.status = 'visible') AS comment_count,
             EXISTS(SELECT 1 FROM agent_listing_likes x WHERE x.listing_id = l.id AND x.user_id = ?) AS is_liked,
             EXISTS(SELECT 1 FROM agent_listing_follows f WHERE f.listing_id = l.id AND f.user_id = ?) AS is_following,
             l.owner_id = ? AS is_owner
             FROM agent_listings l ORDER BY {order} LIMIT ? OFFSET ?"
        );
        let rows = sqlx::query(&sql)
            .bind(user_id.to_string())
            .bind(user_id.to_string())
            .bind(user_id.to_string())
            .bind(limit.clamp(1, 50))
            .bind(offset.max(0))
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(parse_agent).collect()
    }

    pub async fn get_agent(
        &self,
        listing_id: Uuid,
        user_id: Uuid,
    ) -> Result<Option<ExploreAgent>, sqlx::Error> {
        if let Some(repository) = &self.mongo {
            return repository.get_agent(listing_id, user_id).await;
        }
        let row = sqlx::query(
            "SELECT l.id, l.agent_id, l.workspace_id, l.owner_id, l.title, l.provider, l.description, l.category, l.created_at, l.updated_at,
             (SELECT COUNT(*) FROM agent_listing_likes x WHERE x.listing_id = l.id) AS like_count,
             (SELECT COUNT(*) FROM agent_comments c WHERE c.listing_id = l.id AND c.status = 'visible') AS comment_count,
             EXISTS(SELECT 1 FROM agent_listing_likes x WHERE x.listing_id = l.id AND x.user_id = ?) AS is_liked,
             EXISTS(SELECT 1 FROM agent_listing_follows f WHERE f.listing_id = l.id AND f.user_id = ?) AS is_following,
             l.owner_id = ? AS is_owner
             FROM agent_listings l WHERE l.id = ? LIMIT 1"
        )
        .bind(user_id.to_string())
        .bind(user_id.to_string())
        .bind(user_id.to_string())
        .bind(listing_id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(parse_agent).transpose()
    }

    pub async fn listing_exists(&self, listing_id: Uuid) -> Result<bool, sqlx::Error> {
        if let Some(repository) = &self.mongo {
            return repository.listing_exists(listing_id).await;
        }
        let exists: Option<i64> = sqlx::query_scalar("SELECT 1 FROM agent_listings WHERE id = ?")
            .bind(listing_id.to_string())
            .fetch_optional(&self.pool)
            .await?;
        Ok(exists.is_some())
    }

    pub async fn list_comments(
        &self,
        listing_id: Uuid,
        user_id: Uuid,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<ExploreComment>, sqlx::Error> {
        if let Some(repository) = &self.mongo {
            return repository.list_comments(listing_id, user_id, limit, offset).await;
        }
        let rows = sqlx::query(
            "SELECT c.id, c.listing_id, c.parent_comment_id, c.author_id, c.body, c.created_at, c.updated_at,
             (SELECT COUNT(*) FROM agent_comment_likes l WHERE l.comment_id = c.id) AS like_count,
             (SELECT COUNT(*) FROM agent_comments r WHERE r.parent_comment_id = c.id AND r.status = 'visible') AS reply_count,
             EXISTS(SELECT 1 FROM agent_comment_likes l WHERE l.comment_id = c.id AND l.user_id = ?) AS is_liked,
             c.author_id = ? AS is_mine
             FROM agent_comments c WHERE c.listing_id = ? AND c.status = 'visible'
             ORDER BY c.created_at ASC, c.id ASC LIMIT ? OFFSET ?"
        )
        .bind(user_id.to_string())
        .bind(user_id.to_string())
        .bind(listing_id.to_string())
        .bind(limit.clamp(1, 100))
        .bind(offset.max(0))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(parse_comment).collect()
    }

    pub async fn create_comment(
        &self,
        listing_id: Uuid,
        author_id: Uuid,
        parent_comment_id: Option<Uuid>,
        body: &str,
    ) -> Result<Option<ExploreComment>, sqlx::Error> {
        if let Some(repository) = &self.mongo {
            return repository.create_comment(listing_id, author_id, parent_comment_id, body).await;
        }
        if !self.listing_exists(listing_id).await? {
            return Ok(None);
        }
        if let Some(parent_id) = parent_comment_id {
            let parent_listing: Option<String> = sqlx::query_scalar(
                "SELECT listing_id FROM agent_comments WHERE id = ? AND status = 'visible'",
            )
            .bind(parent_id.to_string())
            .fetch_optional(&self.pool)
            .await?;
            if parent_listing.as_deref() != Some(&listing_id.to_string()) {
                return Ok(None);
            }
        }
        let now = Utc::now();
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO agent_comments (id, listing_id, parent_comment_id, author_id, body, status, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, 'visible', ?, ?)"
        )
        .bind(id.to_string())
        .bind(listing_id.to_string())
        .bind(parent_comment_id.map(|value| value.to_string()))
        .bind(author_id.to_string())
        .bind(body)
        .bind(now.to_rfc3339())
        .bind(now.to_rfc3339())
        .execute(&self.pool)
        .await?;
        let recipient: Option<String> = if let Some(parent_id) = parent_comment_id {
            sqlx::query_scalar("SELECT author_id FROM agent_comments WHERE id = ?")
                .bind(parent_id.to_string())
                .fetch_optional(&self.pool)
                .await?
        } else {
            sqlx::query_scalar("SELECT owner_id FROM agent_listings WHERE id = ?")
                .bind(listing_id.to_string())
                .fetch_optional(&self.pool)
                .await?
        };
        if let Some(recipient) = recipient.and_then(|value| Uuid::parse_str(&value).ok()) {
            let workspace = sqlx::query_scalar::<_, String>(
                "SELECT workspace_id FROM agent_listings WHERE id = ?",
            )
            .bind(listing_id.to_string())
            .fetch_one(&self.pool)
            .await?;
            notify_user(
                &self.pool,
                NotificationInput {
                    recipient_id: recipient,
                    workspace_id: Uuid::parse_str(&workspace).ok(),
                    event_type: if parent_comment_id.is_some() {
                        "explore.reply"
                    } else {
                        "explore.comment"
                    },
                    entity_type: "agent_listing",
                    entity_id: listing_id,
                    title: if parent_comment_id.is_some() {
                        "New reply on an agent discussion"
                    } else {
                        "New comment on your agent"
                    },
                    body,
                    actor_id: author_id,
                },
            )
            .await?;
        }
        self.get_comment(id, author_id).await
    }

    async fn get_comment(
        &self,
        comment_id: Uuid,
        user_id: Uuid,
    ) -> Result<Option<ExploreComment>, sqlx::Error> {
        let row = sqlx::query(
            "SELECT c.id, c.listing_id, c.parent_comment_id, c.author_id, c.body, c.created_at, c.updated_at,
             (SELECT COUNT(*) FROM agent_comment_likes l WHERE l.comment_id = c.id) AS like_count,
             (SELECT COUNT(*) FROM agent_comments r WHERE r.parent_comment_id = c.id AND r.status = 'visible') AS reply_count,
             EXISTS(SELECT 1 FROM agent_comment_likes l WHERE l.comment_id = c.id AND l.user_id = ?) AS is_liked,
             c.author_id = ? AS is_mine
             FROM agent_comments c WHERE c.id = ? AND c.status = 'visible'"
        )
        .bind(user_id.to_string())
        .bind(user_id.to_string())
        .bind(comment_id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(parse_comment).transpose()
    }

    pub async fn edit_comment(
        &self,
        comment_id: Uuid,
        author_id: Uuid,
        body: &str,
    ) -> Result<Option<ExploreComment>, sqlx::Error> {
        if let Some(repository) = &self.mongo {
            return repository.edit_comment(comment_id, author_id, body).await;
        }
        let now = Utc::now();
        let result = sqlx::query(
            "UPDATE agent_comments SET body = ?, updated_at = ? WHERE id = ? AND author_id = ? AND status = 'visible'"
        )
        .bind(body)
        .bind(now.to_rfc3339())
        .bind(comment_id.to_string())
        .bind(author_id.to_string())
        .execute(&self.pool)
        .await?;
        if result.rows_affected() == 0 {
            return Ok(None);
        }
        self.get_comment(comment_id, author_id).await
    }

    pub async fn delete_comment(
        &self,
        comment_id: Uuid,
        author_id: Uuid,
    ) -> Result<bool, sqlx::Error> {
        if let Some(repository) = &self.mongo {
            return repository.delete_comment(comment_id, author_id).await;
        }
        let result = sqlx::query(
            "UPDATE agent_comments SET body = '[deleted]', status = 'deleted', updated_at = ? WHERE id = ? AND author_id = ? AND status = 'visible'"
        )
        .bind(Utc::now().to_rfc3339())
        .bind(comment_id.to_string())
        .bind(author_id.to_string())
        .execute(&self.pool)
        .await?;
        if result.rows_affected() == 1 {
            sqlx::query("UPDATE agent_comments SET body = '[deleted]', status = 'deleted', updated_at = ? WHERE parent_comment_id = ? AND status = 'visible'")
                .bind(Utc::now().to_rfc3339())
                .bind(comment_id.to_string())
                .execute(&self.pool)
                .await?;
        }
        Ok(result.rows_affected() == 1)
    }

    pub async fn toggle_listing_like(
        &self,
        listing_id: Uuid,
        user_id: Uuid,
    ) -> Result<bool, sqlx::Error> {
        if let Some(repository) = &self.mongo {
            return repository.toggle_listing_like(listing_id, user_id).await;
        }
        let liked = toggle_relation(
            &self.pool,
            "agent_listing_likes",
            "listing_id",
            listing_id,
            user_id,
        )
        .await?;
        if liked {
            notify_listing_owner(
                &self.pool,
                listing_id,
                user_id,
                "explore.agent_liked",
                "Someone liked your agent",
                "Your public agent received a like.",
            )
            .await?;
        }
        Ok(liked)
    }

    pub async fn toggle_follow(
        &self,
        listing_id: Uuid,
        user_id: Uuid,
    ) -> Result<bool, sqlx::Error> {
        if let Some(repository) = &self.mongo {
            return repository.toggle_follow(listing_id, user_id).await;
        }
        let following = toggle_relation(
            &self.pool,
            "agent_listing_follows",
            "listing_id",
            listing_id,
            user_id,
        )
        .await?;
        if following {
            notify_listing_owner(
                &self.pool,
                listing_id,
                user_id,
                "explore.agent_followed",
                "Someone followed your agent",
                "Your public agent received a new follower.",
            )
            .await?;
        }
        Ok(following)
    }

    pub async fn toggle_comment_like(
        &self,
        comment_id: Uuid,
        user_id: Uuid,
    ) -> Result<bool, sqlx::Error> {
        if let Some(repository) = &self.mongo {
            return repository.toggle_comment_like(comment_id, user_id).await;
        }
        let exists: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM agent_comments WHERE id = ? AND status = 'visible'")
                .bind(comment_id.to_string())
                .fetch_optional(&self.pool)
                .await?;
        if exists.is_none() {
            return Ok(false);
        }
        let liked = toggle_relation(
            &self.pool,
            "agent_comment_likes",
            "comment_id",
            comment_id,
            user_id,
        )
        .await?;
        if liked {
            let row = sqlx::query("SELECT c.author_id, c.listing_id, l.workspace_id FROM agent_comments c JOIN agent_listings l ON l.id = c.listing_id WHERE c.id = ?")
                .bind(comment_id.to_string()).fetch_one(&self.pool).await?;
            let recipient =
                Uuid::parse_str(&row.try_get::<String, _>("author_id")?).unwrap_or_default();
            let listing_id =
                Uuid::parse_str(&row.try_get::<String, _>("listing_id")?).unwrap_or_default();
            let workspace_id = Uuid::parse_str(&row.try_get::<String, _>("workspace_id")?).ok();
            notify_user(
                &self.pool,
                NotificationInput {
                    recipient_id: recipient,
                    workspace_id,
                    event_type: "explore.comment_liked",
                    entity_type: "agent_comment",
                    entity_id: comment_id,
                    title: "Someone liked your comment",
                    body: "Your Explore comment received a like.",
                    actor_id: user_id,
                },
            )
            .await?;
            let _ = listing_id;
        }
        Ok(liked)
    }

    pub async fn list_reports(
        &self,
        listing_id: Uuid,
        owner_id: Uuid,
        limit: i64,
        offset: i64,
    ) -> Result<Option<Vec<ModerationReport>>, sqlx::Error> {
        if let Some(repository) = &self.mongo {
            return repository.list_reports(listing_id, owner_id, limit, offset).await;
        }
        let owned: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM agent_listings WHERE id = ? AND owner_id = ?")
                .bind(listing_id.to_string())
                .bind(owner_id.to_string())
                .fetch_optional(&self.pool)
                .await?;
        if owned.is_none() {
            return Ok(None);
        }
        let rows = sqlx::query(
            "SELECT id, listing_id, comment_id, reporter_id, reason, status, created_at
             FROM agent_reports WHERE listing_id = ? ORDER BY created_at DESC LIMIT ? OFFSET ?",
        )
        .bind(listing_id.to_string())
        .bind(limit.clamp(1, 100))
        .bind(offset.max(0))
        .fetch_all(&self.pool)
        .await?;
        let reports = rows
            .iter()
            .map(parse_report)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some(reports))
    }

    pub async fn resolve_report(
        &self,
        report_id: Uuid,
        owner_id: Uuid,
        action: &str,
    ) -> Result<Option<String>, sqlx::Error> {
        if let Some(repository) = &self.mongo {
            return repository.resolve_report(report_id, owner_id, action).await;
        }
        if action != "dismiss" && action != "hide_comment" {
            return Ok(None);
        }
        let row = sqlx::query(
            "SELECT r.listing_id, r.comment_id FROM agent_reports r
             JOIN agent_listings l ON l.id = r.listing_id
             WHERE r.id = ? AND l.owner_id = ? AND r.status = 'pending'",
        )
        .bind(report_id.to_string())
        .bind(owner_id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let listing_id =
            Uuid::parse_str(&row.try_get::<String, _>("listing_id")?).unwrap_or_default();
        let comment_id = row
            .try_get::<Option<String>, _>("comment_id")?
            .and_then(|value| Uuid::parse_str(&value).ok());
        if action == "hide_comment" {
            let Some(comment_id) = comment_id else {
                return Ok(None);
            };
            let now = Utc::now().to_rfc3339();
            sqlx::query("UPDATE agent_comments SET body = '[removed by listing owner]', status = 'deleted', updated_at = ? WHERE id = ? AND listing_id = ?")
                .bind(&now).bind(comment_id.to_string()).bind(listing_id.to_string()).execute(&self.pool).await?;
            sqlx::query("UPDATE agent_comments SET body = '[removed by listing owner]', status = 'deleted', updated_at = ? WHERE parent_comment_id = ? AND status = 'visible'")
                .bind(now).bind(comment_id.to_string()).execute(&self.pool).await?;
        }
        let status = if action == "dismiss" {
            "dismissed"
        } else {
            "actioned"
        };
        sqlx::query("UPDATE agent_reports SET status = ? WHERE id = ? AND status = 'pending'")
            .bind(status)
            .bind(report_id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(Some(status.to_owned()))
    }

    pub async fn notify_task_event(
        &self,
        notification: NotificationInput<'_>,
    ) -> Result<(), sqlx::Error> {
        if let Some(repository) = &self.mongo {
            return repository.notify_task_event(notification).await;
        }
        notify_user(&self.pool, notification).await
    }

    pub async fn list_notifications(
        &self,
        user_id: Uuid,
        limit: i64,
        offset: i64,
    ) -> Result<NotificationPage, sqlx::Error> {
        if let Some(repository) = &self.mongo {
            return repository.list_notifications(user_id, limit, offset).await;
        }
        let unread_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM notifications WHERE recipient_id = ? AND read_at IS NULL",
        )
        .bind(user_id.to_string())
        .fetch_one(&self.pool)
        .await?;
        let rows = sqlx::query(
            "SELECT id, workspace_id, event_type, entity_type, entity_id, title, body, created_at, read_at
             FROM notifications WHERE recipient_id = ? ORDER BY created_at DESC, id DESC LIMIT ? OFFSET ?"
        )
        .bind(user_id.to_string()).bind(limit.clamp(1, 50)).bind(offset.max(0)).fetch_all(&self.pool).await?;
        let items = rows
            .iter()
            .map(parse_notification)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(NotificationPage {
            items,
            unread_count,
        })
    }

    pub async fn mark_notification_read(
        &self,
        notification_id: Uuid,
        user_id: Uuid,
    ) -> Result<bool, sqlx::Error> {
        if let Some(repository) = &self.mongo {
            return repository.mark_notification_read(notification_id, user_id).await;
        }
        let result = sqlx::query("UPDATE notifications SET read_at = ? WHERE id = ? AND recipient_id = ? AND read_at IS NULL")
            .bind(Utc::now().to_rfc3339()).bind(notification_id.to_string()).bind(user_id.to_string())
            .execute(&self.pool).await?;
        Ok(result.rows_affected() == 1)
    }

    pub async fn mark_all_notifications_read(&self, user_id: Uuid) -> Result<u64, sqlx::Error> {
        if let Some(repository) = &self.mongo {
            return repository.mark_all_notifications_read(user_id).await;
        }
        let result = sqlx::query(
            "UPDATE notifications SET read_at = ? WHERE recipient_id = ? AND read_at IS NULL",
        )
        .bind(Utc::now().to_rfc3339())
        .bind(user_id.to_string())
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected())
    }

    pub async fn report(
        &self,
        listing_id: Uuid,
        comment_id: Option<Uuid>,
        reporter_id: Uuid,
        reason: &str,
    ) -> Result<bool, sqlx::Error> {
        if let Some(repository) = &self.mongo {
            return repository.report(listing_id, comment_id, reporter_id, reason).await;
        }
        if !self.listing_exists(listing_id).await? {
            return Ok(false);
        }
        if let Some(comment_id) = comment_id {
            let belongs: Option<i64> =
                sqlx::query_scalar("SELECT 1 FROM agent_comments WHERE id = ? AND listing_id = ?")
                    .bind(comment_id.to_string())
                    .bind(listing_id.to_string())
                    .fetch_optional(&self.pool)
                    .await?;
            if belongs.is_none() {
                return Ok(false);
            }
        }
        sqlx::query("INSERT INTO agent_reports (id, listing_id, comment_id, reporter_id, reason, status, created_at) VALUES (?, ?, ?, ?, ?, 'pending', ?)")
            .bind(Uuid::new_v4().to_string()).bind(listing_id.to_string())
            .bind(comment_id.map(|id| id.to_string())).bind(reporter_id.to_string())
            .bind(reason).bind(Utc::now().to_rfc3339()).execute(&self.pool).await?;
        notify_listing_owner(
            &self.pool,
            listing_id,
            reporter_id,
            "explore.reported",
            "Your agent listing received a report",
            reason,
        )
        .await?;
        Ok(true)
    }
}


#[derive(Clone)]
struct MongoExploreRepository {
    backend: crate::mongo_backend::MongoBackend,
}

impl MongoExploreRepository {
    fn new(backend: crate::mongo_backend::MongoBackend) -> Self { Self { backend } }

    fn db_error(error: mongodb::error::Error) -> sqlx::Error {
        sqlx::Error::Protocol(error.to_string())
    }

    fn parse_time(value: &str) -> Result<DateTime<Utc>, sqlx::Error> {
        DateTime::parse_from_rfc3339(value)
            .map(|time| time.with_timezone(&Utc))
            .map_err(|error| sqlx::Error::Protocol(error.to_string()))
    }

    fn parse_id(value: &str) -> Result<Uuid, sqlx::Error> {
        Uuid::parse_str(value).map_err(|error| sqlx::Error::Protocol(error.to_string()))
    }

    async fn listing(&self, listing_id: Uuid) -> Result<Option<mongodb::bson::Document>, sqlx::Error> {
        self.backend.collection::<mongodb::bson::Document>("agent_listings")
            .find_one(mongodb::bson::doc! { "id": listing_id.to_string() }, None)
            .await.map_err(Self::db_error)
    }

    async fn build_agent(
        &self,
        document: mongodb::bson::Document,
        user_id: Uuid,
    ) -> Result<ExploreAgent, sqlx::Error> {
        let id = Self::parse_id(document.get_str("id").map_err(|e| sqlx::Error::Protocol(e.to_string()))?)?;
        let agent_id = Self::parse_id(document.get_str("agent_id").map_err(|e| sqlx::Error::Protocol(e.to_string()))?)?;
        let workspace_id = Self::parse_id(document.get_str("workspace_id").map_err(|e| sqlx::Error::Protocol(e.to_string()))?)?;
        let owner_id = Self::parse_id(document.get_str("owner_id").map_err(|e| sqlx::Error::Protocol(e.to_string()))?)?;
        let created_at = Self::parse_time(document.get_str("created_at").map_err(|e| sqlx::Error::Protocol(e.to_string()))?)?;
        let updated_at = Self::parse_time(document.get_str("updated_at").map_err(|e| sqlx::Error::Protocol(e.to_string()))?)?;
        let likes = self.backend.collection::<mongodb::bson::Document>("agent_listing_likes");
        let comments = self.backend.collection::<mongodb::bson::Document>("agent_comments");
        let follows = self.backend.collection::<mongodb::bson::Document>("agent_listing_follows");
        let like_count = likes.count_documents(mongodb::bson::doc! { "listing_id": id.to_string() }, None)
            .await.map_err(Self::db_error)? as i64;
        let comment_count = comments.count_documents(mongodb::bson::doc! {
            "listing_id": id.to_string(), "status": "visible",
        }, None).await.map_err(Self::db_error)? as i64;
        let is_liked = likes.find_one(mongodb::bson::doc! {
            "listing_id": id.to_string(), "user_id": user_id.to_string(),
        }, None).await.map_err(Self::db_error)?.is_some();
        let is_following = follows.find_one(mongodb::bson::doc! {
            "listing_id": id.to_string(), "user_id": user_id.to_string(),
        }, None).await.map_err(Self::db_error)?.is_some();
        Ok(ExploreAgent {
            id, agent_id, workspace_id, owner_id,
            title: document.get_str("title").map_err(|e| sqlx::Error::Protocol(e.to_string()))?.to_owned(),
            provider: document.get_str("provider").map_err(|e| sqlx::Error::Protocol(e.to_string()))?.to_owned(),
            description: document.get_str("description").map_err(|e| sqlx::Error::Protocol(e.to_string()))?.to_owned(),
            category: document.get_str("category").map_err(|e| sqlx::Error::Protocol(e.to_string()))?.to_owned(),
            created_at, updated_at, like_count, comment_count, is_liked, is_following,
            is_owner: owner_id == user_id,
        })
    }

    async fn publish(&self, input: PublishAgentRecord<'_>) -> Result<Option<Uuid>, sqlx::Error> {
        let listings = self.backend.collection::<mongodb::bson::Document>("agent_listings");
        let owner_text = input.owner_id.to_string();
        let workspace_text = input.workspace_id.to_string();
        let existing = listings.find_one(mongodb::bson::doc! {
            "agent_id": input.agent_id.to_string(),
        }, None).await.map_err(Self::db_error)?;
        if let Some(existing) = &existing {
            if existing.get_str("owner_id").ok() != Some(owner_text.as_str())
                || existing.get_str("workspace_id").ok() != Some(workspace_text.as_str())
            {
                return Ok(None);
            }
        }
        let now = Utc::now().to_rfc3339();
        let id = existing.as_ref().and_then(|item| item.get_str("id").ok())
            .and_then(|value| Uuid::parse_str(value).ok()).unwrap_or_else(Uuid::new_v4);
        listings.update_one(
            mongodb::bson::doc! { "agent_id": input.agent_id.to_string() },
            mongodb::bson::doc! { "$set": {
                "id": id.to_string(),
                "agent_id": input.agent_id.to_string(),
                "workspace_id": input.workspace_id.to_string(),
                "owner_id": input.owner_id.to_string(),
                "title": input.title,
                "provider": input.provider,
                "description": input.description,
                "category": input.category,
                "updated_at": &now,
            }, "$setOnInsert": { "created_at": &now }},
            mongodb::options::UpdateOptions::builder().upsert(true).build(),
        ).await.map_err(Self::db_error)?;
        Ok(Some(id))
    }

    async fn unpublish(&self, agent_id: Uuid, workspace_id: Uuid, owner_id: Uuid) -> Result<bool, sqlx::Error> {
        let result = self.backend.collection::<mongodb::bson::Document>("agent_listings")
            .delete_one(mongodb::bson::doc! {
                "agent_id": agent_id.to_string(),
                "workspace_id": workspace_id.to_string(),
                "owner_id": owner_id.to_string(),
            }, None).await.map_err(Self::db_error)?;
        Ok(result.deleted_count == 1)
    }

    async fn list_agents(&self, user_id: Uuid, sort: &str, limit: i64, offset: i64) -> Result<Vec<ExploreAgent>, sqlx::Error> {
        let mut cursor = self.backend.collection::<mongodb::bson::Document>("agent_listings")
            .find(None, None).await.map_err(Self::db_error)?;
        let mut agents = Vec::new();
        while let Some(document) = cursor.try_next().await.map_err(Self::db_error)? {
            agents.push(self.build_agent(document, user_id).await?);
        }
        agents.sort_by(|a, b| {
            let ordering = match sort {
                "popular" => b.like_count.cmp(&a.like_count).then(b.comment_count.cmp(&a.comment_count)),
                "discussed" => b.comment_count.cmp(&a.comment_count).then(b.like_count.cmp(&a.like_count)),
                _ => std::cmp::Ordering::Equal,
            };
            ordering.then(b.updated_at.cmp(&a.updated_at))
        });
        let start = usize::try_from(offset.max(0)).unwrap_or(usize::MAX).min(agents.len());
        let end = start.saturating_add(usize::try_from(limit.clamp(1, 50)).unwrap_or(50)).min(agents.len());
        Ok(agents.into_iter().skip(start).take(end - start).collect())
    }

    async fn get_agent(&self, listing_id: Uuid, user_id: Uuid) -> Result<Option<ExploreAgent>, sqlx::Error> {
        match self.listing(listing_id).await? {
            Some(document) => Ok(Some(self.build_agent(document, user_id).await?)),
            None => Ok(None),
        }
    }

    async fn listing_exists(&self, listing_id: Uuid) -> Result<bool, sqlx::Error> {
        Ok(self.listing(listing_id).await?.is_some())
    }


}

impl MongoExploreRepository {
    async fn notify_user(&self, notification: NotificationInput<'_>) -> Result<(), sqlx::Error> {
        if notification.recipient_id.is_nil() || notification.recipient_id == notification.actor_id {
            return Ok(());
        }
        self.backend.collection::<mongodb::bson::Document>("notifications")
            .insert_one(mongodb::bson::doc! {
                "id": Uuid::new_v4().to_string(),
                "recipient_id": notification.recipient_id.to_string(),
                "workspace_id": notification.workspace_id.map(|id| id.to_string()),
                "event_type": notification.event_type,
                "entity_type": notification.entity_type,
                "entity_id": notification.entity_id.to_string(),
                "title": notification.title,
                "body": notification.body.chars().take(220).collect::<String>(),
                "created_at": Utc::now().to_rfc3339(),
                "read_at": mongodb::bson::Bson::Null,
            }, None).await.map_err(Self::db_error)?;
        Ok(())
    }

    async fn notify_listing_owner(
        &self, listing_id: Uuid, actor_id: Uuid, event_type: &str, title: &str, body: &str,
    ) -> Result<(), sqlx::Error> {
        if let Some(listing) = self.listing(listing_id).await? {
            let owner = Self::parse_id(listing.get_str("owner_id").map_err(|e| sqlx::Error::Protocol(e.to_string()))?)?;
            let workspace = listing.get_str("workspace_id").ok().and_then(|value| Uuid::parse_str(value).ok());
            self.notify_user(NotificationInput {
                recipient_id: owner, workspace_id: workspace, event_type, entity_type: "agent_listing",
                entity_id: listing_id, title, body, actor_id,
            }).await?;
        }
        Ok(())
    }

    async fn build_comment(
        &self, document: mongodb::bson::Document, user_id: Uuid,
    ) -> Result<ExploreComment, sqlx::Error> {
        let id = Self::parse_id(document.get_str("id").map_err(|e| sqlx::Error::Protocol(e.to_string()))?)?;
        let listing_id = Self::parse_id(document.get_str("listing_id").map_err(|e| sqlx::Error::Protocol(e.to_string()))?)?;
        let author_id = Self::parse_id(document.get_str("author_id").map_err(|e| sqlx::Error::Protocol(e.to_string()))?)?;
        let parent_comment_id = document.get_str("parent_comment_id").ok().and_then(|value| Uuid::parse_str(value).ok());
        let created_at = Self::parse_time(document.get_str("created_at").map_err(|e| sqlx::Error::Protocol(e.to_string()))?)?;
        let updated_at = Self::parse_time(document.get_str("updated_at").map_err(|e| sqlx::Error::Protocol(e.to_string()))?)?;
        let likes = self.backend.collection::<mongodb::bson::Document>("agent_comment_likes");
        let comments = self.backend.collection::<mongodb::bson::Document>("agent_comments");
        let like_count = likes.count_documents(mongodb::bson::doc! { "comment_id": id.to_string() }, None)
            .await.map_err(Self::db_error)? as i64;
        let reply_count = comments.count_documents(mongodb::bson::doc! {
            "parent_comment_id": id.to_string(), "status": "visible",
        }, None).await.map_err(Self::db_error)? as i64;
        let is_liked = likes.find_one(mongodb::bson::doc! {
            "comment_id": id.to_string(), "user_id": user_id.to_string(),
        }, None).await.map_err(Self::db_error)?.is_some();
        Ok(ExploreComment {
            id, listing_id, parent_comment_id, author_id, author_label: "Axon member",
            body: document.get_str("body").map_err(|e| sqlx::Error::Protocol(e.to_string()))?.to_owned(),
            created_at, updated_at, like_count, reply_count, is_liked, is_mine: author_id == user_id,
        })
    }

    async fn list_comments(
        &self, listing_id: Uuid, user_id: Uuid, limit: i64, offset: i64,
    ) -> Result<Vec<ExploreComment>, sqlx::Error> {
        let mut cursor = self.backend.collection::<mongodb::bson::Document>("agent_comments")
            .find(
                mongodb::bson::doc! { "listing_id": listing_id.to_string(), "status": "visible" },
                mongodb::options::FindOptions::builder()
                    .sort(mongodb::bson::doc! { "created_at": 1, "id": 1 })
                    .skip(offset.max(0) as u64)
                    .limit(Some(limit.clamp(1, 100)))
                    .build(),
            ).await.map_err(Self::db_error)?;
        let mut comments = Vec::new();
        while let Some(document) = cursor.try_next().await.map_err(Self::db_error)? {
            comments.push(self.build_comment(document, user_id).await?);
        }
        Ok(comments)
    }

    async fn create_comment(
        &self, listing_id: Uuid, author_id: Uuid, parent_comment_id: Option<Uuid>, body: &str,
    ) -> Result<Option<ExploreComment>, sqlx::Error> {
        let Some(listing) = self.listing(listing_id).await? else { return Ok(None); };
        let parent = if let Some(parent_id) = parent_comment_id {
            let parent = self.backend.collection::<mongodb::bson::Document>("agent_comments")
                .find_one(mongodb::bson::doc! {
                    "id": parent_id.to_string(), "listing_id": listing_id.to_string(), "status": "visible",
                }, None).await.map_err(Self::db_error)?;
            if parent.is_none() { return Ok(None); }
            parent
        } else { None };
        let now = Utc::now().to_rfc3339();
        let id = Uuid::new_v4();
        self.backend.collection::<mongodb::bson::Document>("agent_comments")
            .insert_one(mongodb::bson::doc! {
                "id": id.to_string(), "listing_id": listing_id.to_string(),
                "parent_comment_id": parent_comment_id.map(|value| value.to_string()),
                "author_id": author_id.to_string(), "body": body, "status": "visible",
                "created_at": &now, "updated_at": &now,
            }, None).await.map_err(Self::db_error)?;
        let recipient = if let Some(parent) = parent {
            parent.get_str("author_id").ok().and_then(|value| Uuid::parse_str(value).ok())
        } else {
            listing.get_str("owner_id").ok().and_then(|value| Uuid::parse_str(value).ok())
        };
        if let Some(recipient_id) = recipient {
            let workspace_id = listing.get_str("workspace_id").ok().and_then(|value| Uuid::parse_str(value).ok());
            self.notify_user(NotificationInput {
                recipient_id, workspace_id,
                event_type: if parent_comment_id.is_some() { "explore.reply" } else { "explore.comment" },
                entity_type: "agent_listing", entity_id: listing_id,
                title: if parent_comment_id.is_some() { "New reply on an agent discussion" } else { "New comment on your agent" },
                body, actor_id: author_id,
            }).await?;
        }
        let document = self.backend.collection::<mongodb::bson::Document>("agent_comments")
            .find_one(mongodb::bson::doc! { "id": id.to_string() }, None)
            .await.map_err(Self::db_error)?.ok_or(sqlx::Error::RowNotFound)?;
        Ok(Some(self.build_comment(document, author_id).await?))
    }

    async fn get_comment(&self, comment_id: Uuid, user_id: Uuid) -> Result<Option<ExploreComment>, sqlx::Error> {
        let document = self.backend.collection::<mongodb::bson::Document>("agent_comments")
            .find_one(mongodb::bson::doc! {
                "id": comment_id.to_string(), "status": "visible",
            }, None).await.map_err(Self::db_error)?;
        match document {
            Some(document) => Ok(Some(self.build_comment(document, user_id).await?)),
            None => Ok(None),
        }
    }

    async fn edit_comment(&self, comment_id: Uuid, author_id: Uuid, body: &str) -> Result<Option<ExploreComment>, sqlx::Error> {
        let result = self.backend.collection::<mongodb::bson::Document>("agent_comments")
            .update_one(
                mongodb::bson::doc! {
                    "id": comment_id.to_string(), "author_id": author_id.to_string(), "status": "visible",
                },
                mongodb::bson::doc! { "$set": { "body": body, "updated_at": Utc::now().to_rfc3339() } },
                None,
            ).await.map_err(Self::db_error)?;
        if result.modified_count == 0 { return Ok(None); }
        self.get_comment(comment_id, author_id).await
    }

    async fn delete_comment(&self, comment_id: Uuid, author_id: Uuid) -> Result<bool, sqlx::Error> {
        let result = self.backend.collection::<mongodb::bson::Document>("agent_comments")
            .update_one(
                mongodb::bson::doc! {
                    "id": comment_id.to_string(), "author_id": author_id.to_string(), "status": "visible",
                },
                mongodb::bson::doc! { "$set": {
                    "body": "[deleted]", "status": "deleted", "updated_at": Utc::now().to_rfc3339(),
                }},
                None,
            ).await.map_err(Self::db_error)?;
        Ok(result.modified_count == 1)
    }

    async fn toggle_comment_like(&self, comment_id: Uuid, user_id: Uuid) -> Result<bool, sqlx::Error> {
        let comments = self.backend.collection::<mongodb::bson::Document>("agent_comments");
        let comment = comments.find_one(mongodb::bson::doc! {
            "id": comment_id.to_string(), "status": "visible",
        }, None).await.map_err(Self::db_error)?;
        let Some(comment) = comment else { return Ok(false); };
        let liked = self.toggle_relation("agent_comment_likes", "comment_id", comment_id, user_id).await?;
        if liked {
            let listing_id = Self::parse_id(comment.get_str("listing_id").map_err(|e| sqlx::Error::Protocol(e.to_string()))?)?;
            let author_id = Self::parse_id(comment.get_str("author_id").map_err(|e| sqlx::Error::Protocol(e.to_string()))?)?;
            let workspace_id = self.listing(listing_id).await?
                .and_then(|listing| listing.get_str("workspace_id").ok().and_then(|v| Uuid::parse_str(v).ok()));
            self.notify_user(NotificationInput {
                recipient_id: author_id, workspace_id, event_type: "explore.comment_liked",
                entity_type: "agent_comment", entity_id: comment_id,
                title: "Someone liked your comment", body: "Your comment received a like.",
                actor_id: user_id,
            }).await?;
        }
        Ok(liked)
    }

    async fn list_reports(
        &self, listing_id: Uuid, owner_id: Uuid, limit: i64, offset: i64,
    ) -> Result<Option<Vec<ModerationReport>>, sqlx::Error> {
        let listing = self.listing(listing_id).await?;
        if !listing.as_ref().is_some_and(|item| item.get_str("owner_id").ok() == Some(owner_id.to_string().as_str())) {
            return Ok(None);
        }
        let mut cursor = self.backend.collection::<mongodb::bson::Document>("agent_reports")
            .find(
                mongodb::bson::doc! { "listing_id": listing_id.to_string() },
                mongodb::options::FindOptions::builder()
                    .sort(mongodb::bson::doc! { "created_at": -1 })
                    .skip(offset.max(0) as u64).limit(Some(limit.clamp(1, 100))).build(),
            ).await.map_err(Self::db_error)?;
        let mut reports = Vec::new();
        while let Some(doc) = cursor.try_next().await.map_err(Self::db_error)? {
            reports.push(ModerationReport {
                id: Self::parse_id(doc.get_str("id").map_err(|e| sqlx::Error::Protocol(e.to_string()))?)?,
                listing_id: Self::parse_id(doc.get_str("listing_id").map_err(|e| sqlx::Error::Protocol(e.to_string()))?)?,
                comment_id: doc.get_str("comment_id").ok().and_then(|v| Uuid::parse_str(v).ok()),
                reporter_id: Self::parse_id(doc.get_str("reporter_id").map_err(|e| sqlx::Error::Protocol(e.to_string()))?)?,
                reason: doc.get_str("reason").map_err(|e| sqlx::Error::Protocol(e.to_string()))?.to_owned(),
                status: doc.get_str("status").map_err(|e| sqlx::Error::Protocol(e.to_string()))?.to_owned(),
                created_at: Self::parse_time(doc.get_str("created_at").map_err(|e| sqlx::Error::Protocol(e.to_string()))?)?,
            });
        }
        Ok(Some(reports))
    }

    async fn resolve_report(&self, report_id: Uuid, owner_id: Uuid, action: &str) -> Result<Option<String>, sqlx::Error> {
        if action != "dismiss" && action != "hide_comment" { return Ok(None); }
        let reports = self.backend.collection::<mongodb::bson::Document>("agent_reports");
        let report = reports.find_one(mongodb::bson::doc! {
            "id": report_id.to_string(), "status": "pending",
        }, None).await.map_err(Self::db_error)?;
        let Some(report) = report else { return Ok(None); };
        let listing_id = Self::parse_id(report.get_str("listing_id").map_err(|e| sqlx::Error::Protocol(e.to_string()))?)?;
        let listing = self.listing(listing_id).await?;
        if !listing.as_ref().is_some_and(|item| item.get_str("owner_id").ok() == Some(owner_id.to_string().as_str())) {
            return Ok(None);
        }
        if action == "hide_comment" {
            let Some(comment_id) = report.get_str("comment_id").ok().and_then(|v| Uuid::parse_str(v).ok()) else {
                return Ok(None);
            };
            let now = Utc::now().to_rfc3339();
            self.backend.collection::<mongodb::bson::Document>("agent_comments")
                .update_one(mongodb::bson::doc! {
                    "id": comment_id.to_string(), "listing_id": listing_id.to_string(),
                }, mongodb::bson::doc! { "$set": {
                    "body": "[removed by listing owner]", "status": "deleted", "updated_at": &now,
                }}, None).await.map_err(Self::db_error)?;
            self.backend.collection::<mongodb::bson::Document>("agent_comments")
                .update_many(mongodb::bson::doc! {
                    "parent_comment_id": comment_id.to_string(), "status": "visible",
                }, mongodb::bson::doc! { "$set": {
                    "body": "[removed by listing owner]", "status": "deleted", "updated_at": &now,
                }}, None).await.map_err(Self::db_error)?;
        }
        let status = if action == "dismiss" { "dismissed" } else { "actioned" };
        reports.update_one(
            mongodb::bson::doc! { "id": report_id.to_string(), "status": "pending" },
            mongodb::bson::doc! { "$set": { "status": status } },
            None,
        ).await.map_err(Self::db_error)?;
        Ok(Some(status.to_owned()))
    }

    async fn notify_task_event(&self, notification: NotificationInput<'_>) -> Result<(), sqlx::Error> {
        self.notify_user(notification).await
    }

    async fn list_notifications(&self, user_id: Uuid, limit: i64, offset: i64) -> Result<NotificationPage, sqlx::Error> {
        let collection = self.backend.collection::<mongodb::bson::Document>("notifications");
        let unread_count = collection.count_documents(mongodb::bson::doc! {
            "recipient_id": user_id.to_string(), "read_at": mongodb::bson::Bson::Null,
        }, None).await.map_err(Self::db_error)? as i64;
        let mut cursor = collection.find(
            mongodb::bson::doc! { "recipient_id": user_id.to_string() },
            mongodb::options::FindOptions::builder()
                .sort(mongodb::bson::doc! { "created_at": -1, "id": -1 })
                .skip(offset.max(0) as u64).limit(Some(limit.clamp(1, 50))).build(),
        ).await.map_err(Self::db_error)?;
        let mut items = Vec::new();
        while let Some(doc) = cursor.try_next().await.map_err(Self::db_error)? {
            items.push(Notification {
                id: Self::parse_id(doc.get_str("id").map_err(|e| sqlx::Error::Protocol(e.to_string()))?)?,
                workspace_id: doc.get_str("workspace_id").ok().and_then(|v| Uuid::parse_str(v).ok()),
                event_type: doc.get_str("event_type").map_err(|e| sqlx::Error::Protocol(e.to_string()))?.to_owned(),
                entity_type: doc.get_str("entity_type").map_err(|e| sqlx::Error::Protocol(e.to_string()))?.to_owned(),
                entity_id: Self::parse_id(doc.get_str("entity_id").map_err(|e| sqlx::Error::Protocol(e.to_string()))?)?,
                title: doc.get_str("title").map_err(|e| sqlx::Error::Protocol(e.to_string()))?.to_owned(),
                body: doc.get_str("body").map_err(|e| sqlx::Error::Protocol(e.to_string()))?.to_owned(),
                created_at: Self::parse_time(doc.get_str("created_at").map_err(|e| sqlx::Error::Protocol(e.to_string()))?)?,
                read_at: doc.get_str("read_at").ok().and_then(|v| Self::parse_time(v).ok()),
            });
        }
        Ok(NotificationPage { items, unread_count })
    }

    async fn mark_notification_read(&self, notification_id: Uuid, user_id: Uuid) -> Result<bool, sqlx::Error> {
        let result = self.backend.collection::<mongodb::bson::Document>("notifications")
            .update_one(
                mongodb::bson::doc! {
                    "id": notification_id.to_string(), "recipient_id": user_id.to_string(),
                    "read_at": mongodb::bson::Bson::Null,
                },
                mongodb::bson::doc! { "$set": { "read_at": Utc::now().to_rfc3339() } },
                None,
            ).await.map_err(Self::db_error)?;
        Ok(result.modified_count == 1)
    }

    async fn mark_all_notifications_read(&self, user_id: Uuid) -> Result<u64, sqlx::Error> {
        let result = self.backend.collection::<mongodb::bson::Document>("notifications")
            .update_many(
                mongodb::bson::doc! {
                    "recipient_id": user_id.to_string(), "read_at": mongodb::bson::Bson::Null,
                },
                mongodb::bson::doc! { "$set": { "read_at": Utc::now().to_rfc3339() } },
                None,
            ).await.map_err(Self::db_error)?;
        Ok(result.modified_count)
    }

    async fn report(
        &self, listing_id: Uuid, comment_id: Option<Uuid>, reporter_id: Uuid, reason: &str,
    ) -> Result<bool, sqlx::Error> {
        let Some(listing) = self.listing(listing_id).await? else { return Ok(false); };
        if let Some(comment_id) = comment_id {
            if self.backend.collection::<mongodb::bson::Document>("agent_comments")
                .find_one(mongodb::bson::doc! {
                    "id": comment_id.to_string(), "listing_id": listing_id.to_string(),
                }, None).await.map_err(Self::db_error)?.is_none() { return Ok(false); }
        }
        let id = Uuid::new_v4();
        self.backend.collection::<mongodb::bson::Document>("agent_reports")
            .insert_one(mongodb::bson::doc! {
                "id": id.to_string(), "listing_id": listing_id.to_string(),
                "comment_id": comment_id.map(|value| value.to_string()),
                "reporter_id": reporter_id.to_string(), "reason": reason,
                "status": "pending", "created_at": Utc::now().to_rfc3339(),
            }, None).await.map_err(Self::db_error)?;
        let owner = Self::parse_id(listing.get_str("owner_id").map_err(|e| sqlx::Error::Protocol(e.to_string()))?)?;
        let workspace_id = listing.get_str("workspace_id").ok().and_then(|value| Uuid::parse_str(value).ok());
        self.notify_user(NotificationInput {
            recipient_id: owner, workspace_id, event_type: "explore.reported",
            entity_type: "agent_listing", entity_id: listing_id,
            title: "Your agent listing received a report", body: reason, actor_id: reporter_id,
        }).await?;
        Ok(true)
    }
    async fn toggle_relation(
        &self,
        collection: &str,
        foreign_key: &str,
        listing_id: Uuid,
        user_id: Uuid,
    ) -> Result<bool, sqlx::Error> {
        let collection = self.backend.collection::<mongodb::bson::Document>(collection);
        let mut filter = mongodb::bson::doc! { "user_id": user_id.to_string() };
        filter.insert(foreign_key, listing_id.to_string());
        let removed = collection.delete_one(filter.clone(), None).await.map_err(Self::db_error)?;
        if removed.deleted_count == 1 { return Ok(false); }
        let mut document = filter;
        document.insert("created_at", Utc::now().to_rfc3339());
        match collection.insert_one(document, None).await {
            Ok(_) => Ok(true),
            Err(error) if error.to_string().contains("E11000") => Ok(true),
            Err(error) => Err(Self::db_error(error)),
        }
    }

    async fn toggle_listing_like(&self, listing_id: Uuid, user_id: Uuid) -> Result<bool, sqlx::Error> {
        if self.listing(listing_id).await?.is_none() { return Ok(false); }
        let liked = self.toggle_relation("agent_listing_likes", "listing_id", listing_id, user_id).await?;
        if liked {
            self.notify_listing_owner(
                listing_id,
                user_id,
                "explore.agent_liked",
                "Someone liked your agent",
                "Your public agent received a like.",
            ).await?;
        }
        Ok(liked)
    }

    async fn toggle_follow(&self, listing_id: Uuid, user_id: Uuid) -> Result<bool, sqlx::Error> {
        if self.listing(listing_id).await?.is_none() { return Ok(false); }
        let following = self.toggle_relation("agent_listing_follows", "listing_id", listing_id, user_id).await?;
        if following {
            self.notify_listing_owner(
                listing_id,
                user_id,
                "explore.agent_followed",
                "Someone followed your agent",
                "Your public agent received a new follower.",
            ).await?;
        }
        Ok(following)
    }
}


async fn toggle_relation(
    pool: &SqlitePool,
    table: &str,
    foreign_key: &str,
    target_id: Uuid,
    user_id: Uuid,
) -> Result<bool, sqlx::Error> {
    // Table and column names are selected only by the fixed internal call sites above.
    let sql = format!(
        "INSERT OR IGNORE INTO {table} ({foreign_key}, user_id, created_at) VALUES (?, ?, ?)"
    );
    let inserted = sqlx::query(&sql)
        .bind(target_id.to_string())
        .bind(user_id.to_string())
        .bind(Utc::now().to_rfc3339())
        .execute(pool)
        .await?;
    if inserted.rows_affected() == 1 {
        return Ok(true);
    }
    let sql = format!("DELETE FROM {table} WHERE {foreign_key} = ? AND user_id = ?");
    sqlx::query(&sql)
        .bind(target_id.to_string())
        .bind(user_id.to_string())
        .execute(pool)
        .await?;
    Ok(false)
}

async fn notify_user(
    pool: &SqlitePool,
    notification: NotificationInput<'_>,
) -> Result<(), sqlx::Error> {
    if notification.recipient_id.is_nil() || notification.recipient_id == notification.actor_id {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO notifications (id, recipient_id, workspace_id, event_type, entity_type, entity_id, title, body, created_at, read_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, NULL)"
    )
    .bind(Uuid::new_v4().to_string())
    .bind(notification.recipient_id.to_string())
    .bind(notification.workspace_id.map(|id| id.to_string()))
    .bind(notification.event_type)
    .bind(notification.entity_type)
    .bind(notification.entity_id.to_string())
    .bind(notification.title)
    .bind(notification.body.chars().take(220).collect::<String>())
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

async fn notify_listing_owner(
    pool: &SqlitePool,
    listing_id: Uuid,
    actor_id: Uuid,
    event_type: &str,
    title: &str,
    body: &str,
) -> Result<(), sqlx::Error> {
    let row = sqlx::query("SELECT owner_id, workspace_id FROM agent_listings WHERE id = ?")
        .bind(listing_id.to_string())
        .fetch_optional(pool)
        .await?;
    if let Some(row) = row {
        let owner = Uuid::parse_str(&row.try_get::<String, _>("owner_id")?).unwrap_or_default();
        let workspace = Uuid::parse_str(&row.try_get::<String, _>("workspace_id")?).ok();
        notify_user(
            pool,
            NotificationInput {
                recipient_id: owner,
                workspace_id: workspace,
                event_type,
                entity_type: "agent_listing",
                entity_id: listing_id,
                title,
                body,
                actor_id,
            },
        )
        .await?;
    }
    Ok(())
}

fn parse_report(row: &sqlx::sqlite::SqliteRow) -> Result<ModerationReport, sqlx::Error> {
    let created_at: String = row.try_get("created_at")?;
    let comment_id: Option<String> = row.try_get("comment_id")?;
    Ok(ModerationReport {
        id: Uuid::parse_str(&row.try_get::<String, _>("id")?).unwrap_or_default(),
        listing_id: Uuid::parse_str(&row.try_get::<String, _>("listing_id")?).unwrap_or_default(),
        comment_id: comment_id.and_then(|value| Uuid::parse_str(&value).ok()),
        reporter_id: Uuid::parse_str(&row.try_get::<String, _>("reporter_id")?).unwrap_or_default(),
        reason: row.try_get("reason")?,
        status: row.try_get("status")?,
        created_at: DateTime::parse_from_rfc3339(&created_at)
            .map(|time| time.with_timezone(&Utc))
            .map_err(|_| sqlx::Error::ColumnDecode {
                index: "created_at".into(),
                source: Box::new(std::io::Error::other("invalid timestamp")),
            })?,
    })
}

fn parse_notification(row: &sqlx::sqlite::SqliteRow) -> Result<Notification, sqlx::Error> {
    let parse_time = |key: &str| -> Result<DateTime<Utc>, sqlx::Error> {
        let value: String = row.try_get(key)?;
        DateTime::parse_from_rfc3339(&value)
            .map(|time| time.with_timezone(&Utc))
            .map_err(|_| sqlx::Error::ColumnDecode {
                index: key.into(),
                source: Box::new(std::io::Error::other("invalid timestamp")),
            })
    };
    let workspace_id: Option<String> = row.try_get("workspace_id")?;
    let read_at: Option<String> = row.try_get("read_at")?;
    let parse_optional = |value: Option<String>| {
        value.and_then(|raw| {
            DateTime::parse_from_rfc3339(&raw)
                .ok()
                .map(|time| time.with_timezone(&Utc))
        })
    };
    Ok(Notification {
        id: Uuid::parse_str(&row.try_get::<String, _>("id")?).unwrap_or_default(),
        workspace_id: workspace_id.and_then(|value| Uuid::parse_str(&value).ok()),
        event_type: row.try_get("event_type")?,
        entity_type: row.try_get("entity_type")?,
        entity_id: Uuid::parse_str(&row.try_get::<String, _>("entity_id")?).unwrap_or_default(),
        title: row.try_get("title")?,
        body: row.try_get("body")?,
        created_at: parse_time("created_at")?,
        read_at: parse_optional(read_at),
    })
}

fn parse_agent(row: &sqlx::sqlite::SqliteRow) -> Result<ExploreAgent, sqlx::Error> {
    let parse_time = |key: &str| -> Result<DateTime<Utc>, sqlx::Error> {
        let value: String = row.try_get(key)?;
        DateTime::parse_from_rfc3339(&value)
            .map(|time| time.with_timezone(&Utc))
            .map_err(|_| sqlx::Error::ColumnDecode {
                index: key.into(),
                source: Box::new(std::io::Error::other("invalid timestamp")),
            })
    };
    Ok(ExploreAgent {
        id: Uuid::parse_str(&row.try_get::<String, _>("id")?).unwrap_or_default(),
        agent_id: Uuid::parse_str(&row.try_get::<String, _>("agent_id")?).unwrap_or_default(),
        workspace_id: Uuid::parse_str(&row.try_get::<String, _>("workspace_id")?)
            .unwrap_or_default(),
        owner_id: Uuid::parse_str(&row.try_get::<String, _>("owner_id")?).unwrap_or_default(),
        title: row.try_get("title")?,
        provider: row.try_get("provider")?,
        description: row.try_get("description")?,
        category: row.try_get("category")?,
        created_at: parse_time("created_at")?,
        updated_at: parse_time("updated_at")?,
        like_count: row.try_get("like_count")?,
        comment_count: row.try_get("comment_count")?,
        is_liked: row.try_get::<i64, _>("is_liked")? != 0,
        is_following: row.try_get::<i64, _>("is_following")? != 0,
        is_owner: row.try_get::<i64, _>("is_owner")? != 0,
    })
}

fn parse_comment(row: &sqlx::sqlite::SqliteRow) -> Result<ExploreComment, sqlx::Error> {
    let parse_time = |key: &str| -> Result<DateTime<Utc>, sqlx::Error> {
        let value: String = row.try_get(key)?;
        DateTime::parse_from_rfc3339(&value)
            .map(|time| time.with_timezone(&Utc))
            .map_err(|_| sqlx::Error::ColumnDecode {
                index: key.into(),
                source: Box::new(std::io::Error::other("invalid timestamp")),
            })
    };
    let parent: Option<String> = row.try_get("parent_comment_id")?;
    Ok(ExploreComment {
        id: Uuid::parse_str(&row.try_get::<String, _>("id")?).unwrap_or_default(),
        listing_id: Uuid::parse_str(&row.try_get::<String, _>("listing_id")?).unwrap_or_default(),
        parent_comment_id: parent.and_then(|value| Uuid::parse_str(&value).ok()),
        author_id: Uuid::parse_str(&row.try_get::<String, _>("author_id")?).unwrap_or_default(),
        author_label: "Axon member",
        body: row.try_get("body")?,
        created_at: parse_time("created_at")?,
        updated_at: parse_time("updated_at")?,
        like_count: row.try_get("like_count")?,
        reply_count: row.try_get("reply_count")?,
        is_liked: row.try_get::<i64, _>("is_liked")? != 0,
        is_mine: row.try_get::<i64, _>("is_mine")? != 0,
    })
}


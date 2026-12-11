// MongoDB-backed Explore listings, discussions, reactions, moderation and notification access.

use crate::{
    auth_middleware::AuthenticatedUser,
    firebase_messaging::{FirebaseMessagingError, FirebaseMessagingSender},
    storage::mongo_entities::{MongoEntityError, MongoEntityRepository, MongoNotificationPage},
    AppState,
};
use axum::{extract::{Extension, Path, Query, State}, http::StatusCode, Json};
use chrono::{DateTime, Utc};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Document},
    options::FindOptions,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use uuid::Uuid;

fn search_term_variants(term: &str) -> &'static [&'static str] {
    match term {
        "plumber" | "plumbers" | "plummer" => &["plumber", "plumbers", "plumbing", "plummer"],
        "doctor" | "doctors" | "physician" => &["doctor", "doctors", "physician", "medical"],
        "dentist" | "dentists" => &["dentist", "dentists", "dental"],
        "tutor" | "tutors" | "teacher" => &["tutor", "tutors", "teacher", "teaching"],
        "electrician" | "electricians" => &["electrician", "electricians", "electrical"],
        "mechanic" | "mechanics" => &["mechanic", "mechanics", "mechanical", "automotive"],
        "lawyer" | "lawyers" | "advocate" => &["lawyer", "lawyers", "advocate", "legal"],
        "designer" | "designers" => &["designer", "designers", "design"],
        "developer" | "developers" | "programmer" => &["developer", "developers", "programmer", "programming", "software"],
        "carpenter" | "carpenters" => &["carpenter", "carpenters", "carpentry"],
        "cleaner" | "cleaners" => &["cleaner", "cleaners", "cleaning"],
        "photographer" | "photographers" => &["photographer", "photographers", "photography"],
        "accountant" | "accountants" => &["accountant", "accountants", "accounting"],
        "barber" | "barbers" => &["barber", "barbers", "barbering"],
        "tailor" | "tailors" => &["tailor", "tailors", "tailoring"],
        "nurse" | "nurses" => &["nurse", "nurses", "nursing"],
        "therapist" | "therapists" => &["therapist", "therapists", "therapy"],
        "painter" | "painters" => &["painter", "painters", "painting"],
        "roofer" | "roofers" => &["roofer", "roofers", "roofing"],
        "welder" | "welders" => &["welder", "welders", "welding"],
        _ => &[],
    }
}

fn agent_match_score(title: &str, category: &str, description: &str, provider: &str, terms: &[String]) -> usize {
    let title = title.to_lowercase();
    let category = category.to_lowercase();
    let description = description.to_lowercase();
    let provider = provider.to_lowercase();
    terms.iter().map(|term| {
        let variants = search_term_variants(term);
        let candidates: Vec<&str> = if variants.is_empty() { vec![term.as_str()] } else { variants.to_vec() };
        let mut weight = 0usize;
        if candidates.iter().any(|value| title.contains(value)) { weight += 5; }
        if candidates.iter().any(|value| category.contains(value)) { weight += 4; }
        if candidates.iter().any(|value| description.contains(value)) { weight += 3; }
        if candidates.iter().any(|value| provider.contains(value)) { weight += 1; }
        weight
    }).sum()
}

fn people_search_terms(query: &str) -> Vec<String> {
    const IGNORED: &[&str] = &[
        "hey", "future", "need", "looking", "find", "recommend", "know", "want", "hire", "book",
        "for", "me", "the", "and", "with", "someone", "somebody", "person",
        "people", "who", "can", "help", "please", "good", "best", "reliable",
        "experienced", "professional", "near", "around", "within", "in", "at",
        "a", "an", "to", "my", "our", "is", "are",
    ];
    let mut terms = Vec::new();
    for token in query.to_lowercase().split(|character: char| !character.is_ascii_alphanumeric()) {
        if token.len() < 3 || IGNORED.contains(&token) || terms.iter().any(|term| term == token) {
            continue;
        }
        terms.push(token.to_owned());
        if terms.len() == 5 { break; }
    }
    terms
}

#[cfg(test)]
mod people_search_tests {
    use super::{agent_match_score, people_search_terms};

    #[test]
    fn extracts_open_ended_professional_terms_without_prompt_fillers() {
        assert_eq!(people_search_terms("Hey Future, I need a midwife near me"), vec!["midwife"]);
        assert_eq!(people_search_terms("Find me an experienced solar installer in Nakuru"), vec!["solar", "installer", "nakuru"]);
        assert!(people_search_terms("please help me").is_empty());
    }

    #[test]
    fn ranks_agent_title_above_category_description_and_provider_matches() {
        let terms = people_search_terms("I need a plumber");
        let title_match = agent_match_score("Plumbing specialist", "Home services", "Repairs", "Provider X", &terms);
        let description_match = agent_match_score("General assistant", "General", "Helps with plumber bookings", "Provider X", &terms);
        assert!(title_match > description_match);
        assert!(agent_match_score("General home assistant", "Home services", "Pipe repair and plumbing", "Provider X", &terms) > 0);
        assert_eq!(agent_match_score("General assistant", "General", "General help", "Provider X", &terms), 0);
    }
}

#[derive(Clone)]
pub struct ExploreStore {
    repository: Arc<MongoEntityRepository>,
    sender: Option<Arc<FirebaseMessagingSender>>,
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
pub struct ExplorePerson {
    pub id: Uuid,
    pub display_name: String,
    pub headline: Option<String>,
    pub bio: Option<String>,
    pub avatar_url: Option<String>,
    pub skills: Vec<String>,
    pub services: Vec<String>,
    pub location: Option<String>,
    pub follower_count: i64,
    pub is_following: bool,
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
    pub q: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct ExploreApiError {
    error: String,
}

type ApiResult<T> = Result<T, (StatusCode, Json<ExploreApiError>)>;

fn error(status: StatusCode, message: &str) -> (StatusCode, Json<ExploreApiError>) {
    (status, Json(ExploreApiError { error: message.into() }))
}

fn parse_uuid(document: &Document, key: &'static str) -> Result<Uuid, MongoEntityError> {
    document.get_str(key)
        .ok()
        .and_then(|value| Uuid::parse_str(value).ok())
        .ok_or(MongoEntityError::InvalidDocument("Explore UUID field is invalid"))
}

fn parse_optional_uuid(document: &Document, key: &'static str) -> Option<Uuid> {
    document.get_str(key).ok().and_then(|value| Uuid::parse_str(value).ok())
}

fn parse_time(document: &Document, key: &'static str) -> Result<DateTime<Utc>, MongoEntityError> {
    let value = document.get_str(key)
        .map_err(|_| MongoEntityError::InvalidDocument("Explore timestamp is missing"))?;
    DateTime::parse_from_rfc3339(value)
        .map(|time| time.with_timezone(&Utc))
        .map_err(|_| MongoEntityError::InvalidDocument("Explore timestamp is invalid"))
}

fn string_field(document: &Document, key: &'static str) -> Result<String, MongoEntityError> {
    document.get_str(key)
        .map(str::to_owned)
        .map_err(|_| MongoEntityError::InvalidDocument("Explore string field is missing"))
}

impl ExploreStore {
    pub fn new(repository: Arc<MongoEntityRepository>) -> Self {
        Self { repository, sender: None }
    }

    pub fn with_messaging_sender(mut self, sender: Option<Arc<FirebaseMessagingSender>>) -> Self {
        self.sender = sender;
        self
    }

    async fn notify_user(&self, notification: NotificationInput<'_>) -> Result<(), MongoEntityError> {
        let created = match self.repository.create_notification(
            notification.recipient_id,
            notification.workspace_id,
            notification.event_type,
            notification.entity_type,
            notification.entity_id,
            notification.title,
            notification.body,
            notification.actor_id,
        ).await {
            Ok(created) => created,
            Err(error) => {
                tracing::warn!(
                    recipient_id = %notification.recipient_id,
                    error = %error,
                    "Explore notification persistence failed"
                );
                return Ok(());
            }
        };
        if !created {
            return Ok(());
        }
        if let Some(sender) = &self.sender {
            let devices = match self.repository.list_push_devices(notification.recipient_id).await {
                Ok(devices) => devices,
                Err(error) => {
                    tracing::warn!(
                        recipient_id = %notification.recipient_id,
                        error = %error,
                        "Explore push device lookup failed"
                    );
                    return Ok(());
                }
            };
            for (token, platform) in devices {
                let mut data = std::collections::HashMap::new();
                data.insert("event_type".to_owned(), notification.event_type.to_owned());
                data.insert("entity_type".to_owned(), notification.entity_type.to_owned());
                data.insert("entity_id".to_owned(), notification.entity_id.to_string());
                match sender
                    .send_to_fcm_token(
                        &token,
                        &platform,
                        notification.title,
                        notification.body,
                        &data,
                    )
                    .await
                {
                    Ok(()) => {}
                    Err(FirebaseMessagingError::UnregisteredToken) => {
                        if let Err(error) = self.repository
                            .unregister_push_device(notification.recipient_id, &token)
                            .await
                        {
                            tracing::warn!(
                                recipient_id = %notification.recipient_id,
                                platform = %platform,
                                %error,
                                "stale Explore FCM token could not be removed"
                            );
                        }
                    }
                    Err(error) => tracing::warn!(
                        recipient_id = %notification.recipient_id,
                        platform = %platform,
                        error = %error,
                        "Explore push delivery failed"
                    ),
                }
            }
        }
        Ok(())
    }

    fn listings(&self) -> mongodb::Collection<Document> {
        self.repository.backend().collection("explore_agent_listings")
    }

    fn comments(&self) -> mongodb::Collection<Document> {
        self.repository.backend().collection("explore_agent_comments")
    }

    fn reports(&self) -> mongodb::Collection<Document> {
        self.repository.backend().collection("explore_agent_reports")
    }

    async fn relation_exists(&self, collection: &str, target: Uuid, user: Uuid) -> Result<bool, MongoEntityError> {
        let key = format!("{target}:{user}");
        Ok(self.repository.backend().collection::<Document>(collection)
            .find_one(doc! { "_id": key }, None).await?.is_some())
    }

    async fn toggle_relation(&self, collection: &str, target: Uuid, user: Uuid) -> Result<bool, MongoEntityError> {
        let key = format!("{target}:{user}");
        let relations = self.repository.backend().collection::<Document>(collection);
        if relations.find_one_and_delete(doc! { "_id": &key }, None).await?.is_some() {
            return Ok(false);
        }
        relations.insert_one(doc! {
            "_id": key,
            "target_id": target.to_string(),
            "user_id": user.to_string(),
            "created_at": Utc::now().to_rfc3339(),
        }, None).await?;
        Ok(true)
    }

    async fn parse_agent(&self, row: Document, user_id: Uuid) -> Result<ExploreAgent, MongoEntityError> {
        let id = parse_uuid(&row, "id")?;
        let agent_id = parse_uuid(&row, "agent_id")?;
        let like_count = self.repository.backend()
            .collection::<Document>("explore_listing_likes")
            .count_documents(doc! { "target_id": id.to_string() }, None).await? as i64;
        let comment_count = self.comments()
            .count_documents(doc! { "listing_id": id.to_string(), "status": "visible" }, None).await? as i64;
        Ok(ExploreAgent {
            id,
            agent_id,
            workspace_id: parse_uuid(&row, "workspace_id")?,
            owner_id: parse_uuid(&row, "owner_id")?,
            title: string_field(&row, "title")?,
            provider: string_field(&row, "provider")?,
            description: string_field(&row, "description")?,
            category: string_field(&row, "category")?,
            created_at: parse_time(&row, "created_at")?,
            updated_at: parse_time(&row, "updated_at")?,
            like_count,
            comment_count,
            is_liked: self.relation_exists("explore_listing_likes", id, user_id).await?,
            is_following: self.relation_exists("explore_listing_follows", id, user_id).await?,
            is_owner: parse_uuid(&row, "owner_id")? == user_id,
        })
    }

    async fn parse_comment(&self, row: Document, user_id: Uuid) -> Result<ExploreComment, MongoEntityError> {
        let id = parse_uuid(&row, "id")?;
        let reply_count = self.comments()
            .count_documents(doc! { "parent_comment_id": id.to_string(), "status": "visible" }, None).await? as i64;
        let like_count = self.repository.backend()
            .collection::<Document>("explore_comment_likes")
            .count_documents(doc! { "target_id": id.to_string() }, None).await? as i64;
        Ok(ExploreComment {
            id,
            listing_id: parse_uuid(&row, "listing_id")?,
            parent_comment_id: parse_optional_uuid(&row, "parent_comment_id"),
            author_id: parse_uuid(&row, "author_id")?,
            author_label: "Axon member",
            body: string_field(&row, "body")?,
            created_at: parse_time(&row, "created_at")?,
            updated_at: parse_time(&row, "updated_at")?,
            like_count,
            reply_count,
            is_liked: self.relation_exists("explore_comment_likes", id, user_id).await?,
            is_mine: parse_uuid(&row, "author_id")? == user_id,
        })
    }

    async fn get_comment(&self, comment_id: Uuid, user_id: Uuid) -> Result<Option<ExploreComment>, MongoEntityError> {
        let row = self.comments().find_one(doc! { "id": comment_id.to_string(), "status": "visible" }, None).await?;
        match row {
            Some(row) => Ok(Some(self.parse_comment(row, user_id).await?)),
            None => Ok(None),
        }
    }

    async fn notify_listing_owner(
        &self,
        listing_id: Uuid,
        actor_id: Uuid,
        event_type: &str,
        title: &str,
        body: &str,
    ) -> Result<(), MongoEntityError> {
        if let Some(listing) = self.listings().find_one(doc! { "id": listing_id.to_string() }, None).await? {
            let owner_id = parse_uuid(&listing, "owner_id")?;
            let workspace_id = parse_uuid(&listing, "workspace_id")?;
            self.notify_user(NotificationInput {
                recipient_id: owner_id,
                workspace_id: Some(workspace_id),
                event_type,
                entity_type: "agent_listing",
                entity_id: listing_id,
                title,
                body,
                actor_id,
            }).await?;
        }
        Ok(())
    }

    pub async fn publish(&self, input: PublishAgentRecord<'_>) -> Result<Option<Uuid>, MongoEntityError> {
        let existing = self.listings().find_one(doc! { "agent_id": input.agent_id.to_string() }, None).await?;
        if let Some(row) = existing.as_ref() {
            if parse_uuid(row, "owner_id")? != input.owner_id
                || parse_uuid(row, "workspace_id")? != input.workspace_id
            {
                return Ok(None);
            }
        }
        let now = Utc::now().to_rfc3339();
        let id = existing.as_ref()
            .and_then(|row| parse_uuid(row, "id").ok())
            .unwrap_or_else(Uuid::new_v4);
        self.listings().update_one(
            doc! { "_id": input.agent_id.to_string() },
            doc! {
                "$set": {
                    "id": id.to_string(),
                    "agent_id": input.agent_id.to_string(),
                    "workspace_id": input.workspace_id.to_string(),
                    "owner_id": input.owner_id.to_string(),
                    "title": input.title,
                    "provider": input.provider,
                    "description": input.description,
                    "category": input.category,
                    "updated_at": &now,
                },
                "$setOnInsert": { "created_at": &now }
            },
            mongodb::options::UpdateOptions::builder().upsert(true).build(),
        ).await?;
        Ok(Some(id))
    }

    pub async fn unpublish(&self, agent_id: Uuid, workspace_id: Uuid, owner_id: Uuid) -> Result<bool, MongoEntityError> {
        let result = self.listings().delete_one(doc! {
            "agent_id": agent_id.to_string(),
            "workspace_id": workspace_id.to_string(),
            "owner_id": owner_id.to_string(),
        }, None).await?;
        Ok(result.deleted_count == 1)
    }

    pub async fn list_agents(&self, user_id: Uuid, sort: &str, limit: i64, offset: i64) -> Result<Vec<ExploreAgent>, MongoEntityError> {
        let sort_doc = match sort {
            "popular" => doc! { "updated_at": -1, "created_at": -1 },
            "discussed" => doc! { "updated_at": -1, "created_at": -1 },
            _ => doc! { "updated_at": -1, "created_at": -1 },
        };
        let options = FindOptions::builder().sort(sort_doc).build();
        let mut cursor = self.listings().find(None, options).await?;
        let mut items = Vec::new();
        while let Some(row) = cursor.try_next().await? {
            items.push(self.parse_agent(row, user_id).await?);
        }
        if sort == "popular" {
            items.sort_by(|a, b| {
                b.like_count
                    .cmp(&a.like_count)
                    .then(b.comment_count.cmp(&a.comment_count))
            });
        } else if sort == "discussed" {
            items.sort_by(|a, b| {
                b.comment_count
                    .cmp(&a.comment_count)
                    .then(b.like_count.cmp(&a.like_count))
            });
        }
        let start = offset.max(0) as usize;
        let count = limit.clamp(1, 50) as usize;
        Ok(items.into_iter().skip(start).take(count).collect())
    }

    pub async fn match_agents(&self, user_id: Uuid, query: &str, limit: i64) -> Result<Vec<ExploreAgent>, MongoEntityError> {
        let terms = people_search_terms(query);
        if terms.is_empty() { return Ok(Vec::new()); }

        // Only published Explore listings are eligible. Bound the candidate scan
        // so chat matching does not read and parse the entire catalogue.
        let options = FindOptions::builder()
            .sort(doc! { "updated_at": -1, "created_at": -1 })
            .limit(Some(250))
            .build();
        let mut cursor = self.listings().find(None, options).await?;
        let mut ranked = Vec::new();
        while let Some(row) = cursor.try_next().await? {
            let agent = self.parse_agent(row, user_id).await?;
            let score = agent_match_score(
                &agent.title, &agent.category, &agent.description, &agent.provider, &terms,
            );
            if score > 0 { ranked.push((score, agent)); }
        }
        ranked.sort_by(|left, right| right.0.cmp(&left.0)
            .then_with(|| right.1.updated_at.cmp(&left.1.updated_at))
            .then_with(|| left.1.id.cmp(&right.1.id)));
        Ok(ranked.into_iter().take(limit.clamp(1, 20) as usize).map(|(_, agent)| agent).collect())
    }

    pub async fn get_agent(&self, listing_id: Uuid, user_id: Uuid) -> Result<Option<ExploreAgent>, MongoEntityError> {
        match self.listings().find_one(doc! { "id": listing_id.to_string() }, None).await? {
            Some(row) => Ok(Some(self.parse_agent(row, user_id).await?)),
            None => Ok(None),
        }
    }

    pub async fn listing_exists(&self, listing_id: Uuid) -> Result<bool, MongoEntityError> {
        Ok(self.listings().find_one(doc! { "id": listing_id.to_string() }, None).await?.is_some())
    }

    pub async fn list_comments(&self, listing_id: Uuid, user_id: Uuid, limit: i64, offset: i64) -> Result<Vec<ExploreComment>, MongoEntityError> {
        let options = FindOptions::builder()
            .sort(doc! { "created_at": 1, "id": 1 })
            .limit(Some(limit.clamp(1, 100)))
            .skip(Some(offset.max(0) as u64))
            .build();
        let mut cursor = self.comments().find(doc! { "listing_id": listing_id.to_string(), "status": "visible" }, options).await?;
        let mut items = Vec::new();
        while let Some(row) = cursor.try_next().await? {
            items.push(self.parse_comment(row, user_id).await?);
        }
        Ok(items)
    }

    pub async fn create_comment(&self, listing_id: Uuid, author_id: Uuid, parent_comment_id: Option<Uuid>, body: &str) -> Result<Option<ExploreComment>, MongoEntityError> {
        let listing = self.listings().find_one(doc! { "id": listing_id.to_string() }, None).await?;
        let Some(listing) = listing else { return Ok(None) };
        let parent = if let Some(parent_id) = parent_comment_id {
            let parent = self.comments().find_one(doc! {
                "id": parent_id.to_string(),
                "listing_id": listing_id.to_string(),
                "status": "visible",
            }, None).await?;
            let Some(parent) = parent else { return Ok(None) };
            Some(parent)
        } else { None };
        let now = Utc::now().to_rfc3339();
        let id = Uuid::new_v4();
        self.comments().insert_one(doc! {
            "id": id.to_string(),
            "listing_id": listing_id.to_string(),
            "parent_comment_id": parent_comment_id.map(|value| value.to_string()),
            "author_id": author_id.to_string(),
            "body": body,
            "status": "visible",
            "created_at": &now,
            "updated_at": &now,
        }, None).await?;
        let recipient = parent.as_ref()
            .and_then(|row| parse_uuid(row, "author_id").ok())
            .or_else(|| parse_uuid(&listing, "owner_id").ok());
        if let Some(recipient) = recipient {
            let workspace_id = parse_uuid(&listing, "workspace_id").ok();
            self.notify_user(NotificationInput {
                recipient_id: recipient,
                workspace_id,
                event_type: if parent_comment_id.is_some() { "explore.reply" } else { "explore.comment" },
                entity_type: "agent_listing",
                entity_id: listing_id,
                title: if parent_comment_id.is_some() { "New reply on an agent discussion" } else { "New comment on your agent" },
                body,
                actor_id: author_id,
            }).await?;
        }
        self.get_comment(id, author_id).await
    }

    pub async fn edit_comment(&self, comment_id: Uuid, author_id: Uuid, body: &str) -> Result<Option<ExploreComment>, MongoEntityError> {
        let result = self.comments().update_one(
            doc! { "id": comment_id.to_string(), "author_id": author_id.to_string(), "status": "visible" },
            doc! { "$set": { "body": body, "updated_at": Utc::now().to_rfc3339() } },
            None,
        ).await?;
        if result.matched_count == 0 { return Ok(None); }
        self.get_comment(comment_id, author_id).await
    }

    pub async fn delete_comment(&self, comment_id: Uuid, author_id: Uuid) -> Result<bool, MongoEntityError> {
        let now = Utc::now().to_rfc3339();
        let result = self.comments().update_one(
            doc! { "id": comment_id.to_string(), "author_id": author_id.to_string(), "status": "visible" },
            doc! { "$set": { "body": "[deleted]", "status": "deleted", "updated_at": &now } },
            None,
        ).await?;
        if result.modified_count == 1 {
            self.comments().update_many(
                doc! { "parent_comment_id": comment_id.to_string(), "status": "visible" },
                doc! { "$set": { "body": "[deleted]", "status": "deleted", "updated_at": now } },
                None,
            ).await?;
        }
        Ok(result.matched_count == 1)
    }

    pub async fn toggle_listing_like(&self, listing_id: Uuid, user_id: Uuid) -> Result<bool, MongoEntityError> {
        let liked = self.toggle_relation("explore_listing_likes", listing_id, user_id).await?;
        if liked {
            self.notify_listing_owner(listing_id, user_id, "explore.agent_liked", "Someone liked your agent", "Your public agent received a like.").await?;
        }
        Ok(liked)
    }

    pub async fn toggle_follow(&self, listing_id: Uuid, user_id: Uuid) -> Result<bool, MongoEntityError> {
        let following = self.toggle_relation("explore_listing_follows", listing_id, user_id).await?;
        if following {
            self.notify_listing_owner(listing_id, user_id, "explore.agent_followed", "Someone followed your agent", "Your public agent received a new follower.").await?;
        }
        Ok(following)
    }

    pub async fn toggle_comment_like(&self, comment_id: Uuid, user_id: Uuid) -> Result<bool, MongoEntityError> {
        let Some(comment) = self.comments().find_one(doc! { "id": comment_id.to_string(), "status": "visible" }, None).await? else {
            return Ok(false);
        };
        let liked = self.toggle_relation("explore_comment_likes", comment_id, user_id).await?;
        if liked {
            let recipient = parse_uuid(&comment, "author_id")?;
            let listing_id = parse_uuid(&comment, "listing_id")?;
            let listing = self.listings().find_one(doc! { "id": listing_id.to_string() }, None).await?;
            let workspace_id = listing.as_ref().and_then(|row| parse_uuid(row, "workspace_id").ok());
            self.notify_user(NotificationInput {
                recipient_id: recipient,
                workspace_id,
                event_type: "explore.comment_liked",
                entity_type: "agent_comment",
                entity_id: comment_id,
                title: "Someone liked your comment",
                body: "Your Explore comment received a like.",
                actor_id: user_id,
            }).await?;
        }
        Ok(liked)
    }

    pub async fn list_reports(&self, listing_id: Uuid, owner_id: Uuid, limit: i64, offset: i64) -> Result<Option<Vec<ModerationReport>>, MongoEntityError> {
        let owned = self.listings().find_one(doc! { "id": listing_id.to_string(), "owner_id": owner_id.to_string() }, None).await?;
        if owned.is_none() { return Ok(None); }
        let options = FindOptions::builder().sort(doc! { "created_at": -1 })
            .limit(Some(limit.clamp(1, 100))).skip(Some(offset.max(0) as u64)).build();
        let mut cursor = self.reports().find(doc! { "listing_id": listing_id.to_string() }, options).await?;
        let mut items = Vec::new();
        while let Some(row) = cursor.try_next().await? {
            items.push(ModerationReport {
                id: parse_uuid(&row, "id")?,
                listing_id: parse_uuid(&row, "listing_id")?,
                comment_id: parse_optional_uuid(&row, "comment_id"),
                reporter_id: parse_uuid(&row, "reporter_id")?,
                reason: string_field(&row, "reason")?,
                status: string_field(&row, "status")?,
                created_at: parse_time(&row, "created_at")?,
            });
        }
        Ok(Some(items))
    }

    pub async fn resolve_report(&self, report_id: Uuid, owner_id: Uuid, action: &str) -> Result<Option<String>, MongoEntityError> {
        if action != "dismiss" && action != "hide_comment" { return Ok(None); }
        let report = self.reports().find_one(doc! { "id": report_id.to_string(), "status": "pending" }, None).await?;
        let Some(report) = report else { return Ok(None) };
        let listing_id = parse_uuid(&report, "listing_id")?;
        let listing = self.listings().find_one(doc! { "id": listing_id.to_string(), "owner_id": owner_id.to_string() }, None).await?;
        if listing.is_none() { return Ok(None); }
        if action == "hide_comment" {
            let Some(comment_id) = parse_optional_uuid(&report, "comment_id") else { return Ok(None) };
            let now = Utc::now().to_rfc3339();
            self.comments().update_one(
                doc! { "id": comment_id.to_string(), "listing_id": listing_id.to_string() },
                doc! { "$set": { "body": "[removed by listing owner]", "status": "deleted", "updated_at": &now } },
                None,
            ).await?;
            self.comments().update_many(
                doc! { "parent_comment_id": comment_id.to_string(), "status": "visible" },
                doc! { "$set": { "body": "[removed by listing owner]", "status": "deleted", "updated_at": now } },
                None,
            ).await?;
        }
        let status = if action == "dismiss" { "dismissed" } else { "actioned" };
        self.reports().update_one(
            doc! { "id": report_id.to_string(), "status": "pending" },
            doc! { "$set": { "status": status } },
            None,
        ).await?;
        Ok(Some(status.to_owned()))
    }

    pub async fn notify_task_event(&self, notification: NotificationInput<'_>) -> Result<(), MongoEntityError> {
        self.notify_user(notification).await
    }

    pub async fn list_notifications(&self, user_id: Uuid, limit: i64, offset: i64) -> Result<MongoNotificationPage, MongoEntityError> {
        self.repository.list_notifications(user_id, limit, offset).await
    }

    pub async fn mark_notification_read(&self, notification_id: Uuid, user_id: Uuid) -> Result<bool, MongoEntityError> {
        self.repository.mark_notification_read(notification_id, user_id).await
    }

    pub async fn mark_all_notifications_read(&self, user_id: Uuid) -> Result<u64, MongoEntityError> {
        self.repository.mark_all_notifications_read(user_id).await
    }

    pub async fn report(&self, listing_id: Uuid, comment_id: Option<Uuid>, reporter_id: Uuid, reason: &str) -> Result<bool, MongoEntityError> {
        let listing = self.listings().find_one(doc! { "id": listing_id.to_string() }, None).await?;
        let Some(listing) = listing else { return Ok(false) };
        if let Some(comment_id) = comment_id {
            if self.comments().find_one(doc! { "id": comment_id.to_string(), "listing_id": listing_id.to_string() }, None).await?.is_none() {
                return Ok(false);
            }
        }
        self.reports().insert_one(doc! {
            "id": Uuid::new_v4().to_string(),
            "listing_id": listing_id.to_string(),
            "comment_id": comment_id.map(|id| id.to_string()),
            "reporter_id": reporter_id.to_string(),
            "reason": reason,
            "status": "pending",
            "created_at": Utc::now().to_rfc3339(),
        }, None).await?;
        let owner_id = parse_uuid(&listing, "owner_id")?;
        let workspace_id = parse_uuid(&listing, "workspace_id")?;
        self.notify_user(NotificationInput {
            recipient_id: owner_id,
            workspace_id: Some(workspace_id),
            event_type: "explore.reported",
            entity_type: "agent_listing",
            entity_id: listing_id,
            title: "Your agent listing received a report",
            body: reason,
            actor_id: reporter_id,
        }).await?;
        Ok(true)
    }

    /// Return only people who have explicitly opted into public discovery.
    pub async fn list_people(&self, viewer_id: Uuid, limit: i64, offset: i64) -> Result<Vec<ExplorePerson>, MongoEntityError> {
        let users = self.repository.backend().collection::<Document>("users");
        let options = FindOptions::builder()
            .sort(doc! { "display_name": 1 })
            .limit(Some(limit.clamp(1, 50)))
            .skip(Some(offset.max(0) as u64))
            .build();
        let mut cursor = users.find(doc! {
            "discoverable": true,
            "id": { "$ne": viewer_id.to_string() },
        }, options).await?;
        let mut people = Vec::new();
        while let Some(row) = cursor.try_next().await? {
            let Some(id) = row.get_str("id").ok().and_then(|value| Uuid::parse_str(value).ok()) else { continue };
            people.push(ExplorePerson {
                id,
                display_name: row.get_str("display_name").unwrap_or("Future member").to_owned(),
                headline: row.get_str("headline").ok().map(str::to_owned),
                bio: row.get_str("bio").ok().map(str::to_owned),
                avatar_url: row.get_str("avatar_url").ok().map(str::to_owned),
                skills: row.get_array("skills").ok().map(|values| values.iter().filter_map(|value| value.as_str().map(str::to_owned)).collect()).unwrap_or_default(),
                services: row.get_array("services").ok().map(|values| values.iter().filter_map(|value| value.as_str().map(str::to_owned)).collect()).unwrap_or_default(),
                location: row.get_str("location").ok().map(str::to_owned),
                follower_count: self.repository.backend().collection::<Document>("explore_people_follows")
                    .count_documents(doc! { "target_id": id.to_string() }, None).await? as i64,
                is_following: self.relation_exists("explore_people_follows", id, viewer_id).await?,
            });
        }
        Ok(people)
    }

    pub async fn people_discoverable(&self, user_id: Uuid) -> Result<bool, MongoEntityError> {
        let users = self.repository.backend().collection::<Document>("users");
        let row = users.find_one(doc! { "id": user_id.to_string() }, None).await?;
        Ok(row.and_then(|document| document.get_bool("discoverable").ok()).unwrap_or(false))
    }

    pub async fn set_people_discoverable(&self, user_id: Uuid, discoverable: bool) -> Result<bool, MongoEntityError> {
        let users = self.repository.backend().collection::<Document>("users");
        let result = users.update_one(
            doc! { "id": user_id.to_string() },
            doc! { "$set": { "discoverable": discoverable, "profile_visibility_updated_at": Utc::now().to_rfc3339() } },
            None,
        ).await?;
        Ok(result.matched_count == 1)
    }

    pub async fn person_is_discoverable(&self, person_id: Uuid) -> Result<bool, MongoEntityError> {
        let users = self.repository.backend().collection::<Document>("users");
        Ok(users.find_one(doc! { "id": person_id.to_string(), "discoverable": true }, None).await?.is_some())
    }

    pub async fn toggle_person_follow(&self, person_id: Uuid, viewer_id: Uuid) -> Result<bool, MongoEntityError> {
        self.toggle_relation("explore_people_follows", person_id, viewer_id).await
    }

    pub async fn update_public_profile(&self, user_id: Uuid, headline: Option<String>, bio: Option<String>, skills: Vec<String>, services: Vec<String>, location: Option<String>, discoverable: bool) -> Result<bool, MongoEntityError> {
        let users = self.repository.backend().collection::<Document>("users");
        let result = users.update_one(
            doc! { "id": user_id.to_string() },
            doc! { "$set": {
                "headline": headline.map(mongodb::bson::Bson::String).unwrap_or(mongodb::bson::Bson::Null),
                "bio": bio.map(mongodb::bson::Bson::String).unwrap_or(mongodb::bson::Bson::Null),
                "skills": skills,
                "services": services,
                "location": location.map(mongodb::bson::Bson::String).unwrap_or(mongodb::bson::Bson::Null),
                "discoverable": discoverable,
                "profile_visibility_updated_at": Utc::now().to_rfc3339()
            }},
            None,
        ).await?;
        Ok(result.matched_count == 1)
    }

    pub async fn match_people(&self, viewer_id: Uuid, query: &str, limit: i64) -> Result<Vec<ExplorePerson>, MongoEntityError> {
        let terms = people_search_terms(query);
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let users = self.repository.backend().collection::<Document>("users");
        let viewer = users.find_one(doc! { "id": viewer_id.to_string() }, None).await?;
        let patterns = terms.iter().flat_map(|term| {
            let variants = search_term_variants(term);
            if variants.is_empty() { vec![term.as_str()] } else { variants.to_vec() }
        }).map(|term| format!("(?i){}", regex::escape(term))).collect::<Vec<_>>();
        let mut alternatives = Vec::with_capacity(patterns.len() * 5);
        for pattern in &patterns {
            alternatives.extend([
                doc! { "display_name": { "$regex": pattern } },
                doc! { "headline": { "$regex": pattern } },
                doc! { "bio": { "$regex": pattern } },
                doc! { "skills": { "$regex": pattern } },
                doc! { "services": { "$regex": pattern } },
            ]);
        }
        let mut filter = doc! {
            "discoverable": true,
            "id": { "$ne": viewer_id.to_string() },
            "$or": alternatives,
        };
        if let Some(location) = viewer.and_then(|document| document.get_str("location").ok().map(str::to_owned)).filter(|value| !value.trim().is_empty()) {
            filter.insert("location", doc! { "$regex": format!("(?i){}", regex::escape(&location)) });
        }
        let options = FindOptions::builder().limit(Some(100)).build();
        let mut cursor = users.find(filter, options).await?;
        let mut ranked = Vec::<(usize, String, Document)>::new();
        while let Some(row) = cursor.try_next().await? {
            let searchable = [
                row.get_str("display_name").unwrap_or(""),
                row.get_str("headline").unwrap_or(""),
                row.get_str("bio").unwrap_or(""),
            ].join(" ").to_lowercase();
            let skills = row.get_array("skills").ok().map(|values| values.iter().filter_map(|value| value.as_str()).collect::<Vec<_>>().join(" ").to_lowercase()).unwrap_or_default();
            let services = row.get_array("services").ok().map(|values| values.iter().filter_map(|value| value.as_str()).collect::<Vec<_>>().join(" ").to_lowercase()).unwrap_or_default();
            let score = terms.iter().map(|term| {
                let variants = search_term_variants(term);
                let candidates: Vec<&str> = if variants.is_empty() { vec![term.as_str()] } else { variants.to_vec() };
                let mut weight = 0;
                if candidates.iter().any(|value| services.contains(value)) { weight += 5; }
                if candidates.iter().any(|value| skills.contains(value)) { weight += 4; }
                if row.get_str("headline").ok().is_some_and(|value| {
                    let headline = value.to_lowercase();
                    candidates.iter().any(|candidate| headline.contains(candidate))
                }) { weight += 3; }
                if candidates.iter().any(|value| searchable.contains(value)) { weight += 1; }
                weight
            }).sum::<usize>();
            let id = row.get_str("id").unwrap_or("").to_owned();
            ranked.push((score, id, row));
        }
        ranked.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1)));
        let mut people = Vec::new();
        for (_, _, row) in ranked.into_iter().take(limit.clamp(1, 20) as usize) {
            let Some(id) = row.get_str("id").ok().and_then(|value| Uuid::parse_str(value).ok()) else { continue };
            people.push(ExplorePerson {
                id,
                display_name: row.get_str("display_name").unwrap_or("Future member").to_owned(),
                headline: row.get_str("headline").ok().map(str::to_owned),
                bio: row.get_str("bio").ok().map(str::to_owned),
                avatar_url: row.get_str("avatar_url").ok().map(str::to_owned),
                skills: row.get_array("skills").ok().map(|values| values.iter().filter_map(|value| value.as_str().map(str::to_owned)).collect()).unwrap_or_default(),
                services: row.get_array("services").ok().map(|values| values.iter().filter_map(|value| value.as_str().map(str::to_owned)).collect()).unwrap_or_default(),
                location: row.get_str("location").ok().map(str::to_owned),
                follower_count: self.repository.backend().collection::<Document>("explore_people_follows").count_documents(doc! { "target_id": id.to_string() }, None).await? as i64,
                is_following: self.relation_exists("explore_people_follows", id, viewer_id).await?,
            });
        }
        Ok(people)
    }

    pub async fn get_own_public_profile(&self, user_id: Uuid) -> Result<Option<ExplorePerson>, MongoEntityError> {
        let users = self.repository.backend().collection::<Document>("users");
        let Some(row) = users.find_one(doc! { "id": user_id.to_string() }, None).await? else { return Ok(None); };
        let follower_count = self.repository.backend().collection::<Document>("explore_people_follows")
            .count_documents(doc! { "target_id": user_id.to_string() }, None).await? as i64;
        Ok(Some(ExplorePerson {
            id: user_id,
            display_name: row.get_str("display_name").unwrap_or("Future member").to_owned(),
            headline: row.get_str("headline").ok().map(str::to_owned),
            bio: row.get_str("bio").ok().map(str::to_owned),
            avatar_url: row.get_str("avatar_url").ok().map(str::to_owned),
            skills: row.get_array("skills").ok().map(|values| values.iter().filter_map(|value| value.as_str().map(str::to_owned)).collect()).unwrap_or_default(),
            services: row.get_array("services").ok().map(|values| values.iter().filter_map(|value| value.as_str().map(str::to_owned)).collect()).unwrap_or_default(),
            location: row.get_str("location").ok().map(str::to_owned),
            follower_count,
            is_following: false,
        }))
    }

}

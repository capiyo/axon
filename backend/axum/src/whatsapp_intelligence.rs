//! MongoDB-backed WhatsApp intelligence foundation.
//!
//! This module deliberately implements storage and authenticated APIs only.
//! External account onboarding, Meta webhook verification, export-file parsing,
//! agent execution, and user interfaces are separate integration layers.
use crate::{auth_middleware::AuthenticatedUser, mongo_backend::MongoBackend, AppState};
use axum::{extract::{Extension, Path, State}, http::StatusCode, routing, Json, Router};
use chrono::Utc;
use futures_util::TryStreamExt;
use mongodb::{bson::{doc, Document}, options::{FindOptions, IndexOptions, UpdateOptions}, IndexModel};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;
use uuid::Uuid;

const ACCOUNTS: &str = "whatsapp_accounts";
const CONTACTS: &str = "whatsapp_contacts";
const CONVERSATIONS: &str = "whatsapp_conversations";
const MESSAGES: &str = "whatsapp_messages";
const MEDIA: &str = "whatsapp_media";
const SUMMARIES: &str = "whatsapp_summaries";
const INSIGHTS: &str = "whatsapp_insights";
const BRIEFS: &str = "whatsapp_briefs";
const ALERTS: &str = "whatsapp_alerts";
const SYNC_JOBS: &str = "whatsapp_sync_jobs";
const PROCESSING_JOBS: &str = "whatsapp_processing_jobs";
const MAX_BATCH: usize = 100;
const MAX_TEXT_CHARS: usize = 32_000;

#[derive(Clone)]
pub struct WhatsAppIntelligenceStore {
    backend: MongoBackend,
}
impl WhatsAppIntelligenceStore {
    pub async fn new(backend: MongoBackend) -> Result<Self, mongodb::error::Error> {
        let store = Self { backend };
        store.ensure_indexes().await?;
        Ok(store)
    }

    async fn ensure_indexes(&self) -> Result<(), mongodb::error::Error> {
        let specs: [(&str, Document, bool, &str); 12] = [
            (ACCOUNTS, doc!{"owner_id":1,"created_at":-1}, false, "wa_accounts_owner_created"),
            (ACCOUNTS, doc!{"owner_id":1,"id":1}, true, "wa_accounts_owner_id"),
            (CONTACTS, doc!{"owner_id":1,"account_id":1,"external_id":1}, true, "wa_contacts_external_unique"),
            (CONVERSATIONS, doc!{"owner_id":1,"account_id":1,"external_id":1}, true, "wa_conversations_external_unique"),
            (CONVERSATIONS, doc!{"owner_id":1,"last_message_at":-1}, false, "wa_conversations_owner_recent"),
            (MESSAGES, doc!{"owner_id":1,"account_id":1,"external_id":1}, true, "wa_messages_external_unique"),
            (MESSAGES, doc!{"owner_id":1,"conversation_id":1,"sent_at":1}, false, "wa_messages_conversation_time"),
            (SUMMARIES, doc!{"owner_id":1,"conversation_id":1,"updated_at":-1}, false, "wa_summaries_owner_conversation"),
            (INSIGHTS, doc!{"owner_id":1,"status":1,"due_at":1}, false, "wa_insights_owner_due"),
            (BRIEFS, doc!{"owner_id":1,"period_start":-1}, false, "wa_briefs_owner_period"),
            (ALERTS, doc!{"owner_id":1,"status":1,"created_at":-1}, false, "wa_alerts_owner_status"),
            (PROCESSING_JOBS, doc!{"owner_id":1,"status":1,"created_at":1}, false, "wa_processing_owner_status"),
        ];
        for (collection, keys, unique, name) in specs {
            self.backend.collection::<Document>(collection).create_index(
                IndexModel::builder().keys(keys).options(
                    IndexOptions::builder().unique(unique).name(name.to_owned()).build()
                ).build(), None
            ).await?;
        }
        self.backend.collection::<Document>(SYNC_JOBS).create_index(
            IndexModel::builder().keys(doc!{"owner_id":1,"account_id":1,"created_at":-1})
                .options(IndexOptions::builder().name("wa_sync_owner_account_created".to_owned()).build()).build(), None
        ).await?;
        self.backend.collection::<Document>(MEDIA).create_index(
            IndexModel::builder().keys(doc!{"owner_id":1,"message_id":1})
                .options(IndexOptions::builder().name("wa_media_owner_message".to_owned()).build()).build(), None
        ).await?;
        Ok(())
    }

    async fn list(&self, collection: &'static str, owner: Uuid, filter: Document, sort: Document, limit: i64) -> Result<Vec<Value>, mongodb::error::Error> {
        let mut scoped = filter;
        scoped.insert("owner_id", owner.to_string());
        let options = FindOptions::builder().sort(sort).limit(Some(limit.clamp(1, 500))).build();
        let mut cursor = self.backend.collection::<Document>(collection).find(scoped, options).await?;
        let mut rows = Vec::new();
        while let Some(row) = cursor.try_next().await? {
            rows.push(mongodb::bson::from_document::<Value>(row).unwrap_or(Value::Null));
        }
        Ok(rows)
    }

    pub async fn search_messages(&self, owner: Uuid, query: &str, limit: usize) -> Result<Vec<Value>, mongodb::error::Error> {
        let needle = query.trim().to_lowercase();
        if needle.is_empty() {
            return Ok(Vec::new());
        }
        let recent = self.list(MESSAGES, owner, doc!{}, doc!{"sent_at":-1}, 500).await?;
        Ok(recent.into_iter().filter(|message| {
            message.get("text").and_then(Value::as_str)
                .is_some_and(|text| text.to_lowercase().contains(&needle))
                || message.get("sender_name").and_then(Value::as_str)
                    .is_some_and(|name| name.to_lowercase().contains(&needle))
        }).take(limit.clamp(1, 20)).collect())
    }

    async fn create_account(&self, owner: Uuid, input: CreateAccountRequest) -> Result<Value, mongodb::error::Error> {
        let now = Utc::now();
        let id = Uuid::new_v4();
        let account = json!({
            "id":id.to_string(),"owner_id":owner.to_string(),
            "account_type":input.account_type,"display_name":input.display_name.trim(),
            "phone_number":input.phone_number,"provider":"manual_import",
            "connection_status":"not_connected","permissions":{"read_messages":true,"read_media":false},
            "created_at":now,"updated_at":now
        });
        let document = mongodb::bson::to_document(&account).unwrap_or_default();
        self.backend.collection::<Document>(ACCOUNTS).insert_one(document, None).await?;
        Ok(account)
    }

    async fn import_messages(&self, owner: Uuid, account_id: Uuid, input: ImportMessagesRequest) -> Result<ImportResult, ImportError> {
        let accounts = self.backend.collection::<Document>(ACCOUNTS);
        let account = accounts.find_one(doc!{"owner_id":owner.to_string(),"id":account_id.to_string()}, None).await.map_err(|_| ImportError::Storage)?;
        let Some(account) = account else { return Err(ImportError::NotFound); };
        let account_type = account.get_str("account_type").unwrap_or_default();
        let source_allowed = match account_type {
            "personal" => input.source == "personal_export",
            "business" => input.source == "business_webhook" || input.source == "business_history",
            _ => false,
        };
        if !source_allowed || input.messages.is_empty() || input.messages.len() > MAX_BATCH
            || input.messages.iter().any(|message| {
                message.external_id.trim().is_empty()
                    || message.conversation_external_id.trim().is_empty()
                    || message.external_id.len() > 256
                    || message.conversation_external_id.len() > 256
                    || message.text.as_ref().is_some_and(|value| value.chars().count() > MAX_TEXT_CHARS)
                    || !["inbound", "outbound", "system"].contains(&message.direction.as_str())
            })
        {
            return Err(ImportError::Invalid);
        }
        let conversations = self.backend.collection::<Document>(CONVERSATIONS);
        let messages = self.backend.collection::<Document>(MESSAGES);
        let jobs = self.backend.collection::<Document>(PROCESSING_JOBS);
        let now = Utc::now();
        let mut inserted = 0usize;
        let mut duplicates = 0usize;
        let mut queued = Vec::new();
        for message in input.messages {
            let conversation_id = Uuid::new_v5(&account_id, message.conversation_external_id.as_bytes());
            let message_id = Uuid::new_v5(&conversation_id, message.external_id.as_bytes());
            let sent_at = message.sent_at.unwrap_or(now);
            let conversation_update = doc!{
                "$set":{"title":message.conversation_title.clone().unwrap_or_default(),"updated_at":now.to_rfc3339()},
                "$setOnInsert":{
                    "id":conversation_id.to_string(),"owner_id":owner.to_string(),
                    "account_id":account_id.to_string(),"external_id":message.conversation_external_id.clone(),
                    "participant_ids":message.participant_ids.clone().unwrap_or_default(),
                    "created_at":now.to_rfc3339()
                },
                "$max":{"last_message_at":sent_at.to_rfc3339()}
            };
            conversations.update_one(
                doc!{"owner_id":owner.to_string(),"account_id":account_id.to_string(),"external_id":message.conversation_external_id.clone()},
                conversation_update,
                UpdateOptions::builder().upsert(true).build()
            ).await.map_err(|_| ImportError::Storage)?;
            let record = json!({
                "id":message_id.to_string(),"owner_id":owner.to_string(),"account_id":account_id.to_string(),
                "conversation_id":conversation_id.to_string(),"external_id":message.external_id,
                "sender_external_id":message.sender_external_id,"sender_name":message.sender_name,
                "direction":message.direction,"text":message.text,"media":message.media,
                "sent_at":sent_at,"source":input.source,"created_at":now
            });
            let message_doc = mongodb::bson::to_document(&record).unwrap_or_default();
            match messages.insert_one(message_doc, None).await {
                Ok(_) => { inserted += 1; queued.push(message_id.to_string()); }
                Err(error) if error.to_string().contains("E11000") => { duplicates += 1; queued.push(message_id.to_string()); }
                Err(_) => return Err(ImportError::Storage),
            }
        }
        let job_id = Uuid::new_v4();
        let job = doc!{
            "id":job_id.to_string(),"owner_id":owner.to_string(),"account_id":account_id.to_string(),
            "job_type":"whatsapp_message_analysis","status":if queued.is_empty() {"completed"} else {"queued"},
            "message_ids":queued.clone(),"total":queued.len() as i64,"processed":0_i64,
            "attempts":0_i64,"created_at":now.to_rfc3339(),"updated_at":now.to_rfc3339()
        };
        jobs.insert_one(job, None).await.map_err(|_| ImportError::Storage)?;
        let sync_job = doc!{
            "id":Uuid::new_v4().to_string(),"owner_id":owner.to_string(),"account_id":account_id.to_string(),
            "source":input.source,"status":"completed","received":(inserted+duplicates) as i64,
            "inserted":inserted as i64,"duplicates":duplicates as i64,"created_at":now.to_rfc3339(),"completed_at":now.to_rfc3339()
        };
        self.backend.collection::<Document>(SYNC_JOBS).insert_one(sync_job,None).await.map_err(|_|ImportError::Storage)?;
        Ok(ImportResult{account_id, inserted, duplicates, queued_for_analysis:queued.len(), processing_job_id:job_id})
    }
}

#[derive(Debug, Deserialize)]
pub struct CreateAccountRequest {
    pub account_type: String,
    pub display_name: String,
    pub phone_number: Option<String>,
}
#[derive(Debug, Deserialize)]
pub struct ImportMessagesRequest {
    pub source: String,
    pub messages: Vec<ImportedMessage>,
}
#[derive(Debug, Deserialize)]
pub struct ImportedMessage {
    pub external_id: String,
    pub conversation_external_id: String,
    pub conversation_title: Option<String>,
    pub participant_ids: Option<Vec<String>>,
    pub sender_external_id: Option<String>,
    pub sender_name: Option<String>,
    pub direction: String,
    pub text: Option<String>,
    pub media: Option<Vec<Value>>,
    pub sent_at: Option<chrono::DateTime<Utc>>,
}
#[derive(Debug, Serialize)]
pub struct ImportResult {
    pub account_id: Uuid,
    pub inserted: usize,
    pub duplicates: usize,
    pub queued_for_analysis: usize,
    pub processing_job_id: Uuid,
}
#[derive(Debug)]
enum ImportError { Storage, NotFound, Invalid }

fn error(status: StatusCode, message: &str) -> (StatusCode, Json<Value>) { (status, Json(json!({"error":message}))) }
fn store(state: &AppState) -> Result<&WhatsAppIntelligenceStore,(StatusCode,Json<Value>)> {
    state.whatsapp_intelligence.as_deref().ok_or_else(||error(StatusCode::SERVICE_UNAVAILABLE,"WhatsApp intelligence storage is unavailable; configure MongoDB."))
}
fn valid_account(input: &CreateAccountRequest) -> bool {
    ["personal","business"].contains(&input.account_type.as_str())
        && !input.display_name.trim().is_empty() && input.display_name.chars().count() <= 120
        && input.phone_number.as_ref().map_or(true, |v|v.len()<=32)
}
async fn create_account(State(state):State<AppState>, Extension(user):Extension<Arc<AuthenticatedUser>>, Json(input):Json<CreateAccountRequest>) -> Result<(StatusCode,Json<Value>),(StatusCode,Json<Value>)> {
    if !valid_account(&input) { return Err(error(StatusCode::BAD_REQUEST,"account_type must be personal or business and display_name must be 1-120 characters.")); }
    let account=store(&state)?.create_account(user.user_id,input).await.map_err(|e|{tracing::error!(%e,"WhatsApp account creation failed");error(StatusCode::INTERNAL_SERVER_ERROR,"Could not create WhatsApp account.")})?;
    Ok((StatusCode::CREATED,Json(account)))
}
async fn list_accounts(State(state):State<AppState>, Extension(user):Extension<Arc<AuthenticatedUser>>) -> Result<Json<Vec<Value>>,(StatusCode,Json<Value>)> {
    store(&state)?.list(ACCOUNTS,user.user_id,doc!{},doc!{"created_at":-1},100).await.map(Json).map_err(|e|{tracing::error!(%e,"WhatsApp account listing failed");error(StatusCode::INTERNAL_SERVER_ERROR,"Could not list WhatsApp accounts.")})
}
async fn import_messages(State(state):State<AppState>, Extension(user):Extension<Arc<AuthenticatedUser>>, Path(account_id):Path<Uuid>, Json(input):Json<ImportMessagesRequest>) -> Result<(StatusCode,Json<ImportResult>),(StatusCode,Json<Value>)> {
    if !["personal_export","business_webhook","business_history"].contains(&input.source.as_str()) { return Err(error(StatusCode::BAD_REQUEST,"Unsupported WhatsApp ingestion source.")); }
    match store(&state)?.import_messages(user.user_id,account_id,input).await {
        Ok(result)=>Ok((StatusCode::ACCEPTED,Json(result))),
        Err(ImportError::NotFound)=>Err(error(StatusCode::NOT_FOUND,"WhatsApp account not found.")),
        Err(ImportError::Invalid)=>Err(error(StatusCode::BAD_REQUEST,"Message batch is invalid or exceeds 100 messages; each message requires stable external and conversation IDs.")),
        Err(ImportError::Storage)=>Err(error(StatusCode::INTERNAL_SERVER_ERROR,"WhatsApp messages could not be persisted.")),
    }
}
async fn list_conversations(State(state):State<AppState>, Extension(user):Extension<Arc<AuthenticatedUser>>, Path(account_id):Path<Uuid>) -> Result<Json<Vec<Value>>,(StatusCode,Json<Value>)> {
    store(&state)?.list(CONVERSATIONS,user.user_id,doc!{"account_id":account_id.to_string()},doc!{"last_message_at":-1},200).await.map(Json).map_err(|e|{tracing::error!(%e,"WhatsApp conversations query failed");error(StatusCode::INTERNAL_SERVER_ERROR,"Could not list conversations.")})
}
async fn list_messages(State(state):State<AppState>, Extension(user):Extension<Arc<AuthenticatedUser>>, Path(conversation_id):Path<Uuid>) -> Result<Json<Vec<Value>>,(StatusCode,Json<Value>)> {
    store(&state)?.list(MESSAGES,user.user_id,doc!{"conversation_id":conversation_id.to_string()},doc!{"sent_at":1},500).await.map(Json).map_err(|e|{tracing::error!(%e,"WhatsApp messages query failed");error(StatusCode::INTERNAL_SERVER_ERROR,"Could not list messages.")})
}
async fn list_summaries(State(state):State<AppState>, Extension(user):Extension<Arc<AuthenticatedUser>>) -> Result<Json<Vec<Value>>,(StatusCode,Json<Value>)> {
    store(&state)?.list(SUMMARIES,user.user_id,doc!{},doc!{"updated_at":-1},100).await.map(Json).map_err(|e|{tracing::error!(%e,"WhatsApp summaries query failed");error(StatusCode::INTERNAL_SERVER_ERROR,"Could not list summaries.")})
}
async fn list_insights(State(state):State<AppState>, Extension(user):Extension<Arc<AuthenticatedUser>>) -> Result<Json<Vec<Value>>,(StatusCode,Json<Value>)> {
    store(&state)?.list(INSIGHTS,user.user_id,doc!{},doc!{"due_at":1,"created_at":-1},200).await.map(Json).map_err(|e|{tracing::error!(%e,"WhatsApp insights query failed");error(StatusCode::INTERNAL_SERVER_ERROR,"Could not list insights.")})
}
async fn list_briefs(State(state):State<AppState>, Extension(user):Extension<Arc<AuthenticatedUser>>) -> Result<Json<Vec<Value>>,(StatusCode,Json<Value>)> {
    store(&state)?.list(BRIEFS,user.user_id,doc!{},doc!{"period_start":-1},60).await.map(Json).map_err(|e|{tracing::error!(%e,"WhatsApp briefs query failed");error(StatusCode::INTERNAL_SERVER_ERROR,"Could not list briefs.")})
}
async fn list_alerts(State(state):State<AppState>, Extension(user):Extension<Arc<AuthenticatedUser>>) -> Result<Json<Vec<Value>>,(StatusCode,Json<Value>)> {
    store(&state)?.list(ALERTS,user.user_id,doc!{},doc!{"created_at":-1},100).await.map(Json).map_err(|e|{tracing::error!(%e,"WhatsApp alerts query failed");error(StatusCode::INTERNAL_SERVER_ERROR,"Could not list alerts.")})
}
async fn list_processing_jobs(State(state):State<AppState>, Extension(user):Extension<Arc<AuthenticatedUser>>) -> Result<Json<Vec<Value>>,(StatusCode,Json<Value>)> {
    store(&state)?.list(PROCESSING_JOBS,user.user_id,doc!{},doc!{"created_at":-1},100).await.map(Json).map_err(|e|{tracing::error!(%e,"WhatsApp processing jobs query failed");error(StatusCode::INTERNAL_SERVER_ERROR,"Could not list processing jobs.")})
}
async fn list_sync_jobs(State(state):State<AppState>, Extension(user):Extension<Arc<AuthenticatedUser>>, Path(account_id):Path<Uuid>) -> Result<Json<Vec<Value>>,(StatusCode,Json<Value>)> {
    store(&state)?.list(SYNC_JOBS,user.user_id,doc!{"account_id":account_id.to_string()},doc!{"created_at":-1},100).await.map(Json).map_err(|e|{tracing::error!(%e,"WhatsApp sync jobs query failed");error(StatusCode::INTERNAL_SERVER_ERROR,"Could not list sync jobs.")})
}

pub(crate) fn router()->Router<AppState> {
    Router::new()
        .route("/api/v1/whatsapp-intelligence/accounts",routing::get(list_accounts).post(create_account))
        .route("/api/v1/whatsapp-intelligence/accounts/:account_id/import",routing::post(import_messages))
        .route("/api/v1/whatsapp-intelligence/accounts/:account_id/conversations",routing::get(list_conversations))
        .route("/api/v1/whatsapp-intelligence/conversations/:conversation_id/messages",routing::get(list_messages))
        .route("/api/v1/whatsapp-intelligence/summaries",routing::get(list_summaries))
        .route("/api/v1/whatsapp-intelligence/insights",routing::get(list_insights))
        .route("/api/v1/whatsapp-intelligence/briefs",routing::get(list_briefs))
        .route("/api/v1/whatsapp-intelligence/alerts",routing::get(list_alerts))
        .route("/api/v1/whatsapp-intelligence/jobs",routing::get(list_processing_jobs))
        .route("/api/v1/whatsapp-intelligence/accounts/:account_id/sync-jobs",routing::get(list_sync_jobs))
}

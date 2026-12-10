//! WhatsApp Cloud API drafts with explicit, authenticated send approval.
//! Model-generated drafts are inert. Only an owner-authenticated approval call
//! can transition a draft to sending and invoke Meta's Graph API.
use crate::{auth_middleware::AuthenticatedUser, mongo_backend::MongoBackend, AppState};
use axum::{extract::{Extension, Path, State}, http::StatusCode, routing, Json, Router};
use chrono::{DateTime, Utc};
use mongodb::{bson::doc, options::IndexOptions, IndexModel};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::{env, sync::Arc, time::Duration};
use uuid::Uuid;

const COLLECTION: &str = "whatsapp_message_drafts";
pub(crate) const MAX_MESSAGE_CHARS: usize = 4096;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhatsAppDraft {
    pub id: Uuid,
    pub owner_id: Uuid,
    pub recipient: String,
    pub message: String,
    pub status: String,
    pub provider_message_id: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Clone)]
pub struct WhatsAppStore {
    collection: mongodb::Collection<WhatsAppDraft>,
    client: Client,
}
impl WhatsAppStore {
    pub async fn new(backend: MongoBackend) -> Result<Self, mongodb::error::Error> {
        let collection=backend.collection::<WhatsAppDraft>(COLLECTION);
        collection.create_index(
            IndexModel::builder().keys(doc!{"owner_id":1,"created_at":-1})
                .options(IndexOptions::builder().name("whatsapp_owner_created".to_owned()).build()).build(),None
        ).await?;
        collection.create_index(
            IndexModel::builder().keys(doc!{"id":1,"owner_id":1})
                .options(IndexOptions::builder().unique(true).name("whatsapp_draft_owner_unique".to_owned()).build()).build(),None
        ).await?;
        let client=Client::new();
        Ok(Self{collection,client})
    }

    pub(crate) async fn create(&self, owner_id:Uuid, recipient:String, message:String)->Result<WhatsAppDraft,mongodb::error::Error>{
        let now=Utc::now();
        let draft=WhatsAppDraft{id:Uuid::new_v4(),owner_id,recipient,message,status:"pending_approval".into(),provider_message_id:None,created_at:now,updated_at:now};
        self.collection.insert_one(draft.clone(),None).await?;
        Ok(draft)
    }

    async fn list(&self, owner_id:Uuid)->Result<Vec<WhatsAppDraft>,mongodb::error::Error>{
        use futures_util::TryStreamExt;
        let options=mongodb::options::FindOptions::builder().sort(doc!{"created_at":-1}).limit(Some(100)).build();
        let mut cursor=self.collection.find(doc!{"owner_id":owner_id.to_string()},options).await?;
        let mut rows=Vec::new();
        while let Some(row)=cursor.try_next().await?{rows.push(row);}
        Ok(rows)
    }

    async fn approve_and_send(&self, owner_id:Uuid, id:Uuid)->Result<Option<WhatsAppDraft>,SendError>{
        let token=env::var("FUTURE_TOOL_WHATSAPP_ACCESS_TOKEN").ok().filter(|v|!v.trim().is_empty()).ok_or(SendError::NotConfigured)?;
        let phone_id=env::var("FUTURE_TOOL_WHATSAPP_PHONE_NUMBER_ID").ok().filter(|v|!v.trim().is_empty()).ok_or(SendError::NotConfigured)?;
        let version=env::var("FUTURE_TOOL_WHATSAPP_API_VERSION").unwrap_or_else(|_|"v23.0".into());
        let version_valid = version.strip_prefix('v').and_then(|value| value.strip_suffix(".0"))
            .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()));
        if !version_valid || !phone_id.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(SendError::NotConfigured);
        }
        let claimed=self.collection.update_one(
            doc!{"owner_id":owner_id.to_string(),"id":id.to_string(),"status":"pending_approval"},
            doc!{"$set":{"status":"sending","updated_at":mongodb::bson::DateTime::now()}},None
        ).await.map_err(|_|SendError::Storage)?;
        if claimed.modified_count!=1{return Err(SendError::NotPending);}
        let mut draft=self.collection.find_one(doc!{"owner_id":owner_id.to_string(),"id":id.to_string(),"status":"sending"},None)
            .await.map_err(|_|SendError::Storage)?.ok_or(SendError::Storage)?;
        let url=format!("https://graph.facebook.com/{version}/{phone_id}/messages");
        let response=self.client.post(url).bearer_auth(token).json(&serde_json::json!({
            "messaging_product":"whatsapp","recipient_type":"individual","to":draft.recipient.trim_start_matches('+'),
            "type":"text","text":{"preview_url":false,"body":draft.message}
        })).timeout(Duration::from_secs(25)).send().await;
        match response {
            Ok(response) if response.status().is_success()=>{
                let body=response.json::<serde_json::Value>().await.map_err(|_|SendError::Uncertain)?;
                let message_id=body.pointer("/messages/0/id").and_then(serde_json::Value::as_str).ok_or(SendError::Uncertain)?.to_owned();
                self.collection.update_one(doc!{"owner_id":owner_id.to_string(),"id":id.to_string(),"status":"sending"},
                    doc!{"$set":{"status":"sent","provider_message_id":&message_id,"updated_at":mongodb::bson::DateTime::now()}},None)
                    .await.map_err(|_|SendError::Uncertain)?;
                draft.status="sent".into();draft.provider_message_id=Some(message_id);Ok(Some(draft))
            }
            Ok(response)=>{
                let code=format!("provider_http_{}",response.status().as_u16());
                let _=self.collection.update_one(doc!{"owner_id":owner_id.to_string(),"id":id.to_string(),"status":"sending"},
                    doc!{"$set":{"status":"failed","updated_at":mongodb::bson::DateTime::now(),"failure_code":code}},None).await;
                Err(SendError::ProviderRejected)
            }
            Err(_)=>Err(SendError::Uncertain)
        }
    }
}
#[derive(Debug)]
enum SendError{Storage,NotPending,NotConfigured,ProviderRejected,Uncertain}

#[derive(Debug,Deserialize)]
pub struct CreateDraftRequest{pub recipient:String,pub message:String}
fn error(status:StatusCode,message:&str)->(StatusCode,Json<serde_json::Value>){(status,Json(serde_json::json!({"error":message})))}
pub(crate) fn valid_recipient(value:&str)->bool{
    value.len()>=8&&value.len()<=16&&value.starts_with('+')&&value[1..].chars().all(|c|c.is_ascii_digit())
}
async fn create(State(state):State<AppState>,Extension(user):Extension<Arc<AuthenticatedUser>>,Json(input):Json<CreateDraftRequest>)->Result<(StatusCode,Json<WhatsAppDraft>),(StatusCode,Json<serde_json::Value>)>{
    if !valid_recipient(&input.recipient)||input.message.trim().is_empty()||input.message.chars().count()>MAX_MESSAGE_CHARS{
        return Err(error(StatusCode::BAD_REQUEST,"Provide an E.164 phone number and a non-empty message of at most 4096 characters."));
    }
    let store=state.whatsapp.as_ref().ok_or_else(||error(StatusCode::SERVICE_UNAVAILABLE,"WhatsApp draft storage is unavailable."))?;
    let draft=store.create(user.user_id,input.recipient,input.message).await.map_err(|e|{tracing::error!(%e,"WhatsApp draft creation failed");error(StatusCode::INTERNAL_SERVER_ERROR,"WhatsApp draft could not be saved.")})?;
    Ok((StatusCode::CREATED,Json(draft)))
}
async fn list(State(state):State<AppState>,Extension(user):Extension<Arc<AuthenticatedUser>>)->Result<Json<Vec<WhatsAppDraft>>,(StatusCode,Json<serde_json::Value>)>{
    let store=state.whatsapp.as_ref().ok_or_else(||error(StatusCode::SERVICE_UNAVAILABLE,"WhatsApp draft storage is unavailable."))?;
    store.list(user.user_id).await.map(Json).map_err(|e|{tracing::error!(%e,"WhatsApp draft list failed");error(StatusCode::INTERNAL_SERVER_ERROR,"WhatsApp drafts could not be retrieved.")})
}
async fn approve(State(state):State<AppState>,Extension(user):Extension<Arc<AuthenticatedUser>>,Path(id):Path<Uuid>)->Result<Json<WhatsAppDraft>,(StatusCode,Json<serde_json::Value>)>{
    let store=state.whatsapp.as_ref().ok_or_else(||error(StatusCode::SERVICE_UNAVAILABLE,"WhatsApp draft storage is unavailable."))?;
    match store.approve_and_send(user.user_id,id).await{
        Ok(Some(draft))=>Ok(Json(draft)),
        Ok(None)=>Err(error(StatusCode::NOT_FOUND,"WhatsApp draft not found.")),
        Err(SendError::NotPending)=>Err(error(StatusCode::CONFLICT,"Draft is not awaiting approval; duplicate sends are blocked.")),
        Err(SendError::NotConfigured)=>Err(error(StatusCode::SERVICE_UNAVAILABLE,"WhatsApp Cloud API is not configured.")),
        Err(SendError::ProviderRejected)=>Err(error(StatusCode::BAD_GATEWAY,"WhatsApp provider rejected the message.")),
        Err(SendError::Uncertain)=>Err(error(StatusCode::CONFLICT,"Delivery outcome is uncertain. The draft is locked to prevent duplicate sending; reconcile it in WhatsApp Manager.")),
        Err(SendError::Storage)=>Err(error(StatusCode::INTERNAL_SERVER_ERROR,"WhatsApp approval could not be completed.")),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recipient_must_be_e164() {
        assert!(valid_recipient("+254712345678"));
        assert!(!valid_recipient("254712345678"));
        assert!(!valid_recipient("+254abc"));
        assert!(!valid_recipient("+1"));
    }
}

pub(crate) fn router()->Router<AppState>{
    Router::new().route("/api/v1/whatsapp/drafts",routing::get(list).post(create))
        .route("/api/v1/whatsapp/drafts/:draft_id/approve",routing::post(approve))
}

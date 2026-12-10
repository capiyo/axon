# WhatsApp Intelligence Backend

This is the backend-only foundation for Future's WhatsApp intelligence feature. It does not connect a phone, perform Meta Embedded Signup, parse exported ZIP files, call an agent model, or send messages. Those are later integration layers.

## Storage

MongoDB is authoritative. The module initializes these collections and indexes:

- `whatsapp_accounts`
- `whatsapp_contacts`
- `whatsapp_conversations`
- `whatsapp_messages`
- `whatsapp_media`
- `whatsapp_summaries`
- `whatsapp_insights`
- `whatsapp_briefs`
- `whatsapp_alerts`
- `whatsapp_sync_jobs`
- `whatsapp_processing_jobs`

All user-facing reads and writes are scoped by the authenticated `owner_id`. Account IDs are independent, so personal and business accounts are never merged. Messages use a deterministic internal ID derived from account, conversation and external message IDs, plus a unique MongoDB index on owner/account/external message ID for replay protection.

## Authenticated API

All routes use Future's existing authentication middleware.

| Method | Route | Purpose |
|---|---|---|
| POST | `/api/v1/whatsapp-intelligence/accounts` | Create a personal or business source record |
| GET | `/api/v1/whatsapp-intelligence/accounts` | List the caller's source records |
| POST | `/api/v1/whatsapp-intelligence/accounts/:account_id/import` | Ingest a normalized batch of up to 100 messages |
| GET | `/api/v1/whatsapp-intelligence/accounts/:account_id/conversations` | List conversations |
| GET | `/api/v1/whatsapp-intelligence/conversations/:conversation_id/messages` | Read a conversation's messages |
| GET | `/api/v1/whatsapp-intelligence/summaries` | Read generated summaries |
| GET | `/api/v1/whatsapp-intelligence/insights` | Read extracted decisions and commitments |
| GET | `/api/v1/whatsapp-intelligence/briefs` | Read generated briefings |
| GET | `/api/v1/whatsapp-intelligence/alerts` | Read generated alerts |
| GET | `/api/v1/whatsapp-intelligence/jobs` | Read analysis queue records |
| GET | `/api/v1/whatsapp-intelligence/accounts/:account_id/sync-jobs` | Read account import/sync history |

### Create source

```json
{
  "account_type": "personal",
  "display_name": "Personal WhatsApp",
  "phone_number": "+2547XXXXXXXX"
}
```

`account_type` is `personal` or `business`. Account creation only creates a private source record; it does not claim the external account is connected.

### Import normalized messages

```json
{
  "source": "personal_export",
  "messages": [
    {
      "external_id": "stable-source-message-id",
      "conversation_external_id": "stable-source-chat-id",
      "conversation_title": "Supplier",
      "participant_ids": ["contact-1"],
      "sender_external_id": "contact-1",
      "sender_name": "Supplier",
      "direction": "inbound",
      "text": "I will deliver the order on Friday.",
      "sent_at": "2026-12-10T08:30:00Z"
    }
  ]
}
```

Allowed source/account combinations:

- Personal account: `personal_export`
- Business account: `business_webhook` or `business_history`

This endpoint accepts normalized JSON, not raw WhatsApp ZIP/TXT files. A later connector/import adapter must parse exports and map provider webhook events into this stable shape. Batches are limited to 100 messages; callers should chunk large imports and use the returned job IDs to track progress.

## Session agent access

The backend registers a read-only `whatsapp_search` agent tool when `FUTURE_TOOL_WHATSAPP_INTELLIGENCE_ENABLED=true`. It searches only the authenticated task owner's imported archive, returns bounded excerpts with account/conversation/time references, and is recorded through the existing agent tool audit path. Successful results are queued into the originating Session's private memory geometry. It cannot send or draft messages. The search currently scans a bounded recent message window; indexed semantic retrieval and generated-summary search are later improvements.

## Processing contract

New messages are persisted first, then an owner-scoped `whatsapp_processing_jobs` record is queued. The current backend commit establishes the durable queue and read contracts; it does not yet run the summarization/classification worker. Future agent processing must write source-linked records into summaries, insights, briefs and alerts, and update job status with retry/checkpoint semantics.

## Deferred integrations

1. Personal export file parser and media extraction.
2. Meta Business onboarding, webhook signature verification, Coexistence eligibility and history sync.
3. Background agent worker for importance ranking, summary refresh, commitment/deadline extraction and full memory indexing (the read-only archive search tool is wired now).
4. Session retrieval adapter and scheduled daily briefing/urgent alert generation.
5. Retention/deletion controls and audit events for agent reads.

The existing `/api/v1/whatsapp/drafts` API is a separate, approval-gated outbound messaging feature. It is not part of this read-oriented intelligence pipeline.

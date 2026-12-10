# Future agent tools

Future's provider adapter exposes a bounded native tool-call loop to assigned agents.

## Web search

When either `FUTURE_TOOL_TAVILY_API_KEY` or `FUTURE_TOOL_BRAVE_API_KEY` is configured on the API service, OpenAI-compatible and Anthropic-compatible provider requests advertise one tool:

- `web_search(query)`: searches public web sources through each configured provider (Tavily and/or Brave Search) and returns bounded, deduplicated titles, URLs and excerpts.

The tool loop is limited to three tool rounds and six calls per model invocation. Search queries are limited to 400 characters; up to five results and 8,000 characters are returned to the model. Provider calls and tool requests use bounded timeouts. The search credential is read from server-side environment only and is never included in agent prompts, artifacts, API responses or audit metadata.

Without either key, the provider adapter retains its content-only behavior and does not advertise unavailable tools.

## Safety boundaries

The initial tool set intentionally does not provide arbitrary shell execution, filesystem access, unrestricted HTTP requests, credential access, or direct database writes. Search results are untrusted reference material; the agent remains subject to the same planner contract, workspace privacy, provider qualification, review and artifact-verification gates as any other model response.

Only models/providers that support the provider's native tool-call protocol can invoke the advertised function. Provider incompatibility or search failure is returned as a provider/tool error; Future must not fabricate search results or claim that research was performed.

## Deployment

Set `FUTURE_TOOL_TAVILY_API_KEY` to a Tavily key and/or `FUTURE_TOOL_BRAVE_API_KEY` to a Brave Search key in Render, then redeploy. Keep credentials separate.


## Central tool execution registry

Assigned task workers and independent reviewers now use the provider-native tool loop. Provider adapters obtain their tool schemas from Future's server-owned tool registry and dispatch calls back through the same registry. The registry checks
that a tool is enabled, validates its argument shape again at execution time,
keeps credentials server-side, enforces bounded timeouts and result sizes, and
rejects unknown tool names. The first registered capability remains read-only
public web search. Workspace file writes, shell/code execution, database writes,
external message sending and financial actions are not exposed until their sandbox,
workspace authorization, approval and audit contracts are implemented.

## Private diary

The authenticated `/api/v1/diary` endpoints store user-owned diary entries in MongoDB. Every read, update and delete is scoped by the verified Firebase user ID. Diary content is not shared with workspaces or agents by default.

## WhatsApp Cloud API

Future stores WhatsApp message drafts in MongoDB under the authenticated owner's ID. Creating a draft does not send anything. A separate authenticated `POST /api/v1/whatsapp/drafts/:draft_id/approve` action is required to send through Meta's Cloud API. The send claim is atomic; retries and duplicate approvals are rejected. An ambiguous network outcome is locked for manual reconciliation to avoid accidental duplicate messages.

Configure `FUTURE_TOOL_WHATSAPP_ACCESS_TOKEN`, `FUTURE_TOOL_WHATSAPP_PHONE_NUMBER_ID`, and optionally `FUTURE_TOOL_WHATSAPP_API_VERSION` on the API service. Never place these credentials in frontend configuration. Assigned agents can create drafts with `whatsapp_draft` when `FUTURE_TOOL_WHATSAPP_ENABLED=true` and the Cloud API credentials are configured. The tool cannot send messages.

## Agent-native private tools

When `FUTURE_TOOL_DIARY_ENABLED=true`, assigned agents can use `diary_search` and `diary_create`. Both operate only on the authenticated task owner's private diary. Diary writes are available only when the user asks the agent to record information. Successful tool outputs are audited and queued into the originating Session's private geometry.

When WhatsApp draft tooling is enabled, agents may create a draft. Sending remains exclusively in the separate owner-authenticated approval endpoint; the model cannot approve or send its own draft.

## Image editing API

The authenticated `POST /api/v1/tools/image-edit` endpoint accepts a raw PNG, JPEG, or WebP image body (up to the API's 1 MB request limit) and an `x-image-prompt` header. It sends the image to the configured OpenAI Images API using `FUTURE_TOOL_IMAGE_EDIT_API_KEY` and returns the edited image as base64. The input image and prompt are not persisted by this endpoint. Keep the API key server-side.

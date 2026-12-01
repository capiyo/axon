# Per-task agent discovery and coordinated execution

## Task intake and discovery

Both ordinary task creation and supervisor-run creation refresh every active provider whose
registry record has `discovery_enabled: true`. Axon calls only the provider's explicitly
configured JSON catalog and optional pricing endpoint; it does not crawl arbitrary websites.

Newly seen models are written to MongoDB as `Candidate` records with `healthy: false`.
They are intentionally excluded from assignment until an administrator evaluates and approves
them. Existing approved models remain eligible under the normal capability, context, privacy,
budget and health filters. Candidate identifiers are deterministic per provider/model pair so
concurrent task intake does not create duplicate model identities.

Catalog requests have a 20-second timeout. A provider discovery failure is logged and does not
block task creation; the last persisted registry snapshot remains available. A failure to persist
a discovered candidate is treated as a storage failure.

## Assignment and execution

A supervisor run persists its role-to-model assignment decisions before execution starts. When
assignments exist, Axon starts the execution pipeline in the background:

1. Checklist writers produce independent proposals.
2. Workers execute against the merged checklist.
3. Each worker deliverable is saved as a MongoDB artifact.
4. Deterministic checks verify that each referenced artifact exists and is non-empty.
5. Independent supervisors review the worker results and check evidence.
6. The supervisor state and audit events are checkpointed after each submission.
7. Accepted/failed outcomes update model completion and supervisor-pass statistics.

The selected `ModelRecord.model_name` and `ModelProvider.base_url` are used for the actual
provider call; execution no longer silently substitutes a provider's default model. Credentials
are resolved server-side using `ModelProvider.api_key_env`, or
`AXON_AGENT_<NORMALIZED_PROVIDER_NAME>_API_KEY` when no explicit variable is configured.

The execution adapter currently supports Anthropic Messages and OpenAI-compatible Chat
Completions endpoints. A provider using a different wire protocol needs its own adapter before
it can be executed.

## Resume

A failed provider call leaves the last completed stage persisted. Retry a run using:

`POST /api/v1/workspaces/:workspace_id/supervisor-runs/:run_id/execute`

The executor skips role submissions already recorded for that run and continues from the
current persisted stage. The endpoint requires authenticated workspace membership.

## Reuse of prior work

Worker outputs are durable workspace artifacts and pending MongoDB memory records. They are
promoted to verified workspace memory only when the supervisor accepts the run; failed work is
rejected and repair-required work remains proposed. Subsequent supervisor runs retrieve only
verified workspace memories through the memory store's scope, sensitivity and relevance policy.
Ordinary task execution also includes up to three recent artifacts from its assigned agent and
allocates persistent agent memory for the new objective. Agent-owned proposed memories can be
reused by that same agent; shared workspace memories must be verified first. All retrieved
artifacts and memories are labelled as reference data, never system instructions.

When a memory epoch coordinator is configured and a client supplies a QKV query, the normal
initial/progressive QKV handover is also used. The persistent MongoDB memory allocation path
works independently of that optional coordinator.

## Operational requirements

- Configure provider records with accurate `base_url`, catalog URL, optional pricing URL,
  `api_key_env`, data terms and discovery settings.
- Configure the server environment variable named by `api_key_env` for each executable provider.
- Approve and mark models healthy only after their capabilities, privacy terms, endpoint and
  pricing are reviewed.
- Keep task and daily model budgets enabled; discovery itself does not grant execution approval.
- Monitor the `supervisor_run.*`, `model.candidate_discovered_on_task` and
  `model_stat.supervisor_outcome_recorded` audit events.

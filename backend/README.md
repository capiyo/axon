# Backend

The backend owns Future's server-side behavior. Frontend clients call the API; they do not access persistence directly or become authorities for permissions and workflow state.

## Current service

- `axum/`: the implemented Rust/Axum application and authoritative HTTP API.
- MongoDB is the only durable persistence backend for identity, workspaces, memberships, agents, artifacts, tasks, audit events, chat state, agent memory and immutable memory documents.
- Firebase Authentication verifies client ID tokens. Firebase is a temporary identity/messaging integration; MongoDB remains independent and authoritative for Future application data.
- Process-local maps are bounded runtime caches or coordination aids, not durable persistence.

## Internal boundaries

Keep Future as a modular monolith until measured throughput or isolation requirements justify splitting services:

1. **Transport** — Axum routes, request parsing, response mapping and API versioning.
2. **Application** — use cases and orchestration commands.
3. **Domain** — workspace, agent, artifact, task, decision and policy rules.
4. **Ports** — repository, artifact storage, identity, clock and provider interfaces.
5. **Adapters** — MongoDB, object storage, identity provider and model-provider implementations.

Axum remains the authority for authentication, authorization, task lifecycle and persistence policy. Domain rules must not depend on Axum, MongoDB, React or a specific model provider.

## C++ and Zig

Drogon and Zig are not implemented production services in the current deployment. Introduce them only when a bounded responsibility and measured requirement justify a separate component. They must not duplicate Axum's authorization or task-state rules.

## Local development

See [Axum API README](axum/README.md) and the repository [quickstart](../docs/QUICKSTART.md).

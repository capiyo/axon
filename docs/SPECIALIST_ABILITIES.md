# Staffing specialist roles

Frontend, backend, design, database-schema and security tasks are assigned only to models that are approved, healthy, unflagged **and** carry the matching ability (`frontend`, `backend`, `design`, `database_schema`, `security`). Approving a model does not grant abilities.

1. See what is missing: `GET /api/v1/admin/specialist-coverage` returns, per role, how many eligible models carry it, plus `unstaffed_roles` and `ready`.
2. Grant abilities (admin, audited, replaces the list):
   `PUT /api/v1/admin/models/:model_id/abilities` with `{"abilities": ["frontend","design"], "note": "why this model suits these roles"}`.
   Abilities are lowercase letters, digits and underscores, up to 40 characters, at most 16 per model.

This is the operator's explicit attestation, recorded in the audit log with the previous and new lists and the note. Keep the five specialist abilities on at least one eligible model each, and keep several distinct approved models: the independent checker must differ from the planner and every worker.

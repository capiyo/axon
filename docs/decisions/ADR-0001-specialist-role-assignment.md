# ADR-0001: Separate specialist ownership from legacy execution roles

- **Status:** Accepted
- **Date:** 2026-12-02
- **Scope:** Planner task graph and model-registry assignment

## Context

The existing task graph persists a legacy `TaskRole` used by configured Agent routing (`planner`, `coder`, `reviewer`, `tester`, `researcher`, `general`). Replacing that enum would invalidate existing serialized graphs and change provider-pool routing behavior. The new orchestration flow needs a different, closed set of product-specialist responsibilities.

## Decision

1. Keep `TaskRole` unchanged as the legacy execution/routing role.
2. Add a separate closed `SpecialistRole`: `frontend`, `backend`, `design`, `database_schema`, `security`, and `generic`.
3. Persist the specialist role as structured planner output. Never infer it from objective text.
4. Add a typed deliverable contract to each new planner node: stable key, summary, acceptance criteria, and owner role. The owner role must match the node's specialist role.
5. Keep new fields optional/defaulted when deserializing legacy graph documents. New orchestration planning will require complete deliverables before execution.
6. Add explicit model-registry ability requirements per specialist: `frontend`, `backend`, `design`, `database_schema`, and `security`. Generic nodes add no specialist-specific capability. The registry continues to enforce approval, health, category, context, privacy, budget and TaskLevel constraints.

## Consequences

- Existing stored graphs and provider-pool routes retain their legacy behavior.
- Unknown specialist roles fail deserialization instead of silently becoming generic.
- Specialist assignment is based on declared registry capabilities, not natural-language classification.
- A model without the required explicit capability is ineligible; the flow must report no eligible model rather than fabricate a substitute.

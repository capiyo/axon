#[async_trait]
impl Storage for SqliteStorage {
    async fn ping(&self) -> Result<(), StorageError> {
        if let Some(repository) = &self.mongo_entities {
            repository.ping().await?;
        }
        sqlx::query("SELECT 1").execute(&self.pool).await?;
        Ok(())
    }

    fn chat_memory_store(&self) -> ChatMemoryStore {
        if let Some(repository) = &self.mongo_entities {
            return ChatMemoryStore::new_with_mongo(self.pool.clone(), repository.backend().clone());
        }
        ChatMemoryStore::new(self.pool.clone())
    }

    fn memory_epoch_coordinator(&self) -> MemoryEpochCoordinator {
        MemoryEpochCoordinator::new(self.pool.clone())
    }

    async fn apply(&self, mutation: StorageMutation) -> Result<(), StorageError> {
        if let Some(repository) = &self.mongo_entities {
            repository.apply(mutation).await?;
            return Ok(());
        }
        let mut transaction = self.pool.begin().await?;
        for entity in std::iter::once(mutation.entity).chain(mutation.related_entities) {
            let payload = serde_json::to_string(&entity)?;
            let workspace_id = entity.workspace_id().map(|id| id.to_string());
            let created_at = entity.created_at().to_rfc3339();
            sqlx::query(
                "INSERT INTO entities (kind, id, workspace_id, created_at, payload_json) \
                 VALUES (?, ?, ?, ?, ?) \
                 ON CONFLICT(kind, id) DO UPDATE SET \
                 workspace_id = excluded.workspace_id, \
                 created_at = excluded.created_at, \
                 payload_json = excluded.payload_json",
            )
            .bind(entity.kind().as_str())
            .bind(entity.id().to_string())
            .bind(workspace_id)
            .bind(created_at)
            .bind(payload)
            .execute(&mut *transaction)
            .await?;
        }

        let audit = mutation.audit;
        sqlx::query(
            "INSERT INTO audit_events \
             (event_id, workspace_id, actor, event_type, entity_type, entity_id, occurred_at, metadata_json) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(audit.event_id.to_string())
        .bind(audit.workspace_id.map(|id| id.to_string()))
        .bind(audit.actor)
        .bind(audit.event_type)
        .bind(audit.entity_type)
        .bind(audit.entity_id)
        .bind(audit.occurred_at.to_rfc3339())
        .bind(serde_json::to_string(&audit.metadata)?)
        .execute(&mut *transaction)
        .await?;

        transaction.commit().await?;
        Ok(())
    }

    async fn claim_task_execution(
        &self,
        task_id: Uuid,
        owner_token: Uuid,
        lease_seconds: u64,
    ) -> Result<bool, StorageError> {
        if let Some(repository) = &self.mongo_entities {
            let seconds = lease_seconds.clamp(30, 600);
            return Ok(repository.claim_task_execution(
                task_id, owner_token, std::time::Duration::from_secs(seconds),
            ).await?);
        }
        let now = Utc::now();
        let lease_seconds = i64::try_from(lease_seconds.clamp(30, 600)).unwrap_or(240);
        let expires_at = now + ChronoDuration::seconds(lease_seconds);
        let now_text = now.to_rfc3339();
        let mut transaction = self.pool.begin().await?;

        sqlx::query("DELETE FROM task_execution_leases WHERE lease_expires_at <= ?")
            .bind(&now_text)
            .execute(&mut *transaction)
            .await?;

        let result = sqlx::query(
            "INSERT INTO task_execution_leases (task_id, owner_token, lease_expires_at, created_at) \
             VALUES (?, ?, ?, ?) \
             ON CONFLICT(task_id) DO UPDATE SET \
                 owner_token = excluded.owner_token, \
                 lease_expires_at = excluded.lease_expires_at, \
                 created_at = excluded.created_at \
             WHERE task_execution_leases.lease_expires_at <= ?",
        )
        .bind(task_id.to_string())
        .bind(owner_token.to_string())
        .bind(expires_at.to_rfc3339())
        .bind(&now_text)
        .bind(&now_text)
        .execute(&mut *transaction)
        .await?;

        transaction.commit().await?;
        Ok(result.rows_affected() == 1)
    }

    async fn release_task_execution(
        &self,
        task_id: Uuid,
        owner_token: Uuid,
    ) -> Result<(), StorageError> {
        if let Some(repository) = &self.mongo_entities {
            repository.release_task_execution(task_id, owner_token).await?;
            return Ok(());
        }
        sqlx::query("DELETE FROM task_execution_leases WHERE task_id = ? AND owner_token = ?")
            .bind(task_id.to_string())
            .bind(owner_token.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn list_entities(
        &self,
        kind: EntityKind,
        workspace_id: Option<Uuid>,
    ) -> Result<Vec<StoredEntity>, StorageError> {
        if let Some(repository) = &self.mongo_entities {
            return Ok(repository.list_entities(kind, workspace_id, None).await?);
        }
        let workspace_id = workspace_id.map(|id| id.to_string());
        let rows = sqlx::query(
            "SELECT payload_json FROM entities \
             WHERE kind = ? AND (? IS NULL OR workspace_id = ?) \
             ORDER BY created_at ASC, id ASC",
        )
        .bind(kind.as_str())
        .bind(workspace_id.as_deref())
        .bind(workspace_id.as_deref())
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter()
            .map(|row| {
                let payload: String = row.try_get("payload_json")?;
                Ok(serde_json::from_str(&payload)?)
            })
            .collect()
    }

    async fn list_audit_events(&self, workspace_id: Uuid) -> Result<Vec<AuditEvent>, StorageError> {
        if let Some(repository) = &self.mongo_entities {
            return Ok(repository.list_audit_events(workspace_id, None).await?);
        }
        let rows = sqlx::query(
            "SELECT sequence, event_id, workspace_id, actor, event_type, entity_type, \
             entity_id, occurred_at, metadata_json FROM audit_events \
             WHERE workspace_id = ? ORDER BY sequence ASC",
        )
        .bind(workspace_id.to_string())
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter()
            .map(|row| {
                let sequence: i64 = row.try_get("sequence")?;
                let event_id: String = row.try_get("event_id")?;
                let workspace_id: Option<String> = row.try_get("workspace_id")?;
                let occurred_at: String = row.try_get("occurred_at")?;
                let metadata: String = row.try_get("metadata_json")?;
                Ok(AuditEvent {
                    sequence: u64::try_from(sequence)
                        .map_err(|_| StorageError::InvalidStoredSequence)?,
                    event_id: Uuid::parse_str(&event_id)
                        .map_err(|_| StorageError::InvalidStoredIdentifier)?,
                    workspace_id: workspace_id
                        .map(|value| Uuid::parse_str(&value))
                        .transpose()
                        .map_err(|_| StorageError::InvalidStoredIdentifier)?,
                    actor: row.try_get("actor")?,
                    event_type: row.try_get("event_type")?,
                    entity_type: row.try_get("entity_type")?,
                    entity_id: row.try_get("entity_id")?,
                    occurred_at: DateTime::parse_from_rfc3339(&occurred_at)
                        .map_err(|_| StorageError::InvalidStoredTimestamp)?
                        .with_timezone(&Utc),
                    metadata: serde_json::from_str(&metadata)?,
                })
            })
            .collect()
    }

    async fn ensure_google_user(
        &self,
        subject: &str,
        email: &str,
        display_name: Option<&str>,
        avatar_url: Option<&str>,
    ) -> Result<UserWorkspace, StorageError> {
        if let Some(repository) = &self.mongo_entities {
            return Ok(repository.ensure_google_user(subject, email, display_name, avatar_url).await?);
        }
        let mut tx = self.pool.begin().await?;
        let now = Utc::now();
        let candidate_user_id = Uuid::new_v4();

        sqlx::query(
            "INSERT INTO users (id, auth_provider, provider_subject, created_at, email, display_name, avatar_url)
             VALUES (?, 'google', ?, ?, ?, ?, ?)
             ON CONFLICT(auth_provider, provider_subject) DO NOTHING",
        )
        .bind(candidate_user_id.to_string())
        .bind(subject)
        .bind(now.to_rfc3339())
        .bind(email)
        .bind(display_name)
        .bind(avatar_url)
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            "UPDATE users
             SET email = ?, display_name = COALESCE(?, display_name),
                 avatar_url = COALESCE(?, avatar_url)
             WHERE auth_provider = 'google' AND provider_subject = ?",
        )
        .bind(email)
        .bind(display_name)
        .bind(avatar_url)
        .bind(subject)
        .execute(&mut *tx)
        .await?;

        let row = sqlx::query(
            "SELECT id, personal_workspace_id FROM users
             WHERE auth_provider = 'google' AND provider_subject = ?",
        )
        .bind(subject)
        .fetch_one(&mut *tx)
        .await?;
        let user_id_text: String = row.try_get("id")?;
        let user_id = Uuid::parse_str(&user_id_text)
            .map_err(|_| StorageError::InvalidStoredIdentifier)?;

        let linked_workspace: Option<String> = row.try_get("personal_workspace_id")?;
        let workspace = if let Some(workspace_id) = linked_workspace {
            let workspace_id = Uuid::parse_str(&workspace_id)
                .map_err(|_| StorageError::InvalidStoredIdentifier)?;
            let row = sqlx::query(
                "SELECT payload_json FROM entities WHERE kind = 'workspace' AND id = ?",
            )
            .bind(workspace_id.to_string())
            .fetch_one(&mut *tx)
            .await?;
            let payload: String = row.try_get("payload_json")?;
            match serde_json::from_str::<StoredEntity>(&payload)? {
                StoredEntity::Workspace(workspace) => workspace,
                _ => return Err(StorageError::InvalidStoredEntityKind),
            }
        } else {
            let candidate = Workspace {
                id: Uuid::new_v4(),
                name: "Personal workspace".into(),
                created_at: now,
            };
            let payload = serde_json::to_string(&StoredEntity::Workspace(candidate.clone()))?;
            sqlx::query(
                "INSERT INTO entities (kind, id, workspace_id, created_at, payload_json)
                 VALUES ('workspace', ?, NULL, ?, ?)",
            )
            .bind(candidate.id.to_string())
            .bind(candidate.created_at.to_rfc3339())
            .bind(payload)
            .execute(&mut *tx)
            .await?;

            // Compare-and-set the personal workspace pointer. Concurrent first
            // logins may both prepare a candidate, but only one can become the
            // user's canonical personal workspace.
            sqlx::query(
                "UPDATE users SET personal_workspace_id = ?
                 WHERE id = ? AND personal_workspace_id IS NULL",
            )
            .bind(candidate.id.to_string())
            .bind(user_id.to_string())
            .execute(&mut *tx)
            .await?;

            let canonical_workspace_id: String = sqlx::query_scalar(
                "SELECT personal_workspace_id FROM users WHERE id = ?",
            )
            .bind(user_id.to_string())
            .fetch_one(&mut *tx)
            .await?;

            if canonical_workspace_id == candidate.id.to_string() {
                let event = AuditEvent {
                    sequence: 0,
                    event_id: Uuid::new_v4(),
                    workspace_id: Some(candidate.id),
                    actor: format!("human:{user_id}"),
                    event_type: "workspace.personal_created".into(),
                    entity_type: "workspace".into(),
                    entity_id: candidate.id.to_string(),
                    occurred_at: now,
                    metadata: serde_json::json!({"provisioned_by":"google_oauth"}),
                };
                sqlx::query(
                    "INSERT INTO audit_events
                     (event_id, workspace_id, actor, event_type, entity_type, entity_id, occurred_at, metadata_json)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(event.event_id.to_string())
                .bind(event.workspace_id.map(|id| id.to_string()))
                .bind(event.actor)
                .bind(event.event_type)
                .bind(event.entity_type)
                .bind(event.entity_id)
                .bind(event.occurred_at.to_rfc3339())
                .bind(serde_json::to_string(&event.metadata)?)
                .execute(&mut *tx)
                .await?;
                candidate
            } else {
                // Another login won the compare-and-set. Remove this request's
                // unused workspace and load the already committed canonical one.
                sqlx::query("DELETE FROM entities WHERE kind = 'workspace' AND id = ?")
                    .bind(candidate.id.to_string())
                    .execute(&mut *tx)
                    .await?;
                let row = sqlx::query(
                    "SELECT payload_json FROM entities WHERE kind = 'workspace' AND id = ?",
                )
                .bind(canonical_workspace_id)
                .fetch_one(&mut *tx)
                .await?;
                let payload: String = row.try_get("payload_json")?;
                match serde_json::from_str::<StoredEntity>(&payload)? {
                    StoredEntity::Workspace(workspace) => workspace,
                    _ => return Err(StorageError::InvalidStoredEntityKind),
                }
            }
        };

        sqlx::query(
            "INSERT INTO workspace_memberships (workspace_id, user_id, role, created_at)
             VALUES (?, ?, 'owner', ?)
             ON CONFLICT(workspace_id, user_id) DO NOTHING",
        )
        .bind(workspace.id.to_string())
        .bind(user_id.to_string())
        .bind(now.to_rfc3339())
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        Ok(UserWorkspace { user_id, workspace })
    }

    async fn is_workspace_member(
        &self,
        user_id: Uuid,
        workspace_id: Uuid,
    ) -> Result<bool, StorageError> {
        if let Some(repository) = &self.mongo_entities {
            return Ok(repository.is_workspace_member(user_id, workspace_id).await?);
        }
        let exists: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM workspace_memberships WHERE user_id = ? AND workspace_id = ?",
        )
        .bind(user_id.to_string())
        .bind(workspace_id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        Ok(exists.is_some())
    }

    async fn list_user_workspaces(&self, user_id: Uuid) -> Result<Vec<Workspace>, StorageError> {
        if let Some(repository) = &self.mongo_entities {
            return Ok(repository.list_user_workspaces(user_id).await?);
        }
        let rows = sqlx::query(
            "SELECT e.payload_json FROM workspace_memberships m JOIN entities e ON e.kind = 'workspace' AND e.id = m.workspace_id WHERE m.user_id = ? ORDER BY m.created_at ASC"
        )
        .bind(user_id.to_string())
        .fetch_all(&self.pool).await?;
        rows.into_iter()
            .map(|row| {
                let payload: String = row.try_get("payload_json")?;
                match serde_json::from_str::<StoredEntity>(&payload)? {
                    StoredEntity::Workspace(workspace) => Ok(workspace),
                    _ => Err(StorageError::InvalidStoredEntityKind),
                }
            })
            .collect()
    }

    async fn issue_agent_credential(
        &self,
        workspace_id: Uuid,
        agent_id: Uuid,
        owner_user_id: Uuid,
    ) -> Result<IssuedAgentCredential, StorageError> {
        if let Some(repository) = &self.mongo_entities {
            return repository.issue_agent_credential(workspace_id, agent_id, owner_user_id).await;
        }
        let mut tx = self.pool.begin().await?;
        let owner_is_member: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM workspace_memberships WHERE workspace_id = ? AND user_id = ?",
        )
        .bind(workspace_id.to_string())
        .bind(owner_user_id.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        if owner_is_member.is_none() {
            return Err(StorageError::ProjectAuthorizationDenied);
        }
        let payload: Option<String> = sqlx::query_scalar(
            "SELECT payload_json FROM entities WHERE kind = 'agent' AND id = ? AND workspace_id = ?",
        )
        .bind(agent_id.to_string())
        .bind(workspace_id.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        let Some(payload) = payload else {
            return Err(StorageError::ProjectNotFound);
        };
        let entity: StoredEntity = serde_json::from_str(&payload)?;
        if !matches!(entity, StoredEntity::Agent(ref agent)
            if agent.id == agent_id && agent.workspace_id == workspace_id
                && agent.created_by_user_id == Some(owner_user_id))
        {
            return Err(StorageError::ProjectAuthorizationDenied);
        }

        let credential_id = Uuid::new_v4();
        let secret = Uuid::new_v4().simple().to_string();
        let token = format!("axn_{credential_id}.{secret}");
        let now = Utc::now();
        let expires_at = now + ChronoDuration::days(90);
        sqlx::query(
            "INSERT INTO agent_credentials (id, workspace_id, agent_id, owner_user_id, secret_hash, created_at, expires_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(credential_id.to_string())
        .bind(workspace_id.to_string())
        .bind(agent_id.to_string())
        .bind(owner_user_id.to_string())
        .bind(agent_credential_hash(&secret))
        .bind(now.to_rfc3339())
        .bind(expires_at.to_rfc3339())
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO audit_events (event_id, workspace_id, actor, event_type, entity_type, entity_id, occurred_at, metadata_json) VALUES (?, ?, ?, 'agent.credential_issued', 'agent', ?, ?, ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(workspace_id.to_string())
        .bind(format!("human:{owner_user_id}"))
        .bind(agent_id.to_string())
        .bind(now.to_rfc3339())
        .bind(serde_json::json!({"credential_id": credential_id, "expires_at": expires_at}).to_string())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(IssuedAgentCredential {
            credential_id,
            token,
            created_at: now,
            expires_at,
        })
    }

    async fn rotate_agent_credential(
        &self,
        workspace_id: Uuid,
        agent_id: Uuid,
        credential_id: Uuid,
        owner_user_id: Uuid,
    ) -> Result<Option<IssuedAgentCredential>, StorageError> {
        if let Some(repository) = &self.mongo_entities {
            return repository.rotate_agent_credential(workspace_id, agent_id, credential_id, owner_user_id).await;
        }
        let mut tx = self.pool.begin().await?;
        let owner_is_member: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM workspace_memberships WHERE workspace_id = ? AND user_id = ?",
        )
        .bind(workspace_id.to_string())
        .bind(owner_user_id.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        if owner_is_member.is_none() {
            tx.rollback().await?;
            return Ok(None);
        }
        let owner_is_agent_owner: Option<String> = sqlx::query_scalar(
            "SELECT payload_json FROM entities WHERE kind = 'agent' AND id = ? AND workspace_id = ?",
        )
        .bind(agent_id.to_string())
        .bind(workspace_id.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        let Some(payload) = owner_is_agent_owner else {
            return Ok(None);
        };
        let entity: StoredEntity = serde_json::from_str(&payload)?;
        if !matches!(entity, StoredEntity::Agent(ref agent)
            if agent.created_by_user_id == Some(owner_user_id))
        {
            return Err(StorageError::ProjectAuthorizationDenied);
        }
        let now = Utc::now();
        let revoked = sqlx::query(
            "UPDATE agent_credentials SET revoked_at = ? WHERE id = ? AND workspace_id = ? AND agent_id = ? AND owner_user_id = ? AND revoked_at IS NULL",
        )
        .bind(now.to_rfc3339())
        .bind(credential_id.to_string())
        .bind(workspace_id.to_string())
        .bind(agent_id.to_string())
        .bind(owner_user_id.to_string())
        .execute(&mut *tx)
        .await?;
        if revoked.rows_affected() != 1 {
            tx.rollback().await?;
            return Ok(None);
        }
        let new_id = Uuid::new_v4();
        let secret = Uuid::new_v4().simple().to_string();
        let token = format!("axn_{new_id}.{secret}");
        let expires_at = now + ChronoDuration::days(90);
        sqlx::query(
            "INSERT INTO agent_credentials (id, workspace_id, agent_id, owner_user_id, secret_hash, created_at, expires_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(new_id.to_string())
        .bind(workspace_id.to_string())
        .bind(agent_id.to_string())
        .bind(owner_user_id.to_string())
        .bind(agent_credential_hash(&secret))
        .bind(now.to_rfc3339())
        .bind(expires_at.to_rfc3339())
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO audit_events (event_id, workspace_id, actor, event_type, entity_type, entity_id, occurred_at, metadata_json) VALUES (?, ?, ?, 'agent.credential_rotated', 'agent', ?, ?, ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(workspace_id.to_string())
        .bind(format!("human:{owner_user_id}"))
        .bind(agent_id.to_string())
        .bind(now.to_rfc3339())
        .bind(serde_json::json!({"revoked_credential_id": credential_id, "credential_id": new_id}).to_string())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(Some(IssuedAgentCredential {
            credential_id: new_id,
            token,
            created_at: now,
            expires_at,
        }))
    }

    async fn revoke_agent_credential(
        &self,
        workspace_id: Uuid,
        agent_id: Uuid,
        credential_id: Uuid,
        owner_user_id: Uuid,
    ) -> Result<bool, StorageError> {
        if let Some(repository) = &self.mongo_entities {
            return repository.revoke_agent_credential(workspace_id, agent_id, credential_id, owner_user_id).await;
        }
        let now = Utc::now().to_rfc3339();
        let mut tx = self.pool.begin().await?;
        let owner_is_member: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM workspace_memberships WHERE workspace_id = ? AND user_id = ?",
        )
        .bind(workspace_id.to_string())
        .bind(owner_user_id.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        let agent_payload: Option<String> = sqlx::query_scalar(
            "SELECT payload_json FROM entities WHERE kind = 'agent' AND id = ? AND workspace_id = ?",
        )
        .bind(agent_id.to_string())
        .bind(workspace_id.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        let is_owner = agent_payload
            .map(|payload| serde_json::from_str::<StoredEntity>(&payload))
            .transpose()?
            .is_some_and(|entity| {
                matches!(entity, StoredEntity::Agent(ref agent)
                if agent.created_by_user_id == Some(owner_user_id))
            });
        if owner_is_member.is_none() || !is_owner {
            tx.rollback().await?;
            return Ok(false);
        }
        let revoked = sqlx::query(
            "UPDATE agent_credentials SET revoked_at = ? WHERE id = ? AND workspace_id = ? AND agent_id = ? AND owner_user_id = ? AND revoked_at IS NULL",
        )
        .bind(&now)
        .bind(credential_id.to_string())
        .bind(workspace_id.to_string())
        .bind(agent_id.to_string())
        .bind(owner_user_id.to_string())
        .execute(&mut *tx)
        .await?;
        if revoked.rows_affected() == 1 {
            sqlx::query(
                "INSERT INTO audit_events (event_id, workspace_id, actor, event_type, entity_type, entity_id, occurred_at, metadata_json) VALUES (?, ?, ?, 'agent.credential_revoked', 'agent', ?, ?, ?)",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(workspace_id.to_string())
            .bind(format!("human:{owner_user_id}"))
            .bind(agent_id.to_string())
            .bind(&now)
            .bind(serde_json::json!({"credential_id": credential_id}).to_string())
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(revoked.rows_affected() == 1)
    }

    async fn authenticate_agent_credential(
        &self,
        token: &str,
    ) -> Result<Option<AgentCredentialIdentity>, StorageError> {
        if let Some(repository) = &self.mongo_entities {
            return repository.authenticate_agent_credential(token).await;
        }
        let Some((credential_id, secret)) = parse_agent_credential_token(token) else {
            return Ok(None);
        };
        let now = Utc::now();
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(
            "SELECT c.agent_id, c.workspace_id, c.owner_user_id,
                    u.provider_subject, u.email, u.personal_workspace_id
             FROM agent_credentials c
             JOIN users u ON u.id = c.owner_user_id
             WHERE c.id = ? AND c.secret_hash = ? AND c.revoked_at IS NULL AND c.expires_at > ?",
        )
        .bind(credential_id.to_string())
        .bind(agent_credential_hash(&secret))
        .bind(now.to_rfc3339())
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            tx.rollback().await?;
            return Ok(None);
        };
        let agent_id_text: String = row.try_get("agent_id")?;
        let workspace_id_text: String = row.try_get("workspace_id")?;
        let owner_user_id_text: String = row.try_get("owner_user_id")?;
        let identity_subject: String = row.try_get("provider_subject")?;
        let email: Option<String> = row.try_get("email")?;
        let personal_workspace_id: Option<String> = row.try_get("personal_workspace_id")?;
        let agent_id =
            Uuid::parse_str(&agent_id_text).map_err(|_| StorageError::InvalidStoredIdentifier)?;
        let workspace_id = Uuid::parse_str(&workspace_id_text)
            .map_err(|_| StorageError::InvalidStoredIdentifier)?;
        let owner_user_id = Uuid::parse_str(&owner_user_id_text)
            .map_err(|_| StorageError::InvalidStoredIdentifier)?;
        let personal_workspace_id = Uuid::parse_str(
            personal_workspace_id
                .as_deref()
                .ok_or(StorageError::InvalidStoredIdentifier)?,
        )
        .map_err(|_| StorageError::InvalidStoredIdentifier)?;
        let member: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM workspace_memberships WHERE workspace_id = ? AND user_id = ?",
        )
        .bind(workspace_id.to_string())
        .bind(owner_user_id.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        if member.is_none() {
            tx.rollback().await?;
            return Ok(None);
        }
        let payload: Option<String> = sqlx::query_scalar(
            "SELECT payload_json FROM entities WHERE kind = 'agent' AND id = ? AND workspace_id = ?",
        )
        .bind(agent_id.to_string())
        .bind(workspace_id.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        let Some(payload) = payload else {
            tx.rollback().await?;
            return Ok(None);
        };
        let entity: StoredEntity = serde_json::from_str(&payload)?;
        if !matches!(entity, StoredEntity::Agent(ref agent)
            if agent.created_by_user_id == Some(owner_user_id))
        {
            tx.rollback().await?;
            return Ok(None);
        }
        sqlx::query("UPDATE agent_credentials SET last_used_at = ? WHERE id = ?")
            .bind(now.to_rfc3339())
            .bind(credential_id.to_string())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(Some(AgentCredentialIdentity {
            credential_id,
            agent_id,
            workspace_id,
            owner_user_id,
            identity_subject,
            email,
            personal_workspace_id,
        }))
    }

    async fn add_workspace_member(
        &self,
        workspace_id: Uuid,
        actor_user_id: Uuid,
        target_user_id: Uuid,
    ) -> Result<WorkspaceMembership, StorageError> {
        if let Some(repository) = &self.mongo_entities {
            return Ok(repository.add_workspace_member(workspace_id, actor_user_id, target_user_id).await?);
        }
        let mut tx = self.pool.begin().await?;
        let actor_is_owner: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM workspace_memberships WHERE workspace_id = ? AND user_id = ? AND role = 'owner'",
        )
        .bind(workspace_id.to_string())
        .bind(actor_user_id.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        if actor_is_owner.is_none() {
            return Err(StorageError::ProjectAuthorizationDenied);
        }
        let target_exists: Option<i64> = sqlx::query_scalar("SELECT 1 FROM users WHERE id = ?")
            .bind(target_user_id.to_string())
            .fetch_optional(&mut *tx)
            .await?;
        if target_exists.is_none() {
            return Err(StorageError::ProjectWorkspaceMembershipRequired);
        }
        let now = Utc::now();
        let inserted = sqlx::query(
            "INSERT INTO workspace_memberships (workspace_id, user_id, role, created_at) VALUES (?, ?, 'member', ?) ON CONFLICT(workspace_id, user_id) DO NOTHING",
        )
        .bind(workspace_id.to_string())
        .bind(target_user_id.to_string())
        .bind(now.to_rfc3339())
        .execute(&mut *tx)
        .await?;
        let row = sqlx::query(
            "SELECT role, created_at FROM workspace_memberships WHERE workspace_id = ? AND user_id = ?",
        )
        .bind(workspace_id.to_string())
        .bind(target_user_id.to_string())
        .fetch_one(&mut *tx)
        .await?;
        let role: String = row.try_get("role")?;
        let created_at: String = row.try_get("created_at")?;
        if inserted.rows_affected() == 1 {
            sqlx::query(
                "INSERT INTO audit_events (event_id, workspace_id, actor, event_type, entity_type, entity_id, occurred_at, metadata_json) VALUES (?, ?, ?, 'workspace.member_added', 'workspace', ?, ?, ?)",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(workspace_id.to_string())
            .bind(format!("human:{actor_user_id}"))
            .bind(workspace_id.to_string())
            .bind(now.to_rfc3339())
            .bind(serde_json::json!({"user_id": target_user_id, "role": role}).to_string())
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(WorkspaceMembership {
            workspace_id,
            user_id: target_user_id,
            role,
            created_at: DateTime::parse_from_rfc3339(&created_at)
                .map_err(|_| StorageError::InvalidStoredTimestamp)?
                .with_timezone(&Utc),
        })
    }

    async fn revoke_workspace_member(
        &self,
        workspace_id: Uuid,
        actor_user_id: Uuid,
        target_user_id: Uuid,
    ) -> Result<bool, StorageError> {
        if let Some(repository) = &self.mongo_entities {
            return Ok(repository.revoke_workspace_member(workspace_id, actor_user_id, target_user_id).await?);
        }
        let mut tx = self.pool.begin().await?;
        let actor_is_owner: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM workspace_memberships WHERE workspace_id = ? AND user_id = ? AND role = 'owner'",
        )
        .bind(workspace_id.to_string())
        .bind(actor_user_id.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        if actor_is_owner.is_none() {
            return Err(StorageError::ProjectAuthorizationDenied);
        }
        let changed = sqlx::query(
            "DELETE FROM workspace_memberships WHERE workspace_id = ? AND user_id = ? AND role = 'member'",
        )
        .bind(workspace_id.to_string())
        .bind(target_user_id.to_string())
        .execute(&mut *tx)
        .await?;
        if changed.rows_affected() == 1 {
            let now = Utc::now().to_rfc3339();
            sqlx::query(
                "UPDATE project_memberships SET revoked_at = ? WHERE user_id = ? AND project_id IN (SELECT id FROM projects WHERE workspace_id = ?) AND revoked_at IS NULL AND role != 'owner'",
            )
            .bind(&now)
            .bind(target_user_id.to_string())
            .bind(workspace_id.to_string())
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE agent_credentials SET revoked_at = ? WHERE owner_user_id = ? AND workspace_id = ? AND revoked_at IS NULL",
            )
            .bind(&now)
            .bind(target_user_id.to_string())
            .bind(workspace_id.to_string())
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "INSERT INTO audit_events (event_id, workspace_id, actor, event_type, entity_type, entity_id, occurred_at, metadata_json) VALUES (?, ?, ?, 'workspace.member_revoked', 'workspace', ?, ?, ?)",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(workspace_id.to_string())
            .bind(format!("human:{actor_user_id}"))
            .bind(workspace_id.to_string())
            .bind(now)
            .bind(serde_json::json!({"user_id": target_user_id}).to_string())
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(changed.rows_affected() == 1)
    }

    async fn create_project_for_user(
        &self,
        workspace_id: Uuid,
        user_id: Uuid,
        name: String,
    ) -> Result<Project, StorageError> {
        if let Some(repository) = &self.mongo_entities {
            return Ok(repository.create_project_for_user(workspace_id, user_id, name).await?);
        }
        let mut tx = self.pool.begin().await?;
        let workspace_owner: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM workspace_memberships WHERE workspace_id = ? AND user_id = ? AND role = 'owner'",
        )
        .bind(workspace_id.to_string())
        .bind(user_id.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        if workspace_owner.is_none() {
            return Err(StorageError::ProjectAuthorizationDenied);
        }
        let project = Project {
            id: Uuid::new_v4(),
            workspace_id,
            name,
            created_by_user_id: user_id,
            created_at: Utc::now(),
        };
        sqlx::query(
            "INSERT INTO projects (id, workspace_id, name, created_by_user_id, created_at) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(project.id.to_string())
        .bind(workspace_id.to_string())
        .bind(&project.name)
        .bind(user_id.to_string())
        .bind(project.created_at.to_rfc3339())
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO project_memberships (project_id, user_id, role, created_at) VALUES (?, ?, 'owner', ?)",
        )
        .bind(project.id.to_string())
        .bind(user_id.to_string())
        .bind(project.created_at.to_rfc3339())
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO audit_events (event_id, workspace_id, actor, event_type, entity_type, entity_id, occurred_at, metadata_json) VALUES (?, ?, ?, 'project.created', 'project', ?, ?, ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(workspace_id.to_string())
        .bind(format!("human:{user_id}"))
        .bind(project.id.to_string())
        .bind(project.created_at.to_rfc3339())
        .bind(serde_json::json!({"name": project.name}).to_string())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(project)
    }

    async fn list_user_projects(
        &self,
        workspace_id: Uuid,
        user_id: Uuid,
    ) -> Result<Vec<Project>, StorageError> {
        if let Some(repository) = &self.mongo_entities {
            return Ok(repository.list_user_projects(workspace_id, user_id).await?);
        }
        let rows = sqlx::query(
            "SELECT p.id, p.workspace_id, p.name, p.created_by_user_id, p.created_at
             FROM projects p
             JOIN project_memberships m ON m.project_id = p.id
             JOIN workspace_memberships w ON w.workspace_id = p.workspace_id AND w.user_id = m.user_id
             WHERE p.workspace_id = ? AND m.user_id = ? AND m.revoked_at IS NULL
             ORDER BY p.created_at ASC, p.id ASC",
        )
        .bind(workspace_id.to_string())
        .bind(user_id.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|row| {
                let id: String = row.try_get("id")?;
                let workspace: String = row.try_get("workspace_id")?;
                let creator: String = row.try_get("created_by_user_id")?;
                let created_at: String = row.try_get("created_at")?;
                Ok(Project {
                    id: Uuid::parse_str(&id).map_err(|_| StorageError::InvalidStoredIdentifier)?,
                    workspace_id: Uuid::parse_str(&workspace)
                        .map_err(|_| StorageError::InvalidStoredIdentifier)?,
                    name: row.try_get("name")?,
                    created_by_user_id: Uuid::parse_str(&creator)
                        .map_err(|_| StorageError::InvalidStoredIdentifier)?,
                    created_at: DateTime::parse_from_rfc3339(&created_at)
                        .map_err(|_| StorageError::InvalidStoredTimestamp)?
                        .with_timezone(&Utc),
                })
            })
            .collect()
    }

    async fn is_project_member(
        &self,
        workspace_id: Uuid,
        project_id: Uuid,
        user_id: Uuid,
    ) -> Result<bool, StorageError> {
        if let Some(repository) = &self.mongo_entities {
            return Ok(repository.is_project_member(workspace_id, project_id, user_id).await?);
        }
        let exists: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM projects p
             JOIN project_memberships m ON m.project_id = p.id
             JOIN workspace_memberships w ON w.workspace_id = p.workspace_id AND w.user_id = m.user_id
             WHERE p.id = ? AND p.workspace_id = ? AND m.user_id = ? AND m.revoked_at IS NULL",
        )
        .bind(project_id.to_string())
        .bind(workspace_id.to_string())
        .bind(user_id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        Ok(exists.is_some())
    }

    async fn set_project_member(
        &self,
        workspace_id: Uuid,
        project_id: Uuid,
        actor_user_id: Uuid,
        target_user_id: Uuid,
        role: ProjectRole,
    ) -> Result<ProjectMembership, StorageError> {
        if let Some(repository) = &self.mongo_entities {
            return repository.set_project_member(workspace_id, project_id, actor_user_id, target_user_id, role).await;
        }
        let mut tx = self.pool.begin().await?;
        let project = sqlx::query("SELECT id FROM projects WHERE id = ? AND workspace_id = ?")
            .bind(project_id.to_string())
            .bind(workspace_id.to_string())
            .fetch_optional(&mut *tx)
            .await?;
        if project.is_none() {
            return Err(StorageError::ProjectNotFound);
        }
        let actor_workspace_member: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM workspace_memberships WHERE workspace_id = ? AND user_id = ?",
        )
        .bind(workspace_id.to_string())
        .bind(actor_user_id.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        if actor_workspace_member.is_none() {
            return Err(StorageError::ProjectAuthorizationDenied);
        }
        let actor_role: Option<String> = sqlx::query_scalar(
            "SELECT role FROM project_memberships WHERE project_id = ? AND user_id = ? AND revoked_at IS NULL",
        )
        .bind(project_id.to_string())
        .bind(actor_user_id.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        let Some(actor_role) = actor_role else {
            return Err(StorageError::ProjectAuthorizationDenied);
        };
        if actor_role != "owner" && actor_role != "admin" {
            return Err(StorageError::ProjectAuthorizationDenied);
        }
        if role != ProjectRole::Member && role != ProjectRole::Viewer && actor_role != "owner" {
            return Err(StorageError::ProjectAuthorizationDenied);
        }
        let target_role: Option<String> = sqlx::query_scalar(
            "SELECT role FROM project_memberships WHERE project_id = ? AND user_id = ? AND revoked_at IS NULL",
        )
        .bind(project_id.to_string())
        .bind(target_user_id.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        if target_role.as_deref() == Some("owner") && role != ProjectRole::Owner {
            return Err(StorageError::ProjectAuthorizationDenied);
        }
        if actor_role == "admin" && matches!(target_role.as_deref(), Some("owner" | "admin")) {
            return Err(StorageError::ProjectAuthorizationDenied);
        }
        let target_is_workspace_member: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM workspace_memberships WHERE workspace_id = ? AND user_id = ?",
        )
        .bind(workspace_id.to_string())
        .bind(target_user_id.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        if target_is_workspace_member.is_none() {
            return Err(StorageError::ProjectWorkspaceMembershipRequired);
        }
        let now = Utc::now();
        sqlx::query(
            "INSERT INTO project_memberships (project_id, user_id, role, created_at, revoked_at)
             VALUES (?, ?, ?, ?, NULL)
             ON CONFLICT(project_id, user_id) DO UPDATE SET role = excluded.role, revoked_at = NULL",
        )
        .bind(project_id.to_string())
        .bind(target_user_id.to_string())
        .bind(role.as_str())
        .bind(now.to_rfc3339())
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO audit_events (event_id, workspace_id, actor, event_type, entity_type, entity_id, occurred_at, metadata_json) VALUES (?, ?, ?, 'project.member_set', 'project', ?, ?, ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(workspace_id.to_string())
        .bind(format!("human:{actor_user_id}"))
        .bind(project_id.to_string())
        .bind(now.to_rfc3339())
        .bind(serde_json::json!({"user_id": target_user_id, "role": role.as_str()}).to_string())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(ProjectMembership {
            project_id,
            user_id: target_user_id,
            role,
            created_at: now,
        })
    }

    async fn revoke_project_member(
        &self,
        workspace_id: Uuid,
        project_id: Uuid,
        actor_user_id: Uuid,
        target_user_id: Uuid,
    ) -> Result<bool, StorageError> {
        if let Some(repository) = &self.mongo_entities {
            return repository.revoke_project_member(workspace_id, project_id, actor_user_id, target_user_id).await;
        }
        let mut tx = self.pool.begin().await?;
        let project_exists: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM projects WHERE id = ? AND workspace_id = ?")
                .bind(project_id.to_string())
                .bind(workspace_id.to_string())
                .fetch_optional(&mut *tx)
                .await?;
        if project_exists.is_none() {
            return Err(StorageError::ProjectNotFound);
        }
        let actor_workspace_member: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM workspace_memberships WHERE workspace_id = ? AND user_id = ?",
        )
        .bind(workspace_id.to_string())
        .bind(actor_user_id.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        if actor_workspace_member.is_none() {
            return Err(StorageError::ProjectAuthorizationDenied);
        }
        let actor_role: Option<String> = sqlx::query_scalar(
            "SELECT role FROM project_memberships WHERE project_id = ? AND user_id = ? AND revoked_at IS NULL",
        )
        .bind(project_id.to_string())
        .bind(actor_user_id.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        if !matches!(actor_role.as_deref(), Some("owner" | "admin")) {
            return Err(StorageError::ProjectAuthorizationDenied);
        }
        let target_role: Option<String> = sqlx::query_scalar(
            "SELECT role FROM project_memberships WHERE project_id = ? AND user_id = ? AND revoked_at IS NULL",
        )
        .bind(project_id.to_string())
        .bind(target_user_id.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        if target_role.as_deref() == Some("owner")
            || (actor_role.as_deref() == Some("admin") && target_role.as_deref() == Some("admin"))
        {
            return Err(StorageError::ProjectAuthorizationDenied);
        }
        let now = Utc::now().to_rfc3339();
        let changed = sqlx::query(
            "UPDATE project_memberships SET revoked_at = ? WHERE project_id = ? AND user_id = ? AND revoked_at IS NULL AND role != 'owner'",
        )
        .bind(&now)
        .bind(project_id.to_string())
        .bind(target_user_id.to_string())
        .execute(&mut *tx)
        .await?;
        if changed.rows_affected() == 1 {
            sqlx::query(
                "INSERT INTO audit_events (event_id, workspace_id, actor, event_type, entity_type, entity_id, occurred_at, metadata_json) VALUES (?, ?, ?, 'project.member_revoked', 'project', ?, ?, ?)",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(workspace_id.to_string())
            .bind(format!("human:{actor_user_id}"))
            .bind(project_id.to_string())
            .bind(&now)
            .bind(serde_json::json!({"user_id": target_user_id}).to_string())
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(changed.rows_affected() == 1)
    }

    async fn create_workspace_for_user(
        &self,
        user_id: Uuid,
        name: String,
        actor: String,
    ) -> Result<Workspace, StorageError> {
        if let Some(repository) = &self.mongo_entities {
            return Ok(repository.create_workspace_for_user(user_id, name, actor).await?);
        }
        let mut tx = self.pool.begin().await?;
        let workspace = Workspace {
            id: Uuid::new_v4(),
            name,
            created_at: Utc::now(),
        };
        let entity = StoredEntity::Workspace(workspace.clone());
        sqlx::query("INSERT INTO entities (kind, id, workspace_id, created_at, payload_json) VALUES ('workspace', ?, NULL, ?, ?)")
            .bind(workspace.id.to_string())
            .bind(workspace.created_at.to_rfc3339())
            .bind(serde_json::to_string(&entity)?)
            .execute(&mut *tx).await?;
        sqlx::query("INSERT INTO workspace_memberships (workspace_id, user_id, role, created_at) VALUES (?, ?, 'owner', ?)")
            .bind(workspace.id.to_string())
            .bind(user_id.to_string())
            .bind(workspace.created_at.to_rfc3339())
            .execute(&mut *tx).await?;
        let event = AuditEvent {
            sequence: 0,
            event_id: Uuid::new_v4(),
            workspace_id: Some(workspace.id),
            actor,
            event_type: "workspace.created".into(),
            entity_type: "workspace".into(),
            entity_id: workspace.id.to_string(),
            occurred_at: workspace.created_at,
            metadata: serde_json::json!({"name": workspace.name}),
        };
        sqlx::query("INSERT INTO audit_events (event_id, workspace_id, actor, event_type, entity_type, entity_id, occurred_at, metadata_json) VALUES (?, ?, ?, ?, ?, ?, ?, ?)")
            .bind(event.event_id.to_string())
            .bind(event.workspace_id.map(|id| id.to_string()))
            .bind(event.actor)
            .bind(event.event_type)
            .bind(event.entity_type)
            .bind(event.entity_id)
            .bind(event.occurred_at.to_rfc3339())
            .bind(serde_json::to_string(&event.metadata)?)
            .execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(workspace)
    }
    async fn daily_model_spend(
        &self,
        user_id: Uuid,
        usage_date: &str,
    ) -> Result<u64, StorageError> {
        if let Some(repository) = &self.mongo_entities {
            return Ok(repository.daily_model_spend(user_id, usage_date).await?);
        }
        let spent: Option<i64> = sqlx::query_scalar(
            "SELECT spent_micros FROM model_daily_spend WHERE user_id = ? AND usage_date = ?",
        )
        .bind(user_id.to_string())
        .bind(usage_date)
        .fetch_optional(&self.pool)
        .await?;
        Ok(spent.unwrap_or(0).max(0) as u64)
    }

    async fn reserve_model_spend(
        &self,
        user_id: Uuid,
        workspace_id: Uuid,
        usage_date: &str,
        amount_micros: u64,
        daily_limit_micros: u64,
    ) -> Result<bool, StorageError> {
        if let Some(repository) = &self.mongo_entities {
            return Ok(repository.reserve_model_spend(
                user_id, workspace_id, usage_date, amount_micros, daily_limit_micros,
            ).await?);
        }
        let Ok(amount) = i64::try_from(amount_micros) else {
            return Ok(false);
        };
        let Ok(limit) = i64::try_from(daily_limit_micros) else {
            return Ok(false);
        };
        let mut tx = self.pool.begin().await?;
        let now = Utc::now().to_rfc3339();

        sqlx::query(
            "INSERT INTO model_daily_spend (user_id, usage_date, spent_micros, updated_at) \
             VALUES (?, ?, 0, ?) ON CONFLICT(user_id, usage_date) DO NOTHING",
        )
        .bind(user_id.to_string())
        .bind(usage_date)
        .bind(&now)
        .execute(&mut *tx)
        .await?;

        let result = sqlx::query(
            "UPDATE model_daily_spend \
             SET spent_micros = spent_micros + ?, updated_at = ? \
             WHERE user_id = ? AND usage_date = ? AND spent_micros + ? <= ?",
        )
        .bind(amount)
        .bind(&now)
        .bind(user_id.to_string())
        .bind(usage_date)
        .bind(amount)
        .bind(limit)
        .execute(&mut *tx)
        .await?;

        if result.rows_affected() == 1 {
            let event = AuditEvent::attributed(
                format!("human:{user_id}"),
                Some(workspace_id),
                "assignment_budget.reserved",
                "daily_model_budget",
                format!("{user_id}:{usage_date}"),
                serde_json::json!({
                    "reserved_micros": amount_micros,
                    "daily_limit_micros": daily_limit_micros
                }),
            );
            sqlx::query(
                "INSERT INTO audit_events \
                 (event_id, workspace_id, actor, event_type, entity_type, entity_id, occurred_at, metadata_json) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(event.event_id.to_string())
            .bind(event.workspace_id.map(|id| id.to_string()))
            .bind(event.actor)
            .bind(event.event_type)
            .bind(event.entity_type)
            .bind(event.entity_id)
            .bind(event.occurred_at.to_rfc3339())
            .bind(serde_json::to_string(&event.metadata)?)
            .execute(&mut *tx)
            .await?;
        }

        tx.commit().await?;
        Ok(result.rows_affected() == 1)
    }

}

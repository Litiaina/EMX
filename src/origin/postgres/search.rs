use super::{Database, Result, accounts::read_actor, query, record_list::pattern, schema};
use crate::{
    api::mx::{calculated, privacy, schema::FieldDefinition},
    middleware::auth::Claims,
};
use serde_json::Value;
use sqlx_core::{row::Row, types::Json};
use std::collections::BTreeMap;

// Match the module read and attachment grants used when opening a result.
const PERMITTED_MODULES: &str = r#"
    WITH permitted_modules AS MATERIALIZED (
        SELECT m.uid, m.name, m.singular_name, m.icon, m.color, m.config,
               ($1 = 0 OR (role.can_attachments AND account.can_attachments)) AS files_allowed
        FROM mx_workspace.modules m
        LEFT JOIN mx_workspace.module_permissions role
            ON role.module_uid = m.uid AND role.access_level = $1
        LEFT JOIN mx_workspace.module_account_permissions account
            ON account.module_uid = m.uid AND account.user_uid = $2
        WHERE m.active AND ($1 = 0 OR (role.can_read AND account.can_read))
    )
"#;

const MATCHES: &str = r#"
    , visible_fields AS MATERIALIZED (
        SELECT * FROM unnest($3::text[], $4::boolean[]) AS field(uid, creator_only)
    ), matched AS MATERIALIZED (
        SELECT r.uid, r.id, r.creator_uid, r.module_uid,
               COALESCE(cell.context, attachment.context) AS context
        FROM mx_workspace.records r
        JOIN permitted_modules m ON m.uid = r.module_uid
        LEFT JOIN LATERAL (
            SELECT left(f.label, 100) || ': ' ||
                   substring(v.value #>> '{}' FROM greatest(
                       strpos(lower(v.value #>> '{}'), lower($7)) - 36, 1
                   ) FOR 160) AS context
            FROM mx_workspace.record_values v
            JOIN mx_workspace.fields f ON f.uid = v.field_uid
            JOIN visible_fields vf ON vf.uid = f.uid
            WHERE v.record_uid = r.uid
              AND f.active AND f.searchable
              AND f.field_type <> 'attachments'
              AND (NOT vf.creator_only OR r.creator_uid = $2)
              AND jsonb_typeof(v.value) <> 'array'
              AND (v.value #>> '{}') ILIKE $5 ESCAPE '!'
            ORDER BY f.position, f.uid
            LIMIT 1
        ) cell ON true
        LEFT JOIN LATERAL (
            SELECT 'File: ' || rf.file_name AS context
            FROM mx_workspace.record_files rf
            JOIN mx_origin.objects o ON o.uid = rf.object_uid AND o.state = 'ready'
            JOIN visible_fields vf ON vf.uid = rf.field_uid
            WHERE cell.context IS NULL AND m.files_allowed
              AND rf.record_uid = r.uid AND rf.deleted_at IS NULL
              AND (NOT vf.creator_only OR r.creator_uid = $2)
              AND rf.file_name ILIKE $5 ESCAPE '!'
            ORDER BY rf.created_at, rf.uid
            LIMIT 1
        ) attachment ON true
        WHERE r.deleted_at IS NULL
          AND ($1 = 0 OR coalesce(m.config->>'record_visibility', 'module') = 'module'
                      OR r.creator_uid = $2)
          AND (cell.context IS NOT NULL OR attachment.context IS NOT NULL)
        ORDER BY r.id DESC
        LIMIT $6
    )
    SELECT jsonb_build_object(
        'uid', r.uid, 'module_uid', m.uid, 'module_name', m.name,
        'singular_name', m.singular_name, 'icon', m.icon, 'color', m.color,
        'label', coalesce(title.label, m.singular_name || ' #' || r.id),
        'context', r.context
    ) AS result
    FROM matched r
    JOIN permitted_modules m ON m.uid = r.module_uid
    LEFT JOIN LATERAL (
        SELECT left(CASE WHEN jsonb_typeof(v.value) = 'boolean'
                         THEN CASE WHEN v.value = 'true'::jsonb THEN 'Yes' ELSE 'No' END
                         ELSE v.value #>> '{}' END, 200) AS label
        FROM mx_workspace.record_values v
        JOIN mx_workspace.fields f ON f.uid = v.field_uid
        JOIN visible_fields vf ON vf.uid = f.uid
        WHERE v.record_uid = r.uid AND f.active AND f.field_type <> 'attachments'
          AND (NOT vf.creator_only OR r.creator_uid = $2)
          AND jsonb_typeof(v.value) <> 'array' AND btrim(v.value #>> '{}') <> ''
        ORDER BY f.position, f.uid
        LIMIT 1
    ) title ON true
    ORDER BY r.id DESC
"#;

impl Database {
    pub(crate) async fn workspace_search(
        &self,
        claims: &Claims,
        term: &str,
        limit: usize,
    ) -> Result<Vec<Value>> {
        self.require_ready()?;
        let term: String = term.trim().chars().take(200).collect();
        if term.chars().count() < 2 {
            return Ok(Vec::new());
        }

        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        query("SET LOCAL statement_timeout = '3s'")
            .execute(&mut *tx)
            .await?;
        read_actor(&mut tx, claims).await?;

        let definitions = [
            PERMITTED_MODULES,
            "SELECT f.* FROM mx_workspace.fields f JOIN permitted_modules m ON m.uid = f.module_uid",
        ]
        .concat();
        let mut modules = BTreeMap::<String, Vec<FieldDefinition>>::new();
        for row in query(&definitions)
            .bind(claims.access_level)
            .bind(&claims.uid)
            .fetch_all(&mut *tx)
            .await?
        {
            modules
                .entry(row.try_get("module_uid")?)
                .or_default()
                .push(schema::field(row)?);
        }

        let mut fields = Vec::new();
        let mut creator_only = Vec::new();
        for definitions in modules.values() {
            // Archived inputs still determine whether a formula may be revealed.
            let hidden = privacy::restricted(definitions, true, claims.access_level);
            let hidden_for_others = privacy::restricted(definitions, false, claims.access_level);
            for field in definitions {
                let searchable_kind = field.active
                    && !matches!(
                        field.field_type.as_str(),
                        "relationship" | "lookup" | "rollup"
                    )
                    && !calculated::live(field, definitions);
                if (searchable_kind || field.field_type == "attachments")
                    && !hidden.contains(&field.key)
                {
                    fields.push(field.uid.as_str());
                    creator_only.push(hidden_for_others.contains(&field.key));
                }
            }
        }
        if fields.is_empty() {
            tx.commit().await?;
            return Ok(Vec::new());
        }

        let statement = [PERMITTED_MODULES, MATCHES].concat();
        let rows = query(&statement)
            .bind(claims.access_level)
            .bind(&claims.uid)
            .bind(&fields[..])
            .bind(&creator_only[..])
            .bind(pattern(&term, "contains"))
            .bind(limit.clamp(1, 50) as i64)
            .bind(&term)
            .fetch_all(&mut *tx)
            .await?;
        tx.commit().await?;
        rows.into_iter()
            .map(|row| Ok(row.try_get::<Json<Value>, _>("result")?.0))
            .collect()
    }
}

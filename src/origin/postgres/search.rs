use super::{Database, Result, accounts::read_actor, query, schema};
use crate::{
    api::mx::{calculated, privacy, schema::FieldDefinition},
    middleware::auth::Claims,
};
use serde_json::{Value, json};
use sqlx_core::{query_builder::QueryBuilder, row::Row, transaction::Transaction, types::Json};
use sqlx_postgres::Postgres;
use std::collections::BTreeMap;

const PERMITTED_MODULES: &str = r#"
    , permitted_modules AS MATERIALIZED (
        SELECT m.uid, m.name, m.singular_name, m.icon, m.color, m.config,
               (actor.level = 0 OR (role.can_attachments AND account.can_attachments)) AS files_allowed
        FROM search_actor actor
        JOIN mx_workspace.modules m ON m.active
        LEFT JOIN mx_workspace.module_permissions role
            ON role.module_uid = m.uid AND role.access_level = actor.level
        LEFT JOIN mx_workspace.module_account_permissions account
            ON account.module_uid = m.uid AND account.user_uid = actor.uid
        WHERE actor.level = 0 OR (role.can_read AND account.can_read)
    )
"#;

const FIELD_DEFINITIONS: &str = r#"
    SELECT f.* FROM mx_workspace.fields f
    JOIN permitted_modules m ON m.uid = f.module_uid
    CROSS JOIN search_actor actor
    WHERE actor.module_uid IS NULL OR f.module_uid = actor.module_uid OR f.module_uid IN (
        SELECT source.config->>'target_module_uid' FROM mx_workspace.fields source
        WHERE source.module_uid = actor.module_uid AND source.active AND source.field_type = 'relationship'
    )
"#;

fn append_matches(q: &mut QueryBuilder<'_, Postgres>, anchor: bool, narrowed: bool) {
    let (cells, matches, terms) = if anchor {
        ("anchor_cells", "anchor_matches", "anchor_term")
    } else {
        ("matching_cells", "matches", "terms")
    };
    let (records, values) = if narrowed {
        ("candidate_records", "candidate_values")
    } else {
        ("searchable_records", "mx_workspace.record_values")
    };
    q.push(format!(r#"
    , {cells} AS MATERIALIZED (
        SELECT v.record_uid, v.field_uid, term.id, v.value #>> '{{}}' AS value
        FROM {terms} term
        JOIN {values} v ON (v.value #>> '{{}}') ILIKE term.pattern ESCAPE '!'
        JOIN visible_fields vf ON vf.uid = v.field_uid
        JOIN mx_workspace.fields f ON f.uid = vf.uid AND f.searchable
        WHERE jsonb_typeof(v.value) <> 'array'

        UNION ALL

        SELECT v.record_uid, v.field_uid, term.id, option.value->>'label'
        FROM mx_workspace.fields f
        JOIN visible_fields vf ON vf.uid = f.uid
        CROSS JOIN LATERAL jsonb_array_elements(coalesce(f.config->'option_details', '[]')) option
        JOIN {terms} term ON option.value->>'label' ILIKE term.pattern ESCAPE '!'
        JOIN {values} v ON v.field_uid = f.uid
            AND lower(v.value #>> '{{}}') = lower(option.value->>'value')
        WHERE f.searchable AND f.field_type = 'select'
    ), {matches} AS (
        SELECT r.uid, cell.id AS term_id, f.position, f.label, cell.value
        FROM {cells} cell
        JOIN visible_fields vf ON vf.uid = cell.field_uid
        JOIN mx_workspace.fields f ON f.uid = cell.field_uid
        JOIN {records} r ON r.uid = cell.record_uid
        CROSS JOIN search_actor actor
        WHERE (NOT vf.creator_only OR r.creator_uid = actor.uid)
          AND f.field_type NOT IN ('attachments', 'relationship')

        UNION ALL

        SELECT r.uid, cell.id AS term_id, f.position, f.label, cell.value
        FROM {cells} cell
        JOIN mx_workspace.records target ON target.uid = cell.record_uid AND target.deleted_at IS NULL
        JOIN permitted_modules target_module ON target_module.uid = target.module_uid
        JOIN mx_workspace.fields label_field ON label_field.uid = cell.field_uid
        JOIN visible_fields label_scope ON label_scope.uid = label_field.uid
        JOIN mx_workspace.record_links link ON link.target_uid = target.uid
        JOIN mx_workspace.fields f ON f.uid = link.field_uid AND f.field_type = 'relationship'
            AND f.config->>'target_module_uid' = target.module_uid
            AND f.config->>'label_field' = label_field.key
        JOIN visible_fields vf ON vf.uid = f.uid
        JOIN {records} r ON r.uid = link.source_uid
        CROSS JOIN search_actor actor
        WHERE (NOT vf.creator_only OR r.creator_uid = actor.uid)
          AND (actor.level = 0 OR coalesce(target_module.config->>'record_visibility', 'module') = 'module'
                               OR target.creator_uid = actor.uid)
          AND (NOT label_scope.creator_only OR target.creator_uid = actor.uid)

        UNION ALL

        SELECT r.uid, term.id AS term_id, f.position, 'File', rf.file_name
        FROM {terms} term
        JOIN mx_workspace.record_files rf ON rf.file_name ILIKE term.pattern ESCAPE '!'
        JOIN mx_origin.objects o ON o.uid = rf.object_uid AND o.state = 'ready'
        JOIN {records} r ON r.uid = rf.record_uid AND r.files_allowed
        JOIN mx_workspace.fields f ON f.uid = rf.field_uid
        JOIN visible_fields vf ON vf.uid = f.uid
        CROSS JOIN search_actor actor
        WHERE rf.deleted_at IS NULL AND (NOT vf.creator_only OR r.creator_uid = actor.uid)
    )
"#));
}

const CANDIDATES: &str = r#"
    , search_candidates AS MATERIALIZED (
        SELECT DISTINCT uid FROM anchor_matches
    ), candidate_records AS MATERIALIZED (
        SELECT r.* FROM searchable_records r JOIN search_candidates c ON c.uid = r.uid
    ), candidate_value_records AS (
        SELECT uid FROM search_candidates
        UNION
        SELECT link.target_uid FROM search_candidates c
        JOIN mx_workspace.record_links link ON link.source_uid = c.uid
    ), candidate_values AS MATERIALIZED (
        SELECT v.record_uid, v.field_uid, v.value
        FROM candidate_value_records c
        JOIN mx_workspace.record_values v ON v.record_uid = c.uid
    )
"#;

const RANKED_MATCHES: &str = r#"
    , ranked_matches AS (
        SELECT matches.*, CASE WHEN lower(value) = lower(actor.phrase) THEN 0
                               WHEN starts_with(lower(value), lower(actor.phrase)) THEN 1
                               WHEN strpos(lower(value), lower(actor.phrase)) > 0 THEN 2
                               ELSE 3 END AS rank
        FROM matches CROSS JOIN search_actor actor
    ), record_hits AS (
        SELECT uid, min(rank) AS rank
        FROM ranked_matches GROUP BY uid
        HAVING count(DISTINCT term_id) = (SELECT count(*) FROM terms)
    )
"#;

const GLOBAL_RECORDS: &str = r#"
    , selected AS MATERIALIZED (
        SELECT r.uid, r.id, r.creator_uid, r.module_uid, hit.rank
        FROM record_hits hit JOIN searchable_records r ON r.uid = hit.uid
        ORDER BY hit.rank, r.id DESC
        LIMIT
"#;

const GLOBAL_DETAILS: &str = r#"
    )
    SELECT jsonb_build_object(
        'uid', r.uid, 'module_uid', m.uid, 'module_name', m.name,
        'singular_name', m.singular_name, 'icon', m.icon, 'color', m.color,
        'label', coalesce(title.label, m.singular_name || ' #' || r.id),
        'context', context.label || ': ' ||
            substring(context.value FROM greatest(
                strpos(lower(context.value), lower(context.query)) - 36, 1
            ) FOR 160)
    ) AS result
    FROM selected r
    JOIN permitted_modules m ON m.uid = r.module_uid
    CROSS JOIN search_actor actor
    JOIN LATERAL (
        SELECT hit.label, hit.value, term.query
        FROM ranked_matches hit JOIN terms term ON term.id = hit.term_id
        WHERE hit.uid = r.uid
        ORDER BY hit.rank, hit.position, hit.term_id, hit.value
        LIMIT 1
    ) context ON true
    LEFT JOIN LATERAL (
        SELECT left(CASE WHEN jsonb_typeof(v.value) = 'boolean'
                         THEN CASE WHEN v.value = 'true'::jsonb THEN 'Yes' ELSE 'No' END
                         ELSE v.value #>> '{}' END, 200) AS label
        FROM mx_workspace.record_values v
        JOIN mx_workspace.fields f ON f.uid = v.field_uid
        JOIN visible_fields vf ON vf.uid = f.uid
        WHERE v.record_uid = r.uid AND f.field_type NOT IN ('attachments', 'relationship')
          AND (NOT vf.creator_only OR r.creator_uid = actor.uid)
          AND jsonb_typeof(v.value) <> 'array' AND btrim(v.value #>> '{}') <> ''
        ORDER BY f.position, f.uid
        LIMIT 1
    ) title ON true
    ORDER BY r.rank, r.id DESC
"#;

pub(super) fn pattern(s: &str, mode: &str) -> String {
    let v = s.replace('!', "!!").replace('%', "!%").replace('_', "!_");
    match mode {
        "exact" => v,
        "prefix" => format!("{v}%"),
        _ => format!("%{v}%"),
    }
}

fn actor_query(claims: &Claims, module: Option<&str>) -> QueryBuilder<'static, Postgres> {
    let mut q = QueryBuilder::new("WITH search_actor AS (SELECT ");
    q.push_bind(claims.access_level)
        .push("::bigint AS level, ")
        .push_bind(claims.uid.clone())
        .push("::text AS uid, ")
        .push_bind(module.map(str::to_owned))
        .push("::text AS module_uid, ");
    q
}

/// Field authority includes archived formula inputs and is captured in the
/// same repeatable-read transaction as the results.
pub(super) struct SearchScope {
    fields: Vec<String>,
    creator_only: Vec<bool>,
    phrase: String,
    terms: Vec<String>,
    patterns: Vec<String>,
}
impl SearchScope {
    pub(super) async fn load(
        tx: &mut Transaction<'_, Postgres>,
        claims: &Claims,
        module: Option<&str>,
        phrase: &str,
        mode: &str,
    ) -> Result<Self> {
        let mut q = actor_query(claims, module);
        let rows = q
            .push("''::text AS phrase)")
            .push(PERMITTED_MODULES)
            .push(FIELD_DEFINITIONS)
            .build()
            .fetch_all(&mut **tx)
            .await?;
        let mut modules = BTreeMap::<String, Vec<FieldDefinition>>::new();
        for row in rows {
            modules
                .entry(row.try_get("module_uid")?)
                .or_default()
                .push(schema::field(row)?);
        }
        let phrase: String = phrase.trim().chars().take(200).collect();
        let terms: Vec<String> = if mode == "contains" && phrase.split_whitespace().count() <= 8 {
            phrase.split_whitespace().map(str::to_owned).collect()
        } else {
            vec![phrase.clone()]
        };
        let patterns = terms.iter().map(|term| pattern(term, mode)).collect();
        let mut scope = Self {
            fields: Vec::new(),
            creator_only: Vec::new(),
            phrase,
            terms,
            patterns,
        };
        for definitions in modules.values() {
            let hidden = privacy::restricted(definitions, true, claims.access_level);
            let hidden_for_others = privacy::restricted(definitions, false, claims.access_level);
            for field in definitions {
                if field.active
                    && !hidden.contains(&field.key)
                    && !calculated::live(field, definitions)
                {
                    scope.fields.push(field.uid.clone());
                    scope
                        .creator_only
                        .push(hidden_for_others.contains(&field.key));
                }
            }
        }
        Ok(scope)
    }

    pub(super) fn query(
        &self,
        claims: &Claims,
        module: Option<&str>,
    ) -> QueryBuilder<'static, Postgres> {
        let mut q = actor_query(claims, module);
        q.push_bind(self.phrase.clone())
            .push("::text AS phrase)")
            .push(PERMITTED_MODULES)
            .push(", visible_fields AS MATERIALIZED (SELECT * FROM unnest(")
            .push_bind(self.fields.clone())
            .push("::text[],")
            .push_bind(self.creator_only.clone())
            .push("::boolean[]) AS field(uid, creator_only)), terms AS MATERIALIZED (SELECT * FROM unnest(")
            .push_bind(self.terms.clone())
            .push("::text[],")
            .push_bind(self.patterns.clone())
            .push("::text[]) WITH ORDINALITY AS term(query, pattern, id)), searchable_records AS NOT MATERIALIZED (SELECT r.*, m.files_allowed FROM mx_workspace.records r JOIN permitted_modules m ON m.uid=r.module_uid CROSS JOIN search_actor actor WHERE r.deleted_at IS NULL AND (actor.level=0 OR coalesce(m.config->>'record_visibility','module')='module' OR r.creator_uid=actor.uid)");
        if let Some(uid) = module {
            q.push(" AND r.module_uid=").push_bind(uid.to_owned());
        }
        q.push(")");
        if self.terms.len() > 1 {
            // Prefer an ID/date-like or longer word to seed the candidates.
            // Every other word still has to match a visible value on that record.
            let anchor = self
                .terms
                .iter()
                .enumerate()
                .max_by_key(|(_, word)| (word.chars().any(char::is_numeric), word.chars().count()))
                .map(|(index, _)| index + 1)
                .unwrap_or(1);
            q.push(", anchor_term AS (SELECT * FROM terms WHERE id=")
                .push_bind(anchor as i64)
                .push(")");
            append_matches(&mut q, true, false);
            q.push(CANDIDATES);
        }
        append_matches(&mut q, false, self.terms.len() > 1);
        q.push(RANKED_MATCHES);
        q
    }
}

impl Database {
    pub(crate) async fn workspace_search(
        &self,
        claims: &Claims,
        term: &str,
        limit: usize,
    ) -> Result<Value> {
        let term: String = term.trim().chars().take(200).collect();
        self.require_ready()?;
        if term.chars().count() < 2 {
            return Ok(json!({"modules": [], "results": []}));
        }
        let mut tx = self.search_transaction(claims).await?;
        let (modules, results) = search_records_and_modules(
            &mut tx,
            claims,
            &term,
            [limit.min(8), limit.min(50)],
            0,
            WorkspaceSearchScope::All,
        )
        .await?;
        tx.commit().await?;
        Ok(json!({"modules": modules, "results": results}))
    }

    async fn search_transaction(&self, claims: &Claims) -> Result<Transaction<'static, Postgres>> {
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        query("SET LOCAL statement_timeout = '3s'")
            .execute(&mut *tx)
            .await?;
        read_actor(&mut tx, claims).await?;
        Ok(tx)
    }
}

async fn search_records_and_modules(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    term: &str,
    [module_limit, record_limit]: [usize; 2],
    offset: usize,
    scope: WorkspaceSearchScope,
) -> Result<(Vec<Value>, Vec<Value>)> {
    let modules = if !matches!(scope, WorkspaceSearchScope::Records) {
        let mut modules_query = actor_query(claims, None);
        modules_query
            .push_bind(term.to_owned())
            .push("::text AS phrase)")
            .push(PERMITTED_MODULES)
            .push("SELECT jsonb_build_object('uid', m.uid, 'name', m.name, 'icon', m.icon, 'color', m.color) AS result FROM permitted_modules m CROSS JOIN search_actor actor WHERE m.name ILIKE ")
            .push_bind(pattern(term, "contains"))
            .push(" ESCAPE '!' ORDER BY (lower(m.name) = lower(actor.phrase)) DESC, starts_with(lower(m.name), lower(actor.phrase)) DESC, lower(m.name), m.uid LIMIT ")
            .push_bind(module_limit.clamp(1, 51) as i64)
                .push(" OFFSET ")
                .push_bind(offset as i64);
        search_values(modules_query.build().fetch_all(&mut **tx).await?)?
    } else {
        vec![]
    };
    let results = if !matches!(scope, WorkspaceSearchScope::Modules) {
        let scope = SearchScope::load(tx, claims, None, term, "contains").await?;
        let mut records_query = scope.query(claims, None);
        records_query
            .push(GLOBAL_RECORDS)
            .push_bind(record_limit.clamp(1, 51) as i64)
            .push(" OFFSET ")
            .push_bind(offset as i64)
            .push(GLOBAL_DETAILS);
        search_values(records_query.build().fetch_all(&mut **tx).await?)?
    } else {
        vec![]
    };
    Ok((modules, results))
}

#[derive(Clone, Copy, Default, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum WorkspaceSearchScope {
    #[default]
    All,
    Modules,
    Records,
    Files,
    Messages,
}

impl Database {
    pub(crate) async fn search_workspace(
        &self,
        claims: &Claims,
        term: &str,
        limit: usize,
        offset: usize,
        scope: WorkspaceSearchScope,
    ) -> Result<Value> {
        use WorkspaceSearchScope::{All, Files, Messages, Modules, Records};
        self.require_ready()?;
        let term: String = term.trim().chars().take(200).collect();
        let offset = if matches!(scope, All) {
            0
        } else {
            offset.min(100_000)
        };
        let mut result = json!({
            "modules": [], "results": [], "files": [], "messages": [],
            "content_search": super::file_index::capabilities(),
        });
        if term.chars().count() < 2 {
            return Ok(result);
        }
        let mut tx = self.search_transaction(claims).await?;
        if matches!(scope, All | Modules | Records) {
            let (modules, records) =
                search_records_and_modules(&mut tx, claims, &term, [limit; 2], offset, scope)
                    .await?;
            result["modules"] = json!(modules);
            result["results"] = json!(records);
        }
        let name_pattern = pattern(&term, "contains");
        let limit = limit.clamp(1, 51) as i64;

        if matches!(scope, All | Files) {
            let sql = format!(
                r#"
                WITH request AS (SELECT plainto_tsquery('simple', $4) AS terms),
                matching_sections AS (
                    SELECT DISTINCT ON (s.object_uid) s.object_uid,s.position,s.label,
                        ts_rank_cd(s.tokens,request.terms) AS relevance
                    FROM mx_workspace.file_search_sections s CROSS JOIN request
                    WHERE s.tokens @@ request.terms
                    ORDER BY s.object_uid,relevance DESC,s.position
                ), candidates AS (
                    SELECT b.*, NULL::integer AS position,NULL::text AS label,NULL::real AS relevance
                    FROM mx_workspace.browser_files b
                    WHERE b.current_version AND b.source IN ('records','collaboration')
                      AND b.file_name ILIKE $5 ESCAPE '!'
                    UNION ALL
                    SELECT b.*,NULL::integer,NULL::text,NULL::real
                    FROM mx_workspace.drive_items item
                    JOIN mx_workspace.browser_files b ON b.drive_uid=item.uid AND b.current_version
                    WHERE item.name ILIKE $5 ESCAPE '!' AND item.trashed_at IS NULL
                    UNION ALL
                    SELECT b.*,hit.position,hit.label,hit.relevance
                    FROM matching_sections hit JOIN mx_workspace.browser_files b ON b.object_uid=hit.object_uid
                    WHERE b.current_version AND b.source IN ('records','drive','collaboration')
                ), visible AS (
                    SELECT DISTINCT ON (b.id) b.id,b.source,b.resource_uid,coalesce(item.name,b.file_name) AS file_name,
                        b.file_name AS original_file_name,b.mime_type,b.created_at,b.object_uid,
                        b.module_uid,b.record_uid,b.channel_uid,b.drive_uid,b.position,b.label,b.relevance,
                        CASE WHEN lower(coalesce(item.name,b.file_name))=lower($4) THEN 0
                             WHEN coalesce(item.name,b.file_name) ILIKE $5 ESCAPE '!' THEN 1 ELSE 2 END AS rank
                    FROM candidates b
                    LEFT JOIN mx_workspace.drive_items item ON item.uid=b.drive_uid
                    WHERE {} AND (b.source<>'collaboration' OR EXISTS(
                        SELECT FROM mx_workspace.channels channel WHERE channel.uid=b.channel_uid AND channel.archived_at IS NULL
                    ))
                    ORDER BY b.id,b.relevance DESC NULLS LAST
                ), authorized AS MATERIALIZED (
                    SELECT * FROM visible
                    ORDER BY rank,relevance DESC NULLS LAST,created_at DESC,id LIMIT $6 OFFSET $7
                )
                SELECT jsonb_build_object(
                    'uid', a.id, 'file_uid', a.resource_uid, 'source', a.source,
                    'file_name', a.file_name, 'original_file_name', a.original_file_name, 'mime_type', a.mime_type,
                    'module_uid',a.module_uid,'record_uid',a.record_uid,'channel_uid',a.channel_uid,
                    'drive_uid',a.drive_uid,'message_uid',f.message_uid,
                    'location',coalesce(m.name,c.name,'EMX Drive'),'section',a.label,
                    'context',left(ts_headline('simple',s.body,request.terms,
                        'StartSel=“, StopSel=”, MaxFragments=1, MinWords=10, MaxWords=24'),280)
                ) AS result
                FROM authorized a CROSS JOIN request
                LEFT JOIN mx_workspace.file_search_sections s ON s.object_uid=a.object_uid AND s.position=a.position
                LEFT JOIN mx_workspace.modules m ON m.uid=a.module_uid
                LEFT JOIN mx_workspace.channels c ON c.uid=a.channel_uid
                LEFT JOIN mx_workspace.message_files f ON a.source='collaboration' AND f.uid=a.resource_uid
                ORDER BY a.rank,a.relevance DESC NULLS LAST,a.created_at DESC,a.id
            "#,
                super::file_browser::SCOPE
            );
            let rows = query(&sql)
                .bind(&claims.uid)
                .bind(claims.access_level)
                .bind("accessible")
                .bind(&term)
                .bind(&name_pattern)
                .bind(limit)
                .bind(offset as i64)
                .fetch_all(&mut *tx)
                .await?;
            result["files"] = json!(search_values(rows)?);
        }
        if matches!(scope, All | Messages) {
            let rows = query(r#"
                SELECT jsonb_build_object(
                    'uid',m.uid,'channel_uid',c.uid,'channel_name',c.name,'sender_name',u.name,
                    'context',substring(m.body FROM greatest(strpos(lower(m.body),lower($2))-60,1) FOR 240)
                ) AS result
                FROM mx_workspace.messages m
                JOIN mx_workspace.channel_members member ON member.channel_uid=m.channel_uid AND member.user_uid=$1
                JOIN mx_workspace.channels c ON c.uid=m.channel_uid
                JOIN mx_workspace.users u ON u.uid=m.sender_uid
                WHERE c.archived_at IS NULL AND m.deleted_at IS NULL AND m.event_kind IS NULL AND m.body ILIKE $3 ESCAPE '!'
                ORDER BY (lower(m.body)=lower($2)) DESC,m.created_at DESC,m.uid LIMIT $4 OFFSET $5
            "#)
                .bind(&claims.uid)
                .bind(&term)
                .bind(&name_pattern)
                .bind(limit)
                .bind(offset as i64)
                .fetch_all(&mut *tx)
                .await?;
            result["messages"] = json!(search_values(rows)?);
        }
        tx.commit().await?;
        Ok(result)
    }
}

fn search_values(rows: Vec<sqlx_postgres::PgRow>) -> Result<Vec<Value>> {
    rows.into_iter()
        .map(|row| Ok(row.try_get::<Json<Value>, _>("result")?.0))
        .collect()
}

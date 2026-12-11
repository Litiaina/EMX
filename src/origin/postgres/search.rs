use super::{Database, Result, accounts::read_actor, query, schema};
use crate::{
    api::mx::{calculated, privacy, schema::FieldDefinition},
    middleware::auth::Claims,
};
use serde_json::{Value, json};
use sqlx_core::{
    acquire::Acquire, query_builder::QueryBuilder, row::Row, transaction::Transaction, types::Json,
};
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

const VISIBLE_RELATIONSHIPS: &str = r#"
    , visible_relationships AS MATERIALIZED (
        SELECT source.uid, source.position, source.label, source.creator_only,
               target.uid AS label_uid, target.creator_only AS label_creator_only,
               target.module_uid AS target_module_uid
        FROM visible_fields source
        JOIN visible_fields target ON source.config->>'target_module_uid' = target.module_uid
                                  AND source.config->>'label_field' = target.key
        WHERE source.field_type = 'relationship' AND target.searchable
    )
"#;

fn append_matches(q: &mut QueryBuilder<'_, Postgres>, anchor: bool, narrowed: bool, folded: bool) {
    let (cells, matches, terms) = if anchor {
        ("anchor_cells", "anchor_matches", "anchor_term")
    } else if narrowed {
        ("candidate_cells", "candidate_matches", "remaining_terms")
    } else {
        ("matching_cells", "matches", "terms")
    };
    let values = if narrowed {
        "candidate_values"
    } else {
        "mx_workspace.record_values"
    };
    let value = r#"v.value #>> '{}'"#;
    let file = "rf.file_name";
    let label = "option.value->>'label'";
    let value_match = record_search_expression(value, folded);
    let file_match = record_search_expression(file, folded);
    let label_match = record_search_expression(label, folded);
    q.push(format!(r#"
    , {cells} AS MATERIALIZED (
        SELECT v.record_uid, v.field_uid, term.id, {value} AS value
        FROM {terms} term
        JOIN {values} v ON {value_match}
        JOIN visible_fields f ON f.uid = v.field_uid AND f.searchable
        WHERE jsonb_typeof(v.value) <> 'array'

        UNION ALL

        SELECT v.record_uid, v.field_uid, term.id, option.value->>'label'
        FROM visible_fields f
        CROSS JOIN LATERAL jsonb_array_elements(CASE WHEN jsonb_typeof(f.config->'option_details') = 'array'
            THEN f.config->'option_details' ELSE '[]' END) option
        JOIN {terms} term ON {label_match}
        JOIN {values} v ON v.field_uid = f.uid
            AND lower(v.value #>> '{{}}') = lower(option.value->>'value')
        WHERE f.searchable AND f.field_type = 'select'
    ), {matches} AS (
        SELECT r.uid, r.id AS record_id, cell.id AS term_id, f.position, f.label, cell.value
        FROM {cells} cell
        JOIN visible_fields f ON f.uid = cell.field_uid
        JOIN searchable_records r ON r.uid = cell.record_uid
        CROSS JOIN search_actor actor
        WHERE (NOT f.creator_only OR r.creator_uid = actor.uid)
          AND f.field_type NOT IN ('attachments', 'relationship')

        UNION ALL

        SELECT r.uid, r.id AS record_id, cell.id AS term_id, f.position, f.label, cell.value
        FROM {cells} cell
        JOIN visible_relationships f ON f.label_uid = cell.field_uid
        JOIN mx_workspace.record_links link ON link.target_uid = cell.record_uid AND link.field_uid = f.uid
        JOIN mx_workspace.records target ON target.uid = link.target_uid
            AND target.module_uid = f.target_module_uid AND target.deleted_at IS NULL
        JOIN permitted_modules target_module ON target_module.uid = target.module_uid
        JOIN searchable_records r ON r.uid = link.source_uid
        CROSS JOIN search_actor actor
        WHERE (NOT f.creator_only OR r.creator_uid = actor.uid)
          AND (actor.level = 0 OR coalesce(target_module.config->>'record_visibility', 'module') = 'module'
                               OR target.creator_uid = actor.uid)
          AND (NOT f.label_creator_only OR target.creator_uid = actor.uid)

        UNION ALL

        SELECT r.uid, r.id AS record_id, term.id AS term_id, f.position, 'File', rf.file_name
        FROM {terms} term
        JOIN mx_workspace.record_files rf ON {file_match}
        JOIN mx_origin.objects o ON o.uid = rf.object_uid AND o.state = 'ready'
        JOIN searchable_records r ON r.uid = rf.record_uid AND r.files_allowed
        JOIN visible_fields f ON f.uid = rf.field_uid
        CROSS JOIN search_actor actor
        WHERE rf.deleted_at IS NULL AND (NOT f.creator_only OR r.creator_uid = actor.uid)
    )
"#));
}

fn record_search_expression(value: &str, folded: bool) -> String {
    if folded {
        format!("mx_workspace.search_key({value}) LIKE term.pattern ESCAPE '!'")
    } else {
        format!("({value}) ILIKE term.pattern ESCAPE '!'")
    }
}

const CANDIDATES: &str = r#"
    , search_candidates AS MATERIALIZED (
        SELECT DISTINCT uid FROM anchor_matches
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

const SCOPED_HITS: &str = r#"
    , record_hits AS (
        SELECT uid FROM matches GROUP BY uid
        HAVING count(DISTINCT term_id) = (SELECT count(*) FROM terms)
    )
"#;

const RANKED_MATCHES: &str = r#"
    , ranked_matches AS (
        SELECT matches.*, CASE WHEN key = actor.phrase THEN 0
                               WHEN starts_with(key, actor.phrase) THEN 1
                               WHEN strpos(key, actor.phrase) > 0 THEN 2
                               ELSE 3 END AS rank, key,
               term.identifier_pattern IS NOT NULL AND key ~ term.identifier_pattern AS whole_identifier
        FROM matches JOIN terms term ON term.id = matches.term_id
        CROSS JOIN search_actor actor
        CROSS JOIN LATERAL (SELECT mx_workspace.search_key(value) AS key) normalized
    ), record_hits AS (
        SELECT uid, max(record_id) AS id, min(rank) AS rank,
               count(DISTINCT term_id) FILTER (WHERE whole_identifier) AS identifiers
        FROM ranked_matches GROUP BY uid
        HAVING count(DISTINCT term_id) = (SELECT count(*) FROM terms)
    )
"#;

const GLOBAL_RECORDS: &str = r#"
    , selected AS MATERIALIZED (
        SELECT uid, id, rank, identifiers FROM record_hits
        ORDER BY identifiers DESC, rank, id DESC
        LIMIT
"#;

const GLOBAL_DETAILS: &str = r#"
    ), excerpts AS (
        SELECT DISTINCT ON (hit.uid) hit.uid, hit.label, hit.value, term.query, hit.key
        FROM ranked_matches hit
        JOIN terms term ON term.id = hit.term_id
        WHERE hit.uid = ANY(ARRAY(SELECT uid FROM selected))
        ORDER BY hit.uid, hit.rank, hit.whole_identifier DESC, hit.position, hit.term_id, hit.value
    )
    SELECT jsonb_build_object(
        'uid', r.uid, 'module_uid', m.uid, 'module_name', m.name,
        'singular_name', m.singular_name, 'icon', m.icon, 'color', m.color,
        'label', coalesce(title.label, m.singular_name || ' #' || r.id),
        'context', context.label || ': ' ||
            substring(context.value FROM greatest(
                strpos(context.key, context.query) - 36, 1
            ) FOR 160)
    ) AS result
    FROM selected r
    JOIN mx_workspace.records record ON record.uid = r.uid
    JOIN permitted_modules m ON m.uid = record.module_uid
    CROSS JOIN search_actor actor
    JOIN excerpts context ON context.uid = r.uid
    LEFT JOIN LATERAL (
        SELECT left(CASE WHEN jsonb_typeof(v.value) = 'boolean'
                         THEN CASE WHEN v.value = 'true'::jsonb THEN 'Yes' ELSE 'No' END
                         ELSE v.value #>> '{}' END, 200) AS label
        FROM mx_workspace.record_values v
        JOIN visible_fields f ON f.uid = v.field_uid
        WHERE v.record_uid = r.uid AND f.field_type NOT IN ('attachments', 'relationship')
          AND (NOT f.creator_only OR record.creator_uid = actor.uid)
          AND jsonb_typeof(v.value) <> 'array' AND btrim(v.value #>> '{}') <> ''
        ORDER BY f.position, f.uid
        LIMIT 1
    ) title ON true
    ORDER BY r.identifiers DESC, r.rank, r.id DESC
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

fn anchor_index(terms: &[String]) -> usize {
    terms
        .iter()
        .enumerate()
        .max_by_key(|(_, word)| {
            let indexed_length = word.chars().filter(|c| c.is_alphanumeric()).count();
            (
                indexed_length >= 3,
                indexed_length >= 3 && word.chars().any(char::is_numeric),
                indexed_length,
            )
        })
        .map_or(0, |(index, _)| index)
}

#[derive(Clone)]
struct SearchText {
    phrase: String,
    terms: Vec<String>,
    patterns: Vec<String>,
}

impl SearchText {
    async fn load(tx: &mut Transaction<'_, Postgres>, term: &str) -> Result<Self> {
        let folded: String = query("SELECT mx_workspace.search_key($1)")
            .bind(term)
            .fetch_one(&mut **tx)
            .await?
            .try_get(0)?;
        let mut terms = Vec::new();
        for word in folded.split_whitespace() {
            if !terms.iter().any(|term| term == word) {
                terms.push(word.to_owned());
            }
        }
        let phrase = folded.split_whitespace().collect::<Vec<_>>().join(" ");
        if terms.len() > 16 {
            terms = vec![phrase.clone()];
        }
        let patterns = terms.iter().map(|word| pattern(word, "contains")).collect();
        Ok(Self {
            phrase,
            terms,
            patterns,
        })
    }

    fn anchor_pattern(&self) -> &str {
        &self.patterns[anchor_index(&self.terms)]
    }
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
        let phrase: String = phrase.trim().chars().take(200).collect();
        let terms: Vec<String> = if mode == "contains" && phrase.split_whitespace().count() <= 8 {
            phrase.split_whitespace().map(str::to_owned).collect()
        } else {
            vec![phrase.clone()]
        };
        let patterns = terms.iter().map(|term| pattern(term, mode)).collect();
        Self::load_fields(
            tx,
            claims,
            module,
            SearchText {
                phrase,
                terms,
                patterns,
            },
        )
        .await
    }

    async fn load_fields(
        tx: &mut Transaction<'_, Postgres>,
        claims: &Claims,
        module: Option<&str>,
        text: SearchText,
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
        let mut scope = Self {
            fields: Vec::new(),
            creator_only: Vec::new(),
            phrase: text.phrase,
            terms: text.terms,
            patterns: text.patterns,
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
        let folded = module.is_none();
        let identifiers: Vec<Option<String>> = self
            .terms
            .iter()
            .map(|word| {
                (folded && word.len() >= 3 && word.bytes().all(|byte| byte.is_ascii_digit()))
                    .then(|| format!(r"\m{word}\M"))
            })
            .collect();
        q.push_bind(self.phrase.clone())
            .push("::text AS phrase)")
            .push(PERMITTED_MODULES)
            .push(", visible_fields AS MATERIALIZED (SELECT f.*, scope.creator_only FROM unnest(")
            .push_bind(self.fields.clone())
            .push("::text[],")
            .push_bind(self.creator_only.clone())
            .push("::boolean[]) AS scope(uid, creator_only) JOIN mx_workspace.fields f USING (uid)), terms AS MATERIALIZED (SELECT * FROM unnest(")
            .push_bind(self.terms.clone())
            .push("::text[],")
            .push_bind(self.patterns.clone())
            .push("::text[],")
            .push_bind(identifiers)
            .push("::text[]) WITH ORDINALITY AS term(query, pattern, identifier_pattern, id)), searchable_records AS NOT MATERIALIZED (SELECT r.*, m.files_allowed FROM mx_workspace.records r JOIN permitted_modules m ON m.uid=r.module_uid CROSS JOIN search_actor actor WHERE r.deleted_at IS NULL AND (actor.level=0 OR coalesce(m.config->>'record_visibility','module')='module' OR r.creator_uid=actor.uid)");
        if let Some(uid) = module {
            q.push(" AND r.module_uid=").push_bind(uid.to_owned());
        }
        q.push(")");
        q.push(VISIBLE_RELATIONSHIPS);
        let narrowed = self.terms.len() > 1;
        if narrowed {
            // Prefer an ID/date-like or longer word to seed the candidates.
            // Every other word still has to match a visible value on that record.
            let anchor = anchor_index(&self.terms);
            q.push(", anchor_term AS (SELECT ")
                .push_bind((anchor + 1) as i64)
                .push("::bigint AS id, ")
                .push_bind(self.patterns[anchor].clone())
                .push("::text AS pattern)");
            append_matches(&mut q, true, false, folded);
            q.push(CANDIDATES);
            q.push(", remaining_terms AS (SELECT terms.* FROM terms, anchor_term WHERE terms.id <> anchor_term.id)");
        }
        append_matches(&mut q, false, narrowed, folded);
        if narrowed {
            q.push(", matches AS (SELECT * FROM anchor_matches UNION ALL SELECT * FROM candidate_matches)");
        }
        q.push(if folded { RANKED_MATCHES } else { SCOPED_HITS });
        q
    }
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

impl WorkspaceSearchScope {
    fn key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Modules => "modules",
            Self::Records => "results",
            Self::Files => "files",
            Self::Messages => "messages",
        }
    }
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
        let term: String = term
            .trim()
            .chars()
            .filter(|&ch| ch != '\0')
            .take(200)
            .collect();
        let mut result = json!({
            "modules": [], "results": [], "files": [], "messages": [], "unavailable": [],
            "content_search": super::file_index::capabilities(),
        });
        if term.chars().count() < 2 {
            return Ok(result);
        }
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        query("SET LOCAL statement_timeout = '3s'")
            .execute(&mut *tx)
            .await?;
        read_actor(&mut tx, claims).await?;
        let term = SearchText::load(&mut tx, &term).await?;
        if term.phrase.chars().count() < 2 {
            return Ok(result);
        }
        let overall = matches!(scope, All);
        let categories: &[WorkspaceSearchScope] = if overall {
            &[Modules, Records, Files, Messages]
        } else {
            std::slice::from_ref(&scope)
        };
        let offset = if overall {
            0
        } else {
            offset.min(100_000) as i64
        };
        let limit = limit.clamp(1, 51) as i64;
        let mut unavailable = Vec::new();
        for &category in categories {
            // Roll back only the timed-out category while preserving the same
            // read snapshot and authorization for the remaining categories.
            let mut category_tx = tx.begin().await?;
            let rows = match category {
                Modules => search_modules(&mut category_tx, claims, &term, limit, offset).await,
                Records => search_records(&mut category_tx, claims, &term, limit, offset).await,
                Files => search_files(&mut category_tx, claims, &term, limit, offset).await,
                Messages => search_messages(&mut category_tx, claims, &term, limit, offset).await,
                All => unreachable!("search has concrete categories"),
            };
            match rows {
                Ok(rows) => {
                    category_tx.commit().await?;
                    result[category.key()] = json!(rows);
                }
                Err(super::Error::Database(code)) if overall && code == "57014" => {
                    category_tx.rollback().await?;
                    unavailable.push(match category {
                        Records => "records",
                        other => other.key(),
                    });
                }
                Err(error) => return Err(error),
            }
        }
        tx.commit().await?;
        result["unavailable"] = json!(unavailable);
        Ok(result)
    }
}

async fn search_modules(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    term: &SearchText,
    limit: i64,
    offset: i64,
) -> Result<Vec<Value>> {
    let mut sql = actor_query(claims, None);
    sql.push_bind(term.phrase.clone())
        .push("::text AS phrase)")
        .push(PERMITTED_MODULES)
        .push(r#"
        SELECT jsonb_build_object('uid', m.uid, 'name', m.name, 'icon', m.icon, 'color', m.color) AS result
        FROM permitted_modules m CROSS JOIN search_actor actor
        CROSS JOIN LATERAL (SELECT mx_workspace.search_key(m.name) AS name) k
        WHERE NOT EXISTS (SELECT FROM unnest("#)
        .push_bind(term.patterns.clone())
        .push(r#"::text[]) AS terms(pattern) WHERE k.name NOT LIKE terms.pattern ESCAPE '!')
        ORDER BY (k.name = actor.phrase) DESC, starts_with(k.name, actor.phrase) DESC,
                 (strpos(k.name, actor.phrase) > 0) DESC, k.name, m.uid LIMIT "#)
        .push_bind(limit)
        .push(" OFFSET ")
        .push_bind(offset);
    search_values(sql.build().fetch_all(&mut **tx).await?)
}

async fn search_records(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    term: &SearchText,
    limit: i64,
    offset: i64,
) -> Result<Vec<Value>> {
    let scope = SearchScope::load_fields(tx, claims, None, term.clone()).await?;
    let mut sql = scope.query(claims, None);
    sql.push(GLOBAL_RECORDS)
        .push_bind(limit)
        .push(" OFFSET ")
        .push_bind(offset)
        .push(GLOBAL_DETAILS);
    search_values(sql.build().fetch_all(&mut **tx).await?)
}

async fn search_files(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    term: &SearchText,
    limit: i64,
    offset: i64,
) -> Result<Vec<Value>> {
    let sql = format!(
        r#"
        WITH input AS (
            SELECT plainto_tsquery('pg_catalog.simple', $4) AS exact,
                   phraseto_tsquery('pg_catalog.simple', $4) AS phrase
        ), request AS (
            SELECT exact, phrase, CASE WHEN numnode(exact) > 0 AND $8::bool
                THEN (exact::text || ':*')::tsquery ELSE exact END AS terms
            FROM input
        ), matching_sections AS (
            SELECT DISTINCT ON (s.object_uid) s.object_uid,s.position,s.label,
                (s.tokens @@ request.exact) AS exact_match,
                (s.tokens @@ request.phrase) AS phrase_match,
                ts_rank_cd(s.tokens,request.terms,32) AS relevance
            FROM mx_workspace.file_search_sections s CROSS JOIN request
            WHERE numnode(request.terms) > 0 AND s.tokens @@ request.terms
            ORDER BY s.object_uid,exact_match DESC,phrase_match DESC,relevance DESC,s.position
        ), candidates AS (
            SELECT b.*, NULL::integer AS position,NULL::text AS label,NULL::real AS relevance,
                   false AS exact_match,false AS phrase_match
            FROM mx_workspace.browser_files b
            CROSS JOIN LATERAL (SELECT mx_workspace.search_key(b.file_name) AS key) k
            WHERE b.current_version AND b.source IN ('records','collaboration')
              AND k.key LIKE $5 ESCAPE '!'
              AND NOT EXISTS (
                  SELECT FROM unnest($9::text[]) pat WHERE k.key NOT LIKE pat ESCAPE '!'
              )
            UNION ALL
            SELECT b.*,NULL::integer,NULL::text,NULL::real,false,false
            FROM mx_workspace.drive_items item
            JOIN mx_workspace.browser_files b ON b.drive_uid=item.uid AND b.current_version
            CROSS JOIN LATERAL (SELECT mx_workspace.search_key(item.name) AS key) k
            WHERE k.key LIKE $5 ESCAPE '!' AND item.trashed_at IS NULL
              AND NOT EXISTS (
                  SELECT FROM unnest($9::text[]) pat WHERE k.key NOT LIKE pat ESCAPE '!'
              )
            UNION ALL
            SELECT b.*,hit.position,hit.label,hit.relevance,hit.exact_match,hit.phrase_match
            FROM matching_sections hit JOIN mx_workspace.browser_files b ON b.object_uid=hit.object_uid
            WHERE b.current_version AND b.source IN ('records','drive','collaboration')
        ), visible AS (
            SELECT DISTINCT ON (b.id) b.id,b.source,b.resource_uid,coalesce(item.name,b.file_name) AS file_name,
                b.file_name AS original_file_name,b.mime_type,b.created_at,b.object_uid,
                b.module_uid,b.record_uid,b.channel_uid,b.drive_uid,b.position,b.label,b.relevance,
                b.exact_match,b.phrase_match,
                CASE WHEN k.key=$4 THEN 0
                     WHEN starts_with(k.key,$4) THEN 1
                     WHEN strpos(k.key,$4)>0 THEN 2
                     WHEN NOT EXISTS (
                         SELECT FROM unnest($9::text[]) pat WHERE k.key NOT LIKE pat ESCAPE '!'
                     ) THEN 3 ELSE 4 END AS rank
            FROM candidates b
            LEFT JOIN mx_workspace.drive_items item ON item.uid=b.drive_uid
            CROSS JOIN LATERAL (SELECT mx_workspace.search_key(coalesce(item.name,b.file_name)) AS key) k
            WHERE {scope} AND (b.source<>'collaboration' OR EXISTS(
                SELECT FROM mx_workspace.channels channel WHERE channel.uid=b.channel_uid AND channel.archived_at IS NULL
            ))
            ORDER BY b.id,b.relevance DESC NULLS LAST
        ), authorized AS MATERIALIZED (
            SELECT * FROM visible
            ORDER BY rank,exact_match DESC,phrase_match DESC,relevance DESC NULLS LAST,created_at DESC,id
            LIMIT $6 OFFSET $7
        )
        SELECT jsonb_build_object(
            'uid', a.id, 'file_uid', a.resource_uid, 'source', a.source,
            'file_name', a.file_name, 'original_file_name', a.original_file_name, 'mime_type', a.mime_type,
            'module_uid',a.module_uid,'record_uid',a.record_uid,'channel_uid',a.channel_uid,
            'drive_uid',a.drive_uid,'message_uid',f.message_uid,
            'location',coalesce(m.name,c.name,'EMX Drive'),'section',a.label,
            'context',substring(s.body FROM greatest(coalesce(excerpt.position, 1) - 48, 1) FOR 240)
        ) AS result
        FROM authorized a
        LEFT JOIN mx_workspace.file_search_sections s ON s.object_uid=a.object_uid AND s.position=a.position
        LEFT JOIN LATERAL (
            SELECT min(nullif(strpos(key, word), 0)) AS position
            FROM unnest($10::text[]) word
            CROSS JOIN LATERAL (SELECT mx_workspace.search_key(s.body) AS key) text_key
        ) excerpt ON s.body IS NOT NULL
        LEFT JOIN mx_workspace.modules m ON m.uid=a.module_uid
        LEFT JOIN mx_workspace.channels c ON c.uid=a.channel_uid
        LEFT JOIN mx_workspace.message_files f ON a.source='collaboration' AND f.uid=a.resource_uid
        ORDER BY a.rank,a.exact_match DESC,a.phrase_match DESC,a.relevance DESC NULLS LAST,a.created_at DESC,a.id
        "#,
        scope = super::file_browser::SCOPE
    );
    let prefix = term
        .phrase
        .split_whitespace()
        .next_back()
        .is_some_and(|word| word.chars().count() >= 3 && word.chars().all(char::is_alphabetic));
    let rows = query(&sql)
        .bind(&claims.uid)
        .bind(claims.access_level)
        .bind("accessible")
        .bind(&term.phrase)
        .bind(term.anchor_pattern())
        .bind(limit)
        .bind(offset)
        .bind(prefix)
        .bind(&term.patterns)
        .bind(&term.terms)
        .fetch_all(&mut **tx)
        .await?;
    search_values(rows)
}

async fn search_messages(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    term: &SearchText,
    limit: i64,
    offset: i64,
) -> Result<Vec<Value>> {
    let rows = query(r#"
        SELECT jsonb_build_object(
            'uid',m.uid,'channel_uid',c.uid,'channel_name',c.name,'sender_name',u.name,
            'context',substring(m.body FROM greatest(coalesce(excerpt.position, 1) - 60, 1) FOR 240)
        ) AS result
        FROM (
            SELECT m.uid,m.channel_uid,m.sender_uid,m.body,k.key,m.created_at,
                   CASE WHEN k.key=$2 THEN 0 WHEN starts_with(k.key,$2) THEN 1
                        WHEN strpos(k.key,$2)>0 THEN 2 ELSE 3 END AS rank
            FROM mx_workspace.messages m
            JOIN mx_workspace.channel_members member ON member.channel_uid=m.channel_uid AND member.user_uid=$1
            JOIN mx_workspace.channels c ON c.uid=m.channel_uid AND c.archived_at IS NULL
            CROSS JOIN LATERAL (SELECT mx_workspace.search_key(m.body) AS key) k
            WHERE m.deleted_at IS NULL AND m.event_kind IS NULL AND k.key LIKE $3 ESCAPE '!'
              AND NOT EXISTS (
                  SELECT FROM unnest($6::text[]) pat WHERE k.key NOT LIKE pat ESCAPE '!'
              )
            ORDER BY rank,m.created_at DESC,m.uid LIMIT $4 OFFSET $5
        ) m
        JOIN mx_workspace.channels c ON c.uid=m.channel_uid
        JOIN mx_workspace.users u ON u.uid=m.sender_uid
        CROSS JOIN LATERAL (
            SELECT min(nullif(strpos(m.key,word), 0)) AS position FROM unnest($7::text[]) word
        ) excerpt
        ORDER BY m.rank,m.created_at DESC,m.uid
    "#)
        .bind(&claims.uid)
        .bind(&term.phrase)
        .bind(term.anchor_pattern())
        .bind(limit)
        .bind(offset)
        .bind(&term.patterns)
        .bind(&term.terms)
        .fetch_all(&mut **tx)
        .await?;
    search_values(rows)
}

fn search_values(rows: Vec<sqlx_postgres::PgRow>) -> Result<Vec<Value>> {
    rows.into_iter()
        .map(|row| Ok(row.try_get::<Json<Value>, _>("result")?.0))
        .collect()
}

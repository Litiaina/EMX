use super::*;
use serde::Deserialize;
fn mine() -> String {
    "mine".into()
}
fn limit() -> usize {
    50
}
fn sort() -> String {
    "modified_desc".into()
}
#[derive(Deserialize, Default)]
pub(crate) struct Listing {
    #[serde(default = "mine")]
    pub view: String,
    pub parent_uid: Option<String>,
    #[serde(default)]
    pub q: String,
    #[serde(default)]
    pub offset: usize,
    #[serde(default = "limit")]
    pub limit: usize,
    #[serde(default = "sort")]
    pub sort: String,
    #[serde(default)]
    pub kind: String,
}
const CTE: &str = r#"WITH RECURSIVE roots(uid) AS (
 SELECT item_uid FROM mx_workspace.drive_grants WHERE user_uid=$1 AND $4 NOT IN ('mine','trash')
 UNION SELECT g.item_uid FROM mx_workspace.drive_space_grants g JOIN mx_workspace.channel_members m ON m.channel_uid=g.space_uid
 JOIN mx_workspace.channels s ON s.uid=g.space_uid WHERE m.user_uid=$1 AND s.kind<>'direct' AND s.archived_at IS NULL AND $4 NOT IN ('mine','trash')
),shared(uid) AS (SELECT uid FROM roots UNION SELECT i.uid FROM mx_workspace.drive_items i JOIN shared s ON i.parent_uid=s.uid),
relevant(owner_uid) AS (SELECT $1 UNION SELECT i.owner_uid FROM mx_workspace.drive_items i JOIN roots r ON r.uid=i.uid),
hidden(uid) AS (SELECT uid FROM mx_workspace.drive_items WHERE owner_uid IN (SELECT owner_uid FROM relevant) AND trashed_at IS NOT NULL
 UNION SELECT i.uid FROM mx_workspace.drive_items i JOIN hidden h ON i.parent_uid=h.uid) "#;
const FILTER: &str = r#"(i.owner_uid=$1 OR i.uid IN (SELECT uid FROM shared))
 AND ($2::text IS NULL OR i.parent_uid=$2) AND ($3='' OR strpos(lower(i.name COLLATE "C"),lower($3 COLLATE "C"))>0)
 AND ($5='' OR i.kind=$5)
 AND (CASE $4 WHEN 'trash' THEN i.owner_uid=$1 AND i.trashed_at IS NOT NULL ELSE i.uid NOT IN (SELECT uid FROM hidden) END)
 AND (CASE $4 WHEN 'mine' THEN i.owner_uid=$1 AND ($2 IS NOT NULL OR $3<>'' OR i.parent_uid IS NULL)
 WHEN 'shared' THEN i.owner_uid<>$1 AND ($2 IS NOT NULL OR $3<>'' OR i.uid IN (SELECT uid FROM roots))
 WHEN 'starred' THEN EXISTS(SELECT FROM mx_workspace.drive_stars s WHERE s.item_uid=i.uid AND s.user_uid=$1)
 WHEN 'recent' THEN i.kind='file' ELSE TRUE END)"#;
async fn validate(
    tx: &mut Transaction<'_, Postgres>,
    actor: &str,
    q: &Listing,
) -> Result<(&'static str, bool)> {
    if !matches!(
        q.view.as_str(),
        "mine" | "shared" | "recent" | "starred" | "trash"
    ) || !matches!(q.kind.as_str(), "" | "file" | "folder")
        || !(1..=100).contains(&q.limit)
        || q.q.len() > 240
    {
        return Err(Error::Validation(
            "Choose a valid view, search and page size (1–100).".into(),
        ));
    }
    if let Some(uid) = &q.parent_uid {
        if accessible(tx, uid, actor, false).await?["kind"] != "folder" {
            return Err(Error::Validation("Not a folder.".into()));
        }
    }
    match q.sort.as_str() {
        "name_asc" => Ok(("lower(i.name COLLATE \"C\")", false)),
        "name_desc" => Ok(("lower(i.name COLLATE \"C\")", true)),
        "modified_asc" => Ok(("i.updated_at", false)),
        "modified_desc" => Ok(("i.updated_at", true)),
        _ => Err(Error::Validation(
            "Choose name or modified-date sorting.".into(),
        )),
    }
}
impl Database {
    pub(crate) async fn list_drive(&self, claims: &Claims, q: Listing) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        read_actor(&mut tx, claims).await?;
        let (column, desc) = validate(&mut tx, &claims.uid, &q).await?;
        let total: i64 = query(&format!(
            "{CTE} SELECT count(*) FROM mx_workspace.drive_items i WHERE {FILTER}"
        ))
        .bind(&claims.uid)
        .bind(&q.parent_uid)
        .bind(&q.q)
        .bind(&q.view)
        .bind(&q.kind)
        .fetch_one(&mut *tx)
        .await?
        .try_get(0)?;
        let offset = q
            .offset
            .min(total.saturating_sub(1).max(0) as usize / q.limit * q.limit);
        let sql = format!(
            "{CTE} SELECT i.uid FROM mx_workspace.drive_items i WHERE {FILTER} ORDER BY i.kind DESC,{column} {},i.uid LIMIT $6 OFFSET $7",
            if desc { "DESC" } else { "ASC" }
        );
        let rows = query(&sql)
            .bind(&claims.uid)
            .bind(&q.parent_uid)
            .bind(&q.q)
            .bind(&q.view)
            .bind(&q.kind)
            .bind(q.limit as i64)
            .bind(offset as i64)
            .fetch_all(&mut *tx)
            .await?;
        let mut items = Vec::with_capacity(rows.len());
        for row in rows {
            items.push(
                accessible(
                    &mut tx,
                    &row.try_get::<String, _>(0)?,
                    &claims.uid,
                    q.view == "trash",
                )
                .await?,
            );
        }
        let mut breadcrumbs = Vec::new();
        if let Some(uid) = &q.parent_uid {
            for r in ancestors(&mut tx, uid).await?.into_iter().rev() {
                let uid: String = r.try_get("uid")?;
                match accessible(&mut tx, &uid, &claims.uid, false).await {
                    Ok(v) => breadcrumbs.push(json!({"uid":uid,"name":v["name"]})),
                    Err(Error::NotFound) => {}
                    Err(e) => return Err(e),
                }
            }
        }
        let storage = super::quotas::snapshot(&mut tx, &claims.uid).await?;
        let result = json!({"items":items,"total":total,"offset":offset,"limit":q.limit,"page":offset/q.limit+1,"total_pages":(total as usize).div_ceil(q.limit).max(1),"has_more":offset+items.len()<total as usize,"breadcrumbs":breadcrumbs,"used_bytes":storage["used_bytes"],"quota_bytes":storage["quota_bytes"],"reserved_bytes":storage["reserved_bytes"],"quota_assigned":storage["assigned"],"max_file_size_bytes":null,"public_links":crate::config::load_config::CONFIG.drive.public_links});
        tx.commit().await?;
        Ok(result)
    }
    pub(crate) async fn drive_neighbors(
        &self,
        claims: &Claims,
        uid: &str,
        q: Listing,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        read_actor(&mut tx, claims).await?;
        let (column, desc) = validate(&mut tx, &claims.uid, &q).await?;
        let item = accessible(&mut tx, uid, &claims.uid, false).await?;
        if item["kind"] != "file" || q.view == "trash" {
            return Err(Error::Validation("Select an active file.".into()));
        }
        let found:bool=query(&format!("{CTE} SELECT EXISTS(SELECT FROM mx_workspace.drive_items i WHERE {FILTER} AND i.uid=$6)")).bind(&claims.uid).bind(&q.parent_uid).bind(&q.q).bind(&q.view).bind(&q.kind).bind(uid).fetch_one(&mut *tx).await?.try_get(0)?;
        if !found {
            return Err(Error::Conflict(
                "This file is no longer in this listing. Refresh Drive.",
            ));
        }
        // Bind one textual scalar with an explicit type conversion, never user SQL.
        let scalar = if q.sort.starts_with("name") {
            item["name"].as_str().ok_or(Error::Identity)?.into()
        } else {
            item["updated_at"]
                .as_i64()
                .ok_or(Error::Identity)?
                .to_string()
        };
        let rhs = if q.sort.starts_with("name") {
            "lower($6::text COLLATE \"C\")"
        } else {
            "$6::text::bigint"
        };
        let mut neighbors = Vec::new();
        let mut before_count = 0;
        for previous in [true, false] {
            let op = if desc ^ previous { "<" } else { ">" };
            let tie = if previous { "<" } else { ">" };
            let direction = if desc ^ previous { "DESC" } else { "ASC" };
            let tiesort = if previous { "DESC" } else { "ASC" };
            let predicate = format!("({column}{op}{rhs} OR ({column}={rhs} AND i.uid{tie}$7))");
            let sql = format!(
                "{CTE} SELECT i.uid FROM mx_workspace.drive_items i WHERE {FILTER} AND i.kind='file' AND {predicate} ORDER BY {column} {direction},i.uid {tiesort} LIMIT 1"
            );
            let row = query(&sql)
                .bind(&claims.uid)
                .bind(&q.parent_uid)
                .bind(&q.q)
                .bind(&q.view)
                .bind(&q.kind)
                .bind(&scalar)
                .bind(uid)
                .fetch_optional(&mut *tx)
                .await?;
            neighbors.push(if let Some(r) = row {
                accessible(&mut tx, &r.try_get::<String, _>(0)?, &claims.uid, false).await?
            } else {
                Value::Null
            });
            if previous {
                before_count=query(&format!("{CTE} SELECT count(*) FROM mx_workspace.drive_items i WHERE {FILTER} AND i.kind='file' AND {predicate}")).bind(&claims.uid).bind(&q.parent_uid).bind(&q.q).bind(&q.view).bind(&q.kind).bind(&scalar).bind(uid).fetch_one(&mut *tx).await?.try_get::<i64,_>(0)?;
            }
        }
        let total: i64 = query(&format!(
            "{CTE} SELECT count(*) FROM mx_workspace.drive_items i WHERE {FILTER} AND i.kind='file'"
        ))
        .bind(&claims.uid)
        .bind(&q.parent_uid)
        .bind(&q.q)
        .bind(&q.view)
        .bind(&q.kind)
        .fetch_one(&mut *tx)
        .await?
        .try_get(0)?;
        tx.commit().await?;
        Ok(
            json!({"previous":neighbors[0],"next":neighbors[1],"position":before_count+1,"total":total}),
        )
    }
}

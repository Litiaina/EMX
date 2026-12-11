use super::{
    Database, Error, Result, accounts::read_actor, configuration::layout, modules::can, query,
    schema,
};
use crate::{
    api::{
        mx::{calculated, privacy, schema::FieldDefinition},
        workspace_views::{Layout, Plan},
    },
    middleware::auth::Claims,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx_core::{row::Row, transaction::Transaction, types::Json};
use sqlx_postgres::Postgres;
use std::collections::{BTreeMap, HashMap, HashSet};
use uuid::Uuid;

#[derive(Deserialize)]
pub(crate) struct PlanQuery {
    q: Option<String>,
    area: Option<String>,
    after_record: Option<String>,
    after_area: Option<String>,
    #[serde(default)]
    overview: bool,
    #[serde(default)]
    documents: bool,
}

fn keys(plan: &Plan) -> Vec<&str> {
    std::iter::once(plan.title_field.as_str())
        .chain(plan.search_fields.iter().map(String::as_str))
        .chain(plan.detail_fields.iter().map(String::as_str))
        .collect()
}

fn usable(field: &FieldDefinition, fields: &[FieldDefinition]) -> bool {
    field.active
        && field.config["access_scope"].as_str().unwrap_or("module") == "module"
        && !matches!(
            field.field_type.as_str(),
            "attachments" | "relationship" | "lookup" | "rollup"
        )
        && !calculated::live(field, fields)
}

async fn plan_fields(
    tx: &mut Transaction<'_, Postgres>,
    module: &str,
    plan: &Plan,
) -> Result<(Vec<FieldDefinition>, Option<String>)> {
    let fields = schema::fields(tx, &plan.source_module_uid, true).await?;
    // Apply the same transitive formula privacy as the record editor. A
    // shared plan can only use values every authorized record viewer can see.
    let restricted = privacy::restricted(&fields, false, 3);
    if keys(plan).iter().any(|key| {
        !fields.iter().any(|f| {
            f.key == *key
                && usable(f, &fields)
                && !restricted.contains(&f.key)
                && (!plan.search_fields.contains(&f.key) || f.searchable)
        })
    }) {
        return Err(Error::Validation(
            "Layout fields must be active and visible to the module. Enable search on each field you want to search.".into(),
        ));
    }
    if !plan.status_field.is_empty() {
        let status = fields
            .iter()
            .find(|field| {
                field.key == plan.status_field
                    && field.field_type == "select"
                    && usable(field, &fields)
                    && !restricted.contains(&field.key)
            })
            .ok_or_else(|| {
                Error::Validation(
                    "Choose an active, module-visible Select field for the area status.".into(),
                )
            })?;
        if plan.active_statuses.iter().any(|value| {
            !status.config["options"]
                .as_array()
                .is_some_and(|options| options.iter().any(|option| option.as_str() == Some(value)))
        }) {
            return Err(Error::Validation(
                "Every counted status must be an option on the selected field.".into(),
            ));
        }
    }
    let relationship = if plan.relationship_field.is_empty() && module == plan.source_module_uid {
        None
    } else {
        Some(fields.iter().find(|f| f.active && f.key == plan.relationship_field
            && f.field_type == "relationship" && f.config["target_module_uid"] == module
            && f.config["access_scope"].as_str().unwrap_or("module") == "module")
            .ok_or_else(|| Error::Validation("Choose a module-visible relationship that points to this module's locations.".into()))?
            .uid.clone())
    };
    Ok((fields, relationship))
}

async fn visible_locations(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    plan: &Plan,
) -> Result<HashSet<String>> {
    let ids = plan
        .areas
        .iter()
        .map(|a| a.location_uid.as_str())
        .collect::<Vec<_>>();
    query(
        "SELECT r.uid FROM mx_workspace.records r JOIN mx_workspace.modules m ON m.uid=r.module_uid
         WHERE r.module_uid=$1 AND r.uid=ANY($2) AND r.deleted_at IS NULL
           AND ($3=0 OR coalesce(m.config->>'record_visibility','module')='module' OR r.creator_uid=$4)",
    )
    .bind(module)
    .bind(ids)
    .bind(claims.access_level)
    .bind(&claims.uid)
    .fetch_all(&mut **tx)
    .await?
    .into_iter()
    .map(|r| Ok(r.try_get("uid")?))
    .collect()
}

pub(super) async fn restrict_areas(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    layout: &mut Layout,
) -> Result<()> {
    if claims.access_level == 0
        || !layout.views.iter().any(|view| view.plan.is_some())
        || can(tx, claims, module, "configure").await?
    {
        return Ok(());
    }
    for plan in layout
        .views
        .iter_mut()
        .filter_map(|view| view.plan.as_mut())
    {
        let allowed = visible_locations(tx, claims, module, plan).await?;
        plan.areas
            .retain(|area| allowed.contains(&area.location_uid));
        // Source Drive identities are needed only in Administration.
        plan.image.item_uid.clear();
        if !plan.status_order.is_empty()
            && plan.source_module_uid != module
            && !can(tx, claims, &plan.source_module_uid, "read").await?
        {
            plan.status_order.clear();
        }
    }
    Ok(())
}

pub(super) async fn publish_images(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    layout: &Layout,
) -> Result<()> {
    let mut retained = Vec::new();
    for plan in layout.views.iter().filter_map(|view| view.plan.as_ref()) {
        if !can(tx, claims, &plan.source_module_uid, "read").await? {
            return Err(Error::Validation(
                "You must be able to read the Layout's record source.".into(),
            ));
        }
        plan_fields(tx, module, plan).await?;
        if visible_locations(tx, claims, module, plan).await?.len() != plan.areas.len() {
            return Err(Error::Validation(
                "Every area must point to a current location record in this module.".into(),
            ));
        }
        let existing = query(
            "SELECT item_uid FROM mx_workspace.plan_images WHERE module_uid=$1 AND version_uid=$2",
        )
        .bind(module)
        .bind(&plan.image.version_uid)
        .fetch_optional(&mut **tx)
        .await?;
        if let Some(row) = existing {
            if row.try_get::<String, _>("item_uid")? != plan.image.item_uid {
                return Err(Error::Validation(
                    "The plan image does not match the selected version.".into(),
                ));
            }
        } else {
            // An administrator can publish an owned Drive version. Take a row
            // share lock until the new retention reference commits.
            let row = query(
                "SELECT v.object_uid,v.file_name,v.mime_type,v.total_bytes
                 FROM mx_workspace.drive_versions v JOIN mx_origin.objects o ON o.uid=v.object_uid
                 WHERE v.item_uid=$1 AND v.uid=$2 AND mx_workspace.drive_role(v.item_uid,$3)='owner'
                   AND o.state='ready' AND v.mime_type IN ('image/png','image/jpeg','image/webp')
                   AND v.total_bytes BETWEEN 1 AND 20971520 FOR SHARE OF v,o",
            )
            .bind(&plan.image.item_uid)
            .bind(&plan.image.version_uid)
            .bind(&claims.uid)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or_else(|| {
                Error::Validation(
                    "Upload a PNG, JPEG or WebP plan up to 20 MiB from your account.".into(),
                )
            })?;
            query("INSERT INTO mx_workspace.plan_images VALUES($1,$2,$3,$4,$5,$6,$7)")
                .bind(module)
                .bind(&plan.image.version_uid)
                .bind(&plan.image.item_uid)
                .bind(row.try_get::<Uuid, _>("object_uid")?)
                .bind(row.try_get::<String, _>("file_name")?)
                .bind(row.try_get::<String, _>("mime_type")?)
                .bind(row.try_get::<i64, _>("total_bytes")?)
                .execute(&mut **tx)
                .await?;
        }
        retained.push(plan.image.version_uid.as_str());
    }
    query("DELETE FROM mx_workspace.plan_images WHERE module_uid=$1 AND NOT(version_uid=ANY($2))")
        .bind(module)
        .bind(retained)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

async fn readable_plan(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    view: &str,
) -> Result<Plan> {
    read_actor(tx, claims).await?;
    if !can(tx, claims, module, "read").await? {
        return Err(Error::Forbidden);
    }
    layout(tx, module)
        .await?
        .layout
        .views
        .into_iter()
        .find(|candidate| candidate.id == view && candidate.kind == "plan")
        .and_then(|candidate| candidate.plan)
        .ok_or(Error::NotFound)
}

impl Database {
    pub(crate) async fn pin_plan_image(
        &self,
        claims: &Claims,
        module: &str,
        view: &str,
        version: &str,
    ) -> Result<(Value, Uuid, Uuid)> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        let plan = readable_plan(&mut tx, claims, module, view).await?;
        if plan.image.version_uid != version {
            return Err(Error::NotFound);
        }
        let row = query("SELECT * FROM mx_workspace.plan_images WHERE module_uid=$1 AND version_uid=$2 FOR SHARE")
            .bind(module).bind(version).fetch_optional(&mut *tx).await?.ok_or(Error::NotFound)?;
        let object: Uuid = row.try_get("object_uid")?;
        let pin = Uuid::new_v4();
        query("INSERT INTO mx_origin.retention_pins VALUES($1,$2,'reader')")
            .bind(pin)
            .bind(object)
            .execute(&mut *tx)
            .await?;
        let metadata = json!({"file_name":row.try_get::<String,_>("file_name")?,
            "mime_type":row.try_get::<String,_>("mime_type")?, "size":row.try_get::<i64,_>("total_bytes")?});
        tx.commit().await?;
        Ok((metadata, object, pin))
    }

    pub(crate) async fn search_plan(
        &self,
        claims: &Claims,
        module: &str,
        view: &str,
        options: PlanQuery,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        let plan = readable_plan(&mut tx, claims, module, view).await?;
        if !can(&mut tx, claims, &plan.source_module_uid, "read").await? {
            return Err(Error::Forbidden);
        }
        let (fields, relationship) = plan_fields(&mut tx, module, &plan).await?;
        let allowed = visible_locations(&mut tx, claims, module, &plan).await?;
        let areas = plan
            .areas
            .iter()
            .filter(|area| {
                allowed.contains(&area.location_uid)
                    && options
                        .area
                        .as_deref()
                        .is_none_or(|filter| filter == area.location_uid)
            })
            .collect::<Vec<_>>();
        let (locations, labels): (Vec<&str>, Vec<&str>) = areas
            .iter()
            .map(|a| (a.location_uid.as_str(), a.label.as_str()))
            .unzip();
        let groups = areas
            .iter()
            .map(|area| area.group_name())
            .collect::<Vec<_>>();
        for uid in [
            options.area.as_deref(),
            options.after_record.as_deref(),
            options.after_area.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            if Uuid::parse_str(uid).is_err() {
                return Err(Error::Validation(
                    "Invalid layout area or result cursor.".into(),
                ));
            }
        }
        if options.after_record.is_some() != options.after_area.is_some() {
            return Err(Error::Validation("Invalid layout result cursor.".into()));
        }
        let term = options
            .q
            .as_deref()
            .unwrap_or_default()
            .trim()
            .chars()
            .take(150)
            .collect::<String>();
        let search = term
            .replace('!', "!!")
            .replace('%', "!%")
            .replace('_', "!_");
        let title = fields
            .iter()
            .find(|field| field.key == plan.title_field)
            .ok_or(Error::Identity)?;
        let searchable = fields
            .iter()
            .filter(|field| {
                plan.search_fields.contains(&field.key)
                    || (field.uid == title.uid && field.searchable)
            })
            .map(|f| f.uid.as_str())
            .collect::<Vec<_>>();
        let status_field = fields.iter().find(|f| f.key == plan.status_field);
        // The file-browser scope uses actor, role and ownership as its first
        // three bind slots. Reuse the same policy with this query's actor and role.
        let file_scope = super::file_browser::SCOPE
            .replace("$1", "$7")
            .replace("$2", "$6")
            .replace("$3", "'accessible'");
        let sql = format!(
            r#"WITH areas AS (SELECT uid,label,group_name FROM unnest($1::text[],$2::text[],$14::text[]) AS a(uid,label,group_name)),
             matches AS (
                SELECT a.uid AS area_uid,a.uid AS record_uid,a.label,a.group_name FROM areas a WHERE $3::text IS NULL
                UNION ALL
                SELECT a.uid,l.source_uid,a.label,a.group_name FROM areas a JOIN mx_workspace.record_links l
                  ON l.target_uid=a.uid AND l.field_uid=$3
             ), matching_files AS MATERIALIZED (
                SELECT b.id,b.file_name,b.record_uid
                FROM mx_workspace.browser_files b
                WHERE $16::bool AND b.source='records' AND b.current_version AND b.module_uid=$4
                  AND EXISTS (SELECT FROM matches a WHERE a.record_uid=b.record_uid)
                  AND (b.file_name ILIKE $8 ESCAPE '!' OR (
                    $17<>'' AND EXISTS (SELECT FROM mx_workspace.file_search_sections s
                      WHERE s.object_uid=b.object_uid AND s.tokens @@ plainto_tsquery('pg_catalog.simple',mx_workspace.search_key($17)))))
                  AND {file_scope}
             ), visible AS (
                 SELECT a.area_uid,r.uid,a.label,a.group_name,sv.value#>>'{{}}' AS status
                 FROM matches a JOIN mx_workspace.records r ON r.uid=a.record_uid AND r.module_uid=$4
                 JOIN mx_workspace.modules m ON m.uid=r.module_uid
                 LEFT JOIN mx_workspace.record_values sv ON sv.record_uid=r.uid AND sv.field_uid=$13
                 WHERE r.deleted_at IS NULL
                   AND ($6=0 OR coalesce(m.config->>'record_visibility','module')='module' OR r.creator_uid=$7)
                   AND (($16::bool AND EXISTS(SELECT FROM matching_files f WHERE f.record_uid=r.uid))
                    OR (NOT $16::bool AND (a.label ILIKE $8 ESCAPE '!' OR EXISTS(
                     SELECT 1 FROM mx_workspace.record_values v WHERE v.record_uid=r.uid
                         AND v.field_uid=ANY($9) AND v.value#>>'{{}}' ILIKE $8 ESCAPE '!'))))
             ), page AS (
                 SELECT a.area_uid,a.uid AS record_uid,coalesce(title.value#>>'{{}}',a.label) AS title,a.status,
                   coalesce((SELECT jsonb_object_agg(f.key,v.value) FROM mx_workspace.record_values v
                     JOIN mx_workspace.fields f ON f.uid=v.field_uid
                     WHERE v.record_uid=a.uid AND f.module_uid=$4 AND f.active AND f.key=ANY($10)), '{{}}'::jsonb) AS details,
                   CASE WHEN $16::bool THEN coalesce((
                       SELECT jsonb_agg(to_jsonb(file) ORDER BY file.file_name,file.id)
                       FROM (SELECT f.id,f.file_name FROM matching_files f WHERE f.record_uid=a.uid
                             ORDER BY f.file_name,f.id LIMIT 8) file
                   ), '[]'::jsonb) END AS files
                 FROM (SELECT * FROM visible WHERE NOT $15::bool AND (uid,area_uid)>($11,$12) ORDER BY uid,area_uid LIMIT 41) a
                 LEFT JOIN mx_workspace.record_values title ON title.record_uid=a.uid AND title.field_uid=$5
             ), counts AS (
                 SELECT status,count(DISTINCT uid) AS count FROM visible GROUP BY status
             ), overview_counts AS (
                 SELECT group_name,area_uid,status,count(DISTINCT uid) AS count
                 FROM visible WHERE $15::bool GROUP BY GROUPING SETS ((group_name,status),(area_uid,status))
             )
             SELECT coalesce((SELECT jsonb_agg(to_jsonb(page) ORDER BY record_uid,area_uid) FROM page),'[]'::jsonb) AS items,
               coalesce((SELECT jsonb_agg(to_jsonb(counts) ORDER BY status NULLS LAST) FROM counts),'[]'::jsonb) AS counts,
               coalesce((SELECT jsonb_agg(to_jsonb(overview_counts) ORDER BY status NULLS LAST) FROM overview_counts),'[]'::jsonb) AS overview_counts"#,
        );
        let row = query(&sql)
            .bind(locations)
            .bind(labels)
            .bind(relationship)
            .bind(&plan.source_module_uid)
            .bind(&title.uid)
            .bind(claims.access_level)
            .bind(&claims.uid)
            .bind(format!("%{search}%"))
            .bind(searchable)
            .bind(&plan.detail_fields)
            .bind(options.after_record.unwrap_or_default())
            .bind(options.after_area.unwrap_or_default())
            .bind(status_field.map(|field| field.uid.as_str()))
            .bind(&groups)
            .bind(options.overview && !options.documents)
            .bind(options.documents)
            .bind(term)
            .fetch_one(&mut *tx)
            .await?;
        let mut items: Vec<Value> = row.try_get::<Json<Vec<Value>>, _>("items")?.0;
        let has_more = items.len() > 40;
        items.truncate(40);
        let counts = row.try_get::<Json<Vec<Value>>, _>("counts")?.0;
        let mut ranks = HashMap::new();
        if let Some(field) = status_field {
            let offset = plan.status_order.len();
            ranks = field.config["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .enumerate()
                .map(|(index, value)| (value, offset + index))
                .collect::<HashMap<_, _>>();
            // Only current options receive a custom rank. New options follow
            // them in field order. Unconfigured historical values and missing
            // statuses retain their order from the aggregate query.
            for (index, value) in plan.status_order.iter().enumerate() {
                if let Some(rank) = ranks.get_mut(value.as_str()) {
                    *rank = index;
                }
            }
        }
        let summarize = |mut counts: Vec<Value>| {
            counts.sort_by_key(|count| {
                count["status"]
                    .as_str()
                    .and_then(|status| ranks.get(status).copied())
                    .unwrap_or(usize::MAX)
            });
            let total: i64 = counts
                .iter()
                .filter_map(|count| count["count"].as_i64())
                .sum();
            let active: i64 = counts
                .iter()
                .filter(|count| {
                    count["status"].as_str().is_some_and(|status| {
                        plan.active_statuses.iter().any(|value| value == status)
                    })
                })
                .filter_map(|count| count["count"].as_i64())
                .sum();
            json!({"total":total,"active":active,"counts":if status_field.is_some(){counts}else{vec![]}})
        };
        let mut overview = None;
        if options.overview {
            let mut area_counts = HashMap::<String, Vec<Value>>::new();
            let mut group_counts = HashMap::<String, Vec<Value>>::new();
            for count in row.try_get::<Json<Vec<Value>>, _>("overview_counts")?.0 {
                let entry = json!({"status":count["status"],"count":count["count"]});
                if let Some(uid) = count["area_uid"].as_str() {
                    area_counts.entry(uid.to_owned()).or_default().push(entry);
                } else if let Some(group) = count["group_name"].as_str() {
                    group_counts
                        .entry(group.to_owned())
                        .or_default()
                        .push(entry);
                }
            }
            let mut areas_by_group = BTreeMap::<_, Vec<Value>>::new();
            for (area, group) in areas.into_iter().zip(groups) {
                let summary = summarize(area_counts.remove(&area.location_uid).unwrap_or_default());
                areas_by_group.entry(group).or_default().push(json!({
                    "area_uid":area.location_uid,"label":area.label,"summary":summary
                }));
            }
            overview = Some(
                areas_by_group
                    .into_iter()
                    .map(|(name, areas)| {
                        let summary = summarize(group_counts.remove(&name).unwrap_or_default());
                        json!({"name":name,"areas":areas,"summary":summary})
                    })
                    .collect::<Vec<_>>(),
            );
        }
        let detail_fields = plan
            .detail_fields
            .iter()
            .filter_map(|key| fields.iter().find(|field| &field.key == key))
            .collect::<Vec<_>>();
        let next = items
            .last()
            .filter(|_| has_more)
            .map(|item| json!({"after_record":item["record_uid"],"after_area":item["area_uid"]}));
        let payload = json!({"module_uid":plan.source_module_uid,"items":items,"detail_fields":detail_fields,"next":next,
            "summary":summarize(counts),"overview":overview,"status_field":status_field});
        tx.commit().await?;
        Ok(payload)
    }
}

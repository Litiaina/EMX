//! Existing operational books on native PostgreSQL. No float amounts, legacy
//! database calls or process-local writer queue. Evidence and receipts commit
//! with balances; explicit compensations never rewrite a posting.
mod journal;
mod read;
mod stock;
#[cfg(test)]
mod tests;
use super::{
    Database, Error, Result,
    accounts::actor,
    configuration,
    modules::{can, event},
    query, records,
    schema::STRUCTURE_LOCK,
    workflow_decisions,
};
use crate::{
    api::books::{self, Action, Command, Configuration, Settings, Source},
    middleware::auth::Claims,
};
use serde_json::{Value, json};
use sqlx_core::{row::Row, transaction::Transaction, types::Json};
use sqlx_postgres::Postgres;
use uuid::Uuid;

fn invalid(message: impl Into<String>) -> Error {
    Error::Validation(message.into())
}
fn add(a: i64, b: i64) -> Result<i64> {
    a.checked_add(b).ok_or_else(|| {
        invalid(
            "This operation exceeds the book's exact-integer balance limit. Nothing was posted.",
        )
    })
}
fn units(value: &str, scale: u32) -> Result<i64> {
    books::parse_units(value, scale).map_err(Error::Validation)
}
async fn load(tx: &mut Transaction<'_, Postgres>, module: &str) -> Result<Configuration> {
    match query("SELECT revision,settings FROM mx_workspace.books WHERE module_uid=$1")
        .bind(module)
        .fetch_optional(&mut **tx)
        .await?
    {
        Some(r) => Ok(Configuration {
            revision: r.try_get("revision")?,
            settings: r.try_get::<Json<Settings>, _>("settings")?.0,
        }),
        None => Ok(Configuration {
            revision: 0,
            settings: Settings::default(),
        }),
    }
}
async fn operator(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    s: &Settings,
) -> Result<()> {
    if !s.operator_levels.contains(&claims.access_level)
        || !can(tx, claims, module, "read").await?
        || !can(tx, claims, module, "update").await?
        || !can(tx, claims, module, "report").await?
    {
        return Err(Error::Forbidden);
    }
    Ok(())
}
async fn admission(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    exclusive: bool,
) -> Result<()> {
    query(if exclusive {
        "SELECT pg_advisory_xact_lock($1)"
    } else {
        "SELECT pg_advisory_xact_lock_shared($1)"
    })
    .bind(STRUCTURE_LOCK)
    .execute(&mut **tx)
    .await?;
    actor(tx, claims, false).await?;
    Ok(())
}
// Scoped sequence locks establish publication order for this book/kind, rather
// than exposing a global identity value allocated by an uncommitted transaction.
async fn sequence(tx: &mut Transaction<'_, Postgres>, module: &str, kind: &str) -> Result<i64> {
    query("INSERT INTO mx_workspace.book_sequences(module_uid,kind,last_value) VALUES($1,$2,1) ON CONFLICT(module_uid,kind) DO UPDATE SET last_value=mx_workspace.book_sequences.last_value+1 WHERE mx_workspace.book_sequences.last_value<9223372036854775807 RETURNING last_value")
        .bind(module).bind(kind).fetch_optional(&mut **tx).await?.ok_or_else(||invalid("The book sequence limit has been reached. Nothing was posted."))?.try_get("last_value").map_err(Into::into)
}
async fn audit(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    kind: &str,
    evidence: Value,
) -> Result<()> {
    let seq = sequence(tx, module, "audit").await?;
    query("INSERT INTO mx_workspace.book_audit(module_uid,sequence,actor_uid,event,evidence,created_at) VALUES($1,$2,$3,$4,$5,$6)").bind(module).bind(seq).bind(&claims.uid).bind(kind).bind(Json(evidence)).bind(chrono::Utc::now().timestamp_millis()).execute(&mut **tx).await?;
    Ok(())
}
type Snapshot = (Option<String>, Option<String>, Option<i64>);
async fn source(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    s: &Settings,
    value: &Option<Source>,
) -> Result<Snapshot> {
    let Some(value) = value else {
        return if s.required_stage.is_empty() {
            Ok((None, None, None))
        } else {
            Err(invalid(
                "This book requires a source record in the configured process stage.",
            ))
        };
    };
    let (_, revision) = match records::visible(tx, claims, module, &value.record_uid, true).await {
        Err(Error::NotFound) => return Err(Error::Forbidden),
        other => other?,
    };
    if revision != value.record_revision {
        return Err(Error::Conflict(
            "The source record changed. Review its latest values before posting.",
        ));
    }
    if !s.required_stage.is_empty() {
        let cfg = configuration::workflow(tx, module).await?;
        let p =
            workflow_decisions::position(tx, &value.record_uid, revision, &cfg.definition).await?;
        if !cfg.definition.enabled
            || !cfg
                .definition
                .states
                .iter()
                .any(|state| state.key == s.required_stage)
            || p.state != s.required_stage
            || p.changed
            || p.revision == 0
        {
            return Err(Error::Conflict(
                "The source record must have a completed decision in the required stage, with no edits since that decision. Review and approve it again before posting.",
            ));
        }
    }
    let snapshot = records::version(tx, &value.record_uid, claims, "book.posted").await?;
    Ok((
        Some(value.record_uid.clone()),
        Some(snapshot),
        Some(revision),
    ))
}
async fn info(tx: &mut Transaction<'_, Postgres>, claims: &Claims, module: &str) -> Result<Value> {
    if !can(tx, claims, module, "read").await? {
        return Err(Error::Forbidden);
    }
    let cfg = load(tx, module).await?;
    let operate = match operator(tx, claims, module, &cfg.settings).await {
        Ok(()) => true,
        Err(Error::Forbidden) => false,
        Err(e) => return Err(e),
    };
    Ok(
        json!({"revision":cfg.revision,"settings":cfg.settings,"can_configure":can(tx,claims,module,"configure").await?,"can_operate":operate}),
    )
}
impl Database {
    pub(crate) async fn workspace_books(&self, claims: &Claims, module: &str) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
            .execute(&mut *tx)
            .await?;
        admission(&mut tx, claims, module, false).await?;
        let value = info(&mut tx, claims, module).await?;
        tx.commit().await?;
        Ok(value)
    }
    pub(crate) async fn save_workspace_books(
        &self,
        claims: &Claims,
        module: &str,
        next: Configuration,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        admission(&mut tx, claims, module, true).await?;
        if !can(&mut tx, claims, module, "configure").await? {
            return Err(Error::Forbidden);
        }
        let old = load(&mut tx, module).await?;
        if old.revision != next.revision {
            return Err(Error::Conflict(
                "Book settings changed. Reload before saving.",
            ));
        }
        let s = &next.settings;
        if s.money_decimals > 6
            || s.stock_decimals > 6
            || s.operator_levels.is_empty()
            || !s.operator_levels.contains(&0)
            || s.operator_levels.iter().any(|n| !matches!(n, 0 | 1 | 2))
            || s.operator_levels.len() > 3
            || (!s.closed_through.is_empty() && !books::date(&s.closed_through))
            || (!s.currency.is_empty()
                && (s.currency.len() != 3 || !s.currency.bytes().all(|b| b.is_ascii_uppercase())))
            || (s.accounting && s.currency.is_empty())
        {
            return Err(invalid(
                "Choose a three-letter currency, 0–6 decimal places, valid book-operator levels including Administrator, and a valid closed-through date.",
            ));
        }
        if !s.required_stage.is_empty() {
            let cfg = configuration::workflow(&mut tx, module).await?;
            if !cfg.definition.enabled
                || !cfg
                    .definition
                    .states
                    .iter()
                    .any(|state| state.key == s.required_stage)
            {
                return Err(invalid(
                    "Choose a stage from this module's enabled process before requiring it for posting.",
                ));
            }
        }
        let r=query("SELECT EXISTS(SELECT 1 FROM mx_workspace.book_journals WHERE module_uid=$1) journals,EXISTS(SELECT 1 FROM mx_workspace.book_items WHERE module_uid=$1) items").bind(module).fetch_one(&mut *tx).await?;
        if (r.try_get::<bool, _>("journals")?
            && (s.money_decimals != old.settings.money_decimals
                || s.currency != old.settings.currency))
            || (r.try_get::<bool, _>("items")? && s.stock_decimals != old.settings.stock_decimals)
        {
            return Err(Error::Conflict(
                "Currency and money precision cannot change after posting. Stock precision cannot change after creating items. This protects existing amounts.",
            ));
        }
        if !old.settings.closed_through.is_empty() && s.closed_through < old.settings.closed_through
        {
            return Err(Error::Conflict(
                "A closed accounting period cannot be reopened or moved backwards.",
            ));
        }
        query("INSERT INTO mx_workspace.books(module_uid,revision,settings) VALUES($1,$2,$3) ON CONFLICT(module_uid) DO UPDATE SET revision=excluded.revision,settings=excluded.settings").bind(module).bind(add(old.revision,1)?).bind(Json(s)).execute(&mut *tx).await?;
        audit(
            &mut tx,
            claims,
            module,
            "settings",
            json!({"before":old.settings,"after":s}),
        )
        .await?;
        let value = info(&mut tx, claims, module).await?;
        tx.commit().await?;
        Ok(value)
    }
    pub(crate) async fn execute_workspace_book(
        &self,
        claims: &Claims,
        module: &str,
        request: Command,
    ) -> Result<Value> {
        self.require_ready()?;
        let op = crate::api::operations::ClientOperation::parse(
            Some(request.operation_uid.clone()),
            &json!(&request),
        )
        .map_err(Error::Validation)?
        .ok_or(Error::Configuration("book operation identity missing"))?;
        let key = Uuid::parse_str(&op.key).map_err(|_| invalid("operation_uid must be a UUID"))?;
        let mut tx = self.pool.begin().await?;
        admission(&mut tx, claims, module, false).await?;
        let scope = format!("books:{module}");
        query("SELECT pg_advisory_xact_lock(hashtextextended($1,0))")
            .bind(format!("{}:{scope}:{key}", claims.uid))
            .execute(&mut *tx)
            .await?;
        // Preserve the original reconciliation contract: an authenticated actor
        // may retrieve only their exact receipt after settings/access changes.
        if let Some(r)=query("SELECT fingerprint,resource_uid FROM mx_workspace.client_operations WHERE actor_uid=$1 AND scope=$2 AND operation_uid=$3").bind(&claims.uid).bind(&scope).bind(key).fetch_optional(&mut *tx).await? {
            if r.try_get::<String,_>("fingerprint")?!=op.fingerprint{return Err(Error::Conflict("This operation was already submitted with different entries. Reconcile the previous save before starting a new one."));}
            let value=json!({"uid":r.try_get::<String,_>("resource_uid")?,"replayed":true});tx.commit().await?;return Ok(value);
        }
        let cfg = load(&mut tx, module).await?;
        operator(&mut tx, claims, module, &cfg.settings).await?;
        if cfg.revision != request.configuration_revision {
            return Err(Error::Conflict(
                "Book settings changed. Refresh the book and review this operation.",
            ));
        }
        let s = &cfg.settings;
        let uid = match &request.action {
            Action::Account {
                code,
                name,
                category,
            } => {
                if !can(&mut tx, claims, module, "configure").await? {
                    return Err(Error::Forbidden);
                }
                if !s.accounting
                    || !books::text(code, 40)
                    || !books::text(name, 120)
                    || !matches!(
                        category.as_str(),
                        "asset" | "liability" | "equity" | "income" | "expense"
                    )
                {
                    return Err(invalid(
                        "Enable accounting and enter an account code, name and category.",
                    ));
                }
                let uid = Uuid::new_v4().to_string();
                let seq = sequence(&mut tx, module, "accounts").await?;
                if query("INSERT INTO mx_workspace.book_accounts(uid,module_uid,sequence,code,name,category) VALUES($1,$2,$3,$4,$5,$6) ON CONFLICT(module_uid,code) DO NOTHING RETURNING uid").bind(&uid).bind(module).bind(seq).bind(code.trim()).bind(name.trim()).bind(category).fetch_optional(&mut *tx).await?.is_none(){return Err(Error::Conflict("This account code already exists in this module."));}
                uid
            }
            Action::Item { code, name, unit } => {
                if !can(&mut tx, claims, module, "configure").await? {
                    return Err(Error::Forbidden);
                }
                if !s.inventory
                    || !books::text(code, 40)
                    || !books::text(name, 120)
                    || !books::text(unit, 40)
                {
                    return Err(invalid(
                        "Enable inventory and enter an item code, name and unit.",
                    ));
                }
                let uid = Uuid::new_v4().to_string();
                let seq = sequence(&mut tx, module, "items").await?;
                if query("INSERT INTO mx_workspace.book_items(uid,module_uid,sequence,code,name,unit) VALUES($1,$2,$3,$4,$5,$6) ON CONFLICT(module_uid,code) DO NOTHING RETURNING uid").bind(&uid).bind(module).bind(seq).bind(code.trim()).bind(name.trim()).bind(unit.trim()).fetch_optional(&mut *tx).await?.is_none(){return Err(Error::Conflict("This item code already exists in this module."));}
                uid
            }
            Action::Journal {
                date,
                description,
                source,
                lines,
            } => {
                journal::post(
                    &mut tx,
                    claims,
                    module,
                    s,
                    date,
                    description,
                    source,
                    lines,
                    None,
                )
                .await?
            }
            Action::Reverse {
                journal_uid,
                date,
                reason,
            } => journal::reverse(&mut tx, claims, module, s, journal_uid, date, reason).await?,
            Action::Stock {
                item_uid,
                movement,
                quantity,
                note,
                source,
            } => {
                stock::move_stock(
                    &mut tx, claims, module, s, item_uid, movement, quantity, note, source,
                )
                .await?
            }
            Action::Reservation {
                reservation_uid,
                action,
                note,
            } => stock::finish(&mut tx, claims, module, s, reservation_uid, action, note).await?,
        };
        audit(
            &mut tx,
            claims,
            module,
            "command",
            json!({"uid":uid,"command":request}),
        )
        .await?;
        query("INSERT INTO mx_workspace.client_operations(actor_uid,scope,operation_uid,fingerprint,resource_uid,created_at) VALUES($1,$2,$3,$4,$5,$6)").bind(&claims.uid).bind(&scope).bind(key).bind(&op.fingerprint).bind(&uid).bind(chrono::Utc::now().timestamp_millis()).execute(&mut *tx).await?;
        event(
            &mut tx,
            claims,
            None,
            "module.books.updated",
            json!({"module_uid":module}),
        )
        .await?;
        tx.commit().await?;
        Ok(json!({"uid":uid,"replayed":false}))
    }
}

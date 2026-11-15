use super::*;
use books::decimal;
fn page(mut items: Vec<Value>) -> Value {
    let more = items.len() > 40;
    items.truncate(40);
    let next = if more {
        items.last().map(|i| i["sequence"].clone())
    } else {
        None
    };
    json!({"items":items,"has_next":more,"next_cursor":next})
}
impl Database {
    pub(crate) async fn list_workspace_books(
        &self,
        claims: &Claims,
        module: &str,
        kind: &str,
        after: i64,
    ) -> Result<Value> {
        self.require_ready()?;
        if after < 0 {
            return Err(invalid("The page cursor must be nonnegative."));
        }
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
            .execute(&mut *tx)
            .await?;
        admission(&mut tx, claims, module, false).await?;
        let cfg = load(&mut tx, module).await?;
        operator(&mut tx, claims, module, &cfg.settings).await?;
        let s = &cfg.settings;
        let mut items = Vec::new();
        match kind {
            "accounts"=>for r in query("SELECT * FROM mx_workspace.book_accounts WHERE module_uid=$1 AND sequence>$2 ORDER BY sequence LIMIT 41").bind(module).bind(after).fetch_all(&mut *tx).await?{
                let d:i64=r.try_get("debit")?;let cr:i64=r.try_get("credit")?;
                items.push(json!({"sequence":r.try_get::<i64,_>("sequence")?,"uid":r.try_get::<String,_>("uid")?,"code":r.try_get::<String,_>("code")?,"name":r.try_get::<String,_>("name")?,"category":r.try_get::<String,_>("category")?,"debit":decimal(d,s.money_decimals),"credit":decimal(cr,s.money_decimals),"balance":decimal(d-cr,s.money_decimals)}));
            },
            "journals"=>for r in query("SELECT j.*,(SELECT uid FROM mx_workspace.book_journals WHERE reversal_of=j.uid) reversed_by FROM mx_workspace.book_journals j WHERE j.module_uid=$1 AND j.sequence>$2 ORDER BY j.sequence LIMIT 41").bind(module).bind(after).fetch_all(&mut *tx).await?{
                items.push(json!({"sequence":r.try_get::<i64,_>("sequence")?,"uid":r.try_get::<String,_>("uid")?,"date":r.try_get::<String,_>("date")?,"description":r.try_get::<String,_>("description")?,"reversal_of":r.try_get::<Option<String>,_>("reversal_of")?,"reversed_by":r.try_get::<Option<String>,_>("reversed_by")?}));
            },
            "items"=>for r in query("SELECT * FROM mx_workspace.book_items WHERE module_uid=$1 AND sequence>$2 ORDER BY sequence LIMIT 41").bind(module).bind(after).fetch_all(&mut *tx).await?{
                let hand:i64=r.try_get("on_hand")?;let reserved:i64=r.try_get("reserved")?;
                items.push(json!({"sequence":r.try_get::<i64,_>("sequence")?,"uid":r.try_get::<String,_>("uid")?,"code":r.try_get::<String,_>("code")?,"name":r.try_get::<String,_>("name")?,"unit":r.try_get::<String,_>("unit")?,"on_hand":decimal(hand,s.stock_decimals),"reserved":decimal(reserved,s.stock_decimals),"available":decimal(hand-reserved,s.stock_decimals)}));
            },
            "reservations"=>for r in query("SELECT r.*,i.code,i.name FROM mx_workspace.book_reservations r JOIN mx_workspace.book_items i ON i.uid=r.item_uid WHERE r.module_uid=$1 AND r.sequence>$2 ORDER BY r.sequence LIMIT 41").bind(module).bind(after).fetch_all(&mut *tx).await?{
                items.push(json!({"sequence":r.try_get::<i64,_>("sequence")?,"uid":r.try_get::<String,_>("uid")?,"item_uid":r.try_get::<String,_>("item_uid")?,"code":r.try_get::<String,_>("code")?,"name":r.try_get::<String,_>("name")?,"quantity":decimal(r.try_get("quantity")?,s.stock_decimals),"status":r.try_get::<String,_>("status")?,"note":r.try_get::<String,_>("note")?,"actor_uid":r.try_get::<String,_>("actor_uid")?}));
            },
            "stock-events"=>for r in query("SELECT e.*,i.code,i.name FROM mx_workspace.book_stock_events e JOIN mx_workspace.book_items i ON i.uid=e.item_uid WHERE e.module_uid=$1 AND e.sequence>$2 ORDER BY e.sequence LIMIT 41").bind(module).bind(after).fetch_all(&mut *tx).await?{
                items.push(json!({"sequence":r.try_get::<i64,_>("sequence")?,"uid":r.try_get::<String,_>("uid")?,"code":r.try_get::<String,_>("code")?,"name":r.try_get::<String,_>("name")?,"movement":r.try_get::<String,_>("movement")?,"quantity":decimal(r.try_get("quantity")?,s.stock_decimals),"on_hand":decimal(r.try_get("on_hand")?,s.stock_decimals),"reserved":decimal(r.try_get("reserved")?,s.stock_decimals),"note":r.try_get::<String,_>("note")?,"actor_uid":r.try_get::<String,_>("actor_uid")?,"created_at":r.try_get::<i64,_>("created_at")?}));
            },
            _=>return Err(invalid("Choose accounts, journals, items, reservations or stock-events.")),
        }
        tx.commit().await?;
        Ok(page(items))
    }
    pub(crate) async fn workspace_book_journal(
        &self,
        claims: &Claims,
        module: &str,
        uid: &str,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
            .execute(&mut *tx)
            .await?;
        admission(&mut tx, claims, module, false).await?;
        let cfg = load(&mut tx, module).await?;
        operator(&mut tx, claims, module, &cfg.settings).await?;
        let r=query("SELECT j.*,u.name actor_name FROM mx_workspace.book_journals j LEFT JOIN mx_workspace.users u ON u.uid=j.actor_uid WHERE j.uid=$1 AND j.module_uid=$2").bind(uid).bind(module).fetch_optional(&mut *tx).await?.ok_or_else(||invalid("This journal was not found in this module."))?;
        let mut source: Option<String> = r.try_get("source_uid")?;
        let mut snapshot: Option<String> = r.try_get("snapshot_uid")?;
        if let Some(source_uid) = &source {
            let source_row=query("SELECT r.creator_uid,m.config FROM mx_workspace.records r JOIN mx_workspace.modules m ON m.uid=r.module_uid WHERE r.uid=$1").bind(source_uid).fetch_optional(&mut *tx).await?;
            let allowed = match source_row {
                None => false,
                Some(row) => {
                    claims.access_level == 0
                        || row.try_get::<Json<Value>, _>("config")?.0["record_visibility"]
                            != "creator"
                        || row.try_get::<String, _>("creator_uid")? == claims.uid
                }
            };
            if !allowed {
                source = None;
                snapshot = None;
            }
        }
        let mut lines = Vec::new();
        for r in query("SELECT account_uid,account_code,account_name,debit,credit FROM mx_workspace.book_lines WHERE journal_uid=$1 ORDER BY position").bind(uid).fetch_all(&mut *tx).await?{
            lines.push(json!({"account_uid":r.try_get::<String,_>("account_uid")?,"code":r.try_get::<String,_>("account_code")?,"name":r.try_get::<String,_>("account_name")?,"debit":decimal(r.try_get("debit")?,cfg.settings.money_decimals),"credit":decimal(r.try_get("credit")?,cfg.settings.money_decimals)}));
        }
        let value = json!({"uid":uid,"date":r.try_get::<String,_>("date")?,"description":r.try_get::<String,_>("description")?,"actor_uid":r.try_get::<String,_>("actor_uid")?,"actor_name":r.try_get::<Option<String>,_>("actor_name")?,"source_uid":source,"snapshot_uid":snapshot,"reversal_of":r.try_get::<Option<String>,_>("reversal_of")?,"created_at":r.try_get::<i64,_>("created_at")?,"lines":lines});
        tx.commit().await?;
        Ok(value)
    }
}

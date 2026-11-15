use super::*;
use books::decimal;
fn enabled(s: &Settings) -> Result<()> {
    if s.inventory {
        Ok(())
    } else {
        Err(invalid(
            "Inventory is disabled. Existing movements remain available.",
        ))
    }
}
async fn item(tx: &mut Transaction<'_, Postgres>, module: &str, uid: &str) -> Result<(i64, i64)> {
    let r=query("SELECT on_hand,reserved FROM mx_workspace.book_items WHERE uid=$1 AND module_uid=$2 FOR UPDATE").bind(uid).bind(module).fetch_optional(&mut **tx).await?.ok_or_else(||invalid("Choose an item belonging to this module."))?;
    Ok((r.try_get("on_hand")?, r.try_get("reserved")?))
}
async fn movement(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    item: &str,
    kind: &str,
    q: i64,
    hand: i64,
    reserved: i64,
    note: &str,
    source: Snapshot,
    reservation: Option<&str>,
) -> Result<String> {
    let uid = Uuid::new_v4().to_string();
    let seq = sequence(tx, module, "stock-events").await?;
    query(
        "UPDATE mx_workspace.book_items SET on_hand=$2,reserved=$3 WHERE uid=$1 AND module_uid=$4",
    )
    .bind(item)
    .bind(hand)
    .bind(reserved)
    .bind(module)
    .execute(&mut **tx)
    .await?;
    query("INSERT INTO mx_workspace.book_stock_events(uid,module_uid,sequence,item_uid,movement,quantity,on_hand,reserved,note,actor_uid,source_uid,snapshot_uid,source_revision,reservation_uid,created_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15)")
        .bind(&uid).bind(module).bind(seq).bind(item).bind(kind).bind(q).bind(hand).bind(reserved).bind(note.trim()).bind(&claims.uid).bind(source.0).bind(source.1).bind(source.2).bind(reservation).bind(chrono::Utc::now().timestamp_millis()).execute(&mut **tx).await?;
    Ok(uid)
}
pub(super) async fn move_stock(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    s: &Settings,
    uid: &str,
    kind: &str,
    quantity: &str,
    note: &str,
    src: &Option<Source>,
) -> Result<String> {
    enabled(s)?;
    if !books::multiline(note, 1000) || !matches!(kind, "receive" | "issue" | "reserve") {
        return Err(invalid(
            "Choose Receive, Issue or Reserve and enter an explanation.",
        ));
    }
    let q = units(quantity, s.stock_decimals)?;
    let source = source(tx, claims, module, s, src).await?;
    let (hand, reserved) = item(tx, module, uid).await?;
    if kind != "receive" && q > hand - reserved {
        return Err(Error::ConflictDetail(format!(
            "Only {} is available. Reserved stock cannot be issued or reserved twice.",
            decimal(hand - reserved, s.stock_decimals)
        )));
    }
    let (next_hand, next_reserved) = match kind {
        "receive" => (add(hand, q)?, reserved),
        "issue" => (hand - q, reserved),
        _ => (hand, add(reserved, q)?),
    };
    let reservation = if kind == "reserve" {
        let r = Uuid::new_v4().to_string();
        let seq = sequence(tx, module, "reservations").await?;
        query("INSERT INTO mx_workspace.book_reservations(uid,module_uid,sequence,item_uid,quantity,status,note,actor_uid,created_at) VALUES($1,$2,$3,$4,$5,'held',$6,$7,$8)").bind(&r).bind(module).bind(seq).bind(uid).bind(q).bind(note.trim()).bind(&claims.uid).bind(chrono::Utc::now().timestamp_millis()).execute(&mut **tx).await?;
        Some(r)
    } else {
        None
    };
    movement(
        tx,
        claims,
        module,
        uid,
        kind,
        q,
        next_hand,
        next_reserved,
        note,
        source,
        reservation.as_deref(),
    )
    .await
}
pub(super) async fn finish(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    s: &Settings,
    uid: &str,
    action: &str,
    note: &str,
) -> Result<String> {
    if action != "release" {
        enabled(s)?;
    }
    if !matches!(action, "release" | "consume") || !books::multiline(note, 1000) {
        return Err(invalid(
            "Choose Release or Consume and explain the decision.",
        ));
    }
    let selected =
        query("SELECT item_uid FROM mx_workspace.book_reservations WHERE uid=$1 AND module_uid=$2")
            .bind(uid)
            .bind(module)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or_else(|| invalid("This reservation does not belong to the module."))?
            .try_get::<String, _>("item_uid")?;
    // All mutations lock the item before its reservation. Mapping/quantity are
    // immutable, and status is checked again after waiting for that item.
    let (hand, reserved) = item(tx, module, &selected).await?;
    let r=query("SELECT quantity,status FROM mx_workspace.book_reservations WHERE uid=$1 AND module_uid=$2 FOR UPDATE").bind(uid).bind(module).fetch_one(&mut **tx).await?;
    if r.try_get::<String, _>("status")? != "held" {
        return Err(Error::Conflict(
            "This reservation was already released or consumed. It cannot be used twice.",
        ));
    }
    let q: i64 = r.try_get("quantity")?;
    if q > reserved || q > hand {
        return Err(Error::Conflict(
            "Reservation balances need administrator attention. Nothing was changed.",
        ));
    }
    query("UPDATE mx_workspace.book_reservations SET status=$2 WHERE uid=$1")
        .bind(uid)
        .bind(if action == "release" {
            "released"
        } else {
            "consumed"
        })
        .execute(&mut **tx)
        .await?;
    movement(
        tx,
        claims,
        module,
        &selected,
        action,
        q,
        if action == "consume" { hand - q } else { hand },
        reserved - q,
        note,
        (None, None, None),
        Some(uid),
    )
    .await
}

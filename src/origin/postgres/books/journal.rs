use super::*;
use books::{Line, decimal};
use std::collections::{BTreeMap, BTreeSet};

pub(super) async fn post(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    s: &Settings,
    day: &str,
    description: &str,
    src: &Option<Source>,
    lines: &[Line],
    reversal: Option<&str>,
) -> Result<String> {
    if !s.accounting {
        return Err(invalid(
            "Accounting is disabled. Existing journals remain available.",
        ));
    }
    if !books::date(day) || (!s.closed_through.is_empty() && day <= s.closed_through.as_str()) {
        return Err(invalid(
            "Choose a valid posting date after the closed accounting period.",
        ));
    }
    if !books::multiline(description, 1000) || !(2..=100).contains(&lines.len()) {
        return Err(invalid("Enter an explanation and 2–100 journal lines."));
    }
    let mut parsed = Vec::new();
    let mut debit = 0;
    let mut credit = 0;
    let mut keys = BTreeSet::new();
    for line in lines {
        let d = if line.debit.is_empty() {
            0
        } else {
            units(&line.debit, s.money_decimals)?
        };
        let cr = if line.credit.is_empty() {
            0
        } else {
            units(&line.credit, s.money_decimals)?
        };
        if (d == 0) == (cr == 0) {
            return Err(invalid(
                "Each journal line must have a debit OR a credit, not both. Leave the other amount blank.",
            ));
        }
        if !keys.insert(line.account_uid.clone()) {
            return Err(invalid(
                "Combine repeated entries for the same account into one journal line.",
            ));
        }
        debit = add(debit, d)?;
        credit = add(credit, cr)?;
        parsed.push((&line.account_uid, d, cr));
    }
    if debit != credit {
        return Err(invalid(format!(
            "The journal does not balance: debit {} {}, credit {} {}. Nothing was posted.",
            decimal(debit, s.money_decimals),
            s.currency,
            decimal(credit, s.money_decimals),
            s.currency
        )));
    }
    let source = if reversal.is_some() {
        (None, None, None)
    } else {
        source(tx, claims, module, s, src).await?
    };
    // Stable account order prevents overlapping multi-account posts from taking
    // opposite lock orders. Balances are read only after obtaining these locks.
    let keys: Vec<_> = keys.into_iter().collect();
    let rows=query("SELECT uid,code,name,debit,credit FROM mx_workspace.book_accounts WHERE module_uid=$1 AND uid=ANY($2) ORDER BY uid COLLATE \"C\" FOR UPDATE").bind(module).bind(&keys).fetch_all(&mut **tx).await?;
    if rows.len() != keys.len() {
        return Err(invalid(
            "One journal account no longer belongs to this book.",
        ));
    }
    let mut accounts = BTreeMap::new();
    for r in rows {
        accounts.insert(
            r.try_get::<String, _>("uid")?,
            (
                r.try_get::<String, _>("code")?,
                r.try_get::<String, _>("name")?,
                r.try_get::<i64, _>("debit")?,
                r.try_get::<i64, _>("credit")?,
            ),
        );
    }
    let uid = Uuid::new_v4().to_string();
    let seq = sequence(tx, module, "journals").await?;
    query("INSERT INTO mx_workspace.book_journals(uid,module_uid,sequence,date,description,actor_uid,source_uid,snapshot_uid,source_revision,reversal_of,created_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)")
        .bind(&uid).bind(module).bind(seq).bind(day).bind(description.trim()).bind(&claims.uid).bind(source.0).bind(source.1).bind(source.2).bind(reversal).bind(chrono::Utc::now().timestamp_millis()).execute(&mut **tx).await?;
    for (position, (account, d, cr)) in parsed.into_iter().enumerate() {
        let (code, name, total_d, total_cr) = accounts
            .get(account)
            .ok_or(Error::Configuration("locked book account missing"))?;
        let next_d = add(*total_d, d)?;
        let next_cr = add(*total_cr, cr)?;
        query("INSERT INTO mx_workspace.book_lines(journal_uid,module_uid,position,account_uid,account_code,account_name,debit,credit) VALUES($1,$2,$3,$4,$5,$6,$7,$8)").bind(&uid).bind(module).bind(position as i64).bind(account).bind(code).bind(name).bind(d).bind(cr).execute(&mut **tx).await?;
        query("UPDATE mx_workspace.book_accounts SET debit=$2,credit=$3 WHERE uid=$1")
            .bind(account)
            .bind(next_d)
            .bind(next_cr)
            .execute(&mut **tx)
            .await?;
    }
    Ok(uid)
}
pub(super) async fn reverse(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    s: &Settings,
    uid: &str,
    day: &str,
    reason: &str,
) -> Result<String> {
    if !books::multiline(reason, 900) {
        return Err(invalid("Explain why this journal needs reversing."));
    }
    let r=query("SELECT date,reversal_of FROM mx_workspace.book_journals WHERE uid=$1 AND module_uid=$2 FOR UPDATE").bind(uid).bind(module).fetch_optional(&mut **tx).await?.ok_or_else(||invalid("The original journal was not found in this module."))?;
    let reversed: bool = query(
        "SELECT EXISTS(SELECT 1 FROM mx_workspace.book_journals WHERE reversal_of=$1) present",
    )
    .bind(uid)
    .fetch_one(&mut **tx)
    .await?
    .try_get("present")?;
    if r.try_get::<Option<String>, _>("reversal_of")?.is_some() || reversed {
        return Err(Error::Conflict(
            "This journal is already a reversal or has already been reversed.",
        ));
    }
    if day < r.try_get::<String, _>("date")?.as_str() {
        return Err(invalid("A reversal cannot predate its original journal."));
    }
    let mut lines = Vec::new();
    for r in query("SELECT account_uid,debit,credit FROM mx_workspace.book_lines WHERE journal_uid=$1 ORDER BY position").bind(uid).fetch_all(&mut **tx).await? {
        let d:i64=r.try_get("credit")?;let cr:i64=r.try_get("debit")?;
        lines.push(Line{account_uid:r.try_get("account_uid")?,debit:if d==0 {String::new()}else{decimal(d,s.money_decimals)},credit:if cr==0 {String::new()}else{decimal(cr,s.money_decimals)}});
    }
    post(
        tx,
        claims,
        module,
        s,
        day,
        &format!("Reversal: {reason}"),
        &None,
        &lines,
        Some(uid),
    )
    .await
}

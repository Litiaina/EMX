//! Bounded native cleanup. Only an exact owning server's successful delete ACK
//! permits PostgreSQL to release committed budget; an arbitrary 404 is NOT ACK.
use super::{
    postgres::{Database, Error, Result},
    storage,
};
use std::time::Duration;
use uuid::Uuid;

pub(crate) async fn batch(db: &Database) -> Result<usize> {
    let cancelled = db.cancel_drive_storage_batch().await?;
    db.schedule_retirements().await?;
    let mut tasks = tokio::task::JoinSet::new();
    let mut failure = None;
    for _ in 0..4 {
        let claim = match db.claim_purge(Uuid::new_v4(), 300).await {
            Ok(Some(claim)) => claim,
            Ok(None) => break,
            Err(e) => {
                failure = Some(e);
                break;
            }
        };
        let db = db.clone();
        tasks.spawn(async move {
            let result=async {
                let route=db.route(claim.object_uid).await?;
                if route.object.state!="retiring" {return Err(Error::Identity);}
                let key=route.object.link_key.clone().ok_or(Error::Identity)?;
                let client=storage::client(&route).await?;
                let mut connection=client.connect().await.map_err(storage::failure)?;
                connection.purge(key.clone()).await.map_err(storage::failure)?;
                drop(connection);
                db.acknowledge_purge(&claim,route.object.node_uid,&key).await
            }.await;
            if let Err(error)=result {
                db.defer_purge(&claim).await?;
                // Error Display contains status/code only, never native keys.
                tracing::warn!(error=%error,"Origin native cleanup deferred; original ownership and job retained");
                Ok(false)
            } else {Ok::<_,Error>(true)}
        });
    }
    let mut completed = cancelled;
    // Join admitted workers, including an error in another task. Dropping a
    // JoinSet early must not cancel an in-flight deletion and discard its ACK.
    while let Some(result) = tasks.join_next().await {
        match result {
            Ok(Ok(true)) => completed += 1,
            Ok(Ok(false)) => {}
            Ok(Err(e)) => {
                failure = Some(e);
            }
            Err(_) => {
                failure = Some(Error::Storage(503));
            }
        }
    }
    if let Some(e) = failure {
        Err(e)
    } else {
        Ok(completed)
    }
}
pub(crate) async fn worker(db: Database, mut stop: tokio::sync::oneshot::Receiver<()>) {
    let mut timer = tokio::time::interval(Duration::from_secs(10));
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {_=&mut stop=>break,_=timer.tick()=>{}}
        if let Err(error) = batch(&db).await {
            tracing::warn!(error=%error,"Origin cleanup batch deferred");
        }
    }
}

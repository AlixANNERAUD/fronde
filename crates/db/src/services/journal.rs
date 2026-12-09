use crate::{DatabaseConnection, begin_write};
use chrono::{DateTime, TimeDelta, Utc};
use fronde_entity::{service_journal, service_leases, services};
use sea_orm::sea_query::{Expr, OnConflict};
use sea_orm::{
    ColumnTrait, ConnectionTrait, EntityTrait, ExprTrait, QueryFilter, QueryOrder, QuerySelect, Set,
};

pub use service_journal::Model as Entry;

pub const BODY_LIMIT: usize = 16 * 1024;
pub const PAGE_SIZE: u64 = 25;
const LEASE_DURATION: TimeDelta = TimeDelta::minutes(30);

#[derive(Debug, PartialEq, Eq)]
pub enum WriteAccess {
    Allowed,
    ReadOnly,
    LeaseRequired,
    LeaseExpired,
    LeaseSpent,
    Missing,
}

pub async fn open_lease(
    db: &DatabaseConnection,
    service: &str,
    thread: i64,
    writes: u32,
    now: DateTime<Utc>,
) -> anyhow::Result<DateTime<Utc>> {
    let transaction = begin_write(db).await?;
    anyhow::ensure!(
        services::Entity::find_by_id(service)
            .one(&transaction)
            .await?
            .is_some_and(|row| row.policy == "lease"),
        "Choose a service with the lease policy."
    );
    let expires_at = now + LEASE_DURATION;
    service_leases::Entity::insert(service_leases::ActiveModel {
        service: Set(service.to_owned()),
        thread: Set(thread),
        expires_at: Set(expires_at),
        remaining: Set(i64::from(writes)),
    })
    .on_conflict(
        OnConflict::columns([
            service_leases::Column::Service,
            service_leases::Column::Thread,
        ])
        .update_columns([
            service_leases::Column::ExpiresAt,
            service_leases::Column::Remaining,
        ])
        .to_owned(),
    )
    .exec(&transaction)
    .await?;
    transaction.commit().await?;
    Ok(expires_at)
}

/// Check whether a write can proceed before waiting for site permission.
pub async fn check_write(
    db: &DatabaseConnection,
    service: &str,
    thread: Option<i64>,
    now: DateTime<Utc>,
) -> anyhow::Result<WriteAccess> {
    write_access(db, service, thread, now, false).await
}

/// Check the current policy and spend a write in one transaction. A request spends its write
/// before it leaves Fronde. A failed connection may still have sent part of a request.
pub async fn authorize_write(
    db: &DatabaseConnection,
    service: &str,
    thread: Option<i64>,
    now: DateTime<Utc>,
) -> anyhow::Result<WriteAccess> {
    let transaction = begin_write(db).await?;
    let access = write_access(&transaction, service, thread, now, true).await?;
    transaction.commit().await?;
    Ok(access)
}

async fn write_access(
    db: &impl ConnectionTrait,
    service: &str,
    thread: Option<i64>,
    now: DateTime<Utc>,
    spend: bool,
) -> anyhow::Result<WriteAccess> {
    let Some(settings) = services::Entity::find_by_id(service).one(db).await? else {
        return Ok(WriteAccess::Missing);
    };
    Ok(match (settings.policy.as_str(), thread) {
        ("allow", _) => WriteAccess::Allowed,
        ("lease", Some(thread)) => {
            if spend {
                let spent = service_leases::Entity::update_many()
                    .col_expr(
                        service_leases::Column::Remaining,
                        Expr::col(service_leases::Column::Remaining).sub(1),
                    )
                    .filter(service_leases::Column::Service.eq(service))
                    .filter(service_leases::Column::Thread.eq(thread))
                    .filter(service_leases::Column::Remaining.gt(0))
                    .filter(service_leases::Column::ExpiresAt.gt(now))
                    .exec(db)
                    .await?;
                if spent.rows_affected == 1 {
                    return Ok(WriteAccess::Allowed);
                }
            }
            match service_leases::Entity::find_by_id((service.to_owned(), thread))
                .one(db)
                .await?
            {
                Some(lease) if lease.expires_at <= now => WriteAccess::LeaseExpired,
                Some(lease) if !spend && lease.remaining > 0 => WriteAccess::Allowed,
                Some(_) => WriteAccess::LeaseSpent,
                None => WriteAccess::LeaseRequired,
            }
        }
        ("lease", None) => WriteAccess::LeaseRequired,
        _ => WriteAccess::ReadOnly,
    })
}

pub async fn start(
    db: &DatabaseConnection,
    thread: Option<i64>,
    service: &str,
    method: &str,
    host: &str,
    path: &str,
) -> anyhow::Result<i64> {
    let row = service_journal::Entity::insert(service_journal::ActiveModel {
        at: Set(Utc::now()),
        thread: Set(thread),
        service: Set(service.to_owned()),
        method: Set(method.to_owned()),
        host: Set(host.to_owned()),
        path: Set(path.to_owned()),
        ..Default::default()
    })
    .exec(db)
    .await?;
    Ok(row.last_insert_id)
}

pub async fn finish(
    db: &DatabaseConnection,
    id: i64,
    status: u16,
    request_body: String,
    response_body: String,
) -> anyhow::Result<()> {
    service_journal::Entity::update(service_journal::ActiveModel {
        id: Set(id),
        status: Set(Some(i64::from(status))),
        request_body: Set(request_body),
        response_body: Set(response_body),
        ..Default::default()
    })
    .exec(db)
    .await?;
    Ok(())
}

pub async fn page(
    db: &DatabaseConnection,
    service: &str,
    since: Option<DateTime<Utc>>,
    after: i64,
) -> anyhow::Result<Vec<Entry>> {
    let mut query = service_journal::Entity::find()
        .filter(service_journal::Column::Service.eq(service))
        .filter(service_journal::Column::Id.gt(after))
        .order_by_asc(service_journal::Column::Id)
        .limit(PAGE_SIZE);
    if let Some(since) = since {
        query = query.filter(service_journal::Column::At.gte(since));
    }
    Ok(query.all(db).await?)
}

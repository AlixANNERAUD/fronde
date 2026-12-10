//! The folders where the owner always lets an agent run a command ("Toujours pour ce dossier").
//! A row approves exactly its canonical folder; with `write`, also writing there. The hub
//! decides what they approve; nothing here does.

use chrono::Utc;
use fronde_entity::exec_approvals;
use sea_orm::sea_query::OnConflict;
use sea_orm::{ConnectionTrait, DbErr, EntityTrait, Set};

pub use exec_approvals::Model as ExecApproval;

/// The approval of `folder`, if the owner gave one.
pub async fn find<C: ConnectionTrait>(db: &C, folder: &str) -> Result<Option<ExecApproval>, DbErr> {
    exec_approvals::Entity::find_by_id(folder).one(db).await
}

/// Approves `folder`, for writing too when `write`. An approval to write stays one when the
/// folder is approved again to read.
pub async fn add<C: ConnectionTrait>(db: &C, folder: &str, write: bool) -> Result<(), DbErr> {
    let write = write || find(db, folder).await?.is_some_and(|found| found.write);
    exec_approvals::Entity::insert(exec_approvals::ActiveModel {
        folder: Set(folder.to_owned()),
        write: Set(write),
        approved_at: Set(Utc::now()),
    })
    .on_conflict(
        OnConflict::column(exec_approvals::Column::Folder)
            .update_columns([
                exec_approvals::Column::Write,
                exec_approvals::Column::ApprovedAt,
            ])
            .to_owned(),
    )
    .exec(db)
    .await?;
    Ok(())
}

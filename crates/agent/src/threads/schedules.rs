use anyhow::Context as _;
use chrono::{DateTime, Utc};
use fronde_entity::{schedules, threads};
use fronde_protocol::{Card, Event, RequestId};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, sea_query::Expr};

use super::{Background, StartedBy, ThreadId, Threads};

impl Threads {
    /// Advance the schedule and create its thread together so concurrent ticks and removal use
    /// the same decision. A missed series advances from now and starts at most one thread.
    pub async fn run_schedule(
        &self,
        schedule: &schedules::Model,
        now: DateTime<Utc>,
        next: DateTime<Utc>,
    ) -> anyhow::Result<()> {
        let starting = self.schedule_block(schedule, now);
        let transaction = fronde_db::begin_write(&self.db).await?;
        let mut advance = schedules::Entity::update_many()
            .col_expr(schedules::Column::NextRun, Expr::value(next))
            .filter(schedules::Column::Id.eq(schedule.id))
            .filter(schedules::Column::Enabled.eq(true))
            .filter(schedules::Column::NextRun.eq(schedule.next_run))
            .filter(schedules::Column::NextRun.lte(now));
        if starting.is_none() {
            advance = advance.col_expr(schedules::Column::LastRun, Expr::value(now));
        }
        if advance.exec(&transaction).await?.rows_affected == 0 {
            return Ok(());
        }
        if let Some(reason) = starting {
            transaction.commit().await?;
            self.main()
                .log()
                .append(Event::Notice {
                    text: format!(
                        "Planning n° {} « {} » : {reason}",
                        schedule.id, schedule.title
                    ),
                })
                .await?;
            return Ok(());
        }
        let row = self
            .insert(
                &transaction,
                StartedBy::Schedule(schedule.id),
                None,
                Some(&schedule.provider),
                &format!("Planning : {}", schedule.title),
                None,
                schedule.account.as_deref(),
            )
            .await?;
        transaction.commit().await?;
        let assistant = self
            .assistant(row.id)
            .await?
            .context("scheduled thread disappeared")?;
        let result = assistant
            .try_send(
                schedule.task.clone(),
                Some(format!("Planning n° {}", schedule.id)),
            )
            .await;
        self.changes.notify();
        result
            .map_err(|refused| {
                anyhow::anyhow!("the scheduled thread refused its first message: {refused:?}")
            })?
            .context("cannot write the scheduled task to its thread")?;
        Ok(())
    }

    fn schedule_block(
        &self,
        schedule: &schedules::Model,
        now: DateTime<Utc>,
    ) -> Option<&'static str> {
        if self.pool.others.is_none() {
            return Some(
                "exécution ignorée. Augmente max_running dans [threads] pour lancer les plannings.",
            );
        }
        if schedule.provider != self.spec.provider.id {
            return Some("exécution ignorée. Le fournisseur du planning n’est plus configuré.");
        }
        let account = match schedule.account.as_deref() {
            Some(name) => self.accounts().get(&schedule.provider, name),
            None => self.accounts().default_of(&schedule.provider),
        };
        let Some(account) = account else {
            return Some("exécution ignorée. Configure le compte du planning.");
        };
        if matches!(
            self.background_at(&account.account, now),
            Background::Paused(_)
        ) {
            return Some("exécution ignorée. La réserve de l’abonnement est atteinte.");
        }
        None
    }

    /// End waits that reached the schedule limit. A regular answer can win before cancellation.
    pub async fn end_schedule_waits(&self, before: DateTime<Utc>) -> anyhow::Result<()> {
        let Some(requests) = self.requests.get().and_then(std::sync::Weak::upgrade) else {
            return Ok(());
        };
        for waiting in requests.pending_before(before).await? {
            let Some(row) = threads::Entity::find()
                .filter(threads::Column::Topic.eq(&waiting.topic))
                .filter(threads::Column::StartedBy.like("schedule:%"))
                .one(&self.db)
                .await?
            else {
                continue;
            };
            let Some(assistant) = self.assistant(ThreadId(row.id)).await? else {
                continue;
            };
            let missing = match &waiting.card {
                Card::Form { fields, .. } if !fields.is_empty() => {
                    let labels: Vec<_> = fields.iter().map(|field| field.label()).collect();
                    labels.join(" ; ")
                }
                Card::Form { message, .. } => message.clone(),
                Card::Permission { title, .. } => format!("autorisation pour {title}"),
                Card::Secret { label, .. } => format!("secret « {label} »"),
            };
            let (missing, cut) = fronde_protocol::text::readable(&missing, 300);
            let missing = missing.split_whitespace().collect::<Vec<_>>().join(" ");
            let suffix = if cut { "…" } else { "" };
            assistant
                .expire_scheduled_request(
                    &requests,
                    waiting.id,
                    waiting.turn,
                    format!("Exécution arrêtée. Réponse attendue : {missing}{suffix}"),
                )
                .await?;
        }
        Ok(())
    }
}

/// The node has no remote notification transport yet.
pub(crate) fn notify(schedule: i64, thread: ThreadId, request: RequestId) {
    tracing::info!(schedule, %thread, %request, "scheduled run is waiting for an answer");
}

use std::time::Duration;

use anyhow::Context as _;
use chrono::{DateTime, TimeDelta, Utc};
use fronde_entity::schedules;
use fronde_protocol::{Card, Event};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, sea_query::Expr};

use super::children::{MAX_CHAIN, check_background_provider};
use super::{Background, StartedBy, ThreadId, Threads};

/// How long a card of a scheduled run stays open past the wait limit, so that the scheduler ends
/// it, also after a short stop of the node.
pub(super) const SCHEDULE_CARD_MARGIN: Duration = Duration::from_secs(60 * 60);

/// When a schedule tries again if the reset of the usage window that holds it is unknown.
const RESERVE_RETRY: TimeDelta = TimeDelta::hours(1);

/// Why a due schedule starts no run.
enum Hold {
    /// This occurrence is lost.
    Skip(&'static str),
    /// The schedule is due again at this time.
    Pause(DateTime<Utc>),
}

impl Threads {
    /// Advance the schedule and create its thread together so concurrent ticks and removal use
    /// the same decision. A missed series advances from now and starts at most one thread. A stop
    /// of the node between the commit and the first message loses that run.
    pub async fn run_schedule(
        &self,
        schedule: &schedules::Model,
        now: DateTime<Utc>,
        next: DateTime<Utc>,
    ) -> anyhow::Result<()> {
        let hold = if self.run_active(schedule.id).await? {
            Some(Hold::Skip(
                "exécution ignorée. L’exécution précédente est encore en cours.",
            ))
        } else {
            self.schedule_hold(schedule, now)
        };
        let next = match hold {
            Some(Hold::Pause(retry)) => retry,
            _ => next,
        };
        let transaction = fronde_db::begin_write(&self.db).await?;
        let mut advance = schedules::Entity::update_many()
            .col_expr(schedules::Column::NextRun, Expr::value(next))
            .filter(schedules::Column::Id.eq(schedule.id))
            .filter(schedules::Column::Enabled.eq(true))
            .filter(schedules::Column::NextRun.eq(schedule.next_run))
            .filter(schedules::Column::NextRun.lte(now));
        if hold.is_none() {
            advance = advance.col_expr(schedules::Column::LastRun, Expr::value(now));
        }
        if advance.exec(&transaction).await?.rows_affected == 0 {
            return Ok(());
        }
        if let Some(hold) = hold {
            transaction.commit().await?;
            let reason = match hold {
                Hold::Skip(reason) => reason,
                Hold::Pause(_) => "exécution reportée. La réserve de l’abonnement est atteinte.",
            };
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
        let (row, _) = self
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

    /// Whether a run of `schedule` is still active: a turn runs or waits for an agent slot, or a
    /// card is open, in the thread of the run or in a sub-agent of it.
    async fn run_active(&self, schedule: i64) -> anyhow::Result<bool> {
        let mut active = Vec::new();
        // A thread that is not open runs no turn.
        let open: Vec<_> = self.open.lock().await.values().cloned().collect();
        for assistant in open {
            if assistant.current_turn().await.is_some() {
                active.push(assistant.thread());
            }
        }
        if let Some(requests) = self.requests.get().and_then(std::sync::Weak::upgrade) {
            for topic in requests.pending_by_topic().await?.keys() {
                active.extend(self.id_of_topic(topic).await?);
            }
        }
        for thread in active {
            if let Some(run) = self.schedule_run(thread).await?
                && self.existing(run).await?.started_by == StartedBy::Schedule(schedule)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn schedule_hold(&self, schedule: &schedules::Model, now: DateTime<Utc>) -> Option<Hold> {
        // A stored schedule can name a provider that a proposal refuses: the default provider of
        // the node changes with its configuration.
        if check_background_provider(&schedule.provider).is_err() {
            return Some(Hold::Skip(
                "exécution ignorée. Antigravity ne lance aucune exécution planifiée. Recrée le planning avec claude, codex ou opencode.",
            ));
        }
        if self.pool.others.is_none() {
            return Some(Hold::Skip(
                "exécution ignorée. Augmente max_running dans [threads] pour lancer les plannings.",
            ));
        }
        if !self.providers().contains(&schedule.provider.as_str()) {
            return Some(Hold::Skip(
                "exécution ignorée. Le fournisseur du planning n’est plus configuré.",
            ));
        }
        let account = match schedule.account.as_deref() {
            Some(name) => self.accounts().get(&schedule.provider, name),
            None => self.accounts().default_of(&schedule.provider),
        };
        let Some(account) = account else {
            return Some(Hold::Skip(
                "exécution ignorée. Configure le compte du planning.",
            ));
        };
        self.reserve_retry(&account.account, now).map(Hold::Pause)
    }

    /// When work on `account` may try again, if the subscription reserve holds it now.
    fn reserve_retry(&self, account: &str, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        match self.background(account) {
            Background::Paused(pause) => Some(
                pause
                    .resets_at
                    .filter(|reset| *reset > now)
                    .unwrap_or(now + RESERVE_RETRY),
            ),
            Background::Allowed { .. } | Background::Unknown => None,
        }
    }

    /// Makes `schedule` due again when the reserve of `account` allows, for a run that reached
    /// the reserve while it waited for an agent slot. Whether it did.
    pub(crate) async fn postpone_schedule(
        &self,
        schedule: i64,
        account: &str,
    ) -> anyhow::Result<bool> {
        let Some(retry) = self.reserve_retry(account, Utc::now()) else {
            return Ok(false);
        };
        schedules::Entity::update_many()
            .col_expr(schedules::Column::NextRun, Expr::value(retry))
            .filter(schedules::Column::Id.eq(schedule))
            .exec(&self.db)
            .await?;
        Ok(true)
    }

    /// The thread of the scheduled run that thread `id` belongs to: itself, or the thread above
    /// it for a sub-agent. `None` outside a scheduled run.
    pub(super) async fn schedule_run(&self, id: ThreadId) -> anyhow::Result<Option<ThreadId>> {
        let mut current = id;
        for _ in 0..MAX_CHAIN {
            let Some(row) = self.get(current).await? else {
                break;
            };
            if matches!(row.started_by, StartedBy::Schedule(_)) {
                return Ok(Some(current));
            }
            let Some(parent) = row.parent else {
                break;
            };
            current = parent;
        }
        Ok(None)
    }

    /// Ends the scheduled runs whose card opened before `before`: closes the card, stops the run
    /// with its sub-agents if the turn that asked still runs, and says what is missing. A regular
    /// answer can win before the cancellation.
    pub async fn end_schedule_waits(&self, before: DateTime<Utc>) -> anyhow::Result<()> {
        let Some(requests) = self.requests.get().and_then(std::sync::Weak::upgrade) else {
            return Ok(());
        };
        for waiting in requests.pending_before(before).await? {
            let Some(id) = self.id_of_topic(&waiting.topic).await? else {
                continue;
            };
            let Some(run) = self.schedule_run(id).await? else {
                continue;
            };
            let Some(assistant) = self.assistant(id).await? else {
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
            let notice = format!("Exécution arrêtée. Réponse attendue : {missing}{suffix}");
            let starting = self.children.starting.lock().await;
            let stopped = assistant
                .expire_scheduled_request(&requests, waiting.id, waiting.turn, notice.clone())
                .await?;
            let Some(stopped) = stopped else {
                continue;
            };
            if stopped {
                self.stop_tree(run, false, &starting).await?;
            }
            if run != id
                && let Some(run) = self.assistant(run).await?
            {
                run.log().append(Event::Notice { text: notice }).await?;
            }
        }
        Ok(())
    }
}

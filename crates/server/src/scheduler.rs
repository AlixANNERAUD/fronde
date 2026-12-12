use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use chrono_tz::Tz;
use fronde_agent::threads::Threads;
use fronde_db::DatabaseConnection;
use fronde_hub::schedules::{Rule, due};

const CHECK_EVERY: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub(crate) struct Scheduler {
    db: DatabaseConnection,
    threads: Arc<Threads>,
    timezone: Tz,
}

impl Scheduler {
    pub(crate) fn new(db: DatabaseConnection, threads: Arc<Threads>, timezone: Tz) -> Self {
        Self {
            db,
            threads,
            timezone,
        }
    }

    pub(crate) async fn run(self) {
        let mut ticks = tokio::time::interval(CHECK_EVERY);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            ticks.tick().await;
            self.tick(Utc::now()).await;
        }
    }

    async fn tick(&self, now: DateTime<Utc>) {
        match due(&self.db, now).await {
            Ok(schedules) => {
                for schedule in schedules {
                    let result = async {
                        let next = Rule::parse(&schedule.rule)?.next(now, self.timezone)?;
                        self.threads
                            .run_schedule(&schedule, now, next.to_utc())
                            .await
                    }
                    .await;
                    if let Err(error) = result {
                        tracing::error!("cannot run schedule {}: {error:#}", schedule.id);
                    }
                }
            }
            Err(error) => tracing::error!("cannot read due schedules: {error:#}"),
        }
        if let Err(error) = self.threads.end_snoozes(now).await {
            tracing::error!("cannot end the snoozes that are over: {error:#}");
        }
        if let Some(before) = TimeDelta::from_std(self.threads.limits().schedule_wait)
            .ok()
            .and_then(|limit| now.checked_sub_signed(limit))
            && let Err(error) = self.threads.end_schedule_waits(before).await
        {
            tracing::error!("cannot end scheduled runs waiting on a card: {error:#}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fronde_agent::acp::{AgentClient, AgentSpec};
    use fronde_agent::assistant::{Assistant, Connector, SCHEDULE_TIMED_OUT};
    use fronde_agent::fake::{FakeHandle, FakeScript, fake_agent, text_chunk};
    use fronde_agent::provider::Provider;
    use fronde_agent::threads::{
        Accounts, Binding, Budget, ChildTask, Limits, StartedBy, ThreadId, thread_dirs,
    };
    use fronde_agent::usage::UsageBook;
    use fronde_entity::{requests, schedules};
    use fronde_protocol::usage::{LimitStatus, Window, WindowKind};
    use fronde_protocol::{Event, Outcome, TurnOutcome};
    use fronde_requests::Requests;
    use sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait};
    use secrecy::SecretString;
    use std::sync::Mutex;
    use tokio::sync::{Notify, Semaphore};

    /// An agent that answers, then holds its turn until the gate opens.
    fn held(gate: &Arc<Notify>) -> FakeScript {
        FakeScript {
            updates: vec![text_chunk("Je regarde."), text_chunk(" Voilà.")],
            pause: Some((1, gate.clone())),
            ..FakeScript::default()
        }
    }

    struct Bench {
        scheduler: Scheduler,
        requests: Arc<Requests>,
        fakes: Arc<Mutex<Vec<FakeHandle>>>,
        usage: Arc<UsageBook>,
        _directory: tempfile::TempDir,
    }

    impl Bench {
        async fn open(script: FakeScript, max_running: usize) -> Self {
            let budget = Budget {
                max_running,
                ..Budget::default()
            };
            Self::open_with(script, budget).await
        }

        async fn open_with(script: FakeScript, budget: Budget) -> Self {
            let directory = tempfile::tempdir().unwrap();
            let data = directory.path();
            let db = fronde_db::open(data).await.unwrap();
            let main = thread_dirs(data, ThreadId::MAIN);
            let fakes = Arc::new(Mutex::new(Vec::new()));
            let connector: Connector = Arc::new({
                let fakes = fakes.clone();
                move |spec, resume, events| {
                    let (transport, handle) = fake_agent(script.clone());
                    fakes.lock().unwrap().push(handle);
                    let spec = spec.clone();
                    Box::pin(
                        async move { AgentClient::connect(transport, &spec, resume, events).await },
                    )
                }
            });
            let usage = UsageBook::in_memory();
            let spec = AgentSpec {
                thread: ThreadId::MAIN,
                provider: &Provider::CLAUDE,
                command: vec!["fake-agent".into()],
                env: Vec::new(),
                cwd: main.work,
                read_only_workspace: false,
                home: main.home,
                write: Vec::new(),
                read: Vec::new(),
                hub_url: "http://127.0.0.1:1/mcp".into(),
                hub_token: SecretString::from(String::new()),
                oauth_token: None,
                secret_env: Vec::new(),
                system_prompt: String::new(),
                usage: Some(usage.clone()),
                account: Some("subscription".into()),
                held: Default::default(),
            };
            let mut accounts = Accounts::default();
            for name in ["subscription", "work"] {
                accounts.insert(Binding {
                    account: name.into(),
                    provider: "claude".into(),
                    token: None,
                });
            }
            accounts.set_default("claude", "subscription");
            accounts.add_provider(&Provider::CODEX, vec!["fake-agent".into()]);
            accounts.insert(Binding {
                account: "chatgpt".into(),
                provider: "codex".into(),
                token: None,
            });
            let threads =
                Threads::open_accounts(db.clone(), data, spec, connector, accounts, budget)
                    .await
                    .unwrap();
            let requests = Requests::open_with(db.clone(), threads.clone(), None)
                .await
                .unwrap();
            threads.set_requests(&requests).await;
            let scheduler = Scheduler::new(db, threads, chrono_tz::Europe::Paris);
            Self {
                scheduler,
                requests,
                fakes,
                usage,
                _directory: directory,
            }
        }

        async fn schedule(&self, first: DateTime<Utc>) -> schedules::Model {
            schedules::Entity::insert(schedules::ActiveModel {
                title: Set("Bilan".into()),
                task: Set("Use the skill bilan".into()),
                rule: Set("* * * * *".into()),
                provider: Set("claude".into()),
                account: Set(None),
                created_at: Set(first - TimeDelta::days(1)),
                last_run: Set(None),
                next_run: Set(first),
                enabled: Set(true),
                ..Default::default()
            })
            .exec_with_returning(&self.scheduler.db)
            .await
            .unwrap()
        }

        async fn saved(&self, id: i64) -> schedules::Model {
            schedules::Entity::find_by_id(id)
                .one(&self.scheduler.db)
                .await
                .unwrap()
                .unwrap()
        }

        async fn run_thread(&self, schedule: i64) -> Arc<Assistant> {
            let rows = self.scheduler.threads.list(false).await.unwrap();
            assert_eq!(rows.len(), 2);
            let row = &rows[1];
            assert_eq!(row.parent, None);
            assert_eq!(row.started_by, StartedBy::Schedule(schedule));
            assert_eq!(row.title, "Planning : Bilan");
            self.scheduler
                .threads
                .assistant(row.id)
                .await
                .unwrap()
                .unwrap()
        }
    }

    async fn wait_for(assistant: &Assistant, matches: impl Fn(&Event) -> bool) -> Event {
        let mut live = assistant.log().subscribe();
        tokio::time::timeout(Duration::from_secs(10), async {
            for entry in assistant.log().since(0) {
                if matches(&entry.event) {
                    return entry.event;
                }
            }
            loop {
                let event = live.recv().await.unwrap().event;
                if matches(&event) {
                    return event;
                }
            }
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn tick_ends_the_snoozes_that_are_over() {
        let bench = Bench::open(FakeScript::default(), 2).await;
        let threads = &bench.scheduler.threads;
        let until = Utc::now() + TimeDelta::hours(1);
        threads
            .organize(
                ThreadId::MAIN,
                fronde_protocol::Organization::Snooze { until },
            )
            .await
            .unwrap();
        for (now, snoozed) in [(until - TimeDelta::seconds(1), true), (until, false)] {
            bench.scheduler.tick(now).await;
            let main = threads.get(ThreadId::MAIN).await.unwrap().unwrap();
            assert_eq!(main.snoozed_until.is_some(), snoozed);
        }
    }

    #[tokio::test]
    async fn due_schedule_starts_root_with_task() {
        let bench = Bench::open(FakeScript::default(), 2).await;
        let now = Utc::now();
        let schedule = bench.schedule(now).await;
        bench.scheduler.tick(now - TimeDelta::seconds(1)).await;
        assert_eq!(bench.scheduler.threads.list(false).await.unwrap().len(), 1);
        bench.scheduler.tick(now).await;
        let run = bench.run_thread(schedule.id).await;
        wait_for(&run, |event| {
            matches!(
                event,
                Event::TurnEnded {
                    outcome: TurnOutcome::Done
                }
            )
        })
        .await;
        assert_eq!(
            bench.fakes.lock().unwrap()[0].record().prompts,
            [schedule.task]
        );
        assert_eq!(bench.saved(schedule.id).await.last_run, Some(now));
    }

    #[tokio::test]
    async fn scheduler_catches_up_once_after_downtime() {
        let bench = Bench::open(FakeScript::default(), 2).await;
        let now = Utc::now();
        let schedule = bench.schedule(now - TimeDelta::days(3)).await;
        let first = bench.scheduler.clone();
        let second = bench.scheduler.clone();
        tokio::join!(first.tick(now), second.tick(now));
        bench.run_thread(schedule.id).await;
        assert!(bench.saved(schedule.id).await.next_run > now);
        bench.scheduler.tick(now).await;
        bench.run_thread(schedule.id).await;
    }

    #[tokio::test]
    async fn pausing_wins_against_a_tick_that_already_read_the_due_schedule() {
        let bench = Bench::open(FakeScript::default(), 2).await;
        let now = Utc::now();
        let schedule = bench.schedule(now).await;
        let scheduler = &bench.scheduler;
        fronde_hub::schedules::set_enabled(&scheduler.db, schedule.id, false, scheduler.timezone)
            .await
            .unwrap();

        scheduler
            .threads
            .run_schedule(&schedule, now, now + TimeDelta::minutes(1))
            .await
            .unwrap();
        scheduler.tick(now + TimeDelta::days(1)).await;
        assert_eq!(scheduler.threads.list(false).await.unwrap().len(), 1);
        assert!(bench.saved(schedule.id).await.last_run.is_none());
    }

    /// A usage reading of the default account's 5-hour window.
    fn read_usage(bench: &Bench, used: f64, resets_at: Option<DateTime<Utc>>) {
        bench.usage.record(
            "subscription",
            vec![Window {
                kind: WindowKind::Session,
                used: Some(used),
                status: Some(LimitStatus::Allowed),
                resets_at,
                as_of: Utc::now(),
                reset_since_reading: false,
            }],
        );
    }

    #[tokio::test]
    async fn reserve_pauses_the_schedule_until_the_window_resets() {
        let bench = Bench::open(FakeScript::default(), 2).await;
        let now = Utc::now();
        let reset = now + TimeDelta::hours(2);
        read_usage(&bench, 0.8, Some(reset));
        let schedule = bench.schedule(now).await;
        bench.scheduler.tick(now).await;
        assert_eq!(bench.scheduler.threads.list(false).await.unwrap().len(), 1);
        let saved = bench.saved(schedule.id).await;
        assert_eq!(saved.next_run, reset);
        assert!(saved.last_run.is_none());
        assert!(bench.scheduler.threads.main().log().since(0).iter().any(|entry| {
            matches!(&entry.event, Event::Notice { text } if text.contains("réserve de l’abonnement"))
        }));

        // A reading of the next window: use only goes down with a new reset time.
        read_usage(&bench, 0.1, Some(reset + TimeDelta::hours(5)));
        bench.scheduler.tick(reset).await;
        bench.run_thread(schedule.id).await;
    }

    #[tokio::test]
    async fn reserve_with_no_known_reset_retries_an_hour_later() {
        let bench = Bench::open(FakeScript::default(), 2).await;
        let now = Utc::now();
        read_usage(&bench, 0.8, None);
        let schedule = bench.schedule(now).await;
        bench.scheduler.tick(now).await;
        assert_eq!(
            bench.saved(schedule.id).await.next_run,
            now + TimeDelta::hours(1)
        );
    }

    #[tokio::test]
    async fn reserve_reached_while_a_run_waits_for_a_slot_pauses_the_schedule() {
        let gate = Arc::new(Notify::new());
        let bench = Bench::open(held(&gate), 2).await;
        let now = Utc::now();
        bench.schedule(now).await;
        bench.scheduler.tick(now).await;
        let threads = bench.scheduler.threads.clone();
        let first = threads.list(false).await.unwrap()[1].id;
        let first = threads.assistant(first).await.unwrap().unwrap();
        wait_for(&first, |event| matches!(event, Event::Assistant { .. })).await;
        let second = bench.schedule(now).await;
        bench.scheduler.tick(now).await;
        let waiting = threads.list(false).await.unwrap()[2].id;
        let waiting = threads.assistant(waiting).await.unwrap().unwrap();

        let reset = now + TimeDelta::hours(2);
        read_usage(&bench, 0.8, Some(reset));
        gate.notify_waiters();
        wait_for(&waiting, |event| {
            matches!(
                event,
                Event::TurnEnded {
                    outcome: TurnOutcome::Limit
                }
            )
        })
        .await;
        assert_eq!(bench.saved(second.id).await.next_run, reset);
    }

    #[tokio::test]
    async fn codex_schedule_starts_on_codex() {
        let bench = Bench::open(FakeScript::default(), 2).await;
        let now = Utc::now();
        let schedule = bench.schedule(now).await;
        let mut codex: schedules::ActiveModel = schedule.clone().into();
        codex.provider = Set("codex".into());
        codex.update(&bench.scheduler.db).await.unwrap();

        bench.scheduler.tick(now).await;
        let run = bench.run_thread(schedule.id).await;
        wait_for(&run, |event| matches!(event, Event::TurnEnded { .. })).await;
        let row = bench
            .scheduler
            .threads
            .existing(run.thread())
            .await
            .unwrap();
        assert_eq!(row.provider, "codex");
    }

    #[tokio::test]
    async fn named_account_uses_its_own_reserve() {
        let bench = Bench::open(FakeScript::default(), 2).await;
        let now = Utc::now();
        bench.usage.record(
            "subscription",
            vec![Window {
                kind: WindowKind::Session,
                used: Some(0.8),
                status: Some(LimitStatus::Allowed),
                resets_at: Some(now + TimeDelta::hours(2)),
                as_of: now,
                reset_since_reading: false,
            }],
        );
        let schedule = bench.schedule(now).await;
        let mut named: schedules::ActiveModel = schedule.clone().into();
        named.account = Set(Some("work".into()));
        named.update(&bench.scheduler.db).await.unwrap();

        bench.scheduler.tick(now).await;
        let run = bench.run_thread(schedule.id).await;
        wait_for(&run, |event| {
            matches!(
                event,
                Event::TurnEnded {
                    outcome: TurnOutcome::Done
                }
            )
        })
        .await;
        let row = bench
            .scheduler
            .threads
            .existing(run.thread())
            .await
            .unwrap();
        assert_eq!(row.account.as_deref(), Some("work"));
    }

    #[tokio::test]
    async fn schedule_keeps_the_only_slot_for_the_owner() {
        let bench = Bench::open(FakeScript::default(), 1).await;
        let now = Utc::now();
        let schedule = bench.schedule(now).await;
        bench.scheduler.tick(now).await;
        assert_eq!(bench.scheduler.threads.list(false).await.unwrap().len(), 1);
        assert!(bench.saved(schedule.id).await.last_run.is_none());
    }

    #[tokio::test]
    async fn occurrence_is_skipped_while_the_previous_run_is_active() {
        let gate = Arc::new(Notify::new());
        let bench = Bench::open(held(&gate), 3).await;
        let now = Utc::now();
        let schedule = bench.schedule(now).await;
        bench.scheduler.tick(now).await;
        let run = bench.run_thread(schedule.id).await;
        wait_for(&run, |event| matches!(event, Event::Assistant { .. })).await;

        let later = now + TimeDelta::minutes(2);
        bench.scheduler.tick(later).await;
        bench.run_thread(schedule.id).await;
        assert!(bench.saved(schedule.id).await.next_run > later);
        assert!(
            bench
                .scheduler
                .threads
                .main()
                .log()
                .since(0)
                .iter()
                .any(|entry| {
                    matches!(&entry.event, Event::Notice { text } if text.contains("encore en cours"))
                })
        );

        gate.notify_waiters();
        wait_for(&run, |event| matches!(event, Event::TurnEnded { .. })).await;
        bench.scheduler.tick(later + TimeDelta::minutes(2)).await;
        assert_eq!(bench.scheduler.threads.list(false).await.unwrap().len(), 3);
    }

    #[tokio::test]
    async fn your_reply_in_the_thread_of_a_run_takes_the_kept_slot() {
        let gate = Arc::new(Notify::new());
        let paused = Arc::new(Semaphore::new(0));
        let bench = Bench::open(
            FakeScript {
                paused: Some(paused.clone()),
                ..held(&gate)
            },
            2,
        )
        .await;
        let now = Utc::now();
        let schedule = bench.schedule(now).await;
        bench.scheduler.tick(now).await;
        let run = bench.run_thread(schedule.id).await;
        let answering = |event: &Event| matches!(event, Event::Assistant { .. });
        wait_for(&run, answering).await;

        // An older run, idle with no agent, while the new one holds the background slot.
        let threads = &bench.scheduler.threads;
        let older = threads
            .create(StartedBy::Schedule(99), None, "Planning : Reçus")
            .await
            .unwrap();
        let older = threads.assistant(older.id).await.unwrap().unwrap();
        older.send("Voici la réponse".into()).await;
        wait_for(&older, answering).await;
        assert!(run.current_turn().await.is_some());
        assert!(older.current_turn().await.is_some());
        let _both_paused = tokio::time::timeout(Duration::from_secs(10), paused.acquire_many(2))
            .await
            .unwrap()
            .unwrap();
        gate.notify_waiters();
        for thread in [&older, &run] {
            wait_for(thread, |event| {
                matches!(
                    event,
                    Event::TurnEnded {
                        outcome: TurnOutcome::Done
                    }
                )
            })
            .await;
        }
        assert_eq!(
            bench.fakes.lock().unwrap()[1].record().prompts,
            ["Voici la réponse"]
        );
    }

    #[tokio::test]
    async fn waiting_run_ends_with_the_missing_permission() {
        let bench = Bench::open(
            FakeScript {
                ask_permission: true,
                ..FakeScript::default()
            },
            2,
        )
        .await;
        let now = Utc::now();
        let schedule = bench.schedule(now).await;
        bench.scheduler.tick(now).await;
        let run = bench.run_thread(schedule.id).await;
        let Event::Request { id, .. } =
            wait_for(&run, |event| matches!(event, Event::Request { .. })).await
        else {
            unreachable!();
        };
        // Wait for the request to finish opening before the injected scheduler time expires it.
        let turn = run.current_turn().await;
        assert!(turn.is_some());
        schedules::Entity::delete_by_id(schedule.id)
            .exec(&bench.scheduler.db)
            .await
            .unwrap();
        bench
            .scheduler
            .tick(Utc::now() + TimeDelta::hours(25))
            .await;
        wait_for(&run, |event| matches!(event, Event::TurnEnded { .. })).await;
        assert!(bench.requests.pending_by_topic().await.unwrap().is_empty());
        let events = run.log().since(0);
        assert!(events.iter().any(|entry| {
            matches!(entry.event, Event::RequestClosed { id: closed, outcome: Outcome::Cancelled, .. } if closed == id)
        }));
        assert!(events.iter().any(|entry| {
            matches!(&entry.event, Event::Notice { text } if text.contains("Réponse attendue") && text.contains("autorisation"))
        }));
    }

    async fn start_child(bench: &Bench, run: &Assistant) -> Arc<Assistant> {
        let task = ChildTask {
            task: "Lis les relevés".into(),
            title: None,
            kind: None,
            provider: None,
            account: None,
            model: None,
            client_request_id: None,
        };
        let started = bench
            .scheduler
            .threads
            .start_child(run.thread(), run.current_turn().await, task)
            .await
            .unwrap();
        bench
            .scheduler
            .threads
            .assistant(started.row.id)
            .await
            .unwrap()
            .unwrap()
    }

    #[tokio::test]
    async fn preview_refuses_the_schedulers_task() {
        let gate = Arc::new(Notify::new());
        let bench = Bench::open(held(&gate), 2).await;
        let now = Utc::now();
        let schedule = bench.schedule(now).await;
        bench.scheduler.tick(now).await;
        let run = bench.run_thread(schedule.id).await;
        let turn = run.current_turn().await.unwrap();
        let check = crate::preview_turn_check(bench.scheduler.threads.clone());
        assert!(!check(run.thread(), turn).await);
        gate.notify_waiters();
    }

    #[tokio::test]
    async fn preview_does_not_follow_delegation_from_a_chat_message() {
        let gate = Arc::new(Notify::new());
        let bench = Bench::open(held(&gate), 3).await;
        let threads = &bench.scheduler.threads;
        let check = crate::preview_turn_check(threads.clone());
        let main = threads.main();
        main.send("Inspect the records".into()).await;
        let turn = main.current_turn().await.unwrap();
        assert!(check(main.thread(), turn).await);
        let child = start_child(&bench, &main).await;
        let task = child.current_turn().await.unwrap();
        assert!(threads.is_owner_turn(child.thread(), Some(task)).await);
        assert!(!check(child.thread(), task).await);
        child.cancel().await;
        wait_for(&child, |event| matches!(event, Event::TurnEnded { .. })).await;
        let next = threads
            .send_child(main.thread(), Some(turn), child.thread(), "Continue".into())
            .await
            .unwrap();
        assert!(!check(child.thread(), next).await);
        assert!(check(main.thread(), turn).await);
        gate.notify_waiters();
    }

    #[tokio::test]
    async fn preview_requires_direct_input_even_when_no_writer_is_named() {
        let gate = Arc::new(Notify::new());
        let bench = Bench::open(held(&gate), 3).await;
        let threads = &bench.scheduler.threads;
        let check = crate::preview_turn_check(threads.clone());
        let main = threads.main();
        let turn = main.try_send("Task".into(), None).await.unwrap().unwrap();
        assert!(!check(main.thread(), turn).await);

        let row = threads
            .create(StartedBy::User, None, "Cards")
            .await
            .unwrap();
        let thread = threads.assistant(row.id).await.unwrap().unwrap();
        thread
            .answer_late(fronde_requests::LateAnswer {
                request: 1,
                text: "Yes".into(),
                note: None,
            })
            .await;
        assert!(!check(row.id, thread.current_turn().await.unwrap()).await);
        gate.notify_waiters();
    }

    #[tokio::test]
    async fn preview_is_bound_to_the_exact_live_chat_message() {
        let gate = Arc::new(Notify::new());
        let bench = Bench::open(held(&gate), 2).await;
        let threads = &bench.scheduler.threads;
        let check = crate::preview_turn_check(threads.clone());
        let (row, _) = threads
            .create_from_chat("first", "Compare", None, None, &Default::default())
            .await
            .unwrap();
        let chat = threads.assistant(row.id).await.unwrap().unwrap();
        let turn = chat.current_turn().await.unwrap();
        assert!(check(row.id, turn).await);
        assert!(!check(row.id, turn + 1).await);
        assert!(!check(ThreadId::MAIN, turn).await);
        chat.cancel().await;
        assert!(!check(row.id, turn).await);
        gate.notify_waiters();
    }

    #[tokio::test]
    async fn preview_follows_the_chat_message_sent_on_a_chosen_model() {
        let gate = Arc::new(Notify::new());
        let mut script = held(&gate);
        script.models = true;
        let bench = Bench::open(script, 2).await;
        let threads = &bench.scheduler.threads;
        let check = crate::preview_turn_check(threads.clone());
        let main = threads.main();
        // The agent offers its models on the first turn.
        main.send("Hello".into()).await;
        let first = main.current_turn().await.unwrap();
        gate.notify_one();
        wait_for(&main, |event| matches!(event, Event::TurnEnded { .. })).await;
        let (turn, _) = threads
            .send_on_model(
                main.thread(),
                "claude",
                "fake-large".into(),
                "Preview the matches".into(),
                Default::default(),
            )
            .await
            .unwrap();
        assert!(check(main.thread(), turn).await);
        assert!(!check(main.thread(), first).await);
        main.cancel().await;
        assert!(!check(main.thread(), turn).await);
        gate.notify_one();
    }

    /// With the default card timeouts, which are shorter than the schedule's wait limit.
    #[tokio::test]
    async fn cards_of_a_run_and_its_sub_agents_wait_for_the_scheduler() {
        let script = FakeScript {
            ask_permission: true,
            ..FakeScript::default()
        };
        let bench = Bench::open(script, 3).await;
        let now = Utc::now();
        let schedule = bench.schedule(now).await;
        bench.scheduler.tick(now).await;
        let run = bench.run_thread(schedule.id).await;
        let request = |event: &Event| matches!(event, Event::Request { .. });
        let ended = |event: &Event| matches!(event, Event::TurnEnded { .. });
        let Event::Request { id: of_the_run, .. } = wait_for(&run, request).await else {
            unreachable!();
        };
        let child = start_child(&bench, &run).await;
        wait_for(&child, request).await;
        // A scheduled run and its sub-agent count on the account that they spend.
        let loads = bench.scheduler.threads.loads();
        assert_eq!(
            loads
                .iter()
                .map(|load| load.activity.running)
                .sum::<usize>(),
            2
        );
        schedules::Entity::delete_by_id(schedule.id)
            .exec(&bench.scheduler.db)
            .await
            .unwrap();

        let wait = TimeDelta::hours(24);
        let cards = requests::Entity::find()
            .all(&bench.scheduler.db)
            .await
            .unwrap();
        assert_eq!(cards.len(), 2);
        for card in cards {
            assert!(card.expires_at.unwrap() >= card.created_at + TimeDelta::hours(25));
        }
        bench
            .scheduler
            .tick(Utc::now() + wait - TimeDelta::minutes(1))
            .await;
        assert_eq!(bench.requests.pending_by_topic().await.unwrap().len(), 2);

        // Only the sub-agent's card is left, with the run's own turn over.
        bench.requests.cancel(of_the_run).await.unwrap();
        wait_for(&run, ended).await;
        bench
            .scheduler
            .tick(Utc::now() + wait + TimeDelta::seconds(1))
            .await;
        assert!(bench.requests.pending_by_topic().await.unwrap().is_empty());
        wait_for(&child, ended).await;
        for thread in [&run, &child] {
            wait_for(thread, |event| {
                matches!(event, Event::Notice { text } if text.contains("Réponse attendue"))
            })
            .await;
        }
    }

    #[tokio::test]
    async fn turns_of_a_run_end_after_the_wait_limit() {
        let gate = Arc::new(Notify::new());
        let budget = Budget {
            limits: Limits {
                child_turn_timeout: Duration::from_millis(10),
                schedule_wait: Duration::from_secs(2),
                ..Limits::default()
            },
            ..Budget::default()
        };
        let bench = Bench::open_with(held(&gate), budget).await;
        let now = Utc::now();
        let schedule = bench.schedule(now).await;
        bench.scheduler.tick(now).await;
        let run = bench.run_thread(schedule.id).await;
        let answering = |event: &Event| matches!(event, Event::Assistant { .. });
        wait_for(&run, answering).await;
        let child = start_child(&bench, &run).await;
        wait_for(&child, answering).await;
        // A sub-agent of a run gets the run's limit, not `child_turn_timeout`.
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(child.current_turn().await.is_some());
        assert!(run.current_turn().await.is_some());
        for thread in [&run, &child] {
            let Event::Notice { text } = wait_for(thread, |event| {
                matches!(event, Event::Notice { text } if text.starts_with(SCHEDULE_TIMED_OUT))
            })
            .await
            else {
                unreachable!();
            };
            assert!(
                text.contains("[threads] child_turn_timeout + [schedules] wait_timeout"),
                "{text}"
            );
        }
        // The fake agent holds its turn past the cancel until it is released.
        gate.notify_waiters();
        for thread in [&run, &child] {
            wait_for(thread, |event| {
                matches!(
                    event,
                    Event::TurnEnded {
                        outcome: TurnOutcome::Cancelled
                    }
                )
            })
            .await;
        }
    }
}

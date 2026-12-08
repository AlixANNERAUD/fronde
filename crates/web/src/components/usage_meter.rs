//! The subscription meter in the chat header: a pill with the window nearest its line
//! (« 5 h 42 % »), coloured by how full it is, which opens a panel with each window, when it
//! resets, how old the reading is, and whether background work is paused.

use dioxus::html::Key;
use dioxus::prelude::*;
use fronde_client::usage::{Level, Meter, Usage, meter};

use crate::components::request_card::focus;
use crate::components::thread_list::{now_and_offset, offset_at};

/// The meter's element ids: one meter to a page.
const BOX: &str = "usage-meter-box";
const BUTTON: &str = "usage-meter";
const PANEL: &str = "usage-panel";

/// The pill's colours by level, a word beside each so that colour is never the only cue.
pub fn level_class(level: Level) -> &'static str {
    match level {
        Level::Low => "bg-muted text-muted-foreground",
        Level::Near => "bg-amber-100 text-amber-950 dark:bg-amber-900/50 dark:text-amber-50",
        Level::Paused => "bg-orange-200 text-orange-950 dark:bg-orange-900/60 dark:text-orange-50",
        Level::Rejected => "bg-destructive text-white",
    }
}

/// The level in words, for the panel.
fn level_word(level: Level) -> &'static str {
    match level {
        Level::Low => "",
        Level::Near => "proche de la réserve",
        Level::Paused => "réserve atteinte",
        Level::Rejected => "limite atteinte",
    }
}

/// The pill uses the first available reading. Its panel shows every account.
#[component]
pub fn UsageMeter(usage: Usage) -> Element {
    let mut shown = use_signal(|| false);
    let reserve = usage.reserve;
    // Read at each render, opening the panel included: the pause line and the ages follow the
    // clock, a reset passed since the last reading among them.
    let readings: Vec<_> = usage
        .readings
        .iter()
        .filter_map(|reading| {
            let (now, _) = now_and_offset(reading.known_since);
            let details = meter(reading, reserve, now, &offset_at)?;
            Some((&reading.account, details))
        })
        .collect();
    let summary = readings.first().map(|(_, details)| details);
    if summary.is_none() && usage.accounts.is_empty() {
        return rsx! {};
    }
    let level = summary.map_or(Level::Low, |details| details.level);
    let label = summary.map_or("utilisation inconnue", |details| details.label.as_str());
    let pill_text = summary.map_or("Abonnements", |details| details.pill.as_str());
    let pill = format!(
        "inline-flex min-h-11 min-w-11 shrink-0 items-center justify-center rounded-full px-3 text-xs font-medium whitespace-nowrap tabular-nums outline-none focus-visible:ring-[3px] focus-visible:ring-ring/50 md:min-h-8 {}",
        level_class(level)
    );
    rsx! {
        div {
            id: BOX,
            class: "relative shrink-0",
            onkeydown: move |event: KeyboardEvent| {
                if event.key() == Key::Escape && shown() {
                    event.prevent_default();
                    shown.set(false);
                    focus(BUTTON);
                }
            },
            button {
                id: BUTTON,
                r#type: "button",
                class: pill,
                "data-level": "{level:?}",
                aria_label: "Abonnements : {label}",
                aria_expanded: if shown() { "true" } else { "false" },
                aria_controls: PANEL,
                onclick: move |_| shown.toggle(),
                "{pill_text}"
            }
            if shown() {
                // A tap anywhere else closes the panel.
                div {
                    class: "fixed inset-0 z-10",
                    "aria-hidden": "true",
                    onclick: move |_| shown.set(false),
                }
                div {
                    id: PANEL,
                    role: "group",
                    aria_label: "Utilisation des abonnements",
                    class: "bg-popover text-popover-foreground absolute top-full right-0 z-20 mt-1 flex max-h-[70dvh] w-72 max-w-[calc(100vw-2rem)] flex-col gap-2 overflow-y-auto rounded-md border p-3 text-sm shadow-md",
                    if usage.accounts.is_empty() {
                        if let Some(details) = summary {
                            MeterDetails { meter: details.clone() }
                        }
                    }
                    for account in &usage.accounts {
                        section { key: "{account.account}", class: "flex flex-col gap-2 border-b pb-2 last:border-b-0 last:pb-0",
                            h3 { class: "font-medium", "{account.account}" }
                            p { class: "text-xs",
                                "{account.running} en cours, {account.idle} au repos, {account.queued} en attente"
                            }
                            if let Some((_, details)) = readings.iter().find(|(name, _)| name.as_str() == account.account.as_str()) {
                                MeterDetails { meter: details.clone() }
                            } else {
                                p { class: "text-muted-foreground text-xs", "Utilisation inconnue" }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// One account's windows, whether background work runs on it and how old its reading is.
#[component]
fn MeterDetails(meter: Meter) -> Element {
    rsx! {
        ul { class: "flex flex-col gap-2",
            for row in meter.rows {
                li { key: "{row.name}", class: "flex flex-col",
                    div { class: "flex items-baseline justify-between gap-2",
                        span { class: "font-medium", "{row.name}" }
                        span {
                            class: "rounded-full px-2 text-xs tabular-nums {level_class(row.level)}",
                            "{row.used}"
                        }
                    }
                    if !level_word(row.level).is_empty() || row.status.is_some() {
                        span { class: "text-xs",
                            {row.status.clone().unwrap_or_else(|| level_word(row.level).to_owned())}
                        }
                    }
                    if let Some(reset) = row.reset {
                        span { class: "text-muted-foreground text-xs", "{reset}" }
                    }
                }
            }
        }
        p { class: "border-t pt-2 text-xs", "{meter.background}" }
        p { class: "text-muted-foreground text-xs", "{meter.age}" }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::chat::ChatView;
    use crate::socket::{Outgoing, Status};
    use crate::testing::Live;
    use chrono::{DateTime, Duration, Utc};
    use dioxus::html::{Code, Key};
    use fronde_client::Chat;
    use fronde_protocol::usage::{AccountUsage, LimitStatus, Window, WindowKind};

    fn window(kind: WindowKind, used: Option<f64>, status: Option<LimitStatus>) -> Window {
        Window {
            kind,
            used,
            status,
            resets_at: Some(Utc::now() + Duration::hours(2)),
            as_of: Utc::now(),
            reset_since_reading: false,
        }
    }

    fn reading(session: Option<f64>, status: Option<LimitStatus>) -> AccountUsage {
        AccountUsage {
            account: "claude".into(),
            known_since: Utc::now() - Duration::minutes(12),
            windows: vec![
                window(WindowKind::Session, session, status),
                window(WindowKind::Weekly, Some(0.18), Some(LimitStatus::Allowed)),
            ],
        }
    }

    /// The usage a page gets with `reading`, under a reserve of 30 %.
    fn usage_of(reading: AccountUsage) -> Usage {
        Usage {
            reserve: 30,
            accounts: vec![fronde_protocol::usage::AccountActivity {
                account: reading.account.clone(),
                provider: "claude".into(),
                running: 2,
                idle: 3,
                queued: 1,
            }],
            readings: vec![reading],
        }
    }

    fn render_usage(usage: Usage) -> String {
        let mut dom = VirtualDom::new_with_props(UsageMeter, UsageMeterProps { usage });
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    fn render(usage: AccountUsage) -> String {
        render_usage(usage_of(usage))
    }

    /// The pill's text and colour follow the level, with its words for a screen reader.
    #[test]
    fn meter_renders_levels() {
        for (used, status, pill, level) in [
            (Some(0.42), None, "5 h 42 %", Level::Low),
            (Some(0.63), None, "5 h 63 %", Level::Near),
            (Some(0.72), None, "5 h 72 %", Level::Paused),
            (
                Some(0.5),
                Some(LimitStatus::Rejected),
                "5 h 50 %",
                Level::Rejected,
            ),
            (None, Some(LimitStatus::Warning), "5 h ?", Level::Paused),
        ] {
            let page = render(reading(used, status));
            assert!(page.contains(&format!(">{pill}</button>")), "{page}");
            assert!(
                page.contains(&format!(r#"data-level="{level:?}""#)),
                "{page}"
            );
            assert!(page.contains(level_class(level)), "{page}");
            assert!(
                page.contains(r#"aria-label="Abonnements : 5 h : "#),
                "{page}"
            );
            assert!(page.contains(r#"aria-expanded="false""#), "{page}");
            // A 44 px target on a phone.
            assert!(page.contains("min-h-11 min-w-11"), "{page}");
        }
    }

    #[test]
    fn meter_shows_configured_accounts_without_readings() {
        let empty = AccountUsage {
            account: "claude".into(),
            known_since: DateTime::<Utc>::MIN_UTC,
            windows: Vec::new(),
        };
        assert!(render(empty).contains(">Abonnements</button>"));
        // No meter when the server has neither accounts nor readings.
        assert_eq!(
            render_usage(Usage {
                reserve: 30,
                readings: Vec::new(),
                accounts: Vec::new(),
            }),
            ""
        );
    }

    /// A tap opens the panel: each window with its use and reset, how old the reading is, and
    /// whether background work runs; Escape closes it. Every text is escaped.
    #[test]
    fn panel_shows_the_windows() {
        let mut usage = reading(Some(0.72), None);
        usage.windows.push(window(
            WindowKind::Other("<b>x</b>".into()),
            Some(0.1),
            None,
        ));
        let mut usage = usage_of(usage);
        let mut second_reading = reading(Some(0.31), None);
        second_reading.account = "work".into();
        usage.readings.push(second_reading);
        usage
            .accounts
            .push(fronde_protocol::usage::AccountActivity {
                account: "work".into(),
                provider: "claude".into(),
                running: 0,
                idle: 1,
                queued: 0,
            });
        usage
            .accounts
            .push(fronde_protocol::usage::AccountActivity {
                account: "spare".into(),
                provider: "claude".into(),
                running: 0,
                idle: 0,
                queued: 0,
            });
        let mut page = Live::new(VirtualDom::new_with_props(
            UsageMeter,
            UsageMeterProps { usage },
        ));
        assert!(
            !page.html().contains(r#"id="usage-panel""#),
            "closed at first"
        );
        page.click("usage-meter");
        let html = page.html();
        for text in [
            "2 en cours, 3 au repos, 1 en attente",
            "work</h3>",
            "31 % utilisé",
            "spare</h3>",
            "Utilisation inconnue",
            "5 h",
            "72 % utilisé",
            "réserve atteinte",
            "semaine",
            "18 % utilisé",
            "réinitialisée",
            "Tâches de fond en pause jusqu&#39;à",
            "(réserve 30 %)",
            "relevé il y a 12 min",
            "&#60;b&#62;x&#60;/b&#62;",
        ] {
            assert!(html.contains(text), "{text}: {html}");
        }
        assert!(!html.contains("<b>x</b>"), "{html}");
        assert!(html.contains(r#"aria-expanded="true""#), "{html}");
        page.key("usage-meter-box", Key::Escape, Code::Escape);
        assert!(
            !page.html().contains(r#"id="usage-panel""#),
            "closed by Escape"
        );
    }

    #[component]
    fn Header(usage: Option<Usage>) -> Element {
        rsx! {
            ChatView {
                chat: Chat::default(),
                status: Status::Open,
                on_send: move |_: Outgoing| {},
                usage,
            }
        }
    }

    fn header(usage: Option<Usage>) -> String {
        let mut dom = VirtualDom::new_with_props(Header, HeaderProps { usage });
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    /// The chat's header shows the meter when the page got a usage; a page that got none
    /// shows none.
    #[test]
    fn header_shows_the_meter_to_whom_gets_the_usage() {
        let read = header(Some(usage_of(reading(Some(0.42), None))));
        assert!(read.contains(r#"id="usage-meter""#), "{read}");
        assert!(read.contains(">5 h 42 %</button>"), "{read}");
        let unread = header(None);
        assert!(!unread.contains("usage-meter"), "{unread}");
    }
}

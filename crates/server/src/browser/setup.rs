//! The install card: what the person sees when a call needs a browser and none is connected.

use super::{Browser, Failure};
use chrono::Utc;
use fronde_hub::tools::ToolOutput;
use fronde_protocol::request::{BROWSER_SETUP_PAGE, BROWSER_SETUP_PAGE_WITHOUT_PACKAGE};
use fronde_protocol::{Card, Response};
use fronde_requests::{Ask, Caller, Requests};

impl Browser {
    /// The tool error of a call that needs a browser. When no browser is connected, it also
    /// shows the install card.
    pub(super) async fn unavailable(&self, topic: &str, error: Failure) -> ToolOutput {
        let paired = match error {
            Failure::NoPairedDevice => false,
            Failure::Disconnected => true,
            _ => return ToolOutput::error(error.hint()),
        };
        if !self.request_setup(topic, paired).await {
            return ToolOutput::error(error.hint());
        }
        ToolOutput::error(if paired {
            "The paired browser is not connected. A card in the chat asks the user to open it, or to install the extension again. Ask the user to do this. The card closes when the browser connects. Then call this tool again."
        } else {
            "No browser is paired. A card in the chat lets the user install the Fronde extension and pair it. Ask the user to follow the card. The card closes when the browser connects. Then call this tool again."
        })
    }

    /// Whether the chat now holds an open install card for `topic`.
    async fn request_setup(&self, topic: &str, paired: bool) -> bool {
        let Some(setup) = self.setup.get() else {
            return false;
        };
        let Some(requests) = &setup.requests else {
            return false;
        };
        // Held until the card is registered: a browser that connects meanwhile then closes it.
        let mut state = self.state.lock().await;
        if state.connected_any() {
            return false;
        }
        if let Some(id) = state.setup_cards.get(topic)
            && pending(requests).await.contains(id)
        {
            return true;
        }
        let package = self.package().is_some();
        let asked = requests
            .ask(Ask {
                topic: topic.to_owned(),
                caller: Caller::Source("browser".into()),
                turn: None,
                client_request_id: None,
                card: card(paired, package),
                admin_only: false,
                timeout: super::tools::APPROVAL_TIME,
                tied: false,
                secret_fields: false,
                proposal: None,
            })
            .await;
        match asked {
            Ok(waiter) => {
                state.setup_cards.insert(topic.to_owned(), waiter.id());
                true
            }
            Err(error) => {
                tracing::warn!("cannot show the browser install card: {error:#}");
                false
            }
        }
    }

    /// Ends the open install cards: a browser is connected.
    pub(super) async fn close_setup_cards(&self) {
        let Some(requests) = self.setup.get().and_then(|setup| setup.requests.as_ref()) else {
            return;
        };
        let cards = std::mem::take(&mut self.state.lock().await.setup_cards);
        if cards.is_empty() {
            return;
        }
        let open = pending(requests).await;
        for id in cards.into_values().filter(|id| open.contains(id)) {
            let answer = Response::Form {
                values: Default::default(),
            };
            // A person can close the card at the same moment: nothing is left to do then.
            let _ = requests.answer(id, answer, "extension").await;
        }
    }
}

async fn pending(requests: &Requests) -> Vec<u64> {
    match requests.pending_before(Utc::now()).await {
        Ok(cards) => cards.into_iter().map(|card| card.id).collect(),
        Err(error) => {
            tracing::warn!("cannot list the open cards: {error:#}");
            Vec::new()
        }
    }
}

fn card(paired: bool, package: bool) -> Card {
    let message = if paired {
        "Fronde ne voit pas ton navigateur appairé. Ouvre-le. S'il n'a plus l'extension, installe-la de nouveau. Cette carte se ferme quand le navigateur est connecté."
    } else {
        "Fronde a besoin de ton navigateur. Installe l'extension Fronde, puis appaire ce navigateur. Cette carte se ferme quand le navigateur est connecté."
    };
    let page = if package {
        BROWSER_SETUP_PAGE
    } else {
        BROWSER_SETUP_PAGE_WITHOUT_PACKAGE
    };
    Card::Form {
        message: message.into(),
        body: None,
        fields: Vec::new(),
        submit: None,
        truncated: false,
        replaced: false,
        during: Vec::new(),
        url: Some(page.into()),
    }
}

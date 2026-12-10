//! A node that runs inside the calling process: `fronde serve` and the desktop application start
//! it, then stop it with a signal of their own.

use fronde_requests::Requests;
use secrecy::SecretString;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::task::JoinHandle;

/// A node that listens.
pub struct Node {
    pub(crate) address: SocketAddr,
    pub(crate) server: JoinHandle<()>,
    pub(crate) requests: Option<Arc<Requests>>,
    pub(crate) session: Option<Session>,
}

/// The chat's sign-in, for a page that this process shows to the owner.
#[derive(Clone)]
pub struct Session(pub(crate) Arc<crate::web::SignIn>);

impl Session {
    /// The name and value of the cookie of a signed-in browser now: a new password on the
    /// settings page changes the value.
    pub fn cookie(&self) -> (&'static str, SecretString) {
        (crate::web::COOKIE, self.0.session_value())
    }
}

impl Node {
    /// Where the node listens: the port the system chose, when `[server] listen` names port 0.
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// The cards of the chat, `None` without `[web]`.
    pub fn requests(&self) -> Option<Arc<Requests>> {
        self.requests.clone()
    }

    /// `None` when no sign-in is needed (`[web] auth = "none"`) or there is no chat.
    pub fn session(&self) -> Option<Session> {
        self.session.clone()
    }

    /// Serves until `shutdown` completes, then stops the server and waits for it to end: the
    /// listener closes and the data directory is free again. Returns early if the server stops
    /// on its own.
    ///
    /// The caller then drops its runtime, which stops the connections still open and the agents.
    pub async fn run_until(mut self, shutdown: impl Future<Output = ()>) {
        tokio::select! {
            _ = &mut self.server => {}
            () = shutdown => {
                self.server.abort();
                // The only error left is the cancellation asked for.
                let _ = self.server.await;
            }
        }
    }
}

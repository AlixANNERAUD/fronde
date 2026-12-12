//! The chat WebSocket: a thread's log streamed to the page, the thread list kept up to date,
//! and the page's messages passed to Fronde.

use crate::web::{Web, same_origin};
use anyhow::bail;
use axum::extract::State;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade, close_code};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use fronde_agent::assistant::{Assistant, Refused};
use fronde_agent::attachments::{Picked, Unavailable};
use fronde_agent::threads::{Refusal, ThreadRow, Threads};
use fronde_protocol::{
    CLOSE_SIGNED_OUT, ClientMsg, Entry, MAX_CLIENT_ID, ServerMsg, ThreadId, check_title,
};
use std::sync::Arc;
use tokio::sync::broadcast::{self, error::RecvError};
use tokio::sync::watch;

pub async fn upgrade(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    // Browsers do not apply the same-origin policy to WebSockets: the page's origin must match.
    if !same_origin(&headers, web.secure_cookie) {
        return StatusCode::FORBIDDEN.into_response();
    }
    // Watched before the check: a sign-out from now on closes this socket.
    let signed_out = web.signed_out.subscribe();
    if !web.signed_in(&headers) {
        return upgrade.on_upgrade(|mut socket| async move {
            let close = CloseFrame {
                code: CLOSE_SIGNED_OUT,
                reason: "".into(),
            };
            let _ = socket.send(Message::Close(Some(close))).await;
        });
    }
    let mut response = upgrade.max_message_size(MAX_MESSAGE).on_upgrade({
        let web = web.clone();
        move |socket| chat(socket, web, signed_out)
    });
    // The chat page stays open on its socket: opening it renews the cookie too.
    web.renew(&headers, &mut response);
    response
}

/// The largest message a page may send: a message to Fronde or a card's answer is far smaller,
/// and anything bigger only costs the server memory. The socket closes on a bigger one.
const MAX_MESSAGE: usize = 64 * 1024;

/// Streams a thread's log once the page said hello, and passes the page's messages to Fronde.
async fn chat(mut socket: WebSocket, web: Arc<Web>, mut signed_out: watch::Receiver<()>) {
    let mut talk = Talk {
        web: &web,
        current: None,
        live: None,
        last_sent: 0,
        list: None,
        shown: None,
        usage: None,
        load: None,
        usage_sent: None,
    };
    loop {
        tokio::select! {
            // A browser signed out. The page reconnects, which only a cookie still there opens.
            _ = signed_out.changed() => {
                let close = CloseFrame { code: close_code::RESTART, reason: "".into() };
                let _ = socket.send(Message::Close(Some(close))).await;
                return;
            }
            message = socket.recv() => {
                let text = match message {
                    Some(Ok(Message::Text(text))) => text,
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return,
                    Some(Ok(_)) => continue,
                };
                // The frame may carry a secret typed in a card, and cannot be wiped: its bytes
                // share the WebSocket library's read buffer, and serde_json copies a string with
                // escapes into a scratch buffer of its own, both freed without being zeroed: they
                // stay in memory until it is reused. The `SecretString` the request service makes
                // of the value is the copy Fronde holds, and zeroes. Dropped at once, so that the
                // read buffer may reuse that memory sooner.
                let parsed = serde_json::from_str::<ClientMsg>(&text);
                drop(text);
                match parsed {
                    Ok(message) => {
                        if talk.handle(&mut socket, message).await.is_err() {
                            return;
                        }
                    }
                    // serde's message can quote the input, which may be an answer: only where
                    // and what kind of error.
                    Err(error) => tracing::debug!(
                        "ignoring a bad chat message: {:?} error at line {} column {}",
                        error.classify(),
                        error.line(),
                        error.column()
                    ),
                }
            }
            entry = next_live(&mut talk.live) => {
                let sent = match entry {
                    Ok(entry) if entry.seq > talk.last_sent => {
                        talk.last_sent = entry.seq;
                        send(&mut socket, &chat_entry(entry)).await
                    }
                    Ok(_) => Ok(()),
                    Err(RecvError::Lagged(_)) => talk.replay(&mut socket).await,
                    Err(RecvError::Closed) => return,
                };
                if sent.is_err() {
                    return;
                }
            }
            changed = next_change(&mut talk.list) => {
                if !changed {
                    talk.list = None;
                } else if talk.send_list(&mut socket).await.is_err() {
                    return;
                }
            }
            changed = next_change(&mut talk.load) => {
                if !changed {
                    talk.load = None;
                } else if talk.send_usage(&mut socket).await.is_err() {
                    return;
                }
            }
            changed = next_change(&mut talk.usage) => {
                if !changed {
                    talk.usage = None;
                } else if talk.send_usage(&mut socket).await.is_err() {
                    return;
                }
            }
        }
    }
}

/// One page's socket: the thread it streams and the thread list it was last sent.
struct Talk<'a> {
    web: &'a Web,
    /// The thread streamed, once the page said hello.
    current: Option<Arc<Assistant>>,
    live: Option<broadcast::Receiver<Entry>>,
    last_sent: u64,
    /// The thread list's changes, once a hello named a thread: a page that names none knows
    /// nothing of threads, and gets the main thread's log only, as before threads.
    list: Option<watch::Receiver<u64>>,
    /// The thread list last sent.
    shown: Option<ServerMsg>,
    /// The usage book's changes, once a hello came.
    usage: Option<watch::Receiver<u64>>,
    /// Live count changes, once a hello came.
    load: Option<watch::Receiver<u64>>,
    /// The meter's usage and counts last sent.
    usage_sent: Option<ServerMsg>,
}

/// Every configured account's reading and counts, with the defaults' readings first.
pub fn usage_message(threads: &Threads) -> Option<ServerMsg> {
    let mut loads = threads.loads();
    if loads.is_empty() {
        return None;
    }
    loads.sort_by_key(|load| !load.default);
    let mut usage = Vec::new();
    let accounts = loads
        .into_iter()
        .map(|load| {
            usage.extend(load.usage);
            load.activity
        })
        .collect();
    Some(ServerMsg::Usage {
        reserve: threads.limits().reserve,
        usage,
        accounts,
    })
}

/// A message named a file that cannot go with it.
const FILE_GONE: &str =
    "Une pièce jointe n’est plus disponible : retire-la puis ajoute-la de nouveau.";

/// Why a message with files was not sent, as [`refuse`] takes it.
fn files_error(refused: Refused) -> anyhow::Error {
    match refused {
        Refused::Files => Invalid(FILE_GONE).into(),
        refused => anyhow::anyhow!("cannot send a message with files: {refused:?}"),
    }
}

/// Why a thread message failed, when it is not the page's fault.
const UNAVAILABLE: &str = "Impossible pour le moment ; réessaie plus tard.";

fn valid_client_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_CLIENT_ID
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn upload_error(error: anyhow::Error) -> anyhow::Error {
    if error.is::<Unavailable>() {
        Invalid(FILE_GONE).into()
    } else {
        error
    }
}

impl Talk<'_> {
    /// Does what the page asked; an error when the socket failed.
    async fn handle(&mut self, socket: &mut WebSocket, message: ClientMsg) -> Result<(), ()> {
        match message {
            ClientMsg::Hello {
                last_seq,
                log_id,
                thread,
            } => self.hello(socket, last_seq, log_id, thread).await,
            // A refusal names the thread as the page did: none, for a page that named none.
            ClientMsg::Send {
                text,
                thread,
                attachments,
            } => {
                let id = thread.unwrap_or(ThreadId::MAIN);
                match self.writable(id).await {
                    Ok(assistant) => {
                        let files = self.picked(attachments);
                        match assistant.send_with_files(text, files).await {
                            Ok(()) => Ok(()),
                            Err(refused) => {
                                refuse(socket, thread, None, &files_error(refused)).await
                            }
                        }
                    }
                    Err(error) => refuse(socket, thread, None, &error).await,
                }
            }
            ClientMsg::SendWithReceipt {
                client_id,
                thread,
                log_id,
                last_seq,
                text,
                attachments,
            } => {
                let accepted = async {
                    if (self.web.simple && thread != ThreadId::MAIN)
                        || self.current.as_ref().map(|a| a.thread()) != Some(thread)
                        || self.last_sent != last_seq
                    {
                        bail!(Refusal::NotRecorded);
                    }
                    if !valid_client_id(&client_id) {
                        bail!(Invalid("Identifiant de message invalide."));
                    }
                    if text.trim().is_empty() && attachments.is_empty() {
                        bail!(Invalid("Le message est vide."));
                    }
                    self.web
                        .threads
                        .send_with_receipt(
                            thread,
                            &log_id,
                            last_seq,
                            text,
                            self.picked(attachments),
                        )
                        .await
                        .map_err(upload_error)
                }
                .await;
                match accepted {
                    Ok(seq) => {
                        send(
                            socket,
                            &ServerMsg::Sent {
                                client_id,
                                thread,
                                log_id,
                                seq,
                            },
                        )
                        .await
                    }
                    Err(error) => refuse(socket, Some(thread), Some(client_id), &error).await,
                }
            }
            ClientMsg::SendOnModel {
                client_id,
                thread,
                provider,
                model,
                text,
                attachments,
            } => {
                let accepted = async {
                    if self.web.simple || self.current.as_ref().map(|a| a.thread()) != Some(thread)
                    {
                        bail!(Refusal::FixedModel);
                    }
                    if !valid_client_id(&client_id) {
                        bail!(Invalid("Identifiant de message invalide."));
                    }
                    if text.trim().is_empty() && attachments.is_empty() {
                        bail!(Invalid("Le message est vide."));
                    }
                    self.web
                        .threads
                        .send_on_model(thread, &provider, model, text, self.picked(attachments))
                        .await
                        .map_err(upload_error)
                }
                .await;
                match accepted {
                    Ok((seq, log_id)) => {
                        send(
                            socket,
                            &ServerMsg::SentOnModel {
                                client_id,
                                thread,
                                log_id,
                                seq,
                            },
                        )
                        .await
                    }
                    Err(error) => refuse(socket, Some(thread), Some(client_id), &error).await,
                }
            }
            ClientMsg::Cancel { thread } => {
                let id = thread.unwrap_or(ThreadId::MAIN);
                match self.assistant(id).await {
                    Ok((_, assistant)) => {
                        assistant.cancel().await;
                        Ok(())
                    }
                    Err(error) => refuse(socket, thread, None, &error).await,
                }
            }
            ClientMsg::Answer { id, response } => {
                // A refusal is for this page alone: the request did not change.
                let answered = self.web.requests.answer(id, response, &self.web.owner);
                if let Err(refusal) = answered.await {
                    let refused = ServerMsg::Refused {
                        id,
                        reason: refusal.to_string(),
                    };
                    return send(socket, &refused).await;
                }
                Ok(())
            }
            ClientMsg::Create {
                client_id,
                text,
                provider,
                model,
                attachments,
            } => {
                let choice = (provider.as_deref(), model.as_deref());
                let message = (text, self.picked(attachments));
                self.create(socket, client_id, message, choice).await
            }
            ClientMsg::Rename { thread, title } => {
                let renamed = async {
                    let row = self.web.threads.existing(thread).await?;
                    if row.archived_at.is_some() {
                        bail!(Refusal::Archived);
                    }
                    let title = check_title(&title).map_err(Invalid)?;
                    self.web.threads.rename(thread, &title).await
                };
                match renamed.await {
                    Ok(()) => Ok(()),
                    Err(error) => refuse(socket, Some(thread), None, &error).await,
                }
            }
            ClientMsg::Organize { thread, change } => {
                match self.web.threads.organize(thread, change).await {
                    Ok(()) => Ok(()),
                    Err(error) => refuse(socket, Some(thread), None, &error).await,
                }
            }
            ClientMsg::Archive { thread, archived } => {
                let done = async {
                    self.web.threads.existing(thread).await?;
                    self.web.threads.set_archived(thread, archived).await
                };
                match done.await {
                    Ok(()) => Ok(()),
                    Err(error) => refuse(socket, Some(thread), None, &error).await,
                }
            }
        }
    }

    /// Streams thread `thread` (the main one when none): the entries after `last_seq`, then the
    /// live ones; and, when the page named a thread, the thread list.
    async fn hello(
        &mut self,
        socket: &mut WebSocket,
        last_seq: u64,
        log_id: Option<String>,
        thread: Option<ThreadId>,
    ) -> Result<(), ()> {
        let id = thread.unwrap_or(ThreadId::MAIN);
        let assistant = match self.assistant(id).await {
            Ok((_, assistant)) => assistant,
            Err(error) => {
                // The page now shows the thread it named: the one streamed until now must not
                // reach it any more.
                self.current = None;
                self.live = None;
                refuse(socket, thread, None, &error).await?;
                // The list still comes, so that the page offers the threads there are, and so
                // does the meter.
                if thread.is_some() {
                    if self.list.is_none() {
                        self.list = Some(self.web.threads.changes());
                    }
                    self.send_list(socket).await?;
                }
                return self.start_usage(socket).await;
            }
        };
        // Subscribed first, so nothing falls between the replay and the stream.
        self.live = Some(assistant.log().subscribe());
        let log = assistant.log();
        let newest = log.last_seq();
        // A page that saw another log, or one ahead of this log, saw a log since deleted: it
        // gets the whole new one.
        let other_log = log_id.is_some_and(|id| id != log.log_id());
        self.last_sent = if other_log || last_seq > newest {
            0
        } else {
            last_seq
        };
        let hello = ServerMsg::Hello {
            log_id: log.log_id().to_owned(),
            last_seq: newest,
            user: Some(self.web.owner.clone()),
            thread,
            no_sign_in: self.web.sign_in.is_none(),
            simple: self.web.simple,
            attachment_size: self.web.attachment_size,
            send_receipts: true,
        };
        self.current = Some(assistant);
        send(socket, &hello).await?;
        if thread.is_some() {
            if self.list.is_none() {
                self.list = Some(self.web.threads.changes());
            }
            // Sent again at each hello: the page may have missed changes while away.
            self.shown = None;
            self.send_list(socket).await?;
        }
        self.replay(socket).await?;
        // After the log: the meter.
        self.start_usage(socket).await
    }

    /// Sends the meter, again at each hello, and on each new reading from then on.
    async fn start_usage(&mut self, socket: &mut WebSocket) -> Result<(), ()> {
        if self.usage.is_none() {
            self.usage = self.web.threads.usage_changes();
        }
        if self.load.is_none() {
            self.load = Some(self.web.threads.changes());
        }
        self.usage_sent = None;
        self.send_usage(socket).await
    }

    /// Sends the meter's usage, if there is one and it changed since last sent.
    async fn send_usage(&mut self, socket: &mut WebSocket) -> Result<(), ()> {
        let Some(message) = usage_message(&self.web.threads) else {
            return Ok(());
        };
        if self.usage_sent.as_ref() == Some(&message) {
            return Ok(());
        }
        send(socket, &message).await?;
        self.usage_sent = Some(message);
        Ok(())
    }

    /// Makes the thread with its first message on the provider and model the owner picked.
    /// Losing the reply cannot lose the message or send it again.
    async fn create(
        &mut self,
        socket: &mut WebSocket,
        client_id: String,
        (text, files): (String, Picked),
        (provider, model): (Option<&str>, Option<&str>),
    ) -> Result<(), ()> {
        let created = async {
            if !valid_client_id(&client_id) {
                bail!(Invalid("Identifiant de conversation invalide."));
            }
            if text.trim().is_empty() && files.ids.is_empty() {
                bail!(Invalid("Le premier message est vide."));
            }
            let (row, _) = self
                .web
                .threads
                .create_from_chat(&client_id, &text, provider, model, &files)
                .await
                .map_err(upload_error)?;
            Ok(row.id)
        };
        match created.await {
            Ok(thread) => {
                let created = ServerMsg::Created { client_id, thread };
                send(socket, &created).await
            }
            Err(error) => refuse(socket, None, Some(client_id), &error).await,
        }
    }

    /// The uploads a message of this page's user names.
    fn picked(&self, ids: Vec<String>) -> Picked {
        Picked {
            owner: self.web.owner.clone(),
            ids,
        }
    }

    /// Thread `id`'s row and assistant.
    async fn assistant(&self, id: ThreadId) -> anyhow::Result<(ThreadRow, Arc<Assistant>)> {
        let row = self.web.threads.existing(id).await?;
        let assistant = self
            .web
            .threads
            .assistant(id)
            .await?
            .ok_or(Refusal::NotFound)?;
        Ok((row, assistant))
    }

    /// Thread `id`'s assistant, if a page may write to it: not archived.
    async fn writable(&self, id: ThreadId) -> anyhow::Result<Arc<Assistant>> {
        let (row, assistant) = self.assistant(id).await?;
        if row.archived_at.is_some() {
            bail!(Refusal::Archived);
        }
        Ok(assistant)
    }

    /// Sends the entries of the thread streamed after the last one sent.
    async fn replay(&mut self, socket: &mut WebSocket) -> Result<(), ()> {
        let Some(assistant) = &self.current else {
            return Ok(());
        };
        for entry in assistant.log().since(self.last_sent) {
            self.last_sent = entry.seq;
            send(socket, &chat_entry(entry)).await?;
        }
        Ok(())
    }

    /// Sends the thread list, unless the page has it as it is.
    async fn send_list(&mut self, socket: &mut WebSocket) -> Result<(), ()> {
        let listed = async {
            anyhow::Ok(ServerMsg::Threads {
                threads: self.web.threads.summaries().await?,
                providers: self.web.threads.choices().await?,
            })
        };
        let message = match listed.await {
            Ok(message) => message,
            Err(error) => {
                tracing::error!("cannot list the threads: {error:#}");
                return Ok(());
            }
        };
        if self.shown.as_ref() == Some(&message) {
            return Ok(());
        }
        send(socket, &message).await?;
        self.shown = Some(message);
        Ok(())
    }
}

/// A message the page sent that cannot be done as it is; its text is French, for the page.
#[derive(Debug)]
struct Invalid(&'static str);

impl std::fmt::Display for Invalid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Invalid {}

/// Tells the page its thread message was refused, and why when the page can do something about
/// it; other errors are logged and the page only told to try again.
async fn refuse(
    socket: &mut WebSocket,
    thread: Option<ThreadId>,
    client_id: Option<String>,
    error: &anyhow::Error,
) -> Result<(), ()> {
    let reason = if let Some(refusal) = error.downcast_ref::<Refusal>() {
        refusal.to_string()
    } else if let Some(invalid) = error.downcast_ref::<Invalid>() {
        invalid.to_string()
    } else {
        tracing::error!("a thread message failed: {error:#}");
        UNAVAILABLE.into()
    };
    let refused = ServerMsg::ThreadRefused {
        thread,
        client_id,
        reason,
    };
    send(socket, &refused).await
}

/// Waits for the thread list to change: true when it did, false when it never will again;
/// never resolves before a hello named a thread.
async fn next_change(list: &mut Option<watch::Receiver<u64>>) -> bool {
    match list {
        Some(list) => list.changed().await.is_ok(),
        None => std::future::pending().await,
    }
}

/// Waits for the next live entry; never resolves before the page said hello.
fn chat_entry(mut entry: Entry) -> ServerMsg {
    match &mut entry.event {
        fronde_protocol::Event::TeamResult { text, .. } => text.clear(),
        fronde_protocol::Event::ChildEnded { summary, .. } => summary.clear(),
        _ => {}
    }
    ServerMsg::Entry(entry)
}

async fn next_live(live: &mut Option<broadcast::Receiver<Entry>>) -> Result<Entry, RecvError> {
    match live {
        Some(live) => live.recv().await,
        None => std::future::pending().await,
    }
}

async fn send(socket: &mut WebSocket, message: &ServerMsg) -> Result<(), ()> {
    let json = match serde_json::to_string(message) {
        Ok(json) => json,
        Err(error) => {
            tracing::error!("cannot encode a chat message: {error}");
            return Ok(());
        }
    };
    socket
        .send(Message::Text(json.into()))
        .await
        .map_err(|_| ())
}

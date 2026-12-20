# Use several conversations

Fronde keeps several conversations, called threads, each with its own agent, history and files.
The chat you land on at `/` is the main thread, thread 1; it is always there and is never
archived.

## Open the list

On a phone, tap the sidebar button at the top left of the chat. *Conversations* opens as a
drawer without changing the displayed conversation. Select a row to close the drawer and show
that thread. Select *Fronde* at the top of the drawer or rail to open the full list at `/threads`.

On a wider screen the list sits to the left of the chat from the first conversation in full mode.
Use the sidebar button to collapse or restore it. Drag the divider to adjust its width, or focus
it and press the arrow keys, Home or End. Double-click the divider to reset the width.

If the window narrows while you search or rename a conversation, open *Conversations* to
continue, or widen the window again. Resizing does not save a new title.

Each row shows the thread's title and its last activity: the time today, else the day. The most
recently active threads come first. At the end of the title line, a row shows one state, the
first of these that applies:

| State | Meaning |
| --- | --- |
| *Attend ta réponse* | A card waits for you: open the thread to answer. |
| *En cours* | A turn runs. |
| *En file* | A turn waits for a free agent. |
| *Échec* | The last turn failed. |
| A dot, *Nouveau* | Something new happened in the thread since you last opened it. |

A row with no state has nothing to report. Your browser keeps what you have seen, so another
browser can show a different *Nouveau* dot.

Tab moves through the list and its buttons. When a conversation link has focus, the up and
down arrows move to the previous or next visible conversation, including those in other open
groups. They skip closed groups and do not open a conversation. Press Enter to open it.

## Find a conversation by title

In *Rechercher par titre*, type part of a title. Each word must occur in the title, in any
order. Case and French accents do not matter. The results include folded sub-agents and
conversations put aside or archived. Pinned conversations come first, then the most recent ones.
The search uses only titles already in your browser. It does not read messages, send the words
to the node or save them.

Tap a result, or press Enter in the search box to open the first one. Use the down and up
arrows to choose a different result, then press Enter. Press Escape or tap *Effacer la
recherche* to return to the list.

## Start a thread

Press *Nouvelle conversation* next to the search field in the conversation list.
If you can start a conversation on a [paired machine](pair-two-machines.md), choose that
machine or *Ce nœud* before you write. Check the banner after choosing: files go to that
machine as soon as you add them.

If two names match, even with different spacing or two ways of writing the same accented
letter, the chooser shows each matching machine's identifier. *Ce nœud* always means the
current node.

If the first check finds no other eligible machine, the message box opens on the current node.
This also applies to older nodes without the machine list endpoint (HTTP 404). If Fronde
cannot read the list, no message box opens. Wait for the list to refresh or select *Ce nœud*
to stay here. A later update never chooses a destination for you.

A first message you already started stays on its node. If another chat has an unsent draft,
Fronde does not switch machines in that tab. Keep the tab open and open Fronde in another tab
to choose a different machine. If the connection or machine changes before the switch finishes,
go back and choose again.

Send the first message to create the thread. Its first 60 characters become the title. If the
connection drops before Fronde answers, the page asks again for the same thread. If Fronde
refuses, your draft, files and model choice stay in the composer so you can try again.

You can keep typing while the chat catches up after opening or reconnecting. *Envoyer* and
*Stop* wait for the latest messages. If a node restart interrupted the reply, your saved
message stays in the conversation. Fronde does not run it again.

For later messages, the page keeps your draft and attached files until the node confirms
the save. If you see *Envoi non confirmé*, check the conversation first. The node may have
saved the message even if its reply was lost. Older nodes cannot confirm a plain message.
Press *J’ai vérifié* to unlock *Envoyer*. This does not resend or clear the draft. Remove
the draft if the message is already there. If an upload expired, attach the file again.
Keep the page open: drafts do not survive a reload.

To start from one passage of a reply, select the text and press
[**Aparté**](quote-a-reply.md#ask-about-a-passage-in-a-separate-conversation).
The new thread receives your question and the selected passage, not the original history.

## Choose the provider and the model

In the message bar of a new conversation, choose the provider (*Fournisseur*) and model
(*Modèle*) next to Send. The default provider is first. A provider with an account shows
*Modèle par défaut* until its agent has listed its models.

In the searchable model menu, exact names and IDs come before partial matches. Press Enter
from the search box to choose the first result, or use the arrow keys to choose another.
If the list refreshes while you browse with the arrows, Enter still chooses the same
provider and model. If that row disappears, the first search result changes, or the
provider you were browsing disappears, use the arrows or edit your search to choose again.

If Fronde proposes a replacement, check the provider and model. On a short screen,
scroll the notice to read a long name. Choose *Confirmer le choix affiché* to accept
the pair, or change the selection. Confirming does not send the message.

In your own conversations in developer mode, use *Modèle* to change the model for your
**next message**. You can pick it while the agent replies. Wait for the reply to finish,
then send. The node, provider, account and conversation stay the same. Once the agent
confirms the model, following messages use it too. The thread list shows the saved choice.

If a model disappears, choose another or keep the current one. If the agent cannot confirm
your choice, Fronde says so in the conversation instead of sending the prompt to another model.
If you lose the connection before the receipt, check the conversation before sending again.
The selector is absent for sub-agents, scheduled jobs and non-default OpenCode accounts.

Antigravity works only in conversations you write in yourself:
its answers to sub-agents' results wait for your next message.

## Dictate a draft on desktop

In the web app, place the cursor in the message box. A microphone next to the paperclip
means the browser offers local dictation in the interface language (French or US English).

1. If prompted, choose **Enable English** or **Activer le français**. The browser may
   download a language pack, even if another site already uses that language. This does
   not start the microphone. Closing this notice does not cancel a browser download.
2. Click the microphone to start. Allow the site to use the microphone if you want to
   continue. Wait for **Listening**, then speak one phrase.
3. Choose **Stop dictation** or pause to finish. Keep focus in the message box or on
   a dictation control until the words appear. Fronde returns you to the draft and inserts
   the words at the cursor, after any selection. Review them and send the message yourself.

To discard the phrase, click the cross next to the paperclip or press **Escape** in the
message box or on a dictation control. This also works while you wait for the final words.

Typing, sending, focusing a page control outside the composer, switching conversations,
hiding the page, opening the side panel or losing the connection cancels unfinished
dictation. Returning to the draft does not resume a discarded phrase. Each attempt
times out after one minute.

This experiment requires a secure HTTPS page in desktop Chrome 150 or newer on Windows,
macOS or Linux, with [on-device dictation](https://developer.chrome.com/release-notes/150)
available. Fronde does not receive or store audio. Remote transcription would send audio
to a provider. Fronde does not offer that option or fall back to it. Only the text you
choose to send goes to the node, like any typed message.

If the microphone is missing or permission is denied, use the keyboard. On mobile,
you can also use your keyboard's own dictation, subject to its privacy settings.

## Switch between threads

Tap a row. Each thread keeps the message you were typing and where you had scrolled, so you can
come back to it.

## Find the cards waiting for you

While the tab is connected, its title counts open cards on this node, for example *(2) Fronde*.
To find a thread that needs you, including a [scheduled task](../explanation/scheduling.md):

- In **Conversations**, expand the pending request count above the search box. This
  read-only list shows each waiting thread once, even if a fold or search hides it.
  The number beside each title identifies the thread. Scroll to see more, or press
  **Tab** and use the arrow keys. Press **Escape** to collapse the list.
- In a chat, look under **Elsewhere** above the message box.

In the thread, choose a title under **Pending requests** to focus its card. If there are
several, the oldest is first. Read the card before you answer: choosing a title never approves
a request. After a disconnect, the grouped counts return when this tab has a signed-in
connection and both the current thread and the list have caught up.

Through [Fronde Central](set-up-a-central.md#give-each-node-its-own-origin), the count still
covers only the node connected to this tab. It does not combine machines. A closed browser
tab receives no push alerts.

Some cards stay open after a restart or after a tool call stops waiting. See
[Late answers](../explanation/requests.md#late-answers).

## Put a conversation aside

The list shows the active conversations, the pinned ones first. Below them, three groups stay
closed until you tap them: *En pause*, *Réglés* and *Archivées*. The actions button (three dots)
of a conversation offers:

- *Épingler* keeps the conversation at the top of its group. *Désépingler* takes that back.
- *Mettre en pause* hides the conversation in *En pause* until a time: *Dans 1 heure*,
  *Ce soir (18:00)* (before 18:00 only), *Demain (09:00)*, *Lundi prochain (09:00)* or a date and
  time of your own, at most a year ahead. Each row there shows when it comes back.
  *Reprendre* brings it back now.
- *Régler* moves a conversation that you are done with to *Réglés*. *Rouvrir* brings it back.
- *Marquer non lue* shows the dot of a new answer until you open the conversation again.

A snoozed or settled conversation becomes active again by itself when something happens in it: a
message, a card that waits for your answer, the result of a sub-agent, or the end of its pause.
A sub-agent that is neither snoozed nor settled follows its parent into *En pause* or *Réglés*
while it does nothing.

An agent can do the same for its own conversation and those of its sub-agents, for example when
you ask it to come back to a subject tomorrow. It cannot archive a conversation.

## Rename or archive a thread

The actions button of each row and of each chat's title also offers:

- *Renommer* turns the title into a text box. Type the new title and press Enter to save it, or
  Escape to cancel. A title has 1 to 80 characters on one line, without invisible characters.
- *Archiver* moves the thread to *Archivées*, folded at the bottom of the list. Its agent stops,
  the secrets you gave in its cards for this conversation are forgotten, and it can be read but
  not written to. The sub-agents it started stop their work too; they stay in the list with what
  they wrote. *Désarchiver* brings the thread back, not the work its sub-agents stopped. Your home
  conversation, at `/`, has no *Archiver*: it is never archived.

When Fronde refuses an action, the reason shows above the chat, with a button to close it.

## Open the conversation overview

In developer mode, open **Actions** beside the chat title and select **Aperçu de la conversation**.
It lists up to three direct sub-agents that are not archived. Those waiting for your reply come
first, then those running or queued. Select a title to open its thread. If there are more,
**Toutes les conversations** opens the full list.

When the signed-in conversation can open a review, **Modifications** opens the existing
[changes by turn](browse-thread-files.md#review-changes-by-turn) panel. Opening the overview
alone does not fetch files or changes. The overview stays hidden until the connection confirms
the conversation and its list, and appears only if it has a link or action to show.

### Keep a sub-agent in view

When signed in, press **+** (*Afficher dans le panneau*) beside a sub-agent in the overview.
One read-only **Aperçu** tab sits beside your file tabs. It shows the sub-agent's current
status. When the parent reports a turn ending on this connection, **Dernier tour signalé**
shows its outcome and when it was reported. A new turn may already be running.

The preview does not show the sub-agent's answer, load its history or mark it as read.
Select **Ouvrir la conversation** to read the full thread or answer a request.

Choose another sub-agent to replace the preview. To close just the preview, press its **×**
or press Delete on its tab. If you opened or selected it from another tab, you return to
that tab if it is still open. Changing conversations, losing the connection or archiving the
sub-agent also clears the preview. If a sub-agent disappears while files are pinned, choose
a tab to continue. Fronde does not start a file request on its own.

## See a sub-agent's work

When an agent hands a task to a sub-agent, the sub-agent's thread belongs under its parent's,
indented and marked *sous-agent*. The arrow before the parent's row shows or hides its sub-agents.
They are hidden until one of them runs or waits for your answer. A hidden group shows its number
of threads on the parent's row, *Attend ta réponse* if one of them waits, else *En cours* if one
of them runs. Your browser keeps what you chose for each thread. The list always shows the thread you have open: you cannot hide
it. Open a sub-agent's thread to follow the work. Its first message is the task, marked
*Écrit par* followed by the parent thread's title, since the parent wrote it, not you. A card the
sub-agent asks shows in its own thread, and its row says *Attend ta réponse*. What you write in a
sub-agent's thread is read by its parent agent too, with `threads_read` (see
[Threads and sub-agents](../explanation/threads.md#how-the-answer-comes-back)).

When a sub-agent finishes, its parent's chat shows a small line, *Sous-agent terminé* followed by
the sub-agent's title (with *(interrompu)* or *(échec)* when it did not end normally). The title
is a link to the sub-agent's thread. The parent agent then answers on its own with what the
sub-agent found: you do not have to ask. If the parent was in the middle of a reply, it finishes
that reply first. Cards shown during such an answer say *Tour lancé par le résultat du
sous-agent* with its title: that turn follows the sub-agent's text, not yours, so its permission
cards offer no "always" option and it cannot ask you for a secret; nor can the sub-agents it
starts or sends to. Stop interrupts that answer only; the sub-agents keep working. Results that
were waiting when you pressed Stop, and those that come after, then wait for your next message,
which carries them, and its cards say *Ce tour transmet N résultats de sous-agents*. After ten such answers in a row without a
message from you, the next results wait the same way, and the chat says how many. An archived
thread is not woken, nor are the threads under it. Archiving a sub-agent itself shows a
*Sous-agent archivé* line in its parent's chat.

Stop in a sub-agent's own thread stops that sub-agent; its parent is told it ended
*(interrompu)*. A sub-agent's turn that runs longer than 30 minutes is stopped the same way, with
*Délai dépassé* in its thread.

## See the review or retry of a task

Open the original task's thread to see its answer and review status. A passed review shows
*Vérifié par un second modèle*. Other results show *Non vérifié par un second modèle*.
A review or retry has its own thread under the same parent. Find closed follow-ups among
the archived threads. The parent receives the final result and the review history.

## When the subscription's limit is reached

When your subscription's 5-hour or weekly window is used up, Claude refuses the turn, and the
thread says when it can run again, in the server's time:

> Limite d'usage atteinte, reprise vers 16:40.

The turn ends as failed. Send your message again after that time. Fronde keeps the reading the
refusal carried (see [Usage and quotas](../explanation/subscriptions.md#usage-and-quotas)).

## See how much of your subscription is used

In either mode, see [Usage limits](use-the-settings-page.md#usage-limits) under *My profile*
for readings by account and provider.

In developer mode, open *Subscriptions* (*Abonnements*) below the conversation list,
either in the desktop sidebar or in the phone drawer. The button
does not show a percentage: the conversation names a provider, not the account it spends.
The panel lists the configured accounts on this node and their running agents, idle agents
and queued turns. Each collapsed account shows its next known window reset, if any.
Open an account to see which window resets next and check the readings and reserve.
Other windows can keep background work paused longer. Opening an account does not select
it for the conversation. *Usage limits* opens the comparison page. Use the close button,
press Escape or tap outside to close the panel.

Each reading shows its own observation and reset times in your time zone. Missing readings
and windows that have reset do not count as zero. When the reset time is missing, the
reading is historical. Amber means a current 5-hour or weekly window is within 10 percentage
points of the reserve threshold. Orange means the node has paused background work on this
account, even if the reading has no reset time. The text gives the same information. A provider
rejection is marked separately.

Run `fronde accounts` to see the account details in the terminal.
See [Command line](../reference/command-line.md).

## Change the limits on sub-agents

Sub-agents spend your subscription's quota in the background. When an agent says it hit a limit,
the message names the setting, in `[threads]` of `fronde.toml`:

```toml
[threads]
max_depth = 1             # 0: no sub-agents; 2: a sub-agent may start its own
children_running = 3      # per thread, at once
reserve = "30%"           # of each subscription window kept for you; "0%": off
children_per_day = 30     # all threads together, in 24 hours, without a usage reading
children_kept = 200       # per thread, not archived
child_turns_per_day = 100 # each task and each threads_send, all threads, 24 hours, same
child_turn_timeout = "30m" # also caps an answer a sub-agent's result started
wakes_without_owner = 10  # answers to sub-agents' results in a row without your message
```

Restart Fronde for a change to apply. Raise a limit only for work you trust: together they bound
what an agent misled by something it read could spend without you (see
[Threads and sub-agents](../explanation/threads.md#limits)).

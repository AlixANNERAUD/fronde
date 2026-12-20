# Change settings in the chat

The gear (*Réglages* or *Settings*) opens `/settings`. On a wide screen, look below the
conversation list for the gear, key and subscription controls. On a phone or in simple mode,
look in the chat header for the gear and key.

Settings opens above the conversation. The left rail shows the sections and the heading
names the open section. On a narrow screen, the rail uses icons with accessible names.
Use search to find a page or a group of settings. If the interface language changes during a
search, Enter still opens the highlighted result. If it no longer matches, use the arrow keys
to choose another result. Close with the top-right button or Escape to return to the
conversation. Usage limits opens separately, with a link back to your profile.

The three sections need the same sign-in as the chat. Each node serves one
owner. These sections group controls by purpose, not by permission.

- **My profile** (*Mon profil*, `/settings`): choose the interface language,
  [check usage limits](#usage-limits), [set a review rule](#delegated-work) or manage your
  [scheduled tasks](#scheduled-tasks) and [private routines](#preview-a-saved-comparison).
- **My connections** (*Mes connexions*, `/connections`): see service origins and credential
  lifetimes, open [Browsers](connect-a-service-in-the-browser.md), [pair machines](pair-two-machines.md)
  and manage [subscription accounts](#accounts). The key in the chat opens this section directly.
- **Administration** (`/settings?section=administration`): check the node's display mode and
  [change the web password](#password) when the node permits it. The owner sets the mode and
  [data directory](../reference/data-directory.md) in the node's configuration.

## Interface language

Under *My profile*, choose *Automatic*, *Français* or *English*. Automatic uses the first
supported language in the browser's list, or French if neither is listed. There is no restart.

This choice applies to the sign-in page, settings, connections and their links in the chat.
The rest of the chat, the node's messages and the wording of schedule rules can still be in
French. The choice does not translate conversations.

The browser stores only the language override for this origin (scheme, host and port), not
on the node or a provider account. Tabs that share this storage pick up a saved choice without
reloading. Selecting *Automatic* removes the override. Another browser profile or a paired
machine at another address has its own choice. If saving is blocked, the choice stays in
this tab until you reload or successfully save another choice.

## Usage limits

Open *My profile* → *Usage limits* (*Limites d’utilisation*, `/settings?section=usage`) in
either mode. This read-only page uses the chat connection. It shows accounts on **this node**
only, grouped by provider. A reading must match exactly one configured account in the same
snapshot. Fronde hides unmatched or conflicting readings rather than guessing which to show.
It does not combine limits across accounts or request a new reading.

Each window shows when Fronde read it and, if known, when it resets, in your local time.
If the observation time is unavailable or still in the future on your clock, the reset time
stays unknown. The node can still report that a reset has already happened.
**0% used** means the node reported zero. A positive reading that would round down to zero
appears as **<1% used**. A partial reading gives a percentage for only one of the two current
windows (5 hours and one week). A status alone does not count. After a reset, usage stays
unknown until a new reading arrives. Without a reset time, a dated percentage describes only
the last observation.
If the connection drops, the page waits for a new snapshot. A node without configured accounts
may not send one.

The page shows neither costs nor token counts. A *Paid usage* warning can mean that usage
crossed a threshold or that paid usage was active when observed. It does not confirm a charge.

Claude reports limit changes during turns and readings can lag. Fronde can check Codex limits
after a prompt only on Linux with agent confinement. Fronde does not collect quota readings
for OpenCode or Antigravity. See
[Usage and quotas](../explanation/subscriptions.md#usage-and-quotas).

## Delegated work

On a password-protected personal node without an outgoing link, sign in directly and open
*My profile* → *Delegated work* (*Travail délégué*). Choose what happens when a review
rejects changes, then select *Save* (*Enregistrer*).

- **Use the node’s retry policy** is the default. Select it again to remove your override.
- **Stop and return the findings to the parent** ends the task as rejected. Its parent
  receives the findings without another author attempt. This does not undo the changes.

The node saves the choice for your profile, not just this browser. It applies to new
`implement` and `mechanical` tasks delegated directly from your messages in conversations you
started. It does not change work in progress, scheduled tasks, nested delegations or the
node's models, permissions or limits. See [Reviews and retries](../explanation/threads.md#reviews-and-retries).

*Node policy at startup* (*Règles du nœud au démarrage*) shows what can prevent
a retry: delegation, automatic review or retries are off, or no model is configured
to make or review edits. Otherwise it shows the rejection threshold per step.
After that many rejections at one step, a retry requires a later step. Neither a
review nor a retry is guaranteed. *Saved choice* (*Choix enregistré*) shows your
last saved preference, not an unsaved selection.

Expand *Models by role* (*Modèles par rôle*) to see which model IDs in the running
[node policy](../reference/configuration.md#threadsteam) exactly match the last catalog
Fronde recorded for each provider. *Unknown* means no exact match was found, not that
the role is disabled. A family or prefix alone is not a match. The list is read-only,
not a ranking or a guarantee for a particular account. The node still checks the task,
quota and reviewer independence. Opening the list does not start an agent, contact a
provider or change the chat model. The list stays hidden when delegation is disabled
or account changes await a restart.

In developer mode, [open the sub-agent's conversation](use-threads.md#see-a-sub-agents-work)
to check whether a delegated task ran. Look for an agent reply or tool call for that turn.
[Finished reviews and retries](use-threads.md#see-the-review-or-retry-of-a-task) are archived.
A saved task, a model ID or a *running* status alone is not proof: the node can show them
while it is still connecting. No output yet does not prove the task failed. Confirming a
model ID does not confirm a reasoning effort setting.

## Accounts

In *Mes connexions*, *Comptes des abonnements* lists the accounts in `fronde.toml`.
Select an account to see its provider, default and sign-in status, and the most recent usage.
On narrower screens, the account details are below the list.
Refreshing this list keeps the account you are viewing, even if another account moves to the
top. If the node no longer confirms that name and provider, no other account opens in its
place. Select an account yourself or reopen *Mes connexions* to check the list.
When the page asks you to restart Fronde after account changes, it hides usage for all accounts.
The running node may still report a previous account's usage under the same name.

### Add an account

1. Select *Ajouter un compte*.
2. Choose a provider and a name of 1 to 64 characters (`a` to `z`, `0` to `9` or `_`). Start with a letter.
3. Select *Ajouter*. When the node confirms the name and provider, the page opens that
   account’s details. For Claude or Codex, select *Se connecter* there when you want to sign in.
   Opening the details does not start sign-in or switch the default account.

If you select another account while the node adds one, Fronde keeps your choice.

Fronde writes the `[accounts.<name>]` section to `fronde.toml` and keeps the rest of the file,
comments included. A Claude account gets `oauth_token = { stored = "<name>" }`. When the
provider had one account, that account gets `default = true`, so that the same subscription
still pays. A file with no `[accounts]` section gets one for the account it had.

An OpenCode account starts with no model provider. Select *Ajouter un fournisseur de modèles* on
it, then choose a sign-in, or an API key and paste it. Once it has one, *Modèle par défaut* takes
the model of its conversations that name none, as `provider/model` (see
[Choose the default model](connect-an-opencode-account.md#choose-the-default-model)).

**Restart Fronde** to run conversations on the new account, a new model provider or a new default
model. You can sign it in before the restart.

### Sign an account in

Select *Se connecter* on the account:

- **Codex**: the page shows a button to OpenAI's page and the code to type there. This is the
  sign-in of `fronde account login`.
- **Antigravity**: the page shows a button to Google's page. Paste the authorization code, or the
  complete callback address, into the field.
- **Claude**: paste the token that `claude setup-token` prints. Fronde stores it in `fronde.db`,
  sealed for Claude's API, and never shows it again.

- **OpenCode**: each model provider has its own button. A sign-in shows a button to the
  provider's page and the code to type there. *Changer la clé* stores a new API key.

A Claude account whose token comes from a file or an environment variable has no button: change
the token there. The same applies to an API key of an OpenCode account.

To stop an in-progress sign-in, select *Annuler la connexion*. Fronde checks the account again.
If it still shows an active sign-in, cancellation is unconfirmed. Check the details before you
select *Annuler la connexion* again. Fronde does not repeat the cancellation or start a new sign-in automatically.

### Remove an account

Select *Retirer*, then *Retirer le compte*. Fronde removes the section from `fronde.toml`, and
deletes the account's sign-in: the stored token of a Claude account (unless another account reads
it), the credential file of a Codex or Antigravity account, or the sign-ins and the stored API
keys of an OpenCode account. A token in a file or a variable stays. Restart Fronde to stop using
the account.

Fronde refuses to remove the only account, or the default account of a provider that has two
other accounts or more. For the latter, set `default = true` on another account in `fronde.toml`
first.

## Scheduled tasks

In *Mon profil*, *Tâches planifiées* lists each task with its rule, provider, next run and last run.

- Select *Mettre en pause* and confirm to stop future runs. The task shows *En pause*
  instead of a next run, even after a restart.
- Select *Reprendre* and confirm to resume at the next time in the rule. Fronde does not run
  the task for dates missed during the pause.
- Select *Supprimer* and confirm to delete a task.

Pausing or deleting a task leaves runs that already started alone.

The page does not create tasks. Ask for them in the chat: see
[Set up a recurring task](set-up-a-recurring-task.md).

## Preview a saved comparison

On a password-protected personal node without an outgoing link, ask the agent after
comparing two lists: “Save this as a private routine named Monthly check. Compare
Payments with Receipts by exact reference.” Check the labels, rule and version on
the card, then select *Enregistrer*. This saves the rule, not the lists. It does
not create a shared skill or schedule.

1. Open *My profile* (*Mon profil*) → *Routines*. This section appears after the first save.
2. Select a version. Enter one reference per line on each side, without secrets,
   surrounding spaces or blank lines. Use 1 to 500 lines per list and at most
   128 UTF-8 bytes per reference.
3. Select *Preview* (*Simuler*). Check the routine name and version on the result.
   *Unique matches* counts pairs. *Lines to review* counts unmatched and ambiguous
   lines across both lists. A repeated reference on either side makes every line
   with that reference ambiguous.
4. Open *Line numbers* (*Numéros de ligne*) for the breakdown. A pair such as
   `3 ↔ 1` means the third line of the first list matched the first line of the second.

Approval saves only the rule. Even if there are no lines to review, a preview
does not apply or verify changes. If the node does not return a final report
that accounts for each line exactly once on its own side, Fronde shows no result.
Your lists stay in the form so you can retry. Editing either list, starting another
preview or leaving *My profile* clears the result. There is no saved preview history.
If a preview is taking too long, select *Stop waiting* (*Ne plus attendre*)
to edit the same lists again. Fronde ignores any late reply and does not retry
unless you select *Preview* again.

Each preview sends the lists only to this node. It does not keep them, contact
a service, run a script or start another agent. For a different rule, ask the
agent to propose the same title again. Approval adds a version; switching versions
clears the form. If Settings lists a newer version of the selected rule, the chooser
shows its version number without changing your selection, clearing your lists or
running another preview. Choosing an older version never restores any permission.

## Password

In *Administration*, *Mot de passe de l'interface* changes the password of the sign-in page.
Type the current one and the new one twice. The new password has at least 12 characters, and it
differs from `server.token`.

Fronde writes it to the file that `[web] password` names. Every other browser is signed out at
once; the one you use stays signed in. A password from an environment variable cannot be changed
here: change the variable and restart Fronde. The page offers no change with
`[web] auth = "none"`, or through a [central](set-up-a-central.md).

## When it fails

- *Fronde ne peut pas écrire fronde.toml*: the file is read-only (a mounted file) or a link. Make
  the change by hand.
- *fronde.toml ne se charge pas*: `fronde check` says why.
- *Impossible de lancer la connexion*: the provider's program is not on the agent's `PATH`. The
  server's log gives the cause.

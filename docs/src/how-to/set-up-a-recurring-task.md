# Set up a recurring task

1. Ask in the chat for the task and its frequency. For example, say
   “Fais le bilan le 3 de chaque mois à 9 h”.
2. Check the task, account and next three times in the approval card. The dates use
   the node's configured time zone.
3. Select *Créer le planning* to save it. Each run appears in a new thread with a
   title that begins with *Planning*. Open the thread to read the result or answer a
   request card.

You can also propose a schedule with the
[command-line client](../reference/command-line.md#fronde-schedule).

```sh
fronde schedule propose --title 'Bilan mensuel' --rule '0 9 3 * *' \
  --task 'Use the skill bilan'
```

For this example, put the `bilan` skill in the node's
[skills directory](../reference/data-directory.md). You can also give the task in full.

To stop future runs temporarily, select *Mettre en pause* on the
[settings page](use-the-settings-page.md#scheduled-tasks) and confirm. Select *Reprendre*
and confirm to run the task at its next regular time. Fronde skips the missed runs.

To delete the task, select *Supprimer* on the same page. Or find the schedule identifier with
`fronde schedule ls`, run `fronde schedule remove <id>` and select *Supprimer le planning* in
the chat.

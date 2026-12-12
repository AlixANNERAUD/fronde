# Quote a reply

You can quote passages of your agent's replies in your next message, each with a comment.

## Quote a passage

1. Select text in one reply. On a phone, press and hold the text, then move the handles.
2. Press **Citer**, which shows beside the selection. With the keyboard, press Tab once
   after you select the text to reach it, then Enter. Escape hides it.
3. Type a comment in the field of the quote, or leave it empty.
4. Write your message, or leave it empty, and send.

The quote shows above the message box with the start of its text. Its cross removes it. A message
carries at most 8 quotes, and a quote at most 2000 characters: Fronde cuts a longer one and ends
it with `…`. A selection that goes past one reply cannot be quoted.

If the node replaces or shortens this conversation's history, Fronde removes the old quotes
and their comments from the draft. It keeps your message and attachments without sending them.

## Ask about a passage in a separate conversation

In developer mode, select text in one reply and press **Aparté** instead of **Citer**.
With a keyboard, press Tab twice after the selection, then Enter. You can do this while
the current reply is still coming in. The button needs an available provider and waits
until any other conversation you started has been created.

Read the excerpt, check the provider and model, and write a question. Enter adds a line.
Press **Envoyer dans une nouvelle conversation** to start a new thread. **Annuler** or Escape
returns to the original draft. **Stop** interrupts the original reply, not the side question.

Only the excerpt shown and your question go into the first message. It carries no text before
or after the selection, event number, file, card or permission from the first thread. Check
the excerpt for private information before sending, especially if you change providers.
The [new thread](use-threads.md) uses the usual tools and memory of your node. Neither agent
gets the other's later replies automatically.

## What the agent gets

The quotes are part of the text of your message. The text has these parts, with a blank line
between them:

1. One marker for each quote, in order: `[quote-1] [quote-2]`.
2. Your message. This part is absent when you write no message.
3. The quotes, as a JSON array between `<quotes>` tags.

```text
[quote-1] [quote-2]

Measure it again.

<quotes>
[{"id":"quote-1","text":"The garage is 12 m².","comment":"Are you sure?","prefix":"","suffix":"\nThe door is 2 m wide.","seq":2},{"id":"quote-2","text":"The door is 2 m wide.","prefix":"The garage is 12 m².\n","suffix":"","seq":2}]
</quotes>
```

| Field | Content |
| --- | --- |
| `id` | The name in the marker of the quote. |
| `text` | The passage. A formula is its TeX source. |
| `comment` | Your comment. Absent when you leave it empty. |
| `prefix` | At most 32 characters of the reply just before the passage. |
| `suffix` | At most 32 characters of the reply just after the passage. |
| `seq` | The number of the reply's event in the conversation log. Absent when the reply has no event number. |

For **Aparté**, `prefix` and `suffix` are empty and `seq` is absent.

The JSON writes each `<` as `\u003c`, so that no passage or comment can close the block.
Hidden characters, such as zero-width and direction characters, are removed from `text`,
`prefix` and `suffix`.

Your message shows each quote and its comment above your words. The markers and the JSON do not
show. A message that does not have this format exactly shows as you typed it.

The keyboard can select text in a page only with the caret browsing of your browser (F7 in
Firefox and Chrome).

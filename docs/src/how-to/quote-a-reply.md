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

## What the agent gets

The quotes are part of the text of your message. Each passage is a Markdown blockquote, followed
by its comment. Your message comes last:

```markdown
> The garage is 12 m².

Are you sure?

> The door is 2 m wide.

Measure it again.
```

A formula is quoted as its source. Hidden characters, such as zero-width and direction
characters, are removed from a passage.

Your message shows each blockquote as a quote and the rest as you typed it. This also applies to
a line you start with `>` yourself, outside a code block.

The keyboard can select text in a page only with the caret browsing of your browser (F7 in
Firefox and Chrome).

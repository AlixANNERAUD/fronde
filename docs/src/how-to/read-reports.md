# Read reports

In the React interface, select a report in a conversation to open it. Select **Documents** in
the conversation header to browse all published reports. The newest report is first. Both
developer mode and simple mode show **Documents**.

The reader renders GitHub-flavoured Markdown, as the chat does. A code block has a button that
copies it, and colours for common languages. A link shows where it leads. See
[Agent text in the chat](../explanation/security.md#agent-text-in-the-chat) for the limits.

The one difference from the chat is images. A report loads an image whose address uses HTTPS,
without a referrer. Any other image shows as its description.

The button that copies code needs HTTPS, or a node on the same machine as the browser. Browsers
give no clipboard to other pages.

## Math

The reader and the chat draw math with [KaTeX](https://katex.org/):

| Written | Shows |
| --- | --- |
| `$x^2$` or `$$x^2$$` within a sentence | A formula in the line |
| `$$x^2$$` alone on its line, or a `$$` block | A centred formula |
| A code block named `math` | A centred formula |

A single dollar opens a formula only before a character that is not a space. It closes one only
after such a character. No letter or digit may touch the pair from outside. So `$5 and $10` and
`$HOME/bin:$PATH` stay text. `\(…\)` and `\[…\]` are not read as math.

A formula that KaTeX cannot read shows as its source. A wide formula scrolls sideways. The page
loads KaTeX from the node the first time a text has math.

To publish a report from a Fronde turn, use
[`fronde report`](../reference/command-line.md#fronde-report).

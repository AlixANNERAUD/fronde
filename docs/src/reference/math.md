# Math

The chat and the [file viewer](../how-to/browse-thread-files.md) draw math with
[KaTeX](https://katex.org/) in the Markdown that an agent wrote:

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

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

To publish a report from a Fronde turn, use
[`fronde report`](../reference/command-line.md#fronde-report).

# Diagrams

In the chat or the [Markdown viewer](../how-to/browse-thread-files.md), choose **Diagram** on a
`mermaid` block to draw it. Select the image or press Enter on it to enlarge it. Select it again
to fit it to the page. **Source** returns to the text. **Copy** always copies that text.

Ask the agent for a simple [Mermaid](https://mermaid.js.org/) flowchart or sequence diagram.
For architecture diagrams or a phone screen, try `flowchart TD` first. Stacking the groups
from top to bottom often leaves more room for their labels.

````markdown
```mermaid
flowchart TD
  A[Plan] --> B{Approved?}
  B -->|Yes| C[Run]
  B -->|No| D[Wait]
```
````

````markdown
```mermaid
sequenceDiagram
  Client->>Node: Open thread
  Node-->>Client: Messages
```
````

- A flowchart starts with `flowchart` or `graph` and a direction: `LR`, `RL`, `TB`, `TD` or `BT`.
  Use `LR` for left to right and `TD` for top to bottom. A sequence starts with `sequenceDiagram`.
- Use plain labels and one edge at a time. Leave out links, HTML, styles, images, front matter
  and configuration directives. Other diagram types stay as source.
- Keep the block short: at most 4,096 UTF-16 units, 80 lines or statements and 64 connectors.
  Split complex diagrams into smaller ones. If the drawing is too large or fails, the source
  stays available.
- The browser loads the renderer from your node on first use. It does not send the diagram to
  a drawing service. If the renderer is not available offline, reconnect and select **Retry**.

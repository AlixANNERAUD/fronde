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

## Simple D2 branches

In chat or a Markdown file, choose **Preview** on a `d2` block to see which destinations
one node points to. **Source** restores the text. **Copy** copies the source in either view.

````markdown
```d2
Central -> Rouen
Central -> Paris
Central -> Atelier_3
```
````

- Write one `->` per line with the same starting name and 2 to 16 different destinations.
  Follow the same spelling and case for the start. Names that differ only by case do not
  count as distinct destinations.
- Start each name with a letter. Use simple English or French letters, digits and underscores,
  up to 32 characters per name. Keep the block within 32 lines and 4,096 UTF-16 units.
- Tab past **Copy** to reach the destinations. Use the up and down arrows to move and
  Home or End to reach the first or last destination.
- This is a local text preview, not a D2 renderer. More complex input, including labels,
  reserved names, comments, links and chains, stays as source.

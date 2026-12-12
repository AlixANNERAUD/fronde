// Only runs inside the transient sandbox, never as a module of the app.
mermaid.startOnLoad = false;

window.addEventListener("message", async ({ source, data, ports }) => {
  if (source !== window.parent || !ports[0]) return;
  const port = ports[0];
  try {
    const { code, dark } = data;
    mermaid.initialize({
      startOnLoad: false,
      securityLevel: "strict",
      suppressErrorRendering: true,
      htmlLabels: false,
      maxTextSize: 4096,
      maxEdges: 64,
      fontFamily: "system-ui, sans-serif",
      logLevel: "fatal",
      layout: "dagre",
      theme: dark ? "dark" : "neutral",
    });
    const { svg } = await mermaid.render("diagram", code);
    const root = new DOMParser().parseFromString(svg, "image/svg+xml").documentElement;
    if (root.localName !== "svg" || root.querySelector("script,a,image,foreignObject,iframe,object,embed")) throw Error();
    const { width, height } = root.viewBox.baseVal;
    if (!(width > 0 && height > 0 && width <= 4096 && height <= 4096)) throw Error();
    // Decode at two pixels per CSS pixel for zoom and high-density screens, within a hard cap.
    const scale = Math.min(2, 4096 / width, 4096 / height, Math.sqrt(4_000_000 / (width * height)));
    if (scale < 1) throw Error();
    const canvas = document.createElement("canvas");
    canvas.width = Math.floor(width * scale);
    canvas.height = Math.floor(height * scale);
    root.setAttribute("width", canvas.width);
    root.setAttribute("height", canvas.height);
    root.style.maxWidth = "none";
    const image = new Image();
    image.src = "data:image/svg+xml;charset=utf-8," + encodeURIComponent(new XMLSerializer().serializeToString(root));
    await image.decode();
    const context = canvas.getContext("2d");
    context.fillStyle = dark ? "#0a0a0a" : "#ffffff";
    context.fillRect(0, 0, canvas.width, canvas.height);
    context.drawImage(image, 0, 0);
    const png = canvas.toDataURL("image/png");
    port.postMessage(png.length <= 4 * 1024 * 1024 ? png : null);
  } catch {
    // Never echo parser diagnostics or untrusted source to the parent or a log.
    port.postMessage(null);
  } finally {
    port.close();
  }
}, { once: true });

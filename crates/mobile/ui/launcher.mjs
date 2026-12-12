// Check the literal address before URL normalises dot segments, empty credentials,
// backslashes or short numeric IPs. The native policy checks the resulting URL again.
function destination(input) {
  const text = input.trim();
  const match = /^https:\/\/([a-z0-9.-]+)(?::([0-9]{1,5}))?(?:\/|\/central\/?)?$/i.exec(text);
  if (!match) return null;
  let url;
  try {
    url = new URL(text);
  } catch {
    return null;
  }
  const host = url.hostname;
  const labels = host.split(".");
  if (
    host !== match[1].toLowerCase() || host.length > 253 || labels.length < 2 ||
    labels[labels.length - 1] === "localhost" || url.port === "0" ||
    labels.some((label) => !label || label.length > 63 || label.startsWith("-") || label.endsWith("-"))
  ) return null;
  if (labels.every((label) => /^\d+$/.test(label))) {
    const first = Number(labels[0]);
    if (first === 0 || first === 127 || first >= 224) return null;
  }
  if (url.pathname === "/central") url.pathname = "/central/";
  return ["/", "/central/"].includes(url.pathname) ? url : null;
}

export function start(document, open) {
  const get = (id) => document.getElementById(id);
  const input = get("address");
  const form = get("choose");
  const review = get("review");
  let choice;

  form.addEventListener("submit", (event) => {
    event.preventDefault();
    choice = destination(input.value);
    if (!choice) {
      get("error").textContent = /^https:\/\//i.test(input.value.trim())
        ? "Utilise un nom complet ou une adresse IPv4, sans identifiant ni paramètres. Seul le chemin /central/ est accepté."
        : "Commence l’adresse par https://, par exemple https://maison.example.org.";
      input.setAttribute("aria-invalid", "true");
      input.focus();
      return;
    }
    get("error").textContent = "";
    input.removeAttribute("aria-invalid");
    form.hidden = true;
    review.hidden = false;
    get("destination").textContent = choice.href;
    get("scope").textContent = choice.pathname === "/central/"
      ? "Le central pourra ouvrir une machine à la fois sur un sous-domaine dédié."
      : "La navigation restera limitée à cette adresse et à son port.";
    get("destination").focus();
  });

  get("edit").addEventListener("click", () => {
    choice = null;
    review.hidden = true;
    form.hidden = false;
    get("status").textContent = "";
    input.focus();
  });

  get("open").addEventListener("click", () => {
    if (!choice) return;
    get("open").disabled = get("edit").disabled = true;
    get("status").textContent = "Ouverture… Si rien ne s’affiche, vérifie le réseau, le VPN et le certificat du serveur, puis relance Fronde.";
    try {
      open(choice.href);
    } catch {
      get("status").textContent = "Impossible d’ouvrir cette adresse. Vérifie-la puis réessaie.";
      get("open").disabled = get("edit").disabled = false;
    }
  });
}

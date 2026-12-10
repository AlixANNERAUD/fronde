// The install card: the node needs this browser. The page, not the agent, knows which browser
// it is.

import { BROWSER_SETUP_PAGE, BROWSER_SETUP_PAGE_WITHOUT_PACKAGE, type Card as CardType } from "../../protocol/generated";
import { Badge, Button, buttonClass, Card, CardContent, CardFooter, CardHeader } from "../primitives";
import { BUTTON_CLASS, CARD_CLASS, ClosedFooter, ErrorLine, type CardProps } from "./common";
import { Ended } from "./FormCard";

const PACKAGE = "/auth/browser/fronde.xpi";
const PAIR = "/auth/browser/pair";

export function isBrowserSetup(card: Extract<CardType, { kind: "form" }>): boolean {
  return card.url === BROWSER_SETUP_PAGE || card.url === BROWSER_SETUP_PAGE_WITHOUT_PACKAGE;
}

export function BrowserSetupCard({ item, card, open, send }: CardProps<"form">) {
  const header = <CardHeader>Installer l'extension Fronde</CardHeader>;
  if (item.outcome !== null) {
    return (
      <Card className={CARD_CLASS}>
        {header}
        <ClosedFooter by={undefined}>
          {item.outcome.type === "answered" ? <Badge>Navigateur connecté</Badge> : <Ended outcome={item.outcome} />}
        </ClosedFooter>
      </Card>
    );
  }
  // Zen names itself Firefox.
  const firefox = navigator.userAgent.includes("Firefox/");
  const install = firefox && card.url === BROWSER_SETUP_PAGE;
  return (
    <Card className={CARD_CLASS}>
      {header}
      <CardContent className="items-start gap-3">
        <p className="text-sm wrap-break-word">{card.message}</p>
        {install ? (
          <a href={PACKAGE} className={buttonClass({ className: BUTTON_CLASS })}>
            Installer pour Firefox ou Zen
          </a>
        ) : (
          <>
            <p className="text-sm text-muted-foreground">
              {firefox
                ? "Ce nœud n'a pas de paquet signé : l'installation est manuelle."
                : "Pour Chrome et Edge, l'installation est manuelle : l'extension n'est pas encore publiée sur le Chrome Web Store."}
            </p>
            <a
              href={BROWSER_SETUP_PAGE}
              target="_blank"
              rel="noopener"
              className={buttonClass({ variant: "outline", className: BUTTON_CLASS })}
            >
              Voir les étapes
            </a>
          </>
        )}
        {/* A form post, as the node asks for one to make a code, in a tab the extension can read. */}
        <form method="post" action={PAIR} target="_blank" className="w-full sm:w-auto">
          <Button type="submit" variant="outline" className={BUTTON_CLASS}>
            Appairer ce navigateur
          </Button>
        </form>
        {item.refusal !== undefined && <ErrorLine>{item.refusal}</ErrorLine>}
      </CardContent>
      <CardFooter className="justify-end">
        <Button
          variant="ghost"
          className={BUTTON_CLASS}
          disabled={!open}
          onClick={() => send({ type: "answer", id: item.id, response: { type: "decline" } })}
        >
          Plus tard
        </Button>
      </CardFooter>
    </Card>
  );
}

// A request's card: the agent's permission to use a tool, questions with options, or one secret,
// answered once from any page. The page checks the answer with the server's rules before sending
// it; the server stays the judge.

import type { RequestItem } from "../../model/chat";
import type { Send } from "../../page";
import { BrowserSetupCard, isBrowserSetup } from "./BrowserSetupCard";
import { FormCard } from "./FormCard";
import { PermissionCard } from "./PermissionCard";
import { SecretCard } from "./SecretCard";

export function RequestCard({ item, open, send }: { item: RequestItem; open: boolean; send: Send }) {
  const { card } = item;
  if (card.kind === "permission") return <PermissionCard item={item} card={card} open={open} send={send} />;
  if (card.kind === "secret") return <SecretCard item={item} card={card} open={open} send={send} />;
  if (isBrowserSetup(card)) return <BrowserSetupCard item={item} card={card} open={open} send={send} />;
  return <FormCard item={item} card={card} open={open} send={send} />;
}

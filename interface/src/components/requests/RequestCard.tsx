import type { RequestItem } from "../../model/chat";
import { cardTitle } from "../../model/tray";
import type { Send } from "../../page";

export function RequestCard({ item }: { item: RequestItem; open: boolean; send: Send }) {
  return <p className="text-sm">{cardTitle(item.card)}</p>;
}

import { X } from "./icons";
import { Alert, Button } from "./primitives";

/** A thread message the server refused, until dismissed. */
export function Refusal({ reason, onDismiss }: { reason: string; onDismiss: () => void }) {
  return (
    <div className="mx-auto w-full max-w-3xl shrink-0 px-4 pt-3">
      <Alert className="flex items-center gap-2">
        <span className="min-w-0 flex-1">{reason}</span>
        <Button variant="ghost" size="icon" aria-label="Fermer" onClick={onDismiss}>
          <X />
        </Button>
      </Alert>
    </div>
  );
}

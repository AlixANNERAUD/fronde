import type { KeyboardEvent } from "react";
import type { Draft } from "../../model/answer";

/** What each field of an open form gets from its card. */
export type FieldProps = {
  /** The start of the field's element ids. */
  prefix: string;
  draft: Draft;
  change: (change: Partial<Draft>) => void;
  error: string | undefined;
  disabled: boolean;
  /** Enter in a field: the card's send button. */
  onSubmit: () => void;
};

export function submitOnEnter({ disabled, onSubmit }: FieldProps) {
  return (event: KeyboardEvent) => {
    if (event.key !== "Enter" || event.nativeEvent.isComposing || disabled) return;
    // Enter on a button presses it.
    if (event.target instanceof HTMLButtonElement) return;
    event.preventDefault();
    onSubmit();
  };
}

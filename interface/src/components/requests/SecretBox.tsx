// A masked box for a secret. Uncontrolled: the page reads it only to send it, and empties it once
// the answer went out. A new password, so that neither the browser nor a password manager offers
// one it knows.

import { useState, type Ref } from "react";
import { Button, Input } from "../primitives";

type Props = {
  id: string;
  ref: Ref<HTMLInputElement>;
  placeholder?: string | undefined;
  disabled: boolean;
};

export function SecretBox({ id, ref, placeholder, disabled }: Props) {
  const [shown, setShown] = useState(false);
  return (
    <div className="flex items-center gap-2">
      <Input
        id={id}
        ref={ref}
        type={shown ? "text" : "password"}
        placeholder={placeholder}
        autoComplete="new-password"
        spellCheck={false}
        autoCapitalize="off"
        disabled={disabled}
      />
      <Button variant="ghost" className="shrink-0 px-3" disabled={disabled} onClick={() => setShown(!shown)}>
        {shown ? "Masquer" : "Afficher"}
      </Button>
    </div>
  );
}

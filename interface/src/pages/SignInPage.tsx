// `/sign-in`: the password form. A plain form, posted to the server, which sends back here with
// `?error=1` when the password is wrong and `?error=2` when it did not check it, another attempt
// being under way.

import { useEffect } from "react";
import { Alert, Button, Card, CardContent, Input } from "../components/primitives";

export function SignInPage({ error }: { error: string }) {
  useEffect(() => {
    document.title = "Connexion · Fronde";
  }, []);
  return (
    <main className="mx-auto flex min-h-dvh w-full max-w-sm flex-col justify-center gap-6 p-4">
      <p className="text-center text-2xl font-semibold">Fronde</p>
      <Card>
        <h1 className="px-4 font-semibold">Connexion</h1>
        <CardContent>
          <form method="post" action="/auth/sign-in" className="grid gap-4">
            {error !== "" && (
              <Alert>
                {error === "2" ? "Trop d'essais, réessaie dans une seconde." : "Mot de passe incorrect."}
              </Alert>
            )}
            {/* Password managers file a password under a user name: there is one. */}
            <input type="text" autoComplete="username" value="fronde" readOnly hidden />
            <div className="grid gap-2">
              <label htmlFor="password" className="text-sm leading-none font-medium select-none">
                Mot de passe
              </label>
              <Input type="password" id="password" name="password" autoComplete="current-password" autoFocus required />
            </div>
            <Button type="submit" className="w-full">
              Se connecter
            </Button>
          </form>
        </CardContent>
      </Card>
    </main>
  );
}

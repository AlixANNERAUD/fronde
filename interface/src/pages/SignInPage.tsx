// `/sign-in`: the password form. A plain form, posted to the server, which sends back here with
// `?error=1` when the password is wrong and `?error=2` when it did not check it, another attempt
// being under way.

import { useEffect } from "react";
import { useLanguage } from "../Language";
import { Alert, Button, Card, CardContent, Input } from "../components/primitives";

export function SignInPage({ error }: { error: string }) {
  const { t } = useLanguage();
  const help = t.signInHelp;
  useEffect(() => {
    document.title = `${t.login} · Fronde`;
  }, [t]);
  return (
    <main className="mx-auto flex min-h-dvh w-full max-w-sm flex-col justify-center gap-6 p-4">
      <p className="text-center text-2xl font-semibold">Fronde</p>
      <Card>
        <h1 className="px-4 font-semibold">{t.login}</h1>
        <CardContent>
          <p id="sign-in-help" className="mb-2 text-sm text-muted-foreground">
            <bdi dir="ltr" className="mb-1 block wrap-anywhere font-medium text-foreground">{location.origin}</bdi>{" "}
            {help.password}
          </p>
          <form method="post" action="/auth/sign-in" className="grid gap-4">
            {error !== "" && (
              <Alert>
                {error === "2" ? t.tooManyAttempts : t.invalidPassword}
              </Alert>
            )}
            {/* Password managers file a password under a user name: there is one. */}
            <input type="text" autoComplete="username" value="fronde" readOnly hidden />
            <div className="grid gap-2">
              <label htmlFor="password" className="text-sm leading-none font-medium select-none">
                {t.password}
              </label>
              <Input
                type="password" id="password" name="password" autoComplete="current-password"
                aria-describedby="sign-in-help" autoFocus required
              />
            </div>
            <Button type="submit" className="w-full">
              {t.signIn}
            </Button>
          </form>
          <details className="text-sm text-muted-foreground">
            <summary className="-mx-2 min-h-11 cursor-pointer rounded-md px-2 py-3 font-medium hover:text-foreground focus-visible:outline-2 focus-visible:outline-foreground">
              {help.title}
            </summary>
            <dl className="mt-2 grid gap-3">
              <div>
                <dt className="font-medium text-foreground">{help.local}</dt>
                <dd>{help.desktop}</dd>
              </div>
              <div>
                <dt className="font-medium text-foreground">{help.remote}</dt>
                <dd>{help.direct}</dd>
              </div>
              <div>
                <dt className="font-medium text-foreground">Fronde Central</dt>
                <dd>{help.central}</dd>
              </div>
            </dl>
          </details>
        </CardContent>
      </Card>
    </main>
  );
}

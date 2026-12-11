// The addresses and their pages.

import { LanguageProvider } from "./Language";
import { SignInPage } from "./pages/SignInPage";
import { SignedIn } from "./pages/Workspace";
import { pageOf, useAddress } from "./router";

export function App() {
  const address = useAddress();
  const [path = "/", search = ""] = address.split("?");
  const page = pageOf(path, search);
  return (
    <LanguageProvider>
      {page.view === "sign_in" ? <SignInPage error={page.error} /> : <SignedIn place={page} />}
    </LanguageProvider>
  );
}

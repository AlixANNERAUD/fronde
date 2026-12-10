import { useCallback, useEffect, useState, type FormEvent, type ReactNode } from "react";
import { ArrowLeft } from "../components/icons";
import { ICON_LINK, PlaceLink } from "../components/PlaceLink";
import { Badge, Button, buttonClass, Input, Select, Spinner } from "../components/primitives";
import {
  accountNameProblem,
  change,
  loadSettings,
  passwordProblem,
  providerName,
  PROVIDERS,
  signingIn,
  usageLine,
  type Account,
  type Schedule,
  type Settings as Data,
} from "../model/settings";
import type { ThreadId } from "../protocol/generated";

/** How often the page asks how a sign-in goes. */
const POLL = 2_000;

/** Sends one change and then reads the settings again; the refusal, if any. */
type Act = (method: "POST" | "DELETE", path: string, body?: unknown) => Promise<string | undefined>;

export function Settings({ thread }: { thread: ThreadId }) {
  const [data, setData] = useState<Data>();
  const [failed, setFailed] = useState(false);

  const reload = useCallback(async (signal?: AbortSignal) => {
    try {
      const loaded = await loadSettings(signal);
      if (loaded) setData(loaded);
      setFailed(false);
    } catch {
      if (!signal?.aborted) setFailed(true);
    }
  }, []);

  useEffect(() => {
    const controller = new AbortController();
    void reload(controller.signal);
    return () => controller.abort();
  }, [reload]);

  const polling = signingIn(data);
  useEffect(() => {
    if (!polling) return;
    const timer = setInterval(() => void reload(), POLL);
    return () => clearInterval(timer);
  }, [polling, reload]);

  const act: Act = useCallback(
    async (method, path, body) => {
      const error = await change(method, path, body);
      await reload();
      return error;
    },
    [reload],
  );

  return (
    <div className="flex h-dvh flex-col">
      <header className="shrink-0 border-b pt-[env(safe-area-inset-top)]">
        <div className="mx-auto flex h-12 max-w-3xl items-center gap-1 px-4">
          <PlaceLink place={{ view: "thread", id: thread }} className={ICON_LINK} aria-label="Retour à la conversation">
            <ArrowLeft />
          </PlaceLink>
          <h1 className="font-semibold">Réglages</h1>
        </div>
      </header>
      <main className="min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto flex max-w-3xl flex-col gap-8 px-4 py-4">
          {failed && <p role="alert">Impossible de charger les réglages.</p>}
          {!failed && !data && <p role="status">Chargement…</p>}
          {data && (
            <>
              <Accounts data={data} act={act} />
              <Schedules schedules={data.schedules} act={act} />
              <Password password={data.password} act={act} />
            </>
          )}
        </div>
      </main>
    </div>
  );
}

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section aria-label={title} className="flex flex-col gap-3">
      <h2 className="text-lg font-semibold">{title}</h2>
      {children}
    </section>
  );
}

/** A refusal of the server, under what was refused. */
function Problem({ text }: { text: string | undefined }) {
  return text ? <p role="alert" className="text-sm text-destructive">{text}</p> : null;
}

/** A button that asks before it does something that cannot be undone. */
function Confirmed({ label, question, confirm, run }: { label: string; question: string; confirm: string; run: () => void }) {
  const [asking, setAsking] = useState(false);
  if (!asking) {
    return (
      <Button variant="outline" size="small" onClick={() => setAsking(true)}>
        {label}
      </Button>
    );
  }
  return (
    <div role="group" aria-label={question} className="flex flex-wrap items-center gap-2">
      <p className="text-sm">{question}</p>
      <Button size="small" onClick={() => { setAsking(false); run(); }}>
        {confirm}
      </Button>
      <Button variant="ghost" size="small" onClick={() => setAsking(false)}>
        Annuler
      </Button>
    </div>
  );
}

function Accounts({ data, act }: { data: Data; act: Act }) {
  return (
    <Section title="Comptes des abonnements">
      {data.accounts_error && <p role="alert">{data.accounts_error}</p>}
      {data.restart_needed && (
        <p role="status" className="text-sm">
          Redémarre Fronde pour que les changements de comptes s'appliquent aux conversations.
        </p>
      )}
      <ul className="divide-y">
        {data.accounts.map((account) => (
          <AccountRow key={account.name} account={account} act={act} />
        ))}
      </ul>
      <AddAccount act={act} />
    </Section>
  );
}

function AccountRow({ account, act }: { account: Account; act: Act }) {
  const [problem, setProblem] = useState<string>();
  const [tokenForm, setTokenForm] = useState(false);
  const { name, method, sign_in } = account;
  const path = `accounts/${name}`;
  const running = sign_in?.state === "starting" || sign_in?.state === "waiting";
  const usage = usageLine(account.windows, Date.now());
  const run = async (method: "POST" | "DELETE", target: string, body?: unknown) => {
    setProblem(await act(method, target, body));
  };
  return (
    <li className="flex flex-col gap-2 py-3" aria-label={name}>
      <div className="flex flex-wrap items-center gap-2">
        <h3 className="wrap-break-word font-medium">{name}</h3>
        <Badge variant="secondary">{providerName(account.provider)}</Badge>
        {account.default && <Badge variant="outline">par défaut</Badge>}
        <Badge variant={account.signed_in ? "default" : "destructive"}>
          {account.signed_in ? "connecté" : "non connecté"}
        </Badge>
      </div>
      {usage && <p className="text-sm text-muted-foreground">{usage}</p>}
      {method === "file" && <p className="text-sm text-muted-foreground">Jeton lu dans un fichier.</p>}
      {method === "env" && <p className="text-sm text-muted-foreground">Jeton lu dans une variable d'environnement.</p>}
      <div className="flex flex-wrap gap-2">
        {(method === "device" || method === "paste") && !running && (
          <Button size="small" onClick={() => void run("POST", `${path}/sign-in`)}>
            Se connecter
          </Button>
        )}
        {method === "token" && !tokenForm && (
          <Button size="small" onClick={() => setTokenForm(true)}>
            Se connecter
          </Button>
        )}
        <Confirmed
          label="Retirer"
          question={`Retirer le compte « ${name} » et effacer sa connexion ?`}
          confirm="Retirer le compte"
          run={() => void run("DELETE", path)}
        />
      </div>
      {tokenForm && (
        <TokenForm
          path={path}
          act={act}
          done={() => setTokenForm(false)}
        />
      )}
      {sign_in && <SignInPanel path={path} account={account} act={act} />}
      <Problem text={problem} />
    </li>
  );
}

function TokenForm({ path, act, done }: { path: string; act: Act; done: () => void }) {
  const [token, setToken] = useState("");
  const [problem, setProblem] = useState<string>();
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const value = token;
    // The token leaves the page's state as soon as it is sent.
    setToken("");
    const error = await act("POST", `${path}/token`, { token: value });
    setProblem(error);
    if (!error) done();
  };
  return (
    <form onSubmit={(event) => void submit(event)} className="flex flex-col gap-2">
      <label className="flex flex-col gap-1 text-sm">
        Jeton affiché par « claude setup-token »
        <Input type="password" autoComplete="off" value={token} onChange={(event) => setToken(event.target.value)} />
      </label>
      <div className="flex gap-2">
        <Button type="submit" size="small" disabled={token.trim() === ""}>Enregistrer</Button>
        <Button variant="ghost" size="small" onClick={done}>Annuler</Button>
      </div>
      <Problem text={problem} />
    </form>
  );
}

function SignInPanel({ path, account, act }: { path: string; account: Account; act: Act }) {
  const [pasted, setPasted] = useState("");
  const [problem, setProblem] = useState<string>();
  const signIn = account.sign_in!;
  if (signIn.state === "done") {
    return <p role="status" className="text-sm">Connexion réussie.</p>;
  }
  if (signIn.state === "failed") {
    return <p role="alert" className="text-sm text-destructive">{signIn.message}</p>;
  }
  const send = async (event: FormEvent) => {
    event.preventDefault();
    const code = pasted;
    setPasted("");
    setProblem(await act("POST", `${path}/code`, { code }));
  };
  return (
    <div className="flex flex-col gap-2 rounded-lg border p-3 text-sm">
      {signIn.state === "starting" && (
        <p role="status" className="flex items-center gap-2"><Spinner /> Connexion en cours…</p>
      )}
      {signIn.url && (
        <a href={signIn.url} target="_blank" rel="noreferrer noopener" className={buttonClass({ size: "small", className: "w-fit" })}>
          Ouvrir la page de connexion
        </a>
      )}
      {signIn.code && (
        <p>
          Saisis ce code, valable 15 minutes : <strong className="font-mono select-all">{signIn.code}</strong>
        </p>
      )}
      {signIn.paste && signIn.url && (
        <form onSubmit={(event) => void send(event)} className="flex flex-col gap-2">
          <label className="flex flex-col gap-1">
            Code d'autorisation
            <Input type="password" autoComplete="off" value={pasted} onChange={(event) => setPasted(event.target.value)} />
          </label>
          <Button type="submit" size="small" className="w-fit" disabled={pasted.trim() === ""}>Envoyer</Button>
        </form>
      )}
      <Button variant="ghost" size="small" className="w-fit" onClick={() => void act("DELETE", `${path}/sign-in`)}>
        Annuler la connexion
      </Button>
      <Problem text={problem} />
    </div>
  );
}

function AddAccount({ act }: { act: Act }) {
  const [open, setOpen] = useState(false);
  const [provider, setProvider] = useState(PROVIDERS[0]!.id);
  const [name, setName] = useState("");
  const [problem, setProblem] = useState<string>();
  if (!open) {
    return (
      <Button variant="outline" size="small" className="w-fit" onClick={() => setOpen(true)}>
        Ajouter un compte
      </Button>
    );
  }
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const invalid = accountNameProblem(name);
    if (invalid) {
      setProblem(invalid);
      return;
    }
    const error = await act("POST", "accounts", { provider, name });
    setProblem(error);
    if (!error) {
      setName("");
      setOpen(false);
    }
  };
  return (
    <form onSubmit={(event) => void submit(event)} className="flex flex-col gap-2">
      <label className="flex flex-col gap-1 text-sm">
        Fournisseur
        <Select value={provider} onChange={(event) => setProvider(event.target.value)}>
          {PROVIDERS.map(({ id, name }) => (
            <option key={id} value={id}>{name}</option>
          ))}
        </Select>
      </label>
      <label className="flex flex-col gap-1 text-sm">
        Nom du compte
        <Input value={name} autoCapitalize="none" onChange={(event) => setName(event.target.value)} />
      </label>
      <div className="flex gap-2">
        <Button type="submit" size="small">Ajouter</Button>
        <Button variant="ghost" size="small" onClick={() => setOpen(false)}>Annuler</Button>
      </div>
      <Problem text={problem} />
    </form>
  );
}

const when = (iso: string) =>
  new Intl.DateTimeFormat("fr", { dateStyle: "medium", timeStyle: "short" }).format(new Date(iso));

function Schedules({ schedules, act }: { schedules: Schedule[]; act: Act }) {
  const [problem, setProblem] = useState<string>();
  return (
    <Section title="Tâches planifiées">
      <p className="text-sm text-muted-foreground">
        Pour en créer une, demande-la dans la conversation : Fronde propose la règle et tu
        l'approuves sur sa carte.
      </p>
      {schedules.length === 0 && <p>Aucune tâche planifiée.</p>}
      {schedules.length > 0 && (
        <ul className="divide-y">
          {schedules.map((schedule) => (
            <li key={schedule.id} aria-label={schedule.title} className="flex flex-col gap-1 py-3">
              <h3 className="wrap-break-word font-medium">{schedule.title}</h3>
              <p className="text-sm text-muted-foreground">
                {schedule.rule} · {providerName(schedule.provider)}
                {schedule.account !== null && ` (${schedule.account})`}
              </p>
              <p className="text-sm text-muted-foreground">
                Prochaine exécution : {when(schedule.next_run)} · Dernière :{" "}
                {schedule.last_run === null ? "jamais" : when(schedule.last_run)}
              </p>
              <Confirmed
                label="Supprimer"
                question={`Supprimer « ${schedule.title} » ?`}
                confirm="Supprimer la tâche"
                run={() => void act("DELETE", `schedules/${schedule.id}`).then(setProblem)}
              />
            </li>
          ))}
        </ul>
      )}
      <Problem text={problem} />
    </Section>
  );
}

function Password({ password, act }: { password: Data["password"]; act: Act }) {
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [again, setAgain] = useState("");
  const [problem, setProblem] = useState<string>();
  const [changed, setChanged] = useState(false);
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setChanged(false);
    const error = passwordProblem(next, again) ?? (await act("POST", "password", { current, new: next, again }));
    setProblem(error);
    if (error) return;
    setCurrent("");
    setNext("");
    setAgain("");
    setChanged(true);
  };
  return (
    <Section title="Mot de passe de l'interface">
      {!password.change && <p className="text-sm">{password.reason}</p>}
      {password.change && (
        <form onSubmit={(event) => void submit(event)} className="flex flex-col gap-2">
          <label className="flex flex-col gap-1 text-sm">
            Mot de passe actuel
            <Input type="password" autoComplete="current-password" value={current} onChange={(event) => setCurrent(event.target.value)} />
          </label>
          <label className="flex flex-col gap-1 text-sm">
            Nouveau mot de passe
            <Input type="password" autoComplete="new-password" value={next} onChange={(event) => setNext(event.target.value)} />
          </label>
          <label className="flex flex-col gap-1 text-sm">
            Nouveau mot de passe, encore une fois
            <Input type="password" autoComplete="new-password" value={again} onChange={(event) => setAgain(event.target.value)} />
          </label>
          <Button type="submit" size="small" className="w-fit">Changer le mot de passe</Button>
          <Problem text={problem} />
          {changed && <p role="status" className="text-sm">Mot de passe changé. Tes autres navigateurs sont déconnectés.</p>}
        </form>
      )}
    </Section>
  );
}

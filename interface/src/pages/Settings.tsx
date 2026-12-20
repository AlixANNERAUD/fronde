import { useLayoutEffect, useMemo, useRef, useState, type FormEvent } from "react";
import { ChevronRight, Plus } from "../components/icons";
import { Routines } from "../components/Routines";
import { PlaceLink } from "../components/PlaceLink";
import { SettingsSection as Section } from "../components/SettingsSection";
import { Badge, Button, buttonClass, Input, Select, Spinner } from "../components/primitives";
import { useLanguage } from "../Language";
import { dateTime, preference } from "../model/language";
import {
  accountNameProblem,
  CONNECTIONS,
  DELEGATED_ROLES,
  modelProviderName,
  modelProviderProblem,
  passwordProblem,
  providerName,
  PROVIDERS,
  usageLine,
  validDelegatedModels,
  validReviewPolicy,
  type Account,
  type DelegatedModel,
  type ModelProvider,
  type OnRejection,
  type ReviewPolicy,
  type Schedule,
  type Settings as Data,
} from "../model/settings";
import { Connections } from "./Connections";
import type { Act, NodeSettings, SectionName } from "./useNodeSettings";

type Props = {
  section: SectionName;
  simple: boolean | undefined;
  node: NodeSettings;
};

export function Settings({ section, simple, node }: Props) {
  return (
    <main key={section} className="min-h-0 flex-1 overflow-y-auto">
      <div className="settings-body">
        {section === "settings" && <Preferences />}
        <NodeSections section={section} simple={simple} node={node} />
        {section === "connections" && <Connections />}
      </div>
    </main>
  );
}

function Preferences() {
  const { t, choice, choose, temporary } = useLanguage();
  return (
    <Section title={t.preferences} id="preferences">
      <div className="settings-profile-row">
        <div className="space-y-1">
          <label htmlFor="interface-language" className="font-medium">{t.language}</label>
          <p id="language-scope" className="text-xs text-muted-foreground">{t.languageScope}</p>
          {temporary && <p role="status">{t.temporary}</p>}
        </div>
        <Select id="interface-language" value={choice} onChange={(event) => choose(preference(event.target.value))} aria-describedby="language-scope">
          <option value="auto">{t.automatic}</option>
          <option value="fr" lang="fr">Français</option>
          <option value="en" lang="en">English</option>
        </Select>
      </div>
      <PlaceLink place={{ view: "usage" }} className="-mx-3 -mb-3 flex min-h-11 items-center justify-between gap-2 rounded-b-xl border-t px-3 py-3 font-medium hover:bg-muted sm:-mx-4 sm:px-4">
        {t.usageLimits} <ChevronRight className="size-4 shrink-0 text-muted-foreground" />
      </PlaceLink>
    </Section>
  );
}

// The node authorizes these operations. The display mode is not a permission.
function NodeSections({ section, simple, node: { data, failed, busy, act } }: Props) {
  const { t, language } = useLanguage();
  if (!data) return failed ? <p role="alert">{t.loadFailed}</p> : <p role="status">{t.loading}</p>;
  return (
    <>
      {failed && <p role="alert">{t.loadFailed}</p>}
      {section === "settings" && (
        <>
          {!failed && data.on_rejection !== undefined && (
            <Section title={t.delegatedWork}>
              {data.on_rejection === "node" || data.on_rejection === "stop"
                ? <>
                    {validReviewPolicy(data.review_policy) && (
                      <ReviewSummary policy={data.review_policy} saved={data.on_rejection} />
                    )}
                    <DelegatedWork saved={data.on_rejection} act={act} busy={busy.has("delegated-work")} />
                    {validDelegatedModels(data.delegated_models) && <ModelsByRole models={data.delegated_models} />}
                  </>
                : <Problem text={t.delegationUnavailable} />}
            </Section>
          )}
          <Schedules schedules={data.schedules} act={act} busy={busy} />
          {!!data.routines?.length && <Routines versions={data.routines} language={language} />}
        </>
      )}
      {section === "connections" && <Accounts data={data} failed={failed} act={act} busy={busy} />}
      {section === "administration" && (
        <>
          <Section title={t.system}>
            {simple !== undefined && (
              <div className="flex flex-wrap items-center justify-between gap-2 font-medium">
                {t.nodeMode}
                <Badge variant="secondary">{simple ? t.simple : t.developer}</Badge>
              </div>
            )}
            <p className="text-sm text-muted-foreground">{t.nodeScope}</p>
          </Section>
          <Password password={data.password} act={act} busy={busy.has("password")} />
        </>
      )}
    </>
  );
}

function ReviewSummary({ policy, saved }: { policy: ReviewPolicy; saved: OnRejection }) {
  const { t } = useLanguage();
  const rule = t.reviewPolicy;
  return (
    <dl className="grid gap-3 @xl/settings:grid-cols-[2fr_1fr] @xl/settings:gap-6">
      <div>
        <dt className="font-medium">{rule.title}</dt>
        <dd className="mt-1 text-muted-foreground">{policy.state === "threshold" ? rule.threshold(policy.rejections_per_step) : rule[policy.state]}</dd>
      </div>
      <div>
        <dt className="font-medium">{rule.saved}</dt>
        <dd className="mt-1 text-muted-foreground">{rule.choice[saved]}</dd>
      </div>
    </dl>
  );
}

function DelegatedWork({ saved, act, busy }: { saved: OnRejection; act: Act; busy: boolean }) {
  const { t } = useLanguage();
  const [draft, setDraft] = useState<OnRejection>();
  const [result, setResult] = useState<OnRejection | "failed">();
  const choice = draft ?? saved;
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy || choice === saved) return;
    const error = await act("POST", "delegated-work", { on_rejection: choice });
    setDraft(undefined);
    setResult(error ? "failed" : choice);
  };
  return (
    <form onSubmit={(event) => void submit(event)} aria-busy={busy} className="flex flex-col gap-2">
      <fieldset disabled={busy} aria-describedby="delegation-scope" className="flex min-w-0 flex-col">
        <legend className="text-sm font-medium">{t.onRejection}</legend>
        {(["node", "stop"] as const).map((value) => (
          <label key={value} className="flex min-h-11 items-center gap-3 py-1 text-sm">
            <input
              type="radio"
              name="on_rejection"
              className="size-4 shrink-0 accent-primary"
              checked={choice === value}
              onChange={() => { setDraft(value); setResult(undefined); }}
            />
            {value === "node" ? t.retryPolicy : t.stopOnRejection}
          </label>
        ))}
      </fieldset>
      <div className="settings-row">
        <p id="delegation-scope" className="text-muted-foreground">{t.delegationScope}</p>
        <div className="flex flex-wrap items-center gap-3">
          <Button type="submit" variant="outline" size="small" disabled={busy || choice === saved}>{t.save}</Button>
          {busy && <Spinner />}
          {!busy && result === saved && <p role="status">{t.preferenceSaved}</p>}
        </div>
      </div>
      {!busy && result && result !== saved && <Problem text={t.changeFailed} />}
    </form>
  );
}

function ModelsByRole({ models }: { models: DelegatedModel[] }) {
  const { t } = useLanguage();
  return (
    <details className="open:pb-3">
      <summary className="min-h-11 cursor-pointer rounded-md py-3 font-medium focus-visible:outline-hidden focus-visible:outline-offset-0 focus-visible:ring-[3px] focus-visible:ring-muted-foreground">
        {t.modelsByRole}
      </summary>
      <p className="text-muted-foreground">{models.length ? t.roleEvidence : t.noRoleMatches} {t.roleActivity}</p>
      {models.length > 0 && (
        <dl className="mt-2 divide-y">
          {DELEGATED_ROLES.map((role) => {
            const matches = models.filter((model) => model.role === role);
            return (
              <div key={role} className="grid gap-1 py-2 sm:grid-cols-[12rem_1fr]">
                <dt className="font-medium">{t.roleNames[role]}</dt>
                <dd className="min-w-0 wrap-anywhere">
                  {matches.length ? matches.map(({ provider, model }) => (
                    <div key={provider + ":" + model}>{providerName(provider)} · <bdi>{model}</bdi></div>
                  )) : <span className="text-muted-foreground">{t.roleUnknown}</span>}
                </dd>
              </div>
            );
          })}
        </dl>
      )}
    </details>
  );
}

/** A validation error or a node refusal, under the affected control. */
function Problem({ text, id }: { text: string | undefined; id?: string }) {
  return text ? <p id={id} role="alert" className="text-sm text-destructive">{text}</p> : null;
}

/** A button that asks before it does something that cannot be undone. */
function Confirmed({ label, question, confirm, run }: { label: string; question: string; confirm: string; run: () => void }) {
  const { t } = useLanguage();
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
        {t.cancel}
      </Button>
    </div>
  );
}

function Accounts({ data, failed, act, busy }: { data: Data; failed: boolean; act: Act; busy: ReadonlySet<string> }) {
  const { t } = useLanguage();
  const details = useRef<HTMLUListElement>(null);
  const focused = useRef<HTMLElement | null>(null);
  const adding = busy.has("accounts");
  // An explicit choice from a cached list is for that view only, not a later fallback.
  const cachedView = useMemo(() => failed || data.accounts_error !== undefined ? Symbol() : undefined, [data, failed]);
  const [picked, setPicked] = useState<{ name: string; provider: string; cachedView?: symbol; added?: true } | null>(() => {
    const first = data.accounts[0];
    return first ? { name: first.name, provider: first.provider } : null;
  });
  const matches = data.accounts.filter(({ name }) => name === picked?.name);
  const selected = (!cachedView || picked?.cachedView === cachedView) && matches.length === 1 && matches[0]?.provider === picked?.provider
    ? matches[0] : undefined;
  const prepareHandoff = (name: string, provider: string) => {
    // The reread can reorder the list even on refusal. Pin the old identity, not its index.
    const previous = selected ? { name: selected.name, provider: selected.provider } : null;
    setPicked(previous);
    return () => setPicked(current => current === previous ? { name, provider, added: true } : current);
  };
  useLayoutEffect(() => {
    if (!picked?.added) return;
    details.current?.querySelector<HTMLElement>("[data-selected] [tabindex='-1']")?.focus();
  }, [picked]);
  useLayoutEffect(() => {
    const previous = focused.current;
    if (!previous || (selected && !previous.hasAttribute("data-account-notice"))) return;
    const target = details.current?.querySelector<HTMLElement>(
      selected ? "[data-selected] h3" : "[data-account-notice]",
    );
    if (!target || target === previous) return;
    const active = document.activeElement;
    if (active === previous || active === document.body || active === details.current?.closest("dialog")) {
      target.focus();
    }
  }, [selected, picked]);
  return (
    <Section title={t.accounts} id="subscription-accounts" groupClassName="settings-provider-group">
      {data.accounts_error && <p role="alert">{data.accounts_error}</p>}
      {data.restart_needed && (
        <p role="status" className="text-sm">{t.restartAccounts}</p>
      )}
      <div className="settings-provider-panel"
        onFocus={(event) => {
          const element = event.target;
          focused.current = element.closest("[data-selected], button[aria-pressed=true]") ? element : null;
        }}
        onBlur={(event) => {
          const next = event.relatedTarget;
          if (focused.current === event.target && next && next !== document.body && next !== details.current?.closest("dialog")) {
            focused.current = null;
          }
        }}>
        <div className="settings-provider-list" role="group" aria-label={t.accounts}>
          {data.accounts.map(({ name, provider, signed_in }) => (
            <button type="button" key={name + ":" + provider} aria-label={name} aria-pressed={name === selected?.name}
              onClick={(event) => {
                const button = event.currentTarget;
                focused.current = document.activeElement === button ? button : null;
                setPicked({ name, provider, cachedView: adding ? undefined : cachedView });
              }}>
              <span className="min-w-0 flex-1 wrap-anywhere">
                <span className="block font-medium">{name}</span>
                <span className="text-xs text-muted-foreground">{providerName(provider)}</span>
              </span>
              <span className="settings-provider-status" data-connected={signed_in || undefined}
                title={signed_in ? t.signedIn : t.signedOut} />
            </button>
          ))}
          <div className="settings-provider-add">
            <AddAccount act={act} busy={adding} prepareHandoff={prepareHandoff} />
          </div>
        </div>
        <ul ref={details} className="settings-provider-details">
          {picked?.provider && !selected && (
            <li data-selected role="none">
              <p data-account-notice tabIndex={-1} role="status">{t.unconfirmedAccount(providerName(picked.provider), picked.name)}</p>
            </li>
          )}
          {data.accounts.map((account) => (
            <li key={account.name + ":" + account.provider} data-selected={account === selected || undefined} aria-label={account.name}>
              <AccountRow
                account={account}
                showUsage={!data.restart_needed}
                act={act}
                busy={busy.has(`accounts/${account.name}`)}
              />
            </li>
          ))}
        </ul>
      </div>
    </Section>
  );
}

function AccountRow({ account, showUsage, act, busy }: { account: Account; showUsage: boolean; act: Act; busy: boolean }) {
  const { t, language } = useLanguage();
  const [problem, setProblem] = useState<string>();
  const [tokenForm, setTokenForm] = useState(false);
  const { name, method, sign_in } = account;
  const path = `accounts/${name}`;
  const running = sign_in?.state === "starting" || sign_in?.state === "waiting";
  // The running node matches usage by name, which a changed account can reuse.
  const usage = showUsage && usageLine(account.windows, Date.now(), language);
  const run = async (method: "POST" | "DELETE", target: string, body?: unknown) => {
    setProblem(await act(method, target, body));
  };
  return (
    <fieldset disabled={busy} className="settings-account flex min-w-0 flex-col gap-2">
      <div className="flex flex-wrap items-center gap-2">
        <h3 tabIndex={-1} className="wrap-anywhere font-medium">{name}</h3>
        <Badge variant="secondary">{providerName(account.provider)}</Badge>
        {account.default && <Badge variant="outline">{t.defaultAccount}</Badge>}
        <Badge variant={account.signed_in ? "default" : "destructive"}>
          {account.signed_in ? t.signedIn : t.signedOut}
        </Badge>
      </div>
      {usage && <p className="text-sm text-muted-foreground">{usage}</p>}
      {method === "file" && <p className="text-sm text-muted-foreground">{t.tokenFile}</p>}
      {method === "env" && <p className="text-sm text-muted-foreground">{t.tokenEnv}</p>}
      <div className="settings-actions flex flex-wrap gap-2">
        {(method === "device" || method === "paste") && !running && (
          <Button size="small" onClick={() => void run("POST", `${path}/sign-in`)}>
            {t.signIn}
          </Button>
        )}
        {method === "token" && !tokenForm && (
          <Button size="small" onClick={() => setTokenForm(true)}>
            {t.signIn}
          </Button>
        )}
        <Confirmed
          label={t.remove}
          question={t.removeAccountQuestion(name)}
          confirm={t.removeAccount}
          run={() => void run("DELETE", path)}
        />
      </div>
      {tokenForm && (
        <TokenForm
          target={`${path}/token`}
          label={t.claudeToken}
          act={act}
          done={() => setTokenForm(false)}
        />
      )}
      {method === "opencode" && <ModelProviders path={path} account={account} act={act} />}
      {sign_in && <SignInPanel key={running ? "active" : sign_in.state} path={path} account={account} act={act} />}
      <Problem text={problem} />
    </fieldset>
  );
}

function ModelProviders({ path, account, act }: { path: string; account: Account; act: Act }) {
  const { t } = useLanguage();
  const providers = account.model_providers ?? [];
  const running = account.sign_in?.state === "starting" || account.sign_in?.state === "waiting";
  return (
    <div className="flex flex-col gap-2">
      {providers.length === 0 && <p className="text-sm">{t.noModelProviders}</p>}
      {providers.length > 0 && (
        <ul className="flex flex-col gap-2">
          {providers.map((provider) => (
            <ModelProviderRow key={provider.id} path={path} provider={provider} running={running} act={act} />
          ))}
        </ul>
      )}
      <ConnectModelProvider path={path} running={running} act={act} />
      {providers.length > 0 && <AccountModel key={account.model ?? ""} path={path} model={account.model ?? ""} act={act} />}
    </div>
  );
}

function AccountModel({ path, model, act }: { path: string; model: string; act: Act }) {
  const { t } = useLanguage();
  const [value, setValue] = useState(model);
  const [problem, setProblem] = useState<string>();
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setProblem(await act("POST", `${path}/model`, { model: value.trim() }));
  };
  return (
    <form onSubmit={(event) => void submit(event)} className="flex flex-col gap-2">
      <label className="flex flex-col gap-1 text-sm">
        {t.defaultModel}
        <Input value={value} autoCapitalize="none" placeholder="openrouter/anthropic/claude-sonnet-4.5" onChange={(event) => setValue(event.target.value)} />
      </label>
      <p className="text-sm text-muted-foreground">{t.modelHint}</p>
      <Button type="submit" variant="outline" size="small" className="w-fit" disabled={value.trim() === model}>
        {t.saveModel}
      </Button>
      <Problem text={problem} />
    </form>
  );
}

function ModelProviderRow({ path, provider, running, act }: { path: string; provider: ModelProvider; running: boolean; act: Act }) {
  const { t } = useLanguage();
  const [keyForm, setKeyForm] = useState(false);
  const [problem, setProblem] = useState<string>();
  const name = modelProviderName(provider);
  const target = `${path}/providers/${provider.id}`;
  return (
    <li className="flex flex-col gap-2" aria-label={name}>
      <div className="flex flex-wrap items-center gap-2 text-sm">
        <span className="wrap-anywhere">{name}</span>
        <Badge variant={provider.connected ? "default" : "destructive"}>
          {provider.connected ? t.signedIn : t.signedOut}
        </Badge>
        {provider.method === "file" && <span className="text-muted-foreground">{t.keyFile}</span>}
        {provider.method === "env" && <span className="text-muted-foreground">{t.keyEnv}</span>}
        {provider.method === "device" && !running && (
          <Button variant="outline" size="small" onClick={() => void act("POST", `${target}/sign-in`).then(setProblem)}>
            {provider.connected ? t.reconnect : t.signIn}
          </Button>
        )}
        {provider.method === "token" && !keyForm && (
          <Button variant="outline" size="small" onClick={() => setKeyForm(true)}>
            {t.changeKey}
          </Button>
        )}
      </div>
      {keyForm && <TokenForm target={`${target}/key`} label={t.providerKey(name)} act={act} done={() => setKeyForm(false)} />}
      <Problem text={problem} />
    </li>
  );
}

/** The value of the option for a model provider that the list does not name. */
const OTHER = "other";

function ConnectModelProvider({ path, running, act }: { path: string; running: boolean; act: Act }) {
  const { t, language } = useLanguage();
  const [open, setOpen] = useState(false);
  const [choice, setChoice] = useState("0");
  const [other, setOther] = useState("");
  const [key, setKey] = useState("");
  const [problem, setProblem] = useState<string>();
  if (!open) {
    return (
      <Button variant="outline" size="small" className="h-auto min-h-11 w-fit max-w-full whitespace-normal md:min-h-8" onClick={() => setOpen(true)}>
        {t.addModelProvider}
      </Button>
    );
  }
  // A key typed for one provider must never follow the choice of another.
  const forgetKey = () => {
    setKey("");
    setProblem(undefined);
  };
  const connection = choice === OTHER ? undefined : CONNECTIONS[Number(choice)];
  const device = connection?.method === "device";
  const id = connection?.id ?? other;
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const invalid = modelProviderProblem(id, language);
    if (invalid) {
      setProblem(invalid);
      return;
    }
    const value = key;
    // The key leaves the page's state as soon as it is sent.
    setKey("");
    const error = device
      ? await act("POST", `${path}/providers/${id}/sign-in`)
      : await act("POST", `${path}/providers/${id}/key`, { token: value });
    setProblem(error);
    if (!error) {
      setOther("");
      setOpen(false);
    }
  };
  return (
    <form onSubmit={(event) => void submit(event)} className="flex flex-col gap-2 rounded-lg border p-3">
      <label className="flex flex-col gap-1 text-sm">
        {t.modelProvider}
        <Select value={choice} onChange={(event) => { forgetKey(); setChoice(event.target.value); }}>
          {CONNECTIONS.map(({ name, method }, index) => (
            <option key={`${method}-${name}`} value={String(index)}>
              {name} ({method === "device" ? t.connectionMethod : t.keyMethod})
            </option>
          ))}
          <option value={OTHER}>{t.otherProvider}</option>
        </Select>
      </label>
      {choice === OTHER && (
        <label className="flex flex-col gap-1 text-sm">
          {t.openCodeId}
          <Input value={other} autoCapitalize="none" onChange={(event) => { forgetKey(); setOther(event.target.value); }} />
        </label>
      )}
      {connection?.id === "anthropic" && (
        <p className="text-sm text-muted-foreground">
          {t.anthropicHint}
        </p>
      )}
      {!device && (
        <label className="flex flex-col gap-1 text-sm">
          {t.apiKey}
          <Input type="password" autoComplete="off" value={key} onChange={(event) => setKey(event.target.value)} />
        </label>
      )}
      <div className="flex flex-wrap gap-2">
        <Button type="submit" size="small" disabled={device ? running : key.trim() === ""}>
          {device ? t.signIn : t.save}
        </Button>
        <Button variant="ghost" size="small" onClick={() => { forgetKey(); setOpen(false); }}>{t.cancel}</Button>
      </div>
      <Problem text={problem} />
    </form>
  );
}

function TokenForm({ target, label, act, done }: { target: string; label: string; act: Act; done: () => void }) {
  const { t } = useLanguage();
  const [token, setToken] = useState("");
  const [problem, setProblem] = useState<string>();
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const value = token;
    // The token leaves the page's state as soon as it is sent.
    setToken("");
    const error = await act("POST", target, { token: value });
    setProblem(error);
    if (!error) done();
  };
  return (
    <form onSubmit={(event) => void submit(event)} className="flex flex-col gap-2">
      <label className="flex flex-col gap-1 text-sm">
        {label}
        <Input type="password" autoComplete="off" value={token} onChange={(event) => setToken(event.target.value)} />
      </label>
      <div className="flex flex-wrap gap-2">
        <Button type="submit" size="small" disabled={token.trim() === ""}>{t.save}</Button>
        <Button variant="ghost" size="small" onClick={done}>{t.cancel}</Button>
      </div>
      <Problem text={problem} />
    </form>
  );
}

function SignInPanel({ path, account, act }: { path: string; account: Account; act: Act }) {
  const { t } = useLanguage();
  const [pasted, setPasted] = useState("");
  const [problem, setProblem] = useState<"cancel" | { message: string }>();
  const signIn = account.sign_in!;
  if (signIn.state === "done") {
    return <p role="status" className="text-sm">{t.success}</p>;
  }
  if (signIn.state === "failed") {
    return <p role="alert" className="text-sm text-destructive">{signIn.message}</p>;
  }
  const send = async (event: FormEvent) => {
    event.preventDefault();
    const code = pasted;
    setPasted("");
    setProblem(undefined);
    const error = await act("POST", `${path}/code`, { code });
    setProblem(error ? { message: error } : undefined);
  };
  const cancel = async () => {
    setProblem(undefined);
    await act("DELETE", `${path}/sign-in`);
    // The reread, not the DELETE reply, decides if the active panel still exists.
    setProblem("cancel");
  };
  return (
    <div className="flex flex-col gap-2 rounded-lg border p-3 text-sm">
      {signIn.state === "starting" && (
        <p role="status" className="flex items-center gap-2"><Spinner /> {t.signingIn}</p>
      )}
      {signIn.url && (
        <a href={signIn.url} target="_blank" rel="noreferrer noopener" className={buttonClass({ size: "small", className: "w-fit" })}>
          {t.openSignIn}
        </a>
      )}
      {signIn.code && (
        <p>
          {t.enterCode} <strong className="font-mono select-all">{signIn.code}</strong>
        </p>
      )}
      {signIn.paste && signIn.url && (
        <form onSubmit={(event) => void send(event)} className="flex flex-col gap-2">
          <label className="flex flex-col gap-1">
            {t.authorizationCode}
            <Input type="password" autoComplete="off" value={pasted} onChange={(event) => setPasted(event.target.value)} />
          </label>
          <Button type="submit" size="small" className="w-fit" disabled={pasted.trim() === ""}>{t.send}</Button>
        </form>
      )}
      <Button variant="ghost" size="small" className="w-fit" onClick={() => void cancel()}>
        {t.cancelSignIn}
      </Button>
      <Problem text={problem === "cancel" ? t.cancelSignInUnconfirmed : problem?.message} />
    </div>
  );
}

function AddAccount({ act, busy, prepareHandoff }: {
  act: Act; busy: boolean; prepareHandoff: (name: string, provider: string) => () => void;
}) {
  const { t, language } = useLanguage();
  const [open, setOpen] = useState(false);
  const [provider, setProvider] = useState(PROVIDERS[0]!.id);
  const [name, setName] = useState("");
  const [problem, setProblem] = useState<"name" | { message: string }>();
  if (!open) {
    return (
      <Button variant="ghost" size="small" className="settings-provider-add-trigger" disabled={busy} onClick={() => setOpen(true)}>
        <Plus className="size-4 shrink-0" /> {t.addAccount}
      </Button>
    );
  }
  const invalid = accountNameProblem(name, language);
  const nameErrorId = problem === "name" ? "account-name-error" : undefined;
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (invalid) {
      setProblem("name");
      return;
    }
    const form = event.currentTarget;
    const showAdded = prepareHandoff(name, provider);
    const error = await act("POST", "accounts", { provider, name });
    setProblem(error ? { message: error } : undefined);
    if (!error) {
      const active = document.activeElement;
      if (form.contains(active) || active === document.body || active === form.closest("dialog")) showAdded();
      setName("");
      setOpen(false);
    }
  };
  return (
    <form onSubmit={(event) => void submit(event)} onChange={() => setProblem(undefined)}>
      <fieldset disabled={busy} className="flex min-w-0 flex-col gap-2">
        <label className="flex flex-col gap-1 text-sm">
          {t.provider}
          <Select value={provider} onChange={(event) => setProvider(event.target.value)}>
            {PROVIDERS.map(({ id, name }) => (
              <option key={id} value={id}>{name}</option>
            ))}
          </Select>
        </label>
        <label className="flex flex-col gap-1 text-sm">
          {t.accountName}
          <Input
            value={name}
            autoCapitalize="none"
            aria-invalid={problem === "name" || undefined}
            aria-describedby={nameErrorId}
            onChange={(event) => setName(event.target.value)}
          />
        </label>
        <div className="flex flex-wrap gap-2">
          <Button type="submit" size="small">{t.add}</Button>
          <Button variant="ghost" size="small" onClick={() => { setProblem(undefined); setOpen(false); }}>{t.cancel}</Button>
        </div>
        <Problem id={nameErrorId} text={problem === "name" ? invalid : problem?.message} />
      </fieldset>
    </form>
  );
}

function Schedules({ schedules, act, busy }: { schedules: Schedule[]; act: Act; busy: ReadonlySet<string> }) {
  const { t } = useLanguage();
  return (
    <Section title={t.schedules} id="schedules" description={t.scheduleHint}>
      {schedules.length === 0 && <p>{t.noSchedules}</p>}
      {schedules.length > 0 && (
        <ul className="divide-y">
          {schedules.map((schedule) => (
            <ScheduleRow key={schedule.id} schedule={schedule} act={act} busy={busy.has(`schedules/${schedule.id}`)} />
          ))}
        </ul>
      )}
    </Section>
  );
}

function ScheduleRow({ schedule, act, busy }: { schedule: Schedule; act: Act; busy: boolean }) {
  const { t, language } = useLanguage();
  const [problem, setProblem] = useState<string>();
  const { title, enabled } = schedule;
  const run = async (method: "POST" | "DELETE", body?: unknown) => {
    setProblem(undefined);
    setProblem(await act(method, `schedules/${schedule.id}`, body));
  };
  return (
    <li aria-label={title} className="settings-row py-3">
      <div className="space-y-1">
        <div className="flex flex-wrap items-center gap-2">
          <h3 className="font-medium">{title}</h3>
          {!enabled && <Badge variant="secondary">{t.paused}</Badge>}
        </div>
        <p className="text-muted-foreground">
          {schedule.rule} · {providerName(schedule.provider)}
          {schedule.account !== null && ` (${schedule.account})`}
        </p>
        <p className="text-muted-foreground">
          {schedule.next_run !== null && `${t.nextRun(dateTime(schedule.next_run, language))} · `}
          {t.lastRun(schedule.last_run === null ? t.never : dateTime(schedule.last_run, language))}
        </p>
      </div>
      <fieldset disabled={busy} className="flex min-w-0 flex-wrap gap-2">
        <Confirmed
          key={enabled ? "pause" : "resume"}
          label={enabled ? t.pause : t.resume}
          question={enabled ? t.pauseQuestion(title) : t.resumeQuestion(title)}
          confirm={enabled ? t.confirmPause : t.confirmResume}
          run={() => void run("POST", { enabled: !enabled })}
        />
        <Confirmed
          label={t.delete}
          question={t.deleteQuestion(title)}
          confirm={t.deleteSchedule}
          run={() => void run("DELETE")}
        />
      </fieldset>
      <Problem text={problem} />
    </li>
  );
}

function Password({ password, act, busy }: { password: Data["password"]; act: Act; busy: boolean }) {
  const { t, language } = useLanguage();
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [again, setAgain] = useState("");
  const [problem, setProblem] = useState<string>();
  const [changed, setChanged] = useState(false);
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setChanged(false);
    const error = passwordProblem(next, again, language) ?? (await act("POST", "password", { current, new: next, again }));
    setProblem(error);
    if (error) return;
    setCurrent("");
    setNext("");
    setAgain("");
    setChanged(true);
  };
  return (
    <Section title={t.webPassword}>
      {!password.change && <p className="text-sm">{password.reason}</p>}
      {password.change && (
        <form onSubmit={(event) => void submit(event)}>
          <fieldset disabled={busy} className="flex min-w-0 flex-col gap-3">
            <label className="settings-row">
              {t.currentPassword}
              <Input type="password" autoComplete="current-password" value={current} onChange={(event) => setCurrent(event.target.value)} />
            </label>
            <label className="settings-row">
              {t.newPassword}
              <Input type="password" autoComplete="new-password" value={next} onChange={(event) => setNext(event.target.value)} />
            </label>
            <label className="settings-row">
              {t.repeatPassword}
              <Input type="password" autoComplete="new-password" value={again} onChange={(event) => setAgain(event.target.value)} />
            </label>
            <Button type="submit" size="small" className="w-fit self-end">{t.changePassword}</Button>
            <Problem text={problem} />
            {changed && <p role="status" className="text-sm">{t.passwordChanged}</p>}
          </fieldset>
        </form>
      )}
    </Section>
  );
}

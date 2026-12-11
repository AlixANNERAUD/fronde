import { useEffect, useRef, useState, type ReactNode } from "react";
import {
  details,
  openPulls,
  searchLink,
  taskProject,
  type Details,
  type Project,
  type Pull,
  type Result,
} from "../model/pulls";
import type { ThreadId } from "../protocol/generated";
import { ExternalLink } from "./icons";
import { Alert, Badge, Button, Spinner } from "./primitives";

function GitHubLink({ href, children }: { href: string; children: ReactNode }) {
  return (
    <a
      className="inline-flex min-h-11 items-center gap-1 rounded-sm underline underline-offset-2 outline-none focus-visible:ring-[3px] focus-visible:ring-ring/50 md:min-h-7"
      href={href}
      target="_blank"
      rel="noopener noreferrer"
    >
      {children}
    </a>
  );
}

export function PullRequestsTab({ thread }: { thread: ThreadId }) {
  const [project, setProject] = useState<Result<Project>>();
  useEffect(() => {
    const controller = new AbortController();
    void taskProject(thread, controller.signal).then(result => {
      if (!controller.signal.aborted) setProject(result);
    });
    return () => controller.abort();
  }, [thread]);

  return (
    <div className="flex h-full flex-col gap-4 overflow-auto p-4 text-sm wrap-anywhere">
      {!project ? (
        <p role="status">Lecture du projet…</p>
      ) : "error" in project ? (
        <p role="status">{project.error}</p>
      ) : (
        <Lookup project={project.data} />
      )}
    </div>
  );
}

function Lookup({ project }: { project: Project }) {
  const [result, setResult] = useState<Awaited<ReturnType<typeof openPulls>>>();
  const [loading, setLoading] = useState(false);
  const [selected, setSelected] = useState<{ number: number; data?: Details }>();
  const pending = useRef<AbortController | undefined>(undefined);
  useEffect(() => () => pending.current?.abort(), []);
  const inspect = async (pull: Pull) => {
    pending.current?.abort();
    const controller = new AbortController();
    pending.current = controller;
    setSelected({ number: pull.number });
    const data = await details(project, pull, controller.signal);
    if (!controller.signal.aborted) setSelected({ number: pull.number, data });
  };
  const search = async () => {
    pending.current?.abort();
    setSelected(undefined);
    const controller = new AbortController();
    pending.current = controller;
    setLoading(true);
    setResult(undefined);
    const found = await openPulls(project, controller.signal);
    if (!controller.signal.aborted) {
      setLoading(false);
      setResult(found);
      if ("data" in found && found.data.items.length === 1) void inspect(found.data.items[0]!);
    }
  };

  return (
    <>
      <div className="space-y-1">
        <h2 className="font-semibold">{project.github}</h2>
        <code className="text-xs">{project.branch}</code>
      </div>
      <p className="text-muted-foreground">
        La consultation envoie le dépôt et la branche à l’API publique de GitHub, sans jeton ni cookie.
        Pour un dépôt privé, ouvre directement GitHub.
      </p>
      <div className="flex flex-wrap items-center gap-3">
        <Button size="small" disabled={loading} onClick={search}>
          {loading ? <><Spinner /> Lecture de GitHub…</> : result ? "Actualiser sur GitHub" : "Consulter GitHub"}
        </Button>
        <GitHubLink href={searchLink(project)}>
          Ouvrir sur GitHub <ExternalLink className="size-4" />
        </GitHubLink>
      </div>
      {result && ("error" in result ? <Alert>{result.error}</Alert> : (
        <>
          {result.data.items.length === 0 && !result.data.incomplete && (
            <p role="status">Aucune pull request ouverte pour cette branche. Les branches locales seules ne figurent pas sur GitHub.</p>
          )}
          {result.data.items.map(pull => (
            <article key={pull.number} className="space-y-3 border-t pt-3">
              <Summary project={project} pull={pull} />
              {selected?.number === pull.number ? (
                selected.data ? (
                  <Report link={pullLink(project, pull)} data={selected.data} />
                ) : (
                  <p role="status">Lecture des vérifications et des revues…</p>
                )
              ) : (
                <Button variant="outline" size="small" onClick={() => inspect(pull)}>
                  Détails de la PR #{pull.number}
                </Button>
              )}
            </article>
          ))}
          {result.data.incomplete && <p>Liste incomplète. Consulte la suite sur GitHub.</p>}
        </>
      ))}
    </>
  );
}

function pullLink(project: Project, pull: Pull): string {
  return `https://github.com/${project.github}/pull/${pull.number}`;
}

function Summary({ project, pull }: { project: Project; pull: Pull }) {
  const link = pullLink(project, pull);
  return (
    <div className="space-y-2">
      <h3 className="font-semibold">
        <GitHubLink href={link}>#{pull.number} {pull.title}</GitHubLink>
      </h3>
      <div className="flex flex-wrap items-center gap-2">
        <Badge variant="secondary">{pull.draft ? "Brouillon" : "Ouverte"}</Badge>
        <span>Vers <code>{pull.base}</code></span>
        <code className="text-xs text-muted-foreground">{pull.sha.slice(0, 8)}</code>
      </div>
      <div className="flex flex-wrap gap-3">
        <GitHubLink href={link + "/files"}>Fichiers modifiés</GitHubLink>
        <GitHubLink href={link + "/checks"}>CI sur GitHub</GitHubLink>
      </div>
      {pull.references.length > 0 && (
        <p className="flex flex-wrap items-center gap-2">
          Références :
          {pull.references.map(number => (
            <GitHubLink key={number} href={`https://github.com/${project.github}/issues/${number}`}>
              #{number}
            </GitHubLink>
          ))}
        </p>
      )}
    </div>
  );
}

const states = new Map([
  ["success", "Réussi"], ["failure", "Échec"], ["error", "Erreur"], ["cancelled", "Annulé"],
  ["queued", "En attente"], ["requested", "En attente"], ["pending", "En attente"], ["waiting", "En attente"],
  ["in_progress", "En cours"], ["timed_out", "Délai dépassé"], ["action_required", "Action requise"],
  ["skipped", "Ignoré"], ["neutral", "Neutre"], ["stale", "Obsolète"], ["startup_failure", "Échec au démarrage"],
  ["APPROVED", "Approuvée"], ["CHANGES_REQUESTED", "Modifications demandées"], ["COMMENTED", "Commentée"],
  ["DISMISSED", "Écartée"], ["PENDING", "En attente"],
]);

function State({ state }: { state: string }) {
  const failed = ["failure", "error", "timed_out", "action_required", "startup_failure", "CHANGES_REQUESTED"].includes(state);
  const passed = state === "success" || state === "APPROVED";
  return (
    <Badge
      variant={failed ? "destructive" : "secondary"}
      className={passed ? "bg-emerald-100 text-emerald-950 dark:bg-emerald-900/50 dark:text-emerald-50" : undefined}
    >
      {states.get(state) ?? "Inconnu"}
    </Badge>
  );
}

function Report({ link, data: { runs, statuses, reviews } }: { link: string; data: Details }) {
  const checks = [...("data" in runs ? runs.data.items : []), ...("data" in statuses ? statuses.data.items : [])];
  return (
    <>
      <h4 className="font-semibold">Vérifications du commit</h4>
      {"error" in runs ? <p>Vérifications indisponibles. {runs.error}</p> : runs.data.incomplete && <p>Vérifications incomplètes.</p>}
      {"error" in statuses ? <p>Statuts indisponibles. {statuses.error}</p> : statuses.data.incomplete && <p>Statuts incomplets.</p>}
      {checks.length === 0 && "data" in runs && "data" in statuses &&
        !runs.data.incomplete && !statuses.data.incomplete && <p>Aucune vérification publiée.</p>}
      <ul className="space-y-1">
        {checks.map(({ name, state }, index) => (
          <li key={index} className="flex flex-wrap items-center justify-between gap-2">
            <span>{name}</span>
            <State state={state} />
          </li>
        ))}
      </ul>
      <h4 className="font-semibold">Historique des revues</h4>
      {"error" in reviews ? <p>Revues indisponibles. {reviews.error}</p> : (
        <>
          {reviews.data.incomplete ? <p>Revues incomplètes. Consulte la suite sur GitHub.</p> :
            reviews.data.items.length === 0 && <p>Aucune revue publiée.</p>}
          <ul className="space-y-1">
            {reviews.data.items.map(({ id, author, current, state }) => (
              <li key={id} className="flex flex-wrap items-center justify-between gap-2">
                <span>
                  <GitHubLink href={`${link}#pullrequestreview-${id}`}>{author}</GitHubLink>
                  {!current && <span className="text-muted-foreground"> · autre commit</span>}
                </span>
                <State state={state} />
              </li>
            ))}
          </ul>
        </>
      )}
    </>
  );
}

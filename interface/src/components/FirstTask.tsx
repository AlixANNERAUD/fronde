import { useState } from "react";
import { useLanguage } from "../Language";
import { PlaceLink } from "./PlaceLink";
import { Button } from "./primitives";

export function FirstTask() {
  const { t } = useLanguage();
  const task = t.firstTask;
  const [notice, setNotice] = useState<"copied" | "failed">();

  async function copy() {
    try {
      await navigator.clipboard.writeText(task.example);
      setNotice("copied");
    } catch {
      setNotice("failed");
    }
  }

  return (
    <section aria-labelledby="first-task" className="m-auto w-full max-w-lg shrink-0 px-4 pt-4 text-sm">
      <h2 id="first-task" className="mb-2 text-base font-semibold">{task.title}</h2>
      <div className="rounded-xl bg-muted p-3">
        <p className="select-all">{task.example}</p>
        <div className="mt-2 flex flex-wrap items-center gap-2">
          <Button
            size="small"
            variant="outline"
            className="focus-visible:ring-0 focus-visible:outline-solid focus-visible:outline-2 focus-visible:outline-current"
            onClick={() => void copy()}
          >
            {task.copy}
          </Button>
          <span aria-live="polite">{notice && task[notice]}</span>
        </div>
      </div>
      <details
        className="mt-1"
        onToggle={({ currentTarget }) => {
          // The chat grows upwards. Keep the start of the instructions and the focus ring in view.
          currentTarget.querySelector("summary")?.scrollIntoView?.({
            block: currentTarget.open ? "start" : "nearest", inline: "nearest", behavior: "instant",
          });
        }}
      >
        <summary className="-mx-2 min-h-11 scroll-my-1 cursor-pointer rounded-md px-2 py-3 font-medium focus-visible:outline-2 focus-visible:outline-foreground">
          {task.withFile}
        </summary>
        <ol className="list-decimal space-y-2 pl-5">
          <li>
            {task.saveNote}
            <p className="select-all font-medium">{task.note}</p>
          </li>
          <li>{task.attachNote(t.attachFiles)}</li>
          <li>
            {task.ask}
            <p className="select-all font-medium">{task.question}</p>
          </li>
          <li>{task.permission}</li>
          <li>{task.check}</li>
        </ol>
        <p className="mt-2 text-muted-foreground">{task.fallback}</p>
      </details>
      <p className="mt-2 text-muted-foreground">
        {task.account}{" "}
        <PlaceLink
          place={{ view: "connections" }}
          className="inline-flex min-h-11 items-center rounded-sm text-foreground underline underline-offset-2 focus-visible:outline-2 focus-visible:outline-foreground md:min-h-9"
        >
          {task.connections}
        </PlaceLink>
      </p>
    </section>
  );
}

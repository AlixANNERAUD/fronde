import type { ReactNode } from "react";

type Props = {
  title: string;
  id?: string;
  action?: ReactNode;
  description?: string;
  groupClassName?: string;
  children: ReactNode;
};

export function SettingsSection({ title, id, action, description, groupClassName, children }: Props) {
  return (
    <section aria-label={title} className="flex flex-col gap-2.5">
      <div className="flex min-h-7 flex-wrap items-start justify-between gap-x-4 gap-y-1 px-3 sm:px-4">
        <h2 id={id} tabIndex={id ? -1 : undefined} className="flex min-h-7 items-center text-base font-semibold">{title}</h2>
        {action}
        {description && <p className="w-full text-xs text-muted-foreground">{description}</p>}
      </div>
      <div className={`settings-group rounded-xl border border-border/60 bg-card/40 text-sm shadow-xs/5 ${groupClassName ?? ""}`}>
        {children}
      </div>
    </section>
  );
}

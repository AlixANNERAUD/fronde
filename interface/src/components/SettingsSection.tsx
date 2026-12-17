import type { ReactNode } from "react";

type Props = {
  title: string;
  id?: string;
  action?: ReactNode;
  description?: string;
  children: ReactNode;
};

export function SettingsSection({ title, id, action, description, children }: Props) {
  return (
    <section aria-label={title} className="flex flex-col gap-2">
      <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 px-3 sm:px-4">
        <h2 id={id} className="text-base font-semibold">{title}</h2>
        {action}
        {description && <p className="w-full text-sm text-muted-foreground">{description}</p>}
      </div>
      <div className="settings-group flex flex-col gap-3 rounded-xl border bg-card/40 px-3 py-3 text-sm sm:px-4">
        {children}
      </div>
    </section>
  );
}

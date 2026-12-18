import { useLayoutEffect, useRef, type ReactNode } from "react";
import { X } from "../components/icons";
import { WorkspaceBrand } from "./WorkspaceRail";
import { useLanguage } from "../Language";

export const DRAWER_ID = "workspace-thread-drawer";

export function workspaceFocusable(target: HTMLElement | null | undefined): target is HTMLElement {
  return !!target?.isConnected && !target.closest(":disabled, [hidden], [inert], [aria-hidden=true], [aria-disabled=true]") &&
    target.checkVisibility?.({ visibilityProperty: true, opacityProperty: true }) !== false;
}

export function WorkspaceDrawer({ children, actions, firstFocus, dismiss }: {
  children: ReactNode;
  actions: ReactNode;
  firstFocus: HTMLElement | null;
  dismiss: () => void;
}) {
  const { language } = useLanguage();
  const dialog = useRef<HTMLDialogElement>(null);
  const close = useRef<HTMLButtonElement>(null);
  const pressedBackdrop = useRef(false);
  const initialFocus = useRef(firstFocus);
  useLayoutEffect(() => {
    const popup = dialog.current;
    if (!popup) return;
    if (typeof popup.showModal === "function") popup.showModal();
    else popup.open = true;
    const target = initialFocus.current;
    if (workspaceFocusable(target) && popup.contains(target)) target.focus();
    else close.current?.focus();
    return () => {
      popup.close();
      // A selected row may replace the conversation header. Don't focus the
      // previous thread's trigger or disturb another surface that just opened.
      queueMicrotask(() => {
        if (document.activeElement !== document.body) return;
        const opener = document.querySelector<HTMLElement>(".workspace-mobile-toggle");
        if (workspaceFocusable(opener)) opener.focus({ preventScroll: true });
      });
    };
  }, []);
  return (
    <dialog
      id={DRAWER_ID}
      ref={dialog}
      aria-label="Conversations"
      aria-modal="true"
      className="workspace-frame workspace-drawer"
      onCancel={(event) => {
        event.preventDefault();
        dismiss();
      }}
      onKeyDown={(event) => {
        if (event.key !== "Escape" || event.defaultPrevented || event.nativeEvent.isComposing) return;
        event.preventDefault();
        if (!event.repeat) dismiss();
      }}
      onPointerDown={(event) => {
        const bounds = event.currentTarget.getBoundingClientRect();
        pressedBackdrop.current = event.target === event.currentTarget &&
          (event.clientX < bounds.left || event.clientX >= bounds.right ||
           event.clientY < bounds.top || event.clientY >= bounds.bottom);
      }}
      onClick={(event) => {
        if (pressedBackdrop.current && event.target === event.currentTarget) dismiss();
        pressedBackdrop.current = false;
        // Selecting the current row does not change the route, but still closes the drawer.
        if (event.button === 0 && !event.ctrlKey && !event.metaKey && !event.shiftKey && !event.altKey &&
          event.target instanceof Element && event.target.closest("a[href]")) dismiss();
      }}
    >
      <div className="workspace-rail-head">
        <button ref={close} type="button" className="workspace-rail-toggle"
          aria-label={language === "fr" ? "Fermer les conversations" : "Close conversations"} onClick={dismiss}>
          <X />
        </button>
        <WorkspaceBrand />
      </div>
      {children}
      <div className="workspace-rail-footer">{actions}</div>
    </dialog>
  );
}

import type { ComponentProps, MouseEvent } from "react";
import { hrefOf, navigate, type Place } from "../router";

/**
 * A link that the page follows itself, without loading again; one opened in a new tab or window
 * loads as any link.
 */
export function PlaceLink({ place, onClick, ...props }: ComponentProps<"a"> & { place: Place }) {
  const follow = (event: MouseEvent<HTMLAnchorElement>) => {
    onClick?.(event);
    if (event.ctrlKey || event.metaKey || event.shiftKey || event.altKey || event.button !== 0) {
      return;
    }
    event.preventDefault();
    navigate(place);
  };
  return <a href={hrefOf(place)} onClick={follow} {...props} />;
}

/** An icon link's classes: a 44 px target on a phone. */
export const ICON_LINK =
  "inline-flex size-11 shrink-0 items-center justify-center rounded-md outline-none hover:bg-accent hover:text-accent-foreground focus-visible:ring-[3px] focus-visible:ring-ring/50 md:size-9 [&_svg]:size-4";

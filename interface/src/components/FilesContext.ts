import { createContext } from "react";
import type { Folder } from "../model/folder";

/** The working folder of the thread on screen, and how to show one of its files. */
export type Files = { folder: Folder; open: (path: string) => void };

export const FilesContext = createContext<Files | undefined>(undefined);

import { createContext, type RefObject } from "react";

interface FilterEditor {
  editing: boolean;
  setEditing: (value: boolean) => void;
  trigger: RefObject<HTMLButtonElement | null>;
  input: RefObject<HTMLInputElement | null>;
}

/** Shared by the Filter menu and the query strip in one destination's header. */
export const FilterEditorContext = createContext<FilterEditor | null>(null);

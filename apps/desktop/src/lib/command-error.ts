import { CallError } from "@/lib/transport";

/** What a rejected shell command says, in plain words. */
export function commandError(error: unknown): string {
  const e = error as { kind?: string; message?: string };
  return new CallError(e.kind ?? "unknown", e.message ?? String(error)).message;
}

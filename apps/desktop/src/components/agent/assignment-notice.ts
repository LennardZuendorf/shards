import { toast } from "sonner";
import type { UndoToastOptions } from "@/lib/query";
import type { Member, Task } from "@/lib/types";
import { taskHandoff } from "./handoff";

/** Snapshot the intended identity and vault before an asynchronous write begins. */
export function assignmentContext(owner: string | null | undefined, members: Member[], vault: string | null | undefined) {
  const member = members.find((item) => item.id === owner && item.kind === "agent");
  return member && vault ? { id: member.id, name: member.name || member.id, vault } : null;
}

/**
 * Undo-toast options offering the handoff, only when the returned task confirms the requested
 * assignment. The handoff shares the Undo toast because the app shows one toast at a time.
 */
export function assignmentNotice(task: Task, context: ReturnType<typeof assignmentContext>): UndoToastOptions {
  if (!context || task.owner !== context.id) return {};
  const text = taskHandoff(context.id, task.id, context.vault);
  return {
    description: `Assigned to ${context.name} in this vault. Open your AI app to start.`,
    secondary: {
      label: "Copy handoff",
      onClick: () => void navigator.clipboard.writeText(text).then(() => toast.success("Copied"), () => toast.error("Couldn’t copy")),
    },
  };
}

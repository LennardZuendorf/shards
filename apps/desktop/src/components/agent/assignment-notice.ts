import { toast } from "sonner";
import type { Member, Task } from "@/lib/types";
import { taskHandoff } from "./handoff";

/** Snapshot the intended identity and vault before an asynchronous write begins. */
export function assignmentContext(owner: string | null | undefined, members: Member[], vault: string | null | undefined) {
  const member = members.find((item) => item.id === owner && item.kind === "agent");
  return member && vault ? { id: member.id, name: member.name || member.id, vault } : null;
}

/** Only offer handoff when the returned task confirms the requested assignment. */
export function notifyAssignment(task: Task, context: ReturnType<typeof assignmentContext>) {
  if (!context || task.owner !== context.id) return;
  const text = taskHandoff(context.id, task.id, context.vault);
  toast.success(`Assigned to ${context.name} in this vault. Open your AI app to start.`, {
    duration: 10000,
    action: {
      label: "Copy handoff",
      onClick: () => void navigator.clipboard.writeText(text).then(() => toast.success("Copied"), () => toast.error("Couldn’t copy")),
    },
  });
}

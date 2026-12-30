/** "Change folder…" (R23): the shell picks, writes `core.vault_path` and switches. Desktop only. */
import { useQueryClient } from "@tanstack/react-query";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { useState } from "react";
import { closeDetail } from "@/app/detail";
import { forgetQuickAddVault } from "@/app/quickadd-store";
import { Button } from "@/components/ui/button";
import { commandError } from "@/lib/command-error";
import { HUB_REVIEW_KEY } from "./hub-operations";
import { Row } from "./parts";

export function ChangeVaultButton() {
  const client = useQueryClient();
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  if (!isTauri()) return null;

  const change = async () => {
    setBusy(true);
    setError(null);
    try {
      if (await invoke("host_pick_vault")) {
        // Reset old vault data, preserving unresolved writes for a later return to that vault.
        closeDetail();
        forgetQuickAddVault();
        await client.resetQueries({ predicate: (query) => query.queryKey[0] !== HUB_REVIEW_KEY });
      }
    } catch (e) {
      setError(commandError(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Row label="Change vault">
      <span className="flex flex-wrap items-center gap-2 font-sans">
        <Button variant="outline" size="sm" disabled={busy} onClick={() => void change()}>
          Change folder…
        </Button>
        <span className="text-xs text-muted-foreground">Applies to the CLI and agents too.</span>
      </span>
      {error && (
        <span role="alert" className="mt-1 block font-sans text-destructive">
          {error}
        </span>
      )}
    </Row>
  );
}

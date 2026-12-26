/** First run (R23): with no config file the desktop app asks where the vault goes and who you are. */
import { invoke, isTauri } from "@tauri-apps/api/core";
import { useEffect, useState, type FormEvent, type ReactNode } from "react";
import { ShardsLogo } from "@/components/shared/ShardsLogo";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { navigate, paths } from "@/lib/router";
import { commandError } from "@/lib/command-error";

interface SetupStatus {
  configured: boolean;
  default_vault: string;
  env_vault: string | null;
}

function FirstRun({ status, onDone }: { status: SetupStatus; onDone: () => void }) {
  const [vault, setVault] = useState(status.env_vault ?? status.default_vault);
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const pinned = status.env_vault !== null;

  const choose = async () => {
    setError(null);
    try {
      const folder = await invoke<string | null>("shards_pick_folder");
      if (folder) setVault(folder);
    } catch (e) {
      setError(commandError(e));
    }
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setError(null);
    try {
      await invoke("shards_setup", { vault, name });
      onDone();
    } catch (e) {
      setError(commandError(e));
      setBusy(false);
    }
  };

  return (
    <main className="flex h-svh flex-col overflow-auto bg-(--sh-frame)">
      {/* The window has no toolbar yet: this strip keeps it draggable. */}
      <div data-tauri-drag-region="" className="titlebar-drag h-12 shrink-0" />
      <form onSubmit={submit} className="m-auto w-full max-w-md space-y-5 rounded-xl border bg-card p-6">
        <div className="space-y-2">
          <ShardsLogo size={32} />
          <h1 className="text-xl font-semibold tracking-tight">Choose your vault and name</h1>
          <p className="text-[13px] text-muted-foreground">Your vault is a folder of Markdown files. The app, the CLI and agents all use it.</p>
        </div>
        <div className="space-y-1.5">
          <Label htmlFor="setup-vault">Vault folder</Label>
          <div className="flex gap-2">
            <Input id="setup-vault" value={vault} readOnly={pinned} onChange={(e) => setVault(e.target.value)} className="font-mono text-[12.5px]" />
            <Button type="button" variant="outline" disabled={pinned || busy} onClick={() => void choose()}>
              Choose…
            </Button>
          </div>
          {pinned && <p className="text-xs text-muted-foreground">SHARDS_VAULT is set, so this folder is used.</p>}
        </div>
        <div className="space-y-1.5">
          <Label htmlFor="setup-name">Your name</Label>
          <Input id="setup-name" value={name} autoFocus autoComplete="name" onChange={(e) => setName(e.target.value)} />
        </div>
        {error && (
          <p role="alert" className="text-[13px] break-words text-destructive">
            {error}
          </p>
        )}
        <Button type="submit" className="w-full" disabled={busy || !name.trim() || !vault.trim()}>
          Start
        </Button>
      </form>
    </main>
  );
}

/** Holds the app back only when the desktop shell reports there is no config file. */
export function SetupGate({ children }: { children: ReactNode }) {
  const [status, setStatus] = useState<SetupStatus | "ready" | null>(() => (isTauri() ? null : "ready"));

  useEffect(() => {
    if (!isTauri()) return;
    let stale = false;
    invoke<SetupStatus>("shards_setup_status")
      .then((s) => !stale && setStatus(s.configured ? "ready" : s))
      // The app's own reads report what is wrong.
      .catch(() => !stale && setStatus("ready"));
    return () => {
      stale = true;
    };
  }, []);

  if (status === null) return null;
  if (status === "ready") return children;
  return (
    <FirstRun
      status={status}
      onDone={() => {
        navigate(paths.inbox());
        setStatus("ready");
      }}
    />
  );
}

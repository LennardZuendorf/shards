import type { IconComponent } from "@/components/shared/ShardsIcon";
/** Settings: vault & host info, identity, members, appearance, keyboard reference, about. */
import { CheckIcon, InfoIcon, KeyboardIcon, LanguagesIcon, MonitorIcon, MoonIcon, PaletteIcon, ServerIcon, SunIcon, UsersIcon } from "lucide-react";
import { ShardsGlyph } from "@/components/shared/ShardsIcon";
import { useQuery } from "@tanstack/react-query";
import { useMemo, useState } from "react";
import { useTheme, type ThemeMode } from "@/app/theme";
import { collectMembers } from "@/components/agent/agent-utils";
import { useAllMemories } from "@/components/memory/hooks";
import { useScratchList } from "@/components/scratch/hooks";
import { Avatar } from "@/components/shared/Avatar";
import { Kbd } from "@/components/shared/Kbd";
import { ReadError } from "@/components/shared/ReadError";
import { ShardsLogo } from "@/components/shared/ShardsLogo";
import { Skeleton } from "@/components/ui/skeleton";
import { useHotkeyList } from "@/lib/hotkeys";
import { useHostStatus, useMe, useMembers, useNoteFiles, useNotes, useTasks, useTodoistStatus } from "@/lib/hooks";
import { todoistDisplay } from "@/lib/todoist";
import { useLocalePrefs, type DateOrder, type HourCycle, type WeekStart } from "@/lib/locale";
import { timestampLabel, weekdayMonthDay } from "@/lib/dates";
import { useNow } from "@/lib/now";
import type { HubStatus, HubTodoistCredential } from "@/lib/api/hub";
import { qk, useConnection } from "@/lib/query";
import { runtime } from "@/lib/transport";
import type { SpaceName } from "@/lib/types";
import { cn } from "@/lib/utils";
import { availableTargets, pickDefault, setOpenPreference, useOpenPreference, type DefaultOpenTarget } from "@/lib/open";
import { scrollBehavior } from "@/lib/scroll-behavior";
import { PageHeader } from "@/components/shared/PageHeader";
import { PAGE_WIDTH } from "@/components/shared/page-width";
import { ChangeVaultButton } from "./ChangeVaultButton";
import { goToSettingsSection } from "./hub-operations";
import { Row, Section } from "./parts";
import { RemoteHubSettings } from "./RemoteHubSettings";
import { TodoistSettings } from "./TodoistSettings";

const SECTIONS: [string, string, IconComponent][] = [
  ["vault", "Vault", ShardsGlyph.vault],
  ["identity", "Identity", ShardsGlyph.human],
  ["members", "Members", UsersIcon],
  ["remote-server", "Remote server", ServerIcon],
  ["todoist", "Todoist", ShardsGlyph.sync],
  ["appearance", "Appearance", PaletteIcon],
  ["locale", "Locale", LanguagesIcon],
  ["keyboard", "Keyboard", KeyboardIcon],
  ["about", "About", InfoIcon],
];

const ABOUT_LINKS = [
  ["GitHub repository", "https://github.com/LennardZuendorf/shards"],
  ["Report a bug", "https://github.com/LennardZuendorf/shards/issues/new"],
] as const;

const SPACE_META: Record<SpaceName, { label: string; icon: IconComponent }> = {
  tasks: { label: "Tasks", icon: ShardsGlyph.task },
  notes: { label: "Notes", icon: ShardsGlyph.note },
  memories: { label: "Memories", icon: ShardsGlyph.memory },
  scratch: { label: "Scratch", icon: ShardsGlyph.scratch },
  assets: { label: "Assets", icon: ShardsGlyph.asset },
};

/** Shortcuts views register only while mounted; this reference lists them all. */
const REFERENCE: { group: string; items: [string, string][] }[] = [
  {
    group: "General",
    items: [
      ["mod+k", "Command menu"],
      ["q", "Add task"],
      ["mod+n", "Quick add (desktop app)"],
      ["mod+,", "Settings (desktop app)"],
      ["/", "Search"],
      ["mod+z", "Undo last action"],
      ["mod+b|[", "Toggle sidebar"],
      ["shift+?", "All shortcuts"],
      ["escape", "Close detail / go back"],
    ],
  },
  {
    group: "Navigation",
    items: [
      ["g i", "Inbox"],
      ["g t", "Today"],
      ["g u", "Upcoming"],
      ["g a", "Agents"],
      ["g m", "Memories"],
      ["g s", "Scratchpads"],
      ["g n", "Notes"],
      ["g ,", "Settings"],
    ],
  },
  {
    group: "Tasks",
    items: [
      ["j|k", "Next / previous task"],
      ["enter", "Open details"],
      ["e", "Complete"],
      ["x", "Select"],
      ["a", "Assign"],
      ["1|2|3|4", "Set priority"],
      ["t", "Due today"],
      ["shift+t", "Due tomorrow"],
      ["r", "Rename"],
      ["mod+backspace", "Delete (with undo)"],
    ],
  },
  {
    group: "Memories",
    items: [
      ["j|k", "Next / previous"],
      ["n", "Add memory"],
      ["f", "Filter"],
      ["r", "Recall playground"],
      ["e", "Edit details"],
      ["shift+s", "Supersede"],
      ["mod+backspace", "Forget"],
    ],
  },
  {
    group: "Scratchpads",
    items: [
      ["j|k", "Next / previous"],
      ["n", "Add scratchpad"],
      ["e", "Edit"],
      ["v", "Rendered / raw"],
      ["a", "Leave a note"],
    ],
  },
  {
    group: "Notes",
    items: [
      ["j|k", "Next / previous"],
      ["f", "Filter notes"],
      ["mod+shift+o", "Open in Obsidian / default app"],
    ],
  },
];

/** R41: the default "Open in" target. Obsidian is offered only for an Obsidian vault. */
function OpenInChoice({ obsidianVault }: { obsidianVault: string | null }) {
  const pref = useOpenPreference();
  const desktop = runtime() === "tauri";
  const effective = pickDefault(availableTargets({ obsidian: !!obsidianVault, desktop }), pref);
  const options: [DefaultOpenTarget, string, boolean][] = [
    ["obsidian", "Obsidian", !!obsidianVault],
    ["default", "Default app", desktop],
  ];
  return (
    <span className="flex flex-wrap items-center gap-2 font-sans">
      <span className="inline-flex rounded-full border p-0.5">
        {options.map(([t, label, enabled]) => (
          <button
            key={t}
            type="button"
            disabled={!enabled}
            aria-pressed={effective === t}
            onClick={() => setOpenPreference(t)}
            className={cn(
              "rounded-full px-2.5 py-1 text-[12.5px] transition-colors disabled:cursor-not-allowed disabled:opacity-40",
              effective === t ? "bg-accent font-medium text-foreground" : "text-muted-foreground hover:bg-muted",
            )}
          >
            {label}
          </button>
        ))}
      </span>
      <span className="text-xs text-muted-foreground">
        {obsidianVault ? `Obsidian vault: ${obsidianVault}` : "No .obsidian folder in or above the vault"}
        {!desktop && " · the default app needs the desktop app"}
      </span>
    </span>
  );
}

/** A locale override: "System (…)" then the explicit values; picking System clears the override. */
function Choice<T extends string | number>({
  name,
  value,
  systemLabel,
  options,
  onChange,
}: {
  name: string;
  value: T | null;
  systemLabel: string;
  options: [T, string][];
  onChange: (v: T | null) => void;
}) {
  const all: [T | null, string][] = [[null, systemLabel], ...options];
  return (
    <span className="inline-flex flex-wrap rounded-full border p-0.5 font-sans" role="group" aria-label={name}>
      {all.map(([v, label]) => (
        <button
          key={label}
          type="button"
          aria-pressed={value === v}
          onClick={() => onChange(v)}
          className={cn(
            "rounded-full px-2.5 py-1 text-[12.5px] transition-colors",
            value === v ? "bg-accent font-medium text-foreground" : "text-muted-foreground hover:bg-muted",
          )}
        >
          {label}
        </button>
      ))}
    </span>
  );
}

export function SettingsView() {
  const locale = useLocalePrefs();
  const now = useNow();
  const status = useHostStatus();
  const me = useMe();
  const conn = useConnection();
  const members = useMembers();
  const open = useTasks();
  const notes = useNotes();
  // The notes tile counts every Markdown file the notes browser lists, not only Shards notes.
  const noteFiles = useNoteFiles();
  const memories = useAllMemories();
  const scratch = useScratchList();
  const { theme, setTheme } = useTheme();
  const registered = useHotkeyList();
  // An older host has no Todoist tools: no panel, so no nav entry either.
  const todoist = useTodoistStatus().data;
  const hasTodoist = todoistDisplay(todoist, false) !== "unsupported";
  const [credentialRequest, setCredentialRequest] = useState(0);
  const s = status.data;
  const vault = s?.vault ?? null;
  // Observe the Remote server section's status without adding a second network request.
  const hub = useQuery<HubStatus>({
    queryKey: qk.hub.status(vault),
    enabled: false,
  });
  const linkedUrl = !hub.isError && hub.data?.linked && hub.data.vault === vault ? hub.data.hub : null;
  const remoteCredential = useQuery<HubTodoistCredential>({
    queryKey: qk.hub.todoistCredential(vault, linkedUrl),
    enabled: false,
  }).data;
  // A failed read is not the same as a host without host_status (null).
  const statusFailed = !!status.error && !status.data;

  const allMembers = useMemo(
    () => collectMembers({ members: members.data ?? [], me, open: open.data ?? [], done: [], memories: memories.data, scratch: scratch.data }),
    [members.data, me, open.data, memories.data, scratch.data],
  );

  // Without host_status, derive what we can from the lists.
  const counts: Partial<Record<SpaceName, number | undefined>> = {
    ...(s?.counts ?? {
      tasks: open.data?.length,
      notes: notes.data?.length,
      memories: memories.data?.length,
      scratch: scratch.data?.length,
    }),
    ...(noteFiles.data ? { notes: noteFiles.data.length } : {}),
  };

  const extra = registered.filter((h) => !REFERENCE.some((g) => g.items.some(([k]) => k.split("|").includes(h.keys))));

  return (
    <div className={PAGE_WIDTH.wide}>
    <PageHeader title="Settings" subtitle={<span className="font-sans">Vault, identity, members, appearance and shortcuts</span>} />
    <div className="mb-4 min-[1200px]:hidden">
      <label className="flex items-center gap-2 text-sm">Section
        <select aria-label="Settings section" defaultValue="" onChange={(event) => { const section = document.getElementById(`settings-${event.target.value}`); section?.scrollIntoView({ block: "start" }); section?.focus({ preventScroll: true }); event.target.value = ""; }} className="min-w-0 rounded-md border bg-background px-2 py-1">
          <option value="" disabled>Choose section</option>
          {SECTIONS.filter(([id]) => id !== "todoist" || hasTodoist).map(([id, label]) => <option key={id} value={id}>{label}</option>)}
        </select>
      </label>
    </div>
    <div className="flex w-full gap-10">
      <nav aria-label="Settings sections" className="sticky top-8 hidden h-fit w-40 shrink-0 space-y-0.5 min-[1200px]:block">
        {SECTIONS.filter(([id]) => id !== "todoist" || hasTodoist).map(([id, label, Icon]) => (
          <button
            key={id}
            type="button"
            onClick={() => document.getElementById(`settings-${id}`)?.scrollIntoView({ behavior: scrollBehavior(), block: "start" })}
            className="flex h-8 w-full items-center gap-2 rounded-md px-2 text-left text-[13px] text-muted-foreground hover:bg-muted hover:text-foreground"
          >
            <Icon className="size-3.5" /> {label}
          </button>
        ))}
      </nav>

      <div className="min-w-0 flex-1 space-y-10">
        <Section id="vault" title="Vault" icon={ShardsGlyph.vault} description="Shards reads and writes this Markdown folder. Nothing else is the source of truth.">
          {status.isLoading ? (
            <div className="space-y-2 p-4">
              <Skeleton className="h-4 w-2/3" />
              <Skeleton className="h-4 w-1/2" />
            </div>
          ) : (
            <>
              {statusFailed && <ReadError compact error={status.error} what="vault" onRetry={() => void status.refetch()} />}
              {!statusFailed && (
                <>
                  <Row label="Vault folder" mono copyValue={s?.vault}>
                    {s?.vault ?? <span className="font-sans text-muted-foreground">Not reported by this host</span>}
                  </Row>
                  <Row label="Agents folder" mono copyValue={s?.agents_dir}>
                    {s?.agents_dir === null ? <span className="font-sans text-muted-foreground">Disabled</span> : s?.agents_dir ?? <span className="font-sans text-muted-foreground">Not reported by this host</span>}
                  </Row>
                  <Row label="Config file" mono copyValue={s?.config_path}>
                    {s?.config_path ?? <span className="font-sans text-muted-foreground">{s ? "Defaults (no file)" : "Not reported by this host"}</span>}
                  </Row>
                </>
              )}
              <ChangeVaultButton />
              <Row label="Runtime">
                <span className="inline-flex items-center gap-2">
                  {runtime() === "tauri" ? <MonitorIcon className="size-3.5" /> : <ServerIcon className="size-3.5" />}
                  {runtime() === "tauri" ? "Desktop app (Tauri)" : "Browser · shards-host over HTTP"}
                </span>
              </Row>
              <Row label="Live updates">
                <span className="inline-flex items-center gap-2">
                  <span className={cn("size-2 rounded-full", conn === "live" ? "bg-success" : conn === "connecting" ? "bg-warning" : "bg-destructive")} />
                  {conn === "live" ? "Connected — changes from agents appear instantly" : conn === "connecting" ? "Connecting…" : "Offline"}
                </span>
              </Row>
              {!statusFailed && (
                <>
                  <Row label="Open Markdown in">
                    <OpenInChoice obsidianVault={s?.obsidian_vault ?? null} />
                  </Row>
                  <Row label="Version">{s?.version ? `shards ${s.version}` : <span className="text-muted-foreground">Unknown (host_status not available)</span>}</Row>
                </>
              )}
            </>
          )}
          <div className="grid grid-cols-2 gap-px border-t bg-border @md:grid-cols-3 @3xl:grid-cols-5">
            {(Object.keys(SPACE_META) as SpaceName[]).map((sp) => {
              const M = SPACE_META[sp];
              const root = s?.spaces?.[sp];
              const disabled = s ? root === null : false;
              return (
                <div key={sp} className="min-w-0 bg-card px-4 py-3 last:col-span-2 @3xl:last:col-span-1" title={root ?? undefined}>
                  <div className="flex min-w-0 items-center gap-1.5 text-xs text-muted-foreground">
                    <M.icon className="size-3.5 shrink-0" /> <span className="truncate">{M.label}</span>
                  </div>
                  <div className={cn("mt-1 text-lg font-semibold tabular-nums", disabled && "text-muted-foreground")}>{status.isLoading ? <Skeleton className="h-6 w-8" /> : disabled ? "Off" : (counts[sp] ?? "–")}</div>
                  {root && <div className="truncate font-mono text-xs text-muted-foreground">{root.split("/").slice(-2).join("/")}</div>}
                </div>
              );
            })}
          </div>
        </Section>

        <Section id="identity" title="Identity" icon={ShardsGlyph.human} description="Who you act as. Set by [core].me in the config; agents use SHARDS_AGENT.">
          {status.isLoading ? (
            <div className="p-4">
              <Skeleton className="h-10 w-1/2" />
            </div>
          ) : statusFailed ? (
            <ReadError compact error={status.error} what="identity" onRetry={() => void status.refetch()} />
          ) : (
            <div className="flex items-center gap-3 px-4 py-4">
              <Avatar
                id={me ?? "you"}
                kind="human"
                name={allMembers.find((m) => m.id === me)?.name ?? me ?? "You"}
                color={allMembers.find((m) => m.id === me)?.color}
                avatar={allMembers.find((m) => m.id === me)?.avatar}
                size="lg"
              />
              <div>
                <div className="text-[14px] font-semibold">{allMembers.find((m) => m.id === me)?.name ?? me ?? "Unknown"}</div>
                <div className="text-xs text-muted-foreground">
                  {me ? (
                    <>
                      <span className="font-mono">{me}</span> · human · writes you make use this id as the acting identity
                    </>
                  ) : (
                    "This host does not report an identity yet (host_status). Writes use the vault’s configured default."
                  )}
                </div>
              </div>
            </div>
          )}
        </Section>

        <Section id="members" title="Members" icon={UsersIcon} description="Humans and agents seen in this vault. Configure names and kinds with [[members]] in the config.">
          {members.isPending && !members.isError ? (
            <div className="p-4">
              <Skeleton className="h-4 w-1/2" />
            </div>
          ) : members.isError && !members.data ? (
            <ReadError compact error={members.error} what="members" onRetry={() => void members.refetch()} />
          ) : allMembers.length === 0 ? (
            <p className="px-4 py-4 text-[13px] text-muted-foreground">Nobody yet.</p>
          ) : (
            <ul>
              {allMembers.map((m) => (
                <li key={m.id} className="flex items-center gap-3 border-b px-4 py-2.5 last:border-b-0">
                  <Avatar id={m.id} kind={m.kind} name={m.name} color={m.color} avatar={m.avatar} size="md" />
                  <div className="min-w-0 flex-1">
                    <div className="truncate text-[13px] font-medium">
                      {m.name}
                      {m.id === me && <span className="ml-2 rounded-full bg-secondary px-1.5 text-xs font-semibold text-muted-foreground">You</span>}
                    </div>
                    {m.name !== m.id && <div className="truncate font-mono text-xs text-muted-foreground">{m.id}</div>}
                  </div>
                  <span
                    className={cn(
                      "inline-flex h-5 items-center gap-1 rounded-full px-1.5 text-xs font-medium",
                      m.kind === "agent" ? "bg-identity-agent/12 text-identity-agent" : "bg-identity-human/12 text-identity-human",
                    )}
                  >
                    {m.kind === "agent" ? <ShardsGlyph.agent className="size-3" /> : <ShardsGlyph.human className="size-3" />}
                    {m.kind}
                  </span>
                </li>
              ))}
            </ul>
          )}
        </Section>

        <RemoteHubSettings vault={vault} todoist={todoist?.ok ? todoist.status : undefined}
          credentialRequest={credentialRequest} />
        <TodoistSettings
          remoteCredential={linkedUrl ? remoteCredential : undefined}
          onRemoteServer={() => goToSettingsSection("remote-server")}
          onRemoteToken={linkedUrl ? () => {
            goToSettingsSection("remote-server");
            setCredentialRequest((value) => value + 1);
          } : undefined}
        />

        <Section id="appearance" title="Appearance" icon={PaletteIcon}>
          <div className="grid grid-cols-3 gap-3 p-4">
            {(
              [
                ["system", "System", MonitorIcon],
                ["light", "Light", SunIcon],
                ["dark", "Dark", MoonIcon],
              ] as [ThemeMode, string, IconComponent][]
            ).map(([mode, label, Icon]) => (
              <button
                key={mode}
                type="button"
                onClick={() => setTheme(mode)}
                aria-pressed={theme === mode}
                className={cn(
                  "group relative overflow-hidden rounded-xl border text-left transition-colors outline-none focus-visible:ring-3 focus-visible:ring-ring",
                  theme === mode ? "border-ring ring-1 ring-ring" : "hover:border-foreground/20",
                )}
              >
                <ThemePreview mode={mode} />
                <div className="flex items-center gap-2 border-t px-3 py-2 text-[13px]">
                  <Icon className="size-3.5 text-muted-foreground" /> {label}
                  {theme === mode && <CheckIcon className="ml-auto size-3.5 text-foreground" />}
                </div>
              </button>
            ))}
          </div>
        </Section>

        <Section
          id="locale"
          title="Locale"
          icon={LanguagesIcon}
          description="Dates and times follow the system locale. Set an override here; System follows the locale again."
        >
          <Row label="Week starts on">
            <Choice
              name="Week starts on"
              value={locale.overrides.weekStart}
              systemLabel={`System (${locale.system.weekStart === 0 ? "Sunday" : "Monday"})`}
              options={[
                [0, "Sunday"],
                [1, "Monday"],
              ] as [WeekStart, string][]}
              onChange={locale.setWeekStart}
            />
          </Row>
          <Row label="Time">
            <Choice
              name="Time"
              value={locale.overrides.hourCycle}
              systemLabel={`System (${locale.system.hourCycle === "h12" ? "12-hour" : "24-hour"})`}
              options={[
                ["h12", "12-hour"],
                ["h24", "24-hour"],
              ] as [HourCycle, string][]}
              onChange={locale.setHourCycle}
            />
          </Row>
          <Row label="Date order">
            <Choice
              name="Date order"
              value={locale.overrides.dateOrder}
              systemLabel={`System (${locale.system.dateOrder === "dmy" ? "day first" : "month first"})`}
              options={[
                ["mdy", "Month first"],
                ["dmy", "Day first"],
              ] as [DateOrder, string][]}
              onChange={locale.setDateOrder}
            />
          </Row>
          <Row label="Example">
            <span className="font-mono text-[12.5px] text-muted-foreground">
              {weekdayMonthDay(now)} · {timestampLabel(now)}
            </span>
          </Row>
        </Section>

        <Section id="keyboard" title="Keyboard" icon={KeyboardIcon} description="Shards is built to be driven from the keyboard. Press ? anywhere for the shortcuts of the current view.">
          <div className="grid gap-x-8 gap-y-5 p-4 sm:grid-cols-2">
            {[...REFERENCE, ...(extra.length ? [{ group: "This view", items: extra.map((h) => [h.keys, h.description ?? ""] as [string, string]) }] : [])].map((g) => (
              <div key={g.group}>
                <h3 className="mb-1.5 text-xs font-semibold tracking-wide text-muted-foreground uppercase">{g.group}</h3>
                <ul className="space-y-1">
                  {g.items.map(([k, d]) => (
                    <li key={`${g.group}-${k}`} className="flex items-center justify-between gap-3 text-[13px]">
                      <span className="text-foreground/90">{d}</span>
                      {/* "a|b" lists alternative keys. */}
                      <span className="flex shrink-0 items-center gap-1">
                        {k.split("|").map((alt, i) => (
                          <span key={alt} className="flex items-center gap-1">
                            {i > 0 && <span className="text-xs text-muted-foreground">/</span>}
                            <Kbd keys={alt} />
                          </span>
                        ))}
                      </span>
                    </li>
                  ))}
                </ul>
              </div>
            ))}
          </div>
        </Section>

        <Section id="about" title="About" icon={InfoIcon}>
          <div className="flex items-center gap-4 px-4 py-5">
            <ShardsLogo size={48} />
            <div>
              <div className="text-[15px] font-semibold tracking-tight">Shards{s?.version ? ` ${s.version}` : ""}</div>
              <div className="text-[13px] text-muted-foreground">The multiplayer task manager for humans and agents — backed by Markdown you own.</div>
              <div className="mt-1 text-xs text-muted-foreground">Local-first · Sustainable Use License · your vault, your files.</div>
              {/* Plain anchors: the browser opens a new tab, and the desktop opener plugin takes the same click. */}
              <div className="mt-2 flex flex-wrap gap-x-4 gap-y-1">
                {ABOUT_LINKS.map(([text, href]) => (
                  <a
                    key={href}
                    href={href}
                    target="_blank"
                    rel="noopener noreferrer"
                    className="rounded-sm text-[13px] underline underline-offset-2 outline-none hover:text-muted-foreground focus-visible:ring-3 focus-visible:ring-ring"
                  >
                    {text}
                  </a>
                ))}
              </div>
            </div>
          </div>
        </Section>
      </div>
    </div>
    </div>
  );
}

/** Mini mock of the app in each palette (fixed colors, independent of the active theme). */
function ThemePreview({ mode }: { mode: ThemeMode }) {
  const half = (dark: boolean) => (
    <div className={cn("flex h-full flex-1 gap-1.5 bg-background p-2", dark ? "dark" : "light")}>
      <div className="w-1/4 space-y-1 rounded-sm bg-sidebar p-1">
        <div className="h-1.5 w-3/4 rounded-full bg-primary" />
        <div className="h-1 w-full rounded-full bg-foreground/15" />
        <div className="h-1 w-2/3 rounded-full bg-foreground/15" />
      </div>
      <div className="flex-1 space-y-1.5 pt-0.5">
        {[0, 1, 2].map((i) => (
          <div key={i} className="flex items-center gap-1">
            <span className={cn("size-1.5 rounded-full border", i === 0 ? "border-foreground" : "border-foreground/30")} />
            <span className={cn("h-1 rounded-full bg-foreground/20", ["w-[70%]", "w-[55%]", "w-[40%]"][i])} />
          </div>
        ))}
      </div>
    </div>
  );
  return <div className="flex h-20">{mode === "system" ? (
        <>
          {half(false)}
          {half(true)}
        </>
      ) : (
        half(mode === "dark")
      )}</div>;
}

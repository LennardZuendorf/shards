/**
 * Filter query language for task lists (R44, ttv/6): a Todoist-style syntax over `&`, `|`, `!`
 * and parentheses (`|` binds weaker than `&`, `!` binds tightest). Pure lexer, parser, evaluator,
 * printer, suggester, chip bridge and v1 filter migration. No React, no I/O, and nothing here
 * throws: an invalid query is a message with a position.
 *
 * Grammar:
 *   or      := and ("|" and)*
 *   and     := not ("&" not)*
 *   not     := "!" not | primary
 *   primary := "(" or ")" | term
 * A term runs to the next operator character, so names may hold spaces (`#Shards launch`). A
 * name, label, member or search text may be quoted (`#"Shards & co"`, backslash escapes `"` and
 * `\`); a quote is only special at the start of a value. A quoted member is always a literal
 * name, so `assigned to: "none"` is a member called none.
 */
import { addDays } from "date-fns";
import { openBlockers } from "@/components/task/model";
import { BUCKET_LABEL, dueBucket, parseDue, toDateKey, type DueBucket } from "./dates";
import { asPriority } from "./priority";
import type { Priority, Task } from "./types";
import type { TaskFilters } from "./ui-contract";

/* --------------------------------------------------------------- types */

export type QueryDate = { iso: string } | { word: "today" | "tomorrow" };
export type AssigneeWho = { kind: "me" | "none" } | { kind: "member"; name: string };
export type HolderWho = { kind: "any" | "none" } | { kind: "member"; name: string };
export type QueryStatus = "open" | "claimed" | "blocked" | "ready";

export type QueryTerm =
  | { type: "priority"; level: 1 | 2 | 3 | 4 }
  | { type: "due"; bucket: DueBucket }
  | { type: "deadline"; has: boolean }
  | { type: "dueBefore"; date: QueryDate }
  | { type: "dueAfter"; date: QueryDate }
  | { type: "project"; name: string }
  | { type: "label"; name: string }
  | { type: "assignee"; who: AssigneeWho }
  | { type: "heldBy"; who: HolderWho }
  | { type: "status"; status: QueryStatus }
  | { type: "search"; text: string };

export type QueryNode =
  | { kind: "all" }
  | { kind: "and"; args: QueryNode[] }
  | { kind: "or"; args: QueryNode[] }
  | { kind: "not"; arg: QueryNode }
  | { kind: "term"; term: QueryTerm };

export interface QueryError {
  /** Plain language, safe to show inline. */
  message: string;
  pos: number;
  length: number;
}

export type ParseResult = { ok: true; ast: QueryNode } | { ok: false; error: QueryError };

export interface QueryContext {
  now?: Date;
  /** The configured acting human (`[core].me`). */
  me?: string | null;
  /** Ids of every open task, for derived blocked and ready. */
  openIds?: ReadonlySet<string>;
  projects?: readonly { id: string; title: string; archived?: boolean }[];
  /** Display name to member id; unknown names are compared as ids. */
  resolveMember?: (name: string) => string | null;
  /** Suggestion sources. */
  labels?: readonly string[];
  members?: readonly (string | MemberSuggestion)[];
}

/** A member the suggester offers: shown by `name`, inserted as `ref` (see `MemberDirectory.memberRef`). */
export interface MemberSuggestion {
  name: string;
  ref: string;
}

const MATCH_ALL: QueryNode = { kind: "all" };

/** `p1`..`p4` in order (Todoist mapping). */
const LEVELS: readonly Priority[] = ["urgent", "high", "normal", "low"];

/* --------------------------------------------------------------- lexer */

type Tok =
  | { k: "op"; v: "&" | "|" | "!" | "(" | ")"; pos: number; end: number }
  | { k: "word"; text: string; pos: number; end: number }
  | { k: "key"; name: string; pos: number; end: number }
  | { k: "sigil"; v: "#" | "@"; pos: number; end: number }
  | { k: "value"; text: string; quoted: boolean; pos: number; end: number };

const OPS = "&|!()";
const isOp = (c: string) => OPS.includes(c);
const isWs = (c: string) => c === " " || c === "\t" || c === "\n" || c === "\r";
const norm = (s: string) => s.trim().toLowerCase().replace(/\s+/g, " ");

const KEYS: ReadonlySet<string> = new Set(["due before", "due after", "assigned to", "held by", "status", "search"]);

const err = (message: string, pos: number, length = 1): QueryError => ({ message, pos, length: Math.max(1, length) });

function lex(src: string): { tokens: Tok[]; error: QueryError | null } {
  const tokens: Tok[] = [];
  const n = src.length;
  let error: QueryError | null = null;

  const readValue = (start: number): number => {
    let s = start;
    while (s < n && isWs(src[s])) s++;
    if (src[s] === '"') {
      let k = s + 1;
      let out = "";
      while (k < n && src[k] !== '"') {
        if (src[k] === "\\" && k + 1 < n) {
          out += src[k + 1];
          k += 2;
        } else {
          out += src[k];
          k++;
        }
      }
      if (k >= n) {
        error = err("Missing closing quote", s, n - s);
        return n;
      }
      tokens.push({ k: "value", text: out, quoted: true, pos: s, end: k + 1 });
      let m = k + 1;
      while (m < n && !isOp(src[m])) {
        if (!isWs(src[m])) {
          let e = m;
          while (e < n && !isOp(src[e])) e++;
          while (e > m && isWs(src[e - 1])) e--;
          error = err("Unexpected text after the closing quote", m, e - m);
          return n;
        }
        m++;
      }
      return m;
    }
    let m = s;
    while (m < n && !isOp(src[m])) m++;
    let e = m;
    while (e > s && isWs(src[e - 1])) e--;
    tokens.push({ k: "value", text: src.slice(s, e), quoted: false, pos: s, end: e });
    return m;
  };

  let i = 0;
  while (i < n && !error) {
    const c = src[i];
    if (isWs(c)) {
      i++;
      continue;
    }
    if (isOp(c)) {
      tokens.push({ k: "op", v: c as "&" | "|" | "!" | "(" | ")", pos: i, end: i + 1 });
      i++;
      continue;
    }
    if (c === "#" || c === "@") {
      tokens.push({ k: "sigil", v: c, pos: i, end: i + 1 });
      i = readValue(i + 1);
      continue;
    }
    let j = i;
    while (j < n && !isOp(src[j]) && src[j] !== ":") j++;
    if (src[j] === ":" && j < n) {
      const name = norm(src.slice(i, j));
      if (KEYS.has(name)) {
        tokens.push({ k: "key", name, pos: i, end: j + 1 });
        i = readValue(j + 1);
        continue;
      }
    }
    j = i;
    while (j < n && !isOp(src[j])) j++;
    let e = j;
    while (e > i && isWs(src[e - 1])) e--;
    tokens.push({ k: "word", text: src.slice(i, e), pos: i, end: e });
    i = j;
  }
  return { tokens, error };
}

/* -------------------------------------------------------------- parser */

const KEYWORDS: Readonly<Record<string, QueryTerm>> = {
  p1: { type: "priority", level: 1 },
  p2: { type: "priority", level: 2 },
  p3: { type: "priority", level: 3 },
  p4: { type: "priority", level: 4 },
  overdue: { type: "due", bucket: "overdue" },
  today: { type: "due", bucket: "today" },
  tomorrow: { type: "due", bucket: "tomorrow" },
  "next 7 days": { type: "due", bucket: "week" },
  later: { type: "due", bucket: "later" },
  "no date": { type: "due", bucket: "none" },
  "has deadline": { type: "deadline", has: true },
  "no deadline": { type: "deadline", has: false },
};

const STATUSES: readonly QueryStatus[] = ["open", "claimed", "blocked", "ready"];

class Fail extends Error {
  readonly detail: QueryError;
  constructor(detail: QueryError) {
    super(detail.message);
    this.detail = detail;
  }
}

const tokText = (t: Tok): string => (t.k === "op" ? t.v : t.k === "word" ? t.text : t.k === "key" ? `${t.name}:` : t.k === "sigil" ? t.v : t.text);

function parseIsoDate(text: string): string | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(text);
  if (!m) return null;
  const y = Number(m[1]);
  const mo = Number(m[2]);
  const d = Number(m[3]);
  const date = new Date(y, mo - 1, d);
  return date.getFullYear() === y && date.getMonth() === mo - 1 && date.getDate() === d ? text : null;
}

function parseTokens(tokens: readonly Tok[]): QueryNode {
  let idx = 0;
  const fail = (message: string, at: { pos: number; end: number }): never => {
    throw new Fail(err(message, at.pos, at.end - at.pos));
  };

  const term = (): QueryNode => {
    const t = tokens[idx];
    if (t.k === "word") {
      idx++;
      const kw = KEYWORDS[norm(t.text)];
      if (!kw) return fail(`Unknown term "${t.text}"`, t);
      return { kind: "term", term: kw };
    }
    if (t.k === "sigil") {
      const v = tokens[idx + 1];
      idx += 2;
      if (v?.k !== "value" || v.text === "") return fail(t.v === "#" ? "Expected a project name after #" : "Expected a label name after @", t);
      return { kind: "term", term: t.v === "#" ? { type: "project", name: v.text } : { type: "label", name: v.text } };
    }
    if (t.k === "key") {
      const v = tokens[idx + 1];
      idx += 2;
      if (v?.k !== "value" || v.text === "") return fail(`Expected a value after "${t.name}:"`, t);
      return { kind: "term", term: keyTerm(t.name, v) };
    }
    return fail(`Unexpected "${tokText(t)}"`, t);
  };

  const keyTerm = (name: string, v: Extract<Tok, { k: "value" }>): QueryTerm => {
    const word = v.quoted ? null : v.text.toLowerCase();
    switch (name) {
      case "due before":
      case "due after": {
        const w = norm(v.text);
        const date: QueryDate | null = w === "today" || w === "tomorrow" ? { word: w } : parseIsoDate(v.text.trim()) ? { iso: v.text.trim() } : null;
        if (!date) return fail('Expected a date like 2026-12-31, "today" or "tomorrow"', v);
        return name === "due before" ? { type: "dueBefore", date } : { type: "dueAfter", date };
      }
      case "assigned to":
        return { type: "assignee", who: word === "me" || word === "none" ? { kind: word } : { kind: "member", name: v.text } };
      case "held by":
        return { type: "heldBy", who: word === "any" || word === "none" ? { kind: word } : { kind: "member", name: v.text } };
      case "status": {
        const s = norm(v.text) as QueryStatus;
        if (!STATUSES.includes(s)) return fail(`Unknown status "${v.text}": use open, claimed, blocked or ready`, v);
        return { type: "status", status: s };
      }
      default:
        return { type: "search", text: v.text };
    }
  };

  const primary = (): QueryNode => {
    const t = tokens[idx];
    const prev = idx > 0 ? tokens[idx - 1] : undefined;
    if (!t || (t.k === "op" && t.v === ")")) {
      if (prev?.k === "op" && prev.v === "(" && t) return fail("Empty parentheses", { pos: prev.pos, end: t.end });
      if (prev?.k === "op") return fail(`Expected a term after "${prev.v}"`, prev);
      if (t) return fail("Unexpected closing parenthesis", t);
      return fail("Expected a term", { pos: 0, end: 1 });
    }
    if (t.k === "op") {
      if (t.v === "(") {
        idx++;
        const inner = or();
        const close = tokens[idx];
        if (close?.k === "op" && close.v === ")") {
          idx++;
          return inner;
        }
        if (!close) return fail("Missing closing parenthesis", t);
        return fail(`Expected "&" or "|" before "${tokText(close)}"`, close);
      }
      return fail(`Expected a term before "${t.v}"`, t);
    }
    return term();
  };

  const not = (): QueryNode => {
    const t = tokens[idx];
    if (t?.k === "op" && t.v === "!") {
      idx++;
      return { kind: "not", arg: not() };
    }
    return primary();
  };

  const and = (): QueryNode => {
    const args = [not()];
    while (tokens[idx]?.k === "op" && (tokens[idx] as Extract<Tok, { k: "op" }>).v === "&") {
      idx++;
      args.push(not());
    }
    return args.length === 1 ? args[0] : { kind: "and", args };
  };

  const or = (): QueryNode => {
    const args = [and()];
    while (tokens[idx]?.k === "op" && (tokens[idx] as Extract<Tok, { k: "op" }>).v === "|") {
      idx++;
      args.push(and());
    }
    return args.length === 1 ? args[0] : { kind: "or", args };
  };

  const ast = or();
  const rest = tokens[idx];
  if (rest) {
    if (rest.k === "op" && rest.v === ")") return fail("Unexpected closing parenthesis", rest);
    return fail(`Expected "&" or "|" before "${tokText(rest)}"`, rest);
  }
  return ast;
}

/** Parse a query. Never throws; empty or blank source is a match-all query. */
export function parseQuery(src: string): ParseResult {
  try {
    const { tokens, error } = lex(src);
    if (error) return { ok: false, error };
    if (tokens.length === 0) return { ok: true, ast: MATCH_ALL };
    return { ok: true, ast: parseTokens(tokens) };
  } catch (e) {
    if (e instanceof Fail) return { ok: false, error: e.detail };
    return { ok: false, error: err("This query could not be read", 0, Math.max(1, src.length)) };
  }
}

/* ------------------------------------------------------------- printer */

const needsQuotes = (s: string) => /[&|!()"\\]/.test(s) || s !== s.trim() || s === "";
const quote = (s: string) => `"${s.replace(/[\\"]/g, "\\$&")}"`;
const name = (s: string) => (needsQuotes(s) ? quote(s) : s);

function printWho(who: AssigneeWho | HolderWho): string {
  if (who.kind !== "member") return who.kind;
  const lower = who.name.toLowerCase();
  return needsQuotes(who.name) || lower === "me" || lower === "none" || lower === "any" ? quote(who.name) : who.name;
}

const printDate = (d: QueryDate): string => ("iso" in d ? d.iso : d.word);

export function printTerm(t: QueryTerm): string {
  switch (t.type) {
    case "priority":
      return `p${t.level}`;
    case "due":
      return t.bucket === "week" ? "next 7 days" : t.bucket === "none" ? "no date" : t.bucket;
    case "deadline":
      return t.has ? "has deadline" : "no deadline";
    case "dueBefore":
      return `due before: ${printDate(t.date)}`;
    case "dueAfter":
      return `due after: ${printDate(t.date)}`;
    case "project":
      return `#${name(t.name)}`;
    case "label":
      return `@${name(t.name)}`;
    case "assignee":
      return `assigned to: ${printWho(t.who)}`;
    case "heldBy":
      return `held by: ${printWho(t.who)}`;
    case "status":
      return `status: ${t.status}`;
    case "search":
      return `search: ${name(t.text)}`;
  }
}

/** Canonical text: `parseQuery(printQuery(ast))` returns `ast`. Match-all prints as "". */
export function printQuery(ast: QueryNode): string {
  switch (ast.kind) {
    case "all":
      return "";
    case "term":
      return printTerm(ast.term);
    case "not":
      return ast.arg.kind === "term" || ast.arg.kind === "not" ? `!${printQuery(ast.arg)}` : `!(${printQuery(ast.arg)})`;
    case "and":
      return ast.args.map((a) => (a.kind === "term" || a.kind === "not" ? printQuery(a) : `(${printQuery(a)})`)).join(" & ");
    case "or":
      return ast.args.map((a) => (a.kind === "or" ? `(${printQuery(a)})` : printQuery(a))).join(" | ");
  }
}

/* ------------------------------------------------------------ compile */

/**
 * A predicate for one query. Context is read once: pass a fresh `now` and `openIds` per pass.
 * Names match case-insensitively. A project or label nobody has matches nothing, as filters do.
 */
export function compileQuery(ast: QueryNode, ctx: QueryContext = {}): (t: Task) => boolean {
  const now = ctx.now ?? new Date();
  const openIds = ctx.openIds ?? new Set<string>();
  const bucketMemo = new Map<string, DueBucket>();
  const bucketOf = (due: string | null | undefined): DueBucket => {
    if (!due) return "none";
    let b = bucketMemo.get(due);
    if (b === undefined) {
      b = dueBucket(due, now);
      bucketMemo.set(due, b);
    }
    return b;
  };
  const dayMemo = new Map<string, string | null>();
  const dayOf = (due: string | null | undefined): string | null => {
    if (!due) return null;
    let d = dayMemo.get(due);
    if (d === undefined) {
      const p = parseDue(due);
      d = p ? toDateKey(p.date) : null;
      dayMemo.set(due, d);
    }
    return d;
  };
  const dateKey = (d: QueryDate): string => ("iso" in d ? d.iso : toDateKey(d.word === "today" ? now : addDays(now, 1)));
  const memberId = (n: string): string => (ctx.resolveMember?.(n) ?? n).toLowerCase();
  const me = ctx.me ? ctx.me.toLowerCase() : null;

  const build = (n: QueryNode): ((t: Task) => boolean) => {
    switch (n.kind) {
      case "all":
        return () => true;
      case "not": {
        const f = build(n.arg);
        return (t) => !f(t);
      }
      case "and": {
        const fs = n.args.map(build);
        return (t) => {
          for (const f of fs) if (!f(t)) return false;
          return true;
        };
      }
      case "or": {
        const fs = n.args.map(build);
        return (t) => {
          for (const f of fs) if (f(t)) return true;
          return false;
        };
      }
      case "term":
        return buildTerm(n.term);
    }
  };

  const buildTerm = (term: QueryTerm): ((t: Task) => boolean) => {
    switch (term.type) {
      case "priority": {
        const want = LEVELS[term.level - 1];
        return (t) => asPriority(t.priority) === want;
      }
      case "due":
        return (t) => bucketOf(t.due) === term.bucket;
      case "deadline":
        return (t) => !!t.deadline === term.has;
      case "dueBefore": {
        const key = dateKey(term.date);
        return (t) => {
          const d = dayOf(t.due);
          return d !== null && d < key;
        };
      }
      case "dueAfter": {
        const key = dateKey(term.date);
        return (t) => {
          const d = dayOf(t.due);
          return d !== null && d > key;
        };
      }
      case "project": {
        const want = term.name.toLowerCase();
        const projects = ctx.projects ?? [];
        const byId = projects.filter((p) => p.id.toLowerCase() === want);
        const ids = new Set((byId.length ? byId : projects.filter((p) => p.title.toLowerCase() === want)).map((p) => p.id));
        const inbox = want === "inbox" && ids.size === 0;
        return (t) => (t.project ? ids.has(t.project) : inbox);
      }
      case "label": {
        const want = term.name.toLowerCase();
        return (t) => t.tags.some((l) => l.toLowerCase() === want);
      }
      case "assignee": {
        const who = term.who;
        if (who.kind === "none") return (t) => !t.owner;
        const id = "name" in who ? memberId(who.name) : me;
        return (t) => id !== null && !!t.owner && t.owner.toLowerCase() === id;
      }
      case "heldBy": {
        const who = term.who;
        if (!("name" in who)) return who.kind === "any" ? (t) => !!t.claimed_by : (t) => !t.claimed_by;
        const id = memberId(who.name);
        return (t) => !!t.claimed_by && t.claimed_by.toLowerCase() === id;
      }
      case "status": {
        switch (term.status) {
          case "open":
            return (t) => t.status === "open";
          case "claimed":
            return (t) => t.status === "claimed";
          case "blocked":
            return (t) => openBlockers(t, openIds).length > 0;
          case "ready":
            return (t) => t.available_ready ?? (t.status === "open" && openBlockers(t, openIds).length === 0);
        }
        return () => false;
      }
      case "search": {
        const want = term.text.toLowerCase();
        return (t) => t.title.toLowerCase().includes(want);
      }
    }
  };

  return build(ast);
}

/* ----------------------------------------------------------- tokenize */

export type TokenKind = "operator" | "term" | "name" | "text" | "error";

export interface QueryToken {
  kind: TokenKind;
  start: number;
  end: number;
  text: string;
}

/** Highlightable ranges, in source order. Tokens the parser rejects have kind `error`. */
export function tokenize(src: string): QueryToken[] {
  const { tokens, error: lexError } = lex(src);
  const out: QueryToken[] = [];
  let valueKind: TokenKind = "name";
  for (const t of tokens) {
    let kind: TokenKind;
    if (t.k === "op") kind = "operator";
    else if (t.k === "value") kind = valueKind;
    else {
      kind = "term";
      valueKind = t.k === "key" && t.name === "search" ? "text" : "name";
    }
    out.push({ kind, start: t.pos, end: t.end, text: src.slice(t.pos, t.end) });
  }
  const error = lexError ?? (() => {
    const r = parseQuery(src);
    return r.ok ? null : r.error;
  })();
  if (!error) return out;
  const eStart = error.pos;
  const eEnd = error.pos + error.length;
  let marked = false;
  for (const t of out) {
    if (t.start < eEnd && t.end > eStart) {
      t.kind = "error";
      marked = true;
    }
  }
  if (!marked) out.push({ kind: "error", start: eStart, end: Math.min(eEnd, Math.max(eStart, src.length)), text: src.slice(eStart, eEnd) });
  out.sort((a, b) => a.start - b.start);
  return out;
}

/* ------------------------------------------------------------ suggest */

export interface Suggestion {
  label: string;
  /** Replaces `src.slice(from, to)`. */
  text: string;
  from: number;
  to: number;
  kind: "term" | "operator" | "project" | "label" | "member" | "value";
}

const TERM_STARTS: readonly string[] = [
  "p1",
  "p2",
  "p3",
  "p4",
  "today",
  "overdue",
  "tomorrow",
  "next 7 days",
  "later",
  "no date",
  "has deadline",
  "no deadline",
  "due before: ",
  "due after: ",
  "#",
  "@",
  "assigned to: ",
  "held by: ",
  "status: ",
  "search: ",
];

const MAX_SUGGESTIONS = 12;

/** Completions for the term under the cursor. Context fields are optional sources. */
export function suggest(src: string, cursor: number, ctx: QueryContext = {}): Suggestion[] {
  const at = Math.max(0, Math.min(cursor, src.length));
  let start = at;
  while (start > 0 && !isOp(src[start - 1])) start--;
  while (start < at && isWs(src[start])) start++;
  let end = at;
  while (end < src.length && !isOp(src[end])) end++;
  while (end > at && isWs(src[end - 1])) end--;
  const prefix = src.slice(start, at);
  const lower = prefix.toLowerCase();

  interface Choice {
    label: string;
    text: string;
    key?: string;
    terms?: readonly string[];
  }
  const choices = (from: number, typed: string, items: readonly Choice[], kind: Suggestion["kind"]): Suggestion[] => {
    const q = typed.replace(/^"/, "").toLowerCase();
    const seen = new Set<string>();
    const out: Suggestion[] = [];
    for (const item of items) {
      const key = (item.key ?? item.label).toLowerCase();
      if (seen.has(key) || ![item.label, ...(item.terms ?? [])].some((t) => t.toLowerCase().includes(q))) continue;
      seen.add(key);
      out.push({ label: item.label, text: item.text, from, to: Math.max(end, at), kind });
    }
    out.sort((a, b) => Number(!a.label.toLowerCase().startsWith(q)) - Number(!b.label.toLowerCase().startsWith(q)));
    return out.slice(0, MAX_SUGGESTIONS);
  };
  const valueList = (from: number, typed: string, items: readonly string[], kind: Suggestion["kind"], format: (s: string) => string): Suggestion[] =>
    choices(from, typed, items.map((item) => ({ label: item, text: format(item) })), kind);
  const memberList = (from: number, typed: string, specials: readonly ("me" | "none" | "any")[]): Suggestion[] => {
    const members = (ctx.members ?? []).map((m) => (typeof m === "string" ? { name: m, ref: m } : m));
    return choices(
      from,
      typed,
      [
        ...specials.map((s) => ({ label: s, text: printWho({ kind: s }) })),
        ...members.map((m) => ({ label: m.ref === m.name ? m.name : `${m.name} (${m.ref})`, key: m.ref, terms: [m.ref], text: printWho({ kind: "member", name: m.ref }) })),
      ],
      "member",
    );
  };

  if (lower.startsWith("#")) {
    // R35: the archive hides a project from every picker; resolution below still sees the full list.
    return valueList(start + 1, prefix.slice(1).trimStart(), (ctx.projects ?? []).filter((p) => !p.archived).map((p) => p.title), "project", name);
  }
  if (lower.startsWith("@")) return valueList(start + 1, prefix.slice(1).trimStart(), ctx.labels ?? [], "label", name);

  const colon = prefix.indexOf(":");
  if (colon >= 0) {
    const key = norm(prefix.slice(0, colon));
    if (KEYS.has(key)) {
      let from = start + colon + 1;
      while (from < at && isWs(src[from])) from++;
      const typed = src.slice(from, at);
      if (key === "assigned to") return memberList(from, typed, ["me", "none"]);
      if (key === "held by") return memberList(from, typed, ["any", "none"]);
      if (key === "status") return valueList(from, typed, STATUSES, "value", (s) => s);
      if (key === "due before" || key === "due after") return valueList(from, typed, ["today", "tomorrow"], "value", (s) => s);
      return [];
    }
    return [];
  }

  let before = start - 1;
  while (before >= 0 && isWs(src[before])) before--;
  const afterTerm = before >= 0 && (!isOp(src[before]) || src[before] === ")");
  const q = norm(prefix);
  if ((prefix === "" && afterTerm) || (/\s$/.test(prefix) && KEYWORDS[q])) {
    return [
      { label: "&", text: "& ", from: at, to: at, kind: "operator" },
      { label: "|", text: "| ", from: at, to: at, kind: "operator" },
    ];
  }
  return TERM_STARTS.filter((s) => s.startsWith(q)).map((s) => ({ label: s.trim(), text: s, from: start, to: Math.max(end, at), kind: "term" as const }));
}

/* ------------------------------------------------- project ids for display */

type ProjectRef = { id: string; title: string };

function projectOfRef(name: string, projects: readonly ProjectRef[]): ProjectRef | undefined {
  const want = name.toLowerCase();
  return projects.find((p) => p.id.toLowerCase() === want);
}

function mapProjectTerms(node: QueryNode, f: (name: string) => string): QueryNode {
  switch (node.kind) {
    case "all":
      return node;
    case "not":
      return { kind: "not", arg: mapProjectTerms(node.arg, f) };
    case "and":
    case "or":
      return { kind: node.kind, args: node.args.map((a) => mapProjectTerms(a, f)) };
    case "term":
      return node.term.type === "project" ? { kind: "term", term: { type: "project", name: f(node.term.name) } } : node;
  }
}

/** The projects a query names by id, once each in query order. Nothing for a query that does not parse. */
export function queryProjectRefs(query: string, projects: readonly ProjectRef[]): ProjectRef[] {
  const parsed = parseQuery(query);
  if (!parsed.ok) return [];
  const out: ProjectRef[] = [];
  mapProjectTerms(parsed.ast, (name) => {
    const hit = projectOfRef(name, projects);
    if (hit && !out.includes(hit)) out.push(hit);
    return name;
  });
  return out;
}

/**
 * The query as read-only surfaces show it: each `#<project id>` as `#<title>`. The text is for
 * reading, never for parsing back into a view; a query with no known id, or one that does not
 * parse, comes back byte for byte.
 */
export function displayQuery(query: string, projects: readonly ProjectRef[]): string {
  const parsed = parseQuery(query);
  if (!parsed.ok || queryProjectRefs(query, projects).length === 0) return query;
  return printQuery(mapProjectTerms(parsed.ast, (name) => projectOfRef(name, projects)?.title ?? name));
}

/* -------------------------------------------------------------- chips */

export type ChipField = "priority" | "due" | "deadline" | "dueBefore" | "dueAfter" | "project" | "label" | "assignee" | "heldBy" | "status" | "search";

export interface QueryChip {
  field: ChipField;
  label: string;
  negated: boolean;
  /** The conjunct this chip stands for. */
  node: QueryNode;
  /** The query text with this chip's conjunct removed from `from` (query text or its AST). */
  remove: (from: string | QueryNode) => string;
}

const FIELD_OF: Record<QueryTerm["type"], ChipField> = {
  priority: "priority",
  due: "due",
  deadline: "deadline",
  dueBefore: "dueBefore",
  dueAfter: "dueAfter",
  project: "project",
  label: "label",
  assignee: "assignee",
  heldBy: "heldBy",
  status: "status",
  search: "search",
};

const FIELD_NAME: Record<ChipField, string> = {
  priority: "Priority",
  due: "Due",
  deadline: "Deadline",
  dueBefore: "Due before",
  dueAfter: "Due after",
  project: "Project",
  label: "Label",
  assignee: "Assignee",
  heldBy: "Held by",
  status: "Status",
  search: "Search",
};

function termValue(t: QueryTerm): string {
  switch (t.type) {
    case "priority":
      return `P${t.level}`;
    case "due":
      return BUCKET_LABEL[t.bucket];
    case "deadline":
      return t.has ? "Has deadline" : "No deadline";
    case "dueBefore":
    case "dueAfter":
      return printDate(t.date);
    case "project":
    case "label":
      return t.name;
    case "assignee":
      return "name" in t.who ? t.who.name : t.who.kind === "none" ? "Unassigned" : "Me";
    case "heldBy":
      return "name" in t.who ? t.who.name : t.who.kind === "none" ? "Nobody" : "Anyone";
    case "status":
      return t.status[0].toUpperCase() + t.status.slice(1);
    case "search":
      return t.text;
  }
}

const sameNode = (a: QueryNode, b: QueryNode) => JSON.stringify(a) === JSON.stringify(b);

function conjuncts(ast: QueryNode): QueryNode[] {
  return ast.kind === "all" ? [] : ast.kind === "and" ? ast.args : [ast];
}

function toAst(from: string | QueryNode): QueryNode {
  if (typeof from !== "string") return from;
  const r = parseQuery(from);
  return r.ok ? r.ast : MATCH_ALL;
}

function chipOf(node: QueryNode): QueryChip | null {
  let negated = false;
  let body = node;
  if (body.kind === "not") {
    negated = true;
    body = body.arg;
  }
  const terms: QueryTerm[] = [];
  if (body.kind === "term") terms.push(body.term);
  else if (body.kind === "or" && !negated) {
    for (const a of body.args) {
      if (a.kind !== "term") return null;
      terms.push(a.term);
    }
  } else return null;
  const field = FIELD_OF[terms[0].type];
  if (terms.some((t) => FIELD_OF[t.type] !== field)) return null;
  const label = `${negated ? "Not " : ""}${FIELD_NAME[field]}: ${terms.map(termValue).join(", ")}`;
  return {
    field,
    label,
    negated,
    node,
    remove: (from) => {
      const rest = conjuncts(toAst(from)).filter((c) => !sameNode(c, node));
      return printQuery(rest.length === 0 ? MATCH_ALL : rest.length === 1 ? rest[0] : { kind: "and", args: rest });
    },
  };
}

/**
 * Friendly view of a query: one chip per conjunct when every conjunct is a single-field OR group
 * (or one negated term). `null` when any conjunct is more complex; the caller shows "Custom query".
 */
export function queryToChips(ast: QueryNode): QueryChip[] | null {
  const chips: QueryChip[] = [];
  for (const c of conjuncts(ast)) {
    const chip = chipOf(c);
    if (!chip) return null;
    chips.push(chip);
  }
  return chips;
}

/** The query that AND-s the chips' conjuncts. */
export function chipsToQuery(chips: readonly QueryChip[]): string {
  const nodes = chips.map((c) => c.node);
  return printQuery(nodes.length === 0 ? MATCH_ALL : nodes.length === 1 ? nodes[0] : { kind: "and", args: nodes });
}

/* ---------------------------------------------------------- migration */

const termNode = (term: QueryTerm): QueryNode => ({ kind: "term", term });
const anyOf = (nodes: QueryNode[]): QueryNode => (nodes.length === 1 ? nodes[0] : { kind: "or", args: nodes });

export interface FiltersToQueryOptions {
  /** The acting human: their id prints as `me`. */
  me?: string | null;
  /** Display name for a member id; defaults to the id. */
  memberName?: (id: string) => string;
  /** What a member prints as in the query text; wins over `memberName` (see `memberDirectory`). */
  memberRef?: (id: string) => string;
}

export interface MemberDirectory {
  /** An exact member id wins; otherwise the display name (the last member of that name). `null` when nobody matches. */
  resolveMember: (text: string) => string | null;
  /** The display name for a member id, whatever the id's case. */
  memberName: (id: string) => string;
  /** The display name when it names this member alone, else the id: a query must not point at another member. */
  memberRef: (id: string) => string;
  /** The display name of whoever a query reference (`resolveMember`) points at; the text itself when nobody. */
  memberLabel: (text: string) => string;
}

export function memberDirectory(members: Iterable<{ id: string; name: string }>): MemberDirectory {
  const list = [...members];
  const byId = new Map(list.map((m) => [m.id.toLowerCase(), m]));
  const byName = new Map<string, string[]>();
  for (const m of list) {
    const key = m.name.toLowerCase();
    byName.set(key, [...(byName.get(key) ?? []), m.id]);
  }
  const resolveMember = (text: string): string | null => {
    const key = text.toLowerCase();
    return byId.get(key)?.id ?? byName.get(key)?.at(-1) ?? null;
  };
  return {
    resolveMember,
    memberName: (id) => byId.get(id.toLowerCase())?.name ?? id,
    memberRef: (id) => {
      const m = byId.get(id.toLowerCase());
      if (!m || !m.name) return id;
      const key = m.name.toLowerCase();
      const other = byId.get(key);
      return (other !== undefined && other.id.toLowerCase() !== id.toLowerCase()) || (byName.get(key)?.length ?? 0) > 1 ? m.id : m.name;
    },
    memberLabel: (text) => {
      const id = resolveMember(text);
      return (id !== null ? byId.get(id.toLowerCase())?.name : undefined) || text;
    },
  };
}

/**
 * The v1 `TaskFilters` as a query with the same meaning as `filterTasks`: values inside one
 * filter are OR-ed, filters are AND-ed, assignee `""` is `assigned to: none` and
 * `blocked: false` is `!status: blocked`.
 */
export function filtersToQuery(f: TaskFilters, opts: FiltersToQueryOptions = {}): string {
  const groups: QueryNode[] = [];
  if (f.priority?.length) groups.push(anyOf(f.priority.map((p) => termNode({ type: "priority", level: (LEVELS.indexOf(asPriority(p)) + 1) as 1 | 2 | 3 | 4 }))));
  if (f.due?.length) groups.push(anyOf(f.due.map((bucket) => termNode({ type: "due", bucket }))));
  if (f.labels?.length) groups.push(anyOf(f.labels.map((l) => termNode({ type: "label", name: l }))));
  if (f.assignees?.length) {
    const who = (id: string): AssigneeWho => (id === "" ? { kind: "none" } : opts.me && id === opts.me ? { kind: "me" } : { kind: "member", name: opts.memberRef?.(id) ?? opts.memberName?.(id) ?? id });
    groups.push(anyOf(f.assignees.map((id) => termNode({ type: "assignee", who: who(id) }))));
  }
  if (f.hasDeadline !== undefined) groups.push(termNode({ type: "deadline", has: f.hasDeadline }));
  if (f.blocked !== undefined) {
    const blocked = termNode({ type: "status", status: "blocked" });
    groups.push(f.blocked ? blocked : { kind: "not", arg: blocked });
  }
  return printQuery(groups.length === 0 ? MATCH_ALL : groups.length === 1 ? groups[0] : { kind: "and", args: groups });
}

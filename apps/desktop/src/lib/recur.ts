/**
 * RRULE subset used by task-model-v2: FREQ ∈ DAILY/WEEKLY/MONTHLY/YEARLY, INTERVAL,
 * BYDAY (weekly), BYMONTH (yearly), and BYMONTHDAY (monthly or yearly with BYMONTH).
 */

export type Freq = "DAILY" | "WEEKLY" | "MONTHLY" | "YEARLY";
export type Weekday = "MO" | "TU" | "WE" | "TH" | "FR" | "SA" | "SU";

export const WEEKDAYS: readonly Weekday[] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];
const WEEKDAY_SHORT: Record<Weekday, string> = { MO: "Mon", TU: "Tue", WE: "Wed", TH: "Thu", FR: "Fri", SA: "Sat", SU: "Sun" };
/** JS getDay() (0 = Sunday) → RRULE weekday. */
const JS_DAY: readonly Weekday[] = ["SU", "MO", "TU", "WE", "TH", "FR", "SA"];

export interface RRule {
  freq: Freq;
  interval: number;
  byday?: Weekday[];
  bymonthdays?: number[];
  bymonth?: number[];
}

export function parseRRule(s: string | null | undefined): RRule | null {
  if (!s) return null;
  const parts = new Map<string, string>();
  for (const seg of s.trim().replace(/^RRULE\s*:/i, "").split(";")) {
    if (!seg.trim()) continue;
    const match = /^\s*([^=]+?)\s*=\s*([^=]+?)\s*$/.exec(seg);
    if (!match) return null;
    const key = match[1].toUpperCase();
    if (!["FREQ", "INTERVAL", "BYDAY", "BYMONTH", "BYMONTHDAY"].includes(key) || parts.has(key)) return null;
    parts.set(key, match[2].toUpperCase());
  }
  const freq = parts.get("FREQ") as Freq | undefined;
  if (!freq || !["DAILY", "WEEKLY", "MONTHLY", "YEARLY"].includes(freq)) return null;
  const rawInterval = parts.get("INTERVAL") ?? "1";
  if (!/^\+?\d+$/.test(rawInterval)) return null;
  const interval = Number(rawInterval);
  if (interval < 1 || interval > 1000) return null;
  const rule: RRule = { freq, interval };
  const byday = parts.get("BYDAY");
  if (byday !== undefined) {
    const days = byday.split(",").map((d) => d.trim());
    if (freq !== "WEEKLY" || days.some((d) => !(WEEKDAYS as readonly string[]).includes(d))) return null;
    rule.byday = sortWeekdays(days as Weekday[]);
  }
  const parseList = (raw: string, min: number, max: number): number[] | null => {
    const tokens = raw.split(",").map((v) => v.trim());
    if (tokens.some((v) => !/^[+-]?\d+$/.test(v))) return null;
    const values = tokens.map(Number);
    return values.some((n) => n < min || n > max || n === 0) ? null : [...new Set(values)];
  };
  const months = parts.get("BYMONTH");
  if (months !== undefined) {
    const values = parseList(months, 1, 12);
    if (freq !== "YEARLY" || !values) return null;
    rule.bymonth = values.sort((a, b) => a - b);
  }
  const monthdays = parts.get("BYMONTHDAY");
  if (monthdays !== undefined) {
    const values = parseList(monthdays, -31, 31);
    if (!values || (freq !== "MONTHLY" && (freq !== "YEARLY" || !rule.bymonth))) return null;
    rule.bymonthdays = values;
  }
  return rule;
}

export function sortWeekdays(days: Weekday[]): Weekday[] {
  return [...new Set(days)].sort((a, b) => WEEKDAYS.indexOf(a) - WEEKDAYS.indexOf(b));
}

export function formatRRule(r: RRule): string {
  const out = [`FREQ=${r.freq}`];
  if (r.interval > 1) out.push(`INTERVAL=${r.interval}`);
  if (r.freq === "WEEKLY" && r.byday?.length) out.push(`BYDAY=${sortWeekdays(r.byday).join(",")}`);
  if (r.freq === "YEARLY" && r.bymonth?.length) out.push(`BYMONTH=${r.bymonth.join(",")}`);
  const days = r.bymonthdays;
  if ((r.freq === "MONTHLY" || (r.freq === "YEARLY" && r.bymonth?.length)) && days?.length) out.push(`BYMONTHDAY=${days.join(",")}`);
  return out.join(";");
}

function ordinal(n: number): string {
  const s = n % 100 >= 11 && n % 100 <= 13 ? "th" : (["th", "st", "nd", "rd"][n % 10] ?? "th");
  return `${n}${s}`;
}

const UNIT: Record<Freq, string> = { DAILY: "day", WEEKLY: "week", MONTHLY: "month", YEARLY: "year" };

/** Human label: "Every weekday", "Every Mon, Wed", "Every 2 weeks", "Every month on the 1st". */
export function describeRecur(s: string | null | undefined, from?: "due" | "completion" | null): string {
  const r = parseRRule(s);
  if (!r) return s ? `Repeats (${s})${from === "completion" ? " after completion" : ""}` : "";
  let base: string;
  const unit = UNIT[r.freq];
  const every = r.interval > 1 ? `Every ${r.interval} ${unit}s` : `Every ${unit}`;
  if (r.freq === "WEEKLY" && r.byday?.length) {
    const key = r.byday.join(",");
    const days =
      key === "MO,TU,WE,TH,FR" ? "weekday" : key === "SA,SU" ? "weekend day" : r.byday.map((d) => WEEKDAY_SHORT[d]).join(", ");
    base = r.interval > 1 ? `${every} on ${days}` : `Every ${days}`;
  } else if ((r.freq === "MONTHLY" || r.freq === "YEARLY") && (r.bymonthdays?.length || r.bymonth?.length)) {
    const months = r.bymonth?.map((m) => ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"][m - 1]).join(", ");
    const days = r.bymonthdays?.map((n) => n === -1 ? "last day" : n < 0 ? `${ordinal(-n)} last day` : ordinal(n)).join(", ");
    base = `${every}${months ? ` in ${months}` : ""}${days ? ` on the ${days}` : ""}`;
  } else if (r.freq === "DAILY" && r.interval === 1) {
    base = "Every day";
  } else {
    base = every;
  }
  return from === "completion" ? `${base} after completion` : base;
}

function addDays(d: Date, n: number): Date {
  const x = new Date(d.getFullYear(), d.getMonth(), d.getDate(), d.getHours(), d.getMinutes());
  x.setDate(x.getDate() + n);
  return x;
}

function daysInMonth(y: number, m: number): number {
  return new Date(y, m + 1, 0).getDate();
}

/**
 * First occurrence on or after `from` (date part only; time is preserved from `from`).
 * Used to seed `due` when quick-add has a recurrence but no explicit date.
 */
export function firstOccurrence(rule: RRule, from: Date): Date {
  const start = new Date(from.getFullYear(), from.getMonth(), from.getDate(), from.getHours(), from.getMinutes());
  if (rule.freq === "WEEKLY" && rule.byday?.length) {
    for (let i = 0; i < 7; i++) {
      const d = addDays(start, i);
      if (rule.byday.includes(JS_DAY[d.getDay()])) return d;
    }
  }
  const monthDay = rule.bymonthdays?.[0];
  if (rule.freq === "MONTHLY" && rule.bymonthdays?.length === 1 && monthDay && monthDay > 0) {
    let y = start.getFullYear();
    let m = start.getMonth();
    for (let i = 0; i < 24; i++) {
      const day = Math.min(monthDay, daysInMonth(y, m));
      const d = new Date(y, m, day, start.getHours(), start.getMinutes());
      if (d >= new Date(start.getFullYear(), start.getMonth(), start.getDate())) return d;
      m += 1;
      if (m > 11) {
        m = 0;
        y += 1;
      }
    }
  }
  return start;
}

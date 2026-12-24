import type { FieldValue, Row } from "./registry-core";
import { indicatorOf } from "./push-notify";

export type Which = "all" | "pinned" | "asking";

export interface LiveActivityTarget {
  id: string;
  device: string;
  token: string;
  environment: "production" | "sandbox";
  chatId?: string;
  which: Which;
  alert: boolean;
  endAfter: number;
  pinned: string[];
}

export interface ActivityRow {
  id: string;
  title: string;
  project: string;
  branch?: string;
  state: "working" | "asking" | "done" | "failed";
  since?: number;
  step?: string;
  agent?: string;
  took?: number;
}

export interface ContentState {
  rows: ActivityRow[];
  running: number;
  asking: number;
  failed?: number;
}

const MAX_ROWS = 5;

const str = (v: FieldValue | undefined): string | undefined => (typeof v === "string" ? v : undefined);
const num = (v: FieldValue | undefined): number | undefined => (typeof v === "number" ? v : undefined);

/** By bytes as well as letters: APNs drops a payload over 4 KB. */
const clip = (text: string, letters: number): string => {
  let out = "";
  let bytes = 0;
  for (const letter of [...text].slice(0, letters)) {
    bytes += new TextEncoder().encode(letter).length;
    if (bytes > letters * 2) break;
    out += letter;
  }
  return out;
};

export const stepOf = (preview: string | undefined): string | undefined => {
  const line = preview
    ?.split(/\r?\n/)
    .map((l) => l.trim())
    .find((l) => l !== "");
  return line === undefined ? undefined : clip(line, 80);
};

const agentOf = (chat: Row): string | undefined => {
  const config = chat.fields.config;
  return typeof config === "object" && config !== null && !Array.isArray(config) ? str(config.harness) : undefined;
};

const projectName = (space: Row | undefined, device: Row | undefined): string => {
  const name = str(space?.fields.name);
  if (name) return name;
  const path = str(space?.fields.path);
  if (path) return path.split("/").filter((p) => p !== "").pop() ?? path;
  return str(device?.fields.name) ?? "";
};

export const liveRows = (
  sessions: Row[],
  chat: (id: string) => Row | undefined,
  space: (id: string) => Row | undefined,
  device: (id: string) => Row | undefined,
  now: number
): ActivityRow[] => {
  const out: ActivityRow[] = [];
  for (const session of sessions) {
    if (session.deleted) continue;
    const indicator = indicatorOf(session.fields, now);
    if (indicator !== "working" && indicator !== "awaiting") continue;
    const c = chat(session.id);
    if (c === undefined || c.deleted || c.fields.archived === true) continue;
    if (str(c.fields.parentChatId) !== undefined || str(c.fields.sidechatSourceChatId) !== undefined) continue;
    const spaceId = str(c.fields.spaceId);
    const deviceId = str(c.fields.deviceId);
    const startedAt = num(session.fields.startedAt);
    const branch = str(c.fields.branch);
    const title = clip(str(c.fields.title)?.trim() || "New session", 80);
    const step = stepOf(str(c.fields.lastMessagePreview));
    const agent = agentOf(c);
    out.push({
      id: session.id,
      title,
      project: clip(projectName(spaceId ? space(spaceId) : undefined, deviceId ? device(deviceId) : undefined), 40),
      ...(branch ? { branch: clip(branch, 40) } : {}),
      state: indicator === "awaiting" ? "asking" : "working",
      ...(startedAt !== undefined ? { since: startedAt / 1000 } : {}),
      ...(step && step !== title ? { step } : {}),
      ...(agent ? { agent } : {})
    });
  }
  return out.sort((a, b) =>
    a.state !== b.state ? (a.state === "asking" ? -1 : 1) : (a.since ?? 0) - (b.since ?? 0) || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0)
  );
};

/** The rows of the last card whose run has failed since, for as long as the phone keeps a finished run. */
export const failedRows = (
  last: ContentState | null,
  live: ActivityRow[],
  session: (id: string) => Row | undefined,
  now: number,
  endAfter: number
): ActivityRow[] =>
  (last?.rows ?? []).flatMap(({ since, step: _step, ...row }) => {
    const s = session(row.id);
    if (s === undefined || s.deleted || live.some((r) => r.id === row.id) || indicatorOf(s.fields, now) !== "errored") return [];
    const at = num(s.fields.updatedAt) ?? 0;
    if (now - at > endAfter * 1000) return [];
    const took = row.took ?? (row.state === "working" && since !== undefined ? Math.max(0, at / 1000 - since) : undefined);
    return [{ ...row, state: "failed" as const, ...(took !== undefined ? { took } : {}) }];
  });

export const contentFor = (
  target: Pick<LiveActivityTarget, "chatId" | "which" | "pinned">,
  rows: ActivityRow[],
  failed: ActivityRow[] = []
): ContentState | null => {
  let shown = rows;
  if (target.which === "pinned") shown = shown.filter((r) => target.pinned.includes(r.id));
  if (target.which === "asking") shown = shown.filter((r) => r.state === "asking");
  if (target.chatId !== undefined) {
    const row = shown.find((r) => r.id === target.chatId);
    if (row === undefined) return null;
    return { rows: [row], running: row.state === "working" ? 1 : 0, asking: row.state === "asking" ? 1 : 0 };
  }
  if (shown.length === 0) return null;
  const asking = shown.filter((r) => r.state === "asking");
  const working = shown.filter((r) => r.state === "working");
  const broken = target.which === "asking" ? [] : failed;
  return {
    rows: [...asking, ...broken, ...working].slice(0, MAX_ROWS),
    running: working.length,
    asking: asking.length,
    ...(broken.length > 0 ? { failed: broken.length } : {})
  };
};

export const finalState = (last: ContentState | null, failed: ActivityRow[] = [], now?: number): ContentState => ({
  rows: (last?.rows ?? []).map(({ since, ...row }) => {
    const broken = failed.find((r) => r.id === row.id);
    if (broken) return broken;
    const took = row.state === "working" && since !== undefined && now !== undefined ? { took: Math.max(0, now / 1000 - since) } : {};
    return { ...row, ...took, state: "done" as const };
  }),
  running: 0,
  asking: 0,
  ...(failed.length > 0 ? { failed: failed.length } : {})
});

export const newlyAsking = (prev: ContentState | null, next: ContentState): ActivityRow[] => {
  const before = new Set((prev?.rows ?? []).filter((r) => r.state === "asking").map((r) => r.id));
  return next.rows.filter((r) => r.state === "asking" && !before.has(r.id));
};

export const liveActivityPayload = (
  event: "update" | "end",
  state: ContentState,
  timestamp: number,
  options: { alert?: { title: string; body: string }; dismissalDate?: number } = {}
) => ({
  aps: {
    timestamp,
    event,
    "content-state": state,
    ...(options.alert ? { alert: { ...options.alert, sound: "default" } } : {}),
    ...(options.dismissalDate !== undefined ? { "dismissal-date": options.dismissalDate } : {})
  }
});

export const parseTarget = (
  id: string,
  device: string,
  body: Record<string, unknown>
): Omit<LiveActivityTarget, "token" | "environment"> => ({
  id,
  device,
  ...(typeof body.chatId === "string" && body.chatId !== "" ? { chatId: body.chatId } : {}),
  which: body.which === "pinned" || body.which === "asking" ? body.which : "all",
  alert: body.alert !== false,
  endAfter: typeof body.endAfter === "number" && body.endAfter >= 0 ? Math.min(body.endAfter, 4 * 60 * 60) : 15 * 60,
  pinned: Array.isArray(body.pinned) ? body.pinned.filter((p): p is string => typeof p === "string").slice(0, 500) : []
});

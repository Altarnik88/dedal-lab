import { createHmac, randomBytes, randomUUID, timingSafeEqual } from "node:crypto";
import { readFileSync } from "node:fs";
import { mkdir, open, readdir, readFile, rename, writeFile } from "node:fs/promises";
import path from "node:path";
import type { ServerResponse } from "node:http";
import type { URL as RequestUrl } from "node:url";
import { idemFile } from "./reservation.ts";
import { contentSha256 } from "./signature.ts";

const REASONS = ["spam", "abuse", "off_topic", "duplicate", "other"];
const STOPWORDS = ["buy-now", "casino-link"];
const MIN_FILL_MS = 3000;
const MAX_TOKEN_AGE_MS = 900_000;
const FORM_SCOPE = "moderation-form";
type CodeRange = [number, number];
type FoldFile = {
  default_ignorable: CodeRange[];
  format: CodeRange[];
  nonspacing_mark: CodeRange[];
  whitespace: CodeRange[];
  hangul_fillers: number[];
  dashes: number[];
  confusable_to_latin: { from: string; to: string; codepoint: string; name: string; renders_as: string }[];
  cases: { name: string; body: string; expect: string }[];
};

const foldFile = JSON.parse(readFileSync(new URL("../../moderation/fold-classes.json", import.meta.url), "utf8")) as FoldFile;
const earlyRanges = coalesce([
  ...foldFile.default_ignorable,
  ...foldFile.format,
  ...foldFile.hangul_fillers.map((cp): CodeRange => [cp, cp]),
]);
const markRanges = foldFile.nonspacing_mark;
const spaceRanges = foldFile.whitespace;
const dashCodes = new Set(foldFile.dashes);
const confusable = new Map(foldFile.confusable_to_latin.map((entry) => [entry.from, entry.to]));
const rateLimit = Math.max(1, Number(process.env.FIXTURE_RATE_LIMIT ?? "3"));
const captcha = process.env.FIXTURE_CAPTCHA ?? "disabled";
const submitNeed = Number(process.env.FIXTURE_SUBMIT_BARRIER ?? "0");
const decideNeed = Number(process.env.FIXTURE_DECIDE_BARRIER ?? "0");

type Item = {
  id: string;
  author: string;
  body: string;
  status: "pending" | "approved" | "rejected" | "hidden";
  revision: number;
  reason_code: string | null;
  note: string | null;
  decided_by: string | null;
};

type Effect = { status: number; body: unknown; observed?: number | null };
type Settle = (
  res: ServerResponse,
  actor: string,
  capability: string,
  resource: string,
  file: string,
  hash: string,
  effect: () => Promise<Effect>,
) => Promise<void>;

let submitChain: Promise<unknown> = Promise.resolve();
function exclusiveSubmit<T>(fn: () => Promise<T>): Promise<T> {
  const run = submitChain.then(fn, fn);
  submitChain = run.then(() => undefined, () => undefined);
  return run;
}
const itemChains = new Map<string, Promise<unknown>>();
function exclusiveItem<T>(id: string, fn: () => Promise<T>): Promise<T> {
  const previous = itemChains.get(id) ?? Promise.resolve();
  const run = previous.then(fn, fn);
  itemChains.set(id, run.then(() => undefined, () => undefined));
  return run;
}

let submitArrivals = 0;
const submitWaiters: Array<() => void> = [];
function arriveSubmit(): Promise<void> {
  if (submitNeed < 2) return Promise.resolve();
  submitArrivals += 1;
  if (submitArrivals % submitNeed === 0) {
    const pending = submitWaiters.splice(0);
    for (const wake of pending) wake();
    return Promise.resolve();
  }
  return new Promise((resolve) => submitWaiters.push(resolve));
}
let decideArrivals = 0;
const decideWaiters: Array<() => void> = [];
function arriveDecide(): Promise<void> {
  if (decideNeed < 2) return Promise.resolve();
  decideArrivals += 1;
  if (decideArrivals % decideNeed === 0) {
    const pending = decideWaiters.splice(0);
    for (const wake of pending) wake();
    return Promise.resolve();
  }
  return new Promise((resolve) => decideWaiters.push(resolve));
}

export async function routeModeration(input: {
  res: ServerResponse;
  method: string;
  url: RequestUrl;
  body: Buffer;
  actor: string;
  capability: string;
  keyId: string;
  idem: string;
  contentType: string;
  formSecret: Buffer;
  root: string;
  idemDir: string;
  audit: (actor: string, capability: string, resource: string, revision: number | null, result: string) => Promise<void>;
  settle: Settle;
  problem: (status: number, code: string, title: string, detail: string) => unknown;
  send: (res: ServerResponse, status: number, type: string, body: unknown) => void;
}): Promise<void> {
  const { res, method, url, body, actor, capability, keyId, idem, contentType, formSecret, root, idemDir, audit, settle, problem, send } = input;
  const dir = path.join(root, "moderation");
  await mkdir(dir, { recursive: true });
  const parts = url.pathname.split("/").filter(Boolean);
  const id = parts[3] ?? "";
  if (method === "GET" && url.pathname === "/v1/moderation/form-token") {
    send(res, 200, "application/json", { token: issueFormToken(formSecret) });
    return;
  }
  if (method === "GET" && url.pathname === "/v1/moderation/items") {
    const status = url.searchParams.get("status") ?? "pending";
    const items = (await listItems(dir)).filter((item) => status === "all" || item.status === status);
    send(res, 200, "application/json", { items });
    return;
  }
  if (method === "GET" && id && url.pathname.endsWith("/public")) {
    const item = await readItem(dir, id);
    if (!item || item.status !== "approved") {
      send(res, 404, "application/problem+json", problem(404, "not_visible", "Not visible", "the item is not public"));
      return;
    }
    send(res, 200, "application/json", { id: item.id, author: item.author, body: item.body, status: item.status });
    return;
  }
  if (method === "GET" && id) {
    const item = await readItem(dir, id);
    if (!item) {
      send(res, 404, "application/problem+json", problem(404, "not_found", "Not found", "moderation item does not exist"));
      return;
    }
    send(res, 200, "application/json", item);
    return;
  }
  if (method === "POST" && url.pathname === "/v1/moderation/items") {
    let early: unknown = null;
    try { early = JSON.parse(body.toString("utf8")); } catch { early = null; }
    if (containsForbiddenControl(early)) {
      await audit(actor, capability, "moderation", null, "invalid_payload");
      send(res, 422, "application/problem+json", problem(422, "invalid_payload", "Invalid payload", "control characters are not allowed"));
      return;
    }
  }
  if (!idem) {
    await audit(actor, capability, "moderation", null, "idempotency_required");
    send(res, 400, "application/problem+json", problem(400, "idempotency_required", "Idempotency key required", "Idempotency-Key is required"));
    return;
  }
  const hash = contentSha256(body);
  const reservation = idemFile(idemDir, keyId, actor, method, url.pathname, idem);
  if (method === "POST" && url.pathname === "/v1/moderation/items") {
    let parsed: unknown;
    try { parsed = JSON.parse(body.toString("utf8")); } catch { parsed = null; }
    const record = parsed && typeof parsed === "object" && !Array.isArray(parsed) ? parsed as Record<string, unknown> : null;
    await arriveSubmit();
    await settle(res, actor, capability, "moderation", reservation, hash, async () => {
      if (contentType !== "application/json" || !record) {
        await audit(actor, capability, "moderation", null, "invalid_payload");
        return { status: 422, body: problem(422, "invalid_payload", "Invalid payload", "content type must be application/json and the body an object") };
      }
      const code = signalError(record);
      if (code) {
        await audit(actor, capability, "moderation", null, code);
        return { status: 422, body: problem(422, code, "Rejected submit", "the submit signal refused the item") };
      }
      const token = verifyFormToken(formSecret, record.form_token, Date.now());
      if (!token.ok) {
        await audit(actor, capability, "moderation", null, "time_trap");
        return { status: 422, body: problem(422, "time_trap", "Time trap", "the form token is missing, forged, expired, reused, or not old enough") };
      }
      if (!await claimNonce(root, token.nonce)) {
        await audit(actor, capability, "moderation", null, "time_trap");
        return { status: 422, body: problem(422, "time_trap", "Time trap", "the form token was already used") };
      }
      return exclusiveSubmit(async () => {
      const bucket = `${actor}:${String(record.client_key)}`;
      const actorBucket = `actor-total:${actor}`;
      const quota = await readQuota(root);
      const successes = quota[bucket] ?? 0;
      const actorSuccesses = quota[actorBucket] ?? 0;
      if (successes >= rateLimit || actorSuccesses >= actorCeiling(rateLimit)) {
        await audit(actor, capability, "moderation", null, "rate_limited");
        return { status: 429, body: problem(429, "rate_limited", "Rate limited", "this actor and client key are over the submit limit") };
      }
      const item: Item = {
        id: randomUUID(),
        author: String(record.author),
        body: String(record.body),
        status: "pending",
        revision: 1,
        reason_code: null,
        note: null,
        decided_by: null,
      };
      quota[bucket] = successes + 1;
      quota[actorBucket] = actorSuccesses + 1;
      await writeQuota(root, quota);
      await writeItem(dir, item);
      await audit(actor, capability, `moderation:${item.id}`, 1, "created");
      return { status: 201, body: item };
      });
    });
    return;
  }
  if (method === "POST" && id && url.pathname.endsWith("/decide")) {
    let parsed: unknown;
    try { parsed = JSON.parse(body.toString("utf8")); } catch {
      await audit(actor, capability, `moderation:${id}`, null, "invalid_payload");
      send(res, 422, "application/problem+json", problem(422, "invalid_payload", "Invalid payload", "body was not an object"));
      return;
    }
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      await audit(actor, capability, `moderation:${id}`, null, "invalid_payload");
      send(res, 422, "application/problem+json", problem(422, "invalid_payload", "Invalid payload", "body was not an object"));
      return;
    }
    const record = parsed as Record<string, unknown>;
    if (Object.keys(record).some((key) => !["expected_revision", "action", "reason_code", "note"].includes(key))) {
      await audit(actor, capability, `moderation:${id}`, null, "invalid_payload");
      send(res, 422, "application/problem+json", problem(422, "invalid_payload", "Invalid payload", "decide has an unknown field"));
      return;
    }
    const action = String(record.action ?? "");
    const reason = String(record.reason_code ?? "");
    const expected = typeof record.expected_revision === "number" ? record.expected_revision : -1;
    if (!["approve", "reject", "hide"].includes(action)) {
      await audit(actor, capability, `moderation:${id}`, expected, "invalid_payload");
      send(res, 422, "application/problem+json", problem(422, "invalid_payload", "Invalid payload", "action is not approve, reject, or hide"));
      return;
    }
    if (!REASONS.includes(reason)) {
      await audit(actor, capability, `moderation:${id}`, expected, "unknown_reason");
      send(res, 422, "application/problem+json", problem(422, "unknown_reason", "Unknown reason", "reason_code is not in the allowlist"));
      return;
    }
    const note = record.note === undefined ? null : String(record.note);
    if (note !== null && [...note].length > 200) {
      await audit(actor, capability, `moderation:${id}`, expected, "invalid_payload");
      send(res, 422, "application/problem+json", problem(422, "invalid_payload", "Invalid payload", "note is too long"));
      return;
    }
    await arriveDecide();
    await settle(res, actor, capability, `moderation:${id}`, reservation, hash, () => exclusiveItem(id, async () => {
      const item = await readItem(dir, id);
      if (!item || item.status !== "pending" || item.revision !== expected) {
        await audit(actor, capability, `moderation:${id}`, expected, "already_decided");
        return { status: 409, body: problem(409, "already_decided", "Already decided", "the item is not pending at that revision") };
      }
      item.status = action === "approve" ? "approved" : action === "reject" ? "rejected" : "hidden";
      item.revision += 1;
      item.reason_code = reason;
      item.note = note;
      item.decided_by = actor;
      await writeItem(dir, item);
      await audit(actor, capability, `moderation:${id}`, item.revision, item.status);
      return { status: 200, body: item };
    }));
    return;
  }
  send(res, 404, "application/problem+json", problem(404, "not_found", "Not found", "moderation route does not exist"));
}

function signalError(record: Record<string, unknown>): string | null {
  if (Object.keys(record).some((key) => !["author", "body", "filled_ms", "company_website", "captcha_token", "client_key", "form_token"].includes(key))) return "invalid_payload";
  const author = typeof record.author === "string" ? record.author : "";
  const body = typeof record.body === "string" ? record.body : "";
  const clientKey = typeof record.client_key === "string" ? record.client_key : "";
  if (!authorOk(author) || body.length === 0 || [...body].length > 2000 || !clientKey.startsWith("ip-fixture-") || clientKey.length > 32) return "invalid_payload";
  if ("company_website" in record && record.company_website !== "") return "honeypot_triggered";
  const folded = foldForStopword(body);
  if (STOPWORDS.some((word) => folded.includes(foldForStopword(word)))) return "stopword_hit";
  if (captcha === "disabled") return null;
  if (captcha === "pass") {
    if (record.captcha_token === undefined) return "captcha_required";
    return record.captcha_token === "stub-pass" ? null : "captcha_failed";
  }
  return "captcha_failed";
}

function authorOk(author: string): boolean {
  return /^[a-z0-9-]{1,32}$/.test(author) && !author.includes("@") && (author.match(/\d/g)?.length ?? 0) < 8;
}

async function listItems(dir: string): Promise<Item[]> {
  const names = await readdir(dir).catch(() => []);
  const items: Item[] = [];
  for (const name of names) {
    if (!name.endsWith(".json")) continue;
    const item = await readItem(dir, name.replace(/\.json$/, ""));
    if (item) items.push(item);
  }
  items.sort((left, right) => left.id.localeCompare(right.id));
  return items;
}

async function readItem(dir: string, id: string): Promise<Item | null> {
  if (!/^[0-9a-f-]{36}$/.test(id)) return null;
  try {
    return JSON.parse(await readFile(path.join(dir, `${id}.json`), "utf8")) as Item;
  } catch {
    return null;
  }
}

async function writeItem(dir: string, item: Item): Promise<void> {
  const target = path.join(dir, `${item.id}.json`);
  const temporary = `${target}.tmp`;
  await writeFile(temporary, JSON.stringify(item));
  await rename(temporary, target);
}

async function readQuota(root: string): Promise<Record<string, number>> {
  try {
    return JSON.parse(await readFile(path.join(root, "moderation-quota.json"), "utf8")) as Record<string, number>;
  } catch {
    return {};
  }
}

async function writeQuota(root: string, quota: Record<string, number>): Promise<void> {
  const target = path.join(root, "moderation-quota.json");
  const temporary = `${target}.tmp`;
  await writeFile(temporary, JSON.stringify(quota));
  await rename(temporary, target);
}

function issueFormToken(secret: Buffer, issued = Date.now(), nonce = randomBytes(16).toString("hex")): string {
  const payload = `${FORM_SCOPE}.${issued}.${nonce}`;
  const mac = createHmac("sha256", secret).update(payload).digest("hex");
  return `${payload}.${mac}`;
}

function verifyFormToken(secret: Buffer, token: unknown, now: number): { ok: true; nonce: string } | { ok: false } {
  if (typeof token !== "string") return { ok: false };
  const macAt = token.lastIndexOf(".");
  if (macAt <= 0) return { ok: false };
  const payload = token.slice(0, macAt);
  const mac = token.slice(macAt + 1);
  const parts = payload.split(".");
  if (parts.length !== 3) return { ok: false };
  const [scope, issuedRaw, nonce] = parts;
  if (scope !== FORM_SCOPE || !/^[0-9]+$/.test(issuedRaw ?? "") || !/^[0-9a-f]{32}$/.test(nonce ?? "") || !/^[0-9a-f]{64}$/.test(mac)) return { ok: false };
  const expected = createHmac("sha256", secret).update(payload).digest("hex");
  if (expected.length !== mac.length || !timingSafeEqual(Buffer.from(expected), Buffer.from(mac))) return { ok: false };
  const issued = Number(issuedRaw);
  const elapsed = now - issued;
  if (!Number.isSafeInteger(issued) || elapsed < MIN_FILL_MS || elapsed > MAX_TOKEN_AGE_MS) return { ok: false };
  return { ok: true, nonce: nonce ?? "" };
}

function actorCeiling(rateLimit: number): number {
  return Math.max(rateLimit, rateLimit * 4);
}

export function foldForStopword(body: string): string {
  let stripped = "";
  for (const ch of body.normalize("NFKC")) {
    const cp = ch.codePointAt(0) ?? 0;
    if (!inRanges(earlyRanges, cp)) stripped += ch;
  }
  let folded = "";
  for (const ch of stripped.normalize("NFKD")) {
    const cp = ch.codePointAt(0) ?? 0;
    if (inRanges(earlyRanges, cp) || inRanges(markRanges, cp) || inRanges(spaceRanges, cp) || dashCodes.has(cp)) continue;
    const direct = confusable.get(ch);
    if (direct !== undefined) {
      folded += direct;
      continue;
    }
    const lower = ch.toLowerCase();
    folded += confusable.get(lower) ?? lower;
  }
  return folded;
}

export function containsForbiddenControl(value: unknown): boolean {
  if (typeof value === "string") {
    for (const ch of value) {
      const cp = ch.codePointAt(0) ?? 0;
      if (cp === 0x7f || (cp < 0x20 && cp !== 0x09 && cp !== 0x0a && cp !== 0x0d)) return true;
    }
    return false;
  }
  if (Array.isArray(value)) return value.some((item) => containsForbiddenControl(item));
  if (value !== null && typeof value === "object") return Object.values(value).some((item) => containsForbiddenControl(item));
  return false;
}

function coalesce(ranges: CodeRange[]): CodeRange[] {
  const sorted = [...ranges].sort((left, right) => left[0] - right[0]);
  const out: CodeRange[] = [];
  for (const range of sorted) {
    const last = out.at(-1);
    if (last && range[0] <= last[1] + 1) last[1] = Math.max(last[1], range[1]);
    else out.push([range[0], range[1]]);
  }
  return out;
}

function inRanges(ranges: CodeRange[], cp: number): boolean {
  let lo = 0;
  let hi = ranges.length - 1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    const [start, end] = ranges[mid] ?? [0, 0];
    if (cp < start) hi = mid - 1;
    else if (cp > end) lo = mid + 1;
    else return true;
  }
  return false;
}

async function claimNonce(root: string, nonce: string): Promise<boolean> {
  if (!/^[0-9a-f]{32}$/.test(nonce)) return false;
  const dir = path.join(root, "moderation-nonces");
  await mkdir(dir, { recursive: true });
  try {
    const handle = await open(path.join(dir, nonce), "wx");
    await handle.close();
    return true;
  } catch (error) {
    if (error && typeof error === "object" && "code" in error && error.code === "EEXIST") return false;
    throw error;
  }
}



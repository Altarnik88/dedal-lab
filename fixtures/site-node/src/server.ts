import { createServer, type IncomingMessage, type ServerResponse } from "node:http";
import { mkdir, readFile, readdir, writeFile, appendFile, open, rename } from "node:fs/promises";
import { writeSync } from "node:fs";
import { createHash } from "node:crypto";
import path from "node:path";
import { randomUUID } from "node:crypto";
import { Ajv } from "ajv";
import { contentSha256, verify, type SignInput } from "./signature.ts";
import { abortReservation, complete, idemFile, reserve } from "./reservation.ts";
import { claimSlug, releaseSlug } from "./slug-lock.ts";
import { archiveMedia, ensureMedia, listDerivatives, listMedia, readDerivative, readMedia, withMediaLocks, writeDerivative, writeMedia, type DerivativeMeta, type MediaMeta } from "./media-store.ts";
import { DOCUMENT_CSP, validateDocument } from "./document.ts";
import { routeModeration } from "./moderation.ts";
import { acceptDocument, projectDocument } from "./document-v2.ts";

interface Key {
  id: string;
  secret: Buffer;
  notBefore: number;
  notAfter: number;
}

interface PageFile {
  id: string;
  slug: string;
  title: string;
  body: string;
  summary?: string;
  status: "draft" | "published" | "archived";
  revision: number;
  bodyFormat?: "markdown_lite" | "document_v1" | "document_v2";
  document?: unknown;
  publishedDocument?: unknown;
}

const root = process.env.FIXTURE_ROOT ?? "";
const protocol = process.env.FIXTURE_PROTOCOL ?? "1.0.0";
const keys = loadKeys(process.env.FIXTURE_KEYS ?? "[]");
const policy = JSON.parse(process.env.FIXTURE_POLICY ?? "{\"actors\":{}}") as { actors: Record<string, string[]> };
const pageSchema = protocol.startsWith("1.0") ? "1.0.0" : protocolMinor(protocol) >= 4 ? "1.4.0" : "1.1.0";
const schema = JSON.parse(
  await readFile(new URL(`../../../protocol/schema/page-write-${pageSchema}.json`, import.meta.url), "utf8"),
) as object;
const ajv = new Ajv({ allErrors: true, strict: false });
const validateWrite = ajv.compile(schema);

const pageChains = new Map<string, Promise<unknown>>();
function exclusivePage<T>(pageId: string, fn: () => Promise<T>): Promise<T> {
  const previous = pageChains.get(pageId) ?? Promise.resolve();
  const run = previous.then(fn, fn);
  pageChains.set(pageId, run.then(() => undefined, () => undefined));
  return run;
}
let pageRaceArrivals = 0;
const pageRaceWaiters: Array<() => void> = [];
const pageRaceEnabled = process.env.FIXTURE_PAGE_RACE === "1";
function arrivePageRace(): Promise<void> {
  if (!pageRaceEnabled) return Promise.resolve();
  pageRaceArrivals += 1;
  if (pageRaceArrivals % 2 === 0) {
    const pending = pageRaceWaiters.splice(0);
    for (const wake of pending) wake();
    return Promise.resolve();
  }
  return new Promise((resolve) => {
    pageRaceWaiters.push(resolve);
  });
}

let authority = "";
const failReserve = { left: Number(process.env.FIXTURE_FAIL_RESERVE ?? "0") };
let slugFaults = Number(process.env.FIXTURE_FAIL_AFTER_SLUG ?? "0");

function takeSlugFault(): boolean {
  if (slugFaults <= 0) return false;
  slugFaults -= 1;
  return true;
}

function loadKeys(raw: string): Key[] {
  const parsed = JSON.parse(raw) as Array<{ id: string; secret_hex: string; not_before: number; not_after: number }>;
  return parsed.map((key) => ({
    id: key.id,
    secret: Buffer.from(key.secret_hex, "hex"),
    notBefore: key.not_before,
    notAfter: key.not_after,
  }));
}

const contentDir = path.join(root, "content");
const idemDir = path.join(root, "idempotency");
const nonceDir = path.join(root, "nonces");
const slugDir = path.join(root, "slugs");
const auditPath = path.join(root, "audit.ndjson");
await mkdir(contentDir, { recursive: true });
await mkdir(idemDir, { recursive: true });
await mkdir(nonceDir, { recursive: true });
await mkdir(slugDir, { recursive: true });
await ensureMedia(root);

const publishBarrierSize = Number(process.env.FIXTURE_PUBLISH_BARRIER ?? "0");
const mediaBarrierSize = Number(process.env.FIXTURE_MEDIA_BARRIER ?? "0");
let mediaArchives = 0;
let mediaSawGet = false;
let mediaSawList = false;
const mediaWaiters: Array<() => void> = [];

function mediaHold(kind: "archive" | "get" | "list"): Promise<void> {
  if (mediaBarrierSize < 2) return Promise.resolve();
  if (kind === "archive") mediaArchives += 1;
  if (kind === "get") mediaSawGet = true;
  if (kind === "list") mediaSawList = true;
  const ready = mediaArchives >= mediaBarrierSize && mediaSawGet && mediaSawList;
  if (ready) {
    const pending = mediaWaiters.splice(0);
    for (const wake of pending) wake();
    return Promise.resolve();
  }
  if (kind !== "archive") return Promise.resolve();
  return new Promise((resolve) => {
    mediaWaiters.push(resolve);
  });
}

const raceEnabled = process.env.FIXTURE_RACE_BARRIER === "1";
let sawDerive = false;
let sawArchiveRace = false;
const raceWaiters: Array<() => void> = [];

function raceHold(kind: "derive" | "archive"): Promise<void> {
  if (!raceEnabled) return Promise.resolve();
  if (kind === "derive") sawDerive = true;
  else sawArchiveRace = true;
  if (sawDerive && sawArchiveRace) {
    const pending = raceWaiters.splice(0);
    for (const wake of pending) wake();
    return Promise.resolve();
  }
  return new Promise((resolve) => {
    raceWaiters.push(resolve);
  });
}
let publishArrivals = 0;
const publishWaiters: Array<() => void> = [];
function arrivePublish(): Promise<void> {
  if (publishBarrierSize < 2) return Promise.resolve();
  publishArrivals += 1;
  if (publishArrivals >= publishBarrierSize) {
    const pending = publishWaiters.splice(0);
    for (const wake of pending) wake();
    return Promise.resolve();
  }
  return new Promise((resolve) => {
    publishWaiters.push(resolve);
  });
}

const server = createServer((req, res) => {
  void handle(req, res).catch((error: unknown) => {
    if (res.headersSent) return;
    const code = (error as { code?: string }).code;
    if (code === "TOO_LARGE") {
      send(res, 413, "application/problem+json", problem(413, "too_large", "Too large", "body exceeds 65536 bytes"));
      return;
    }
    send(res, 500, "application/problem+json", problem(500, "storage", "Storage", "fixture failed"));
  });
});
server.listen(Number(process.env.PORT ?? 0), "127.0.0.1", () => {
  const address = server.address();
  if (address && typeof address === "object") {
    authority = `http://127.0.0.1:${address.port}`;
    writeSync(1, `ua-fixture-listen 127.0.0.1:${address.port}\n`);
  }
});

async function routeMedia(
  req: IncomingMessage,
  res: ServerResponse,
  method: string,
  pathAndQuery: string,
  body: Buffer,
): Promise<void> {
  const url = new URL(pathAndQuery, "http://127.0.0.1");
  const idemHeader = header(req.headers, "idempotency-key") ?? "";
  const capability = method === "GET"
    ? "media.read"
    : url.pathname.endsWith("/archive")
      ? "media.archive"
      : url.pathname.endsWith("/derivatives")
        ? "media.derive"
        : "media.upload";
  const auth = await authenticate(method, pathAndQuery, body, req.headers, idemHeader);
  if (!auth.ok) {
    await audit(auth.actor, capability, "media", null, auth.result);
    send(res, auth.status, "application/problem+json", problem(auth.status, auth.code, auth.title, auth.detail));
    return;
  }
  if (auth.capability !== capability || !policy.actors[auth.actor]?.includes(capability)) {
    await audit(auth.actor, capability, "media", null, "forbidden");
    send(res, 403, "application/problem+json", problem(403, "forbidden", "Forbidden", "actor capability policy denied the operation"));
    return;
  }
  if (method === "GET" && url.pathname === "/v1/media") {
    await mediaHold("list");
    const media = (await listMedia(root)).map(publicMeta);
    send(res, 200, "application/json", { media });
    return;
  }
  const id = url.pathname.split("/")[3] ?? "";
  if (method === "GET" && id && !url.pathname.endsWith("/archive") && !url.pathname.includes("/derivatives")) {
    await mediaHold("get");
    const found = await readMedia(root, id);
    if (!found) {
      send(res, 404, "application/problem+json", problem(404, "not_found", "Not found", "media does not exist"));
      return;
    }
    const ext = found.meta.mime === "image/png" ? "png" : found.meta.mime === "image/webp" ? "webp" : "jpg";
    const raw = found.bytes;
    res.writeHead(200, {
      "content-type": found.meta.mime,
      "content-length": raw.length,
      "x-content-type-options": "nosniff",
      "content-disposition": `inline; filename="${found.meta.id}.${ext}"`,
    });
    res.end(raw);
    return;
  }
  if (protocolMinor(protocol) >= 3 && url.pathname.endsWith("/derivatives") && method === "GET") {
    const derivatives = await listDerivatives(root, id);
    send(res, 200, "application/json", { derivatives: derivatives.map(publicDerivative) });
    return;
  }
  if (protocolMinor(protocol) >= 3 && url.pathname.includes("/derivatives/") && method === "GET") {
    const preset = url.pathname.split("/").at(-1) ?? "";
    const crop = cropQuery(url);
    const found = await readDerivative(root, id, preset, crop);
    if (!found) {
      send(res, 404, "application/problem+json", problem(404, "not_found", "Not found", "derivative does not exist"));
      return;
    }
    const ext = found.meta.mime === "image/png" ? "png" : found.meta.mime === "image/webp" ? "webp" : "jpg";
    res.writeHead(200, {
      "content-type": found.meta.mime,
      "content-length": found.bytes.length,
      "x-content-type-options": "nosniff",
      "content-disposition": `inline; filename="${preset}.${ext}"`,
    });
    res.end(found.bytes);
    return;
  }
  if (!idemHeader) {
    send(res, 400, "application/problem+json", problem(400, "idempotency_required", "Idempotency key required", "Idempotency-Key is required"));
    return;
  }
  const hash = contentSha256(body);
  const reservation = idemFile(idemDir, auth.keyId, auth.actor, method, url.pathname, idemHeader);
  if (method === "POST" && url.pathname === "/v1/media") {
    await settle(res, auth.actor, capability, "media", reservation, hash, async () => {
      const sha = url.searchParams.get("sha") ?? "";
      const width = Number(url.searchParams.get("w"));
      const height = Number(url.searchParams.get("h"));
      const mime = header(req.headers, "content-type") ?? "";
      if (sha !== hash) {
        return { status: 400, body: problem(400, "sha_mismatch", "SHA mismatch", "declared sha does not match the body") };
      }
      if (!["image/jpeg", "image/png", "image/webp", "image/gif"].includes(mime) || !Number.isInteger(width) || !Number.isInteger(height) || width < 1 || height < 1) {
        return { status: 415, body: problem(415, "unsupported_type", "Unsupported type", "media content type is not a sanitized image") };
      }
      const meta: MediaMeta = {
        id: randomUUID(),
        sha256: sha,
        mime,
        width,
        height,
        byteLength: body.length,
        status: "stored",
      };
      await writeMedia(root, meta, body);
      await audit(auth.actor, capability, `media:${sha}`, 1, "created");
      return { status: 201, body: publicMeta(meta) };
    });
    return;
  }
  if (method === "POST" && url.pathname.endsWith("/archive")) {
    await settle(res, auth.actor, capability, `media:${id}`, reservation, hash, async () => {
      await mediaHold("archive");
      await raceHold("archive");
      const meta = await archiveMedia(root, id);
      if (meta === "in_use") {
        return { status: 409, body: problem(409, "media_in_use", "Media in use", "a draft or published document still references this media") };
      }
      if (!meta) {
        return { status: 404, body: problem(404, "not_found", "Not found", "media does not exist") };
      }
      await audit(auth.actor, capability, `media:${id}`, null, "archived");
      return { status: 200, body: { id: meta.id, status: "archived" } };
    });
    return;
  }
  if (protocolMinor(protocol) >= 3 && method === "POST" && url.pathname.endsWith("/derivatives")) {
    if (!idemHeader) {
      send(res, 400, "application/problem+json", problem(400, "idempotency_required", "Idempotency key required", "Idempotency-Key is required"));
      return;
    }
    await settle(res, auth.actor, capability === "media.derive" ? capability : "media.derive", `media:${id}`, reservation, hash, async () => {
      await raceHold("derive");
      const preset = url.searchParams.get("preset") ?? "";
      const crop = requiredCrop(url);
      if (!["thumb", "content", "full"].includes(preset) || !crop) {
        return { status: 422, body: problem(422, preset ? "invalid_crop" : "unknown_preset", "Rejected derivative", "preset or crop was rejected") };
      }
      const mime = header(req.headers, "content-type") ?? "";
      if (!["image/jpeg", "image/png", "image/webp"].includes(mime)) {
        return { status: 415, body: problem(415, "unsupported_type", "Unsupported type", "derivative content type is not an image") };
      }
      const meta: DerivativeMeta = {
        id: randomUUID(),
        mediaId: id,
        preset,
        ...crop,
        sha256: hash,
        mime,
        width: Number(url.searchParams.get("w") ?? "0"),
        height: Number(url.searchParams.get("h") ?? "0"),
      };
      const outcome = await writeDerivative(root, meta, body);
      if (outcome === "missing") return { status: 404, body: problem(404, "not_found", "Not found", "media does not exist") };
      if (outcome === "archived") return { status: 409, body: problem(409, "media_archived", "Media archived", "an archived master is not derived") };
      if (outcome === "exists") return { status: 409, body: problem(409, "derivative_exists", "Derivative exists", "this preset and crop already exist") };
      await audit(auth.actor, "media.derive", `derivative:${meta.id}`, 1, "created");
      return { status: 201, body: publicDerivative(meta) };
    });
    return;
  }
  send(res, 404, "application/problem+json", problem(404, "not_found", "Not found", "media route does not exist"));
}

function cropQuery(url: URL): { cx: number; cy: number; cw: number; ch: number } {
  return {
    cx: Number(url.searchParams.get("cx") ?? "0"),
    cy: Number(url.searchParams.get("cy") ?? "0"),
    cw: Number(url.searchParams.get("cw") ?? "1000000"),
    ch: Number(url.searchParams.get("ch") ?? "1000000"),
  };
}

function requiredCrop(url: URL): { cx: number; cy: number; cw: number; ch: number } | null {
  const cx = Number(url.searchParams.get("cx"));
  const cy = Number(url.searchParams.get("cy"));
  const cw = Number(url.searchParams.get("cw"));
  const ch = Number(url.searchParams.get("ch"));
  if (![cx, cy, cw, ch].every(Number.isInteger)) return null;
  if (cw <= 0 || ch <= 0 || cx < 0 || cy < 0 || cx + cw > 1_000_000 || cy + ch > 1_000_000) return null;
  return { cx, cy, cw, ch };
}

function publicDerivative(meta: DerivativeMeta): Record<string, unknown> {
  return {
    id: meta.id,
    media_id: meta.mediaId,
    preset: meta.preset,
    cx: meta.cx,
    cy: meta.cy,
    cw: meta.cw,
    ch: meta.ch,
    sha256: meta.sha256,
    mime: meta.mime,
    width: meta.width,
    height: meta.height,
  };
}

function publicMeta(meta: MediaMeta): Record<string, unknown> {
  return {
    id: meta.id,
    sha256: meta.sha256,
    mime: meta.mime,
    width: meta.width,
    height: meta.height,
    byte_length: meta.byteLength,
    status: meta.status,
  };
}

async function handle(req: IncomingMessage, res: ServerResponse): Promise<void> {
  const url = new URL(req.url ?? "/", "http://127.0.0.1");
  const method = (req.method ?? "GET").toUpperCase();
  const pathAndQuery = `${url.pathname}${url.search}`;
  const bodyLimit = url.pathname.startsWith("/v1/media") ? 10 * 1024 * 1024 + 1 : 65536;
  const body = Buffer.from(await readBody(req, bodyLimit));
  if (method === "GET" && url.pathname === "/.well-known/admin-adapter") {
    send(res, 200, "application/json", manifest(url.searchParams.get("ua-protocol")));
    return;
  }
  const idemHeader = header(req.headers, "idempotency-key") ?? "";
  if (protocolMinor(protocol) >= 2 && (url.pathname === "/v1/media" || url.pathname.startsWith("/v1/media/"))) {
    await routeMedia(req, res, method, pathAndQuery, body);
    return;
  }
  const auth = await authenticate(method, pathAndQuery, body, req.headers, idemHeader);
  const early = method === "GET" ? null : parseJson(body);
  const wantsDocument = early?.ok === true && isRecord(early.value) && "document" in early.value && !url.pathname.endsWith("/publish") && !url.pathname.endsWith("/archive");
  const capability = wantsDocument ? "page.document" : requiredCapability(url.pathname, method);
  if (url.pathname.startsWith("/v1/moderation")) {
    if (!auth.ok) {
      await audit(auth.actor, capability, "moderation", null, auth.result);
      send(res, auth.status, "application/problem+json", problem(auth.status, auth.code, auth.title, auth.detail));
      return;
    }
    if (protocolMinor(protocol) < 5) {
      await audit(auth.actor, capability, "moderation", null, "incompatible_adapter");
      send(res, 409, "application/problem+json", problem(409, "incompatible_adapter", "Adapter incompatible", "this adapter does not serve moderation"));
      return;
    }
    if (auth.capability !== capability || !policy.actors[auth.actor]?.includes(capability)) {
      await audit(auth.actor, capability, "moderation", null, "forbidden");
      send(res, 403, "application/problem+json", problem(403, "forbidden", "Forbidden", "actor capability policy denied the operation"));
      return;
    }
    await routeModeration({
      res, method, url, body,
      actor: auth.actor,
      capability,
      keyId: auth.keyId,
      idem: idemHeader,
      contentType: header(req.headers, "content-type") ?? "",
      formSecret: keys[0]?.secret ?? Buffer.alloc(0),
      root, idemDir, audit, settle, problem, send,
    });
    return;
  }
  if (!auth.ok) {
    await audit(auth.actor, capability, "request", null, auth.result);
    send(res, auth.status, "application/problem+json", problem(auth.status, auth.code, auth.title, auth.detail));
    return;
  }
  if (auth.capability !== capability || !policy.actors[auth.actor]?.includes(capability)) {
    await audit(auth.actor, capability, "request", null, "forbidden");
    send(res, 403, "application/problem+json", problem(403, "forbidden", "Forbidden", "actor capability policy denied the operation"));
    return;
  }
  if (method === "GET" && url.pathname === "/v1/pages") {
    const pages = (await listPages()).map((page) => project(page, allowsV2(req.headers)));
    send(res, 200, "application/json", { pages });
    return;
  }
  if (method === "GET" && url.pathname === "/v1/audit") {
    send(res, 200, "application/json", { events: await readAudit() });
    return;
  }
  const id = pageId(url.pathname);
  if (method === "GET" && id) {
    const page = await readPage(id);
    if (!page) {
      send(res, 404, "application/problem+json", problem(404, "not_found", "Not found", "page does not exist"));
      return;
    }
    if (protocolMinor(protocol) >= 4 && page.document !== undefined) {
      const checked = acceptDocument(page.document, true);
      if (!checked.ok) {
        send(res, 422, "application/problem+json", problem(422, checked.code, "Rejected document", checked.detail));
        return;
      }
    }
    send(res, 200, "application/json", project(page, allowsV2(req.headers)));
    return;
  }
  if (method === "POST" && url.pathname === "/v1/pages/validate") {
    const value = parseJson(body);
    if (!value.ok) return invalidJson(res, auth.actor);
    if (wantsDocument && protocolMinor(protocol) < 4) {
      send(res, 409, "application/problem+json", problem(409, "incompatible_adapter", "Adapter incompatible", "this adapter does not accept a document"));
      return;
    }
    if (!validateWrite(value.value)) {
      await audit(auth.actor, capability, "page", null, "invalid_payload");
      send(res, 422, "application/problem+json", problem(422, "invalid_payload", "Invalid payload", ajv.errorsText(validateWrite.errors)));
      return;
    }
    let rendered: Record<string, unknown> = { valid: true };
    if (wantsDocument && isRecord(value.value)) {
      const checked = acceptDocument(value.value.document, allowsV2(req.headers));
      if (!checked.ok) {
        await audit(auth.actor, capability, "page", null, checked.code);
        send(res, 422, "application/problem+json", problem(422, checked.code, "Rejected document", checked.detail));
        return;
      }
      rendered = { valid: true, rendered_html: checked.html, content_security_policy: DOCUMENT_CSP };
    }
    await audit(auth.actor, capability, "page", null, "validated");
    send(res, 200, "application/json", rendered, undefined, wantsDocument ? DOCUMENT_CSP : undefined);
    return;
  }
  const idem = idemHeader;
  if (!idem) {
    await audit(auth.actor, capability, id ? `page:${id}` : "page", null, "idempotency_required");
    send(res, 400, "application/problem+json", problem(400, "idempotency_required", "Idempotency key required", "Idempotency-Key is required"));
    return;
  }
  const hash = contentSha256(body);
  const reservation = idemFile(idemDir, auth.keyId, auth.actor, method, wantsDocument ? url.pathname : pathAndQuery, idem);
  const value = parseJson(body);
  if (!value.ok) return invalidJson(res, auth.actor);
  if (method === "POST" && url.pathname === "/v1/pages") {
    await settle(res, auth.actor, capability, "page", reservation, hash, async () => {
      const record = value.value as { title: string; slug: string; body: string; summary?: string; document?: unknown };
      if (record.document !== undefined && protocolMinor(protocol) < 4) {
        return { status: 409, body: problem(409, "incompatible_adapter", "Adapter incompatible", "this adapter does not accept a document") };
      }
      if (!validateWrite(value.value)) {
        await audit(auth.actor, capability, "page", null, "invalid_payload");
        return { status: 422, body: problem(422, "invalid_payload", "Invalid payload", ajv.errorsText(validateWrite.errors)) };
      }
      const pageId = randomUUID();
      if (!(await claimSlug(slugDir, record.slug, pageId))) {
        await audit(auth.actor, capability, "page", null, "slug_taken");
        return { status: 409, body: problem(409, "slug_taken", "Slug taken", "slug already exists") };
      }
      const page: PageFile = {
        id: pageId,
        slug: record.slug,
        title: record.title,
        body: record.body,
        status: "draft",
        revision: 1,
      };
      if (keepsPageSummary(protocol) && record.summary !== undefined) page.summary = record.summary;
      if (record.document !== undefined) page.document = record.document;
      try {
        if (takeSlugFault()) throw new Error("injected slug fault");
        const rejected = await commitDocument(page, "draft", allowsV2(req.headers));
        if (rejected) {
          await releaseSlug(slugDir, record.slug, pageId);
          await audit(auth.actor, capability, "page", null, "invalid_media_ref");
          return rejected;
        }
        if (record.document === undefined) await writePage(page);
      } catch (error) {
        await releaseSlug(slugDir, record.slug, pageId);
        throw error;
      }
      await audit(auth.actor, capability, `page:${page.id}`, 1, "created");
      return { status: 201, body: project(page, allowsV2(req.headers)) };
    });
    return;
  }
  if (method === "PATCH" && id) {
    await settle(res, auth.actor, capability, `page:${id}`, reservation, hash, async () => {
      const expected = (value.value as { expected_revision?: number }).expected_revision;
      const content = { ...(value.value as Record<string, unknown>) };
      delete content.expected_revision;
      if (expected === undefined || !validateWrite(content)) {
        await audit(auth.actor, capability, `page:${id}`, expected ?? null, "invalid_payload");
        return { status: 422, body: problem(422, "invalid_payload", "Invalid payload", "draft update was rejected") };
      }
      const documentUpdate = isRecord(content) && "document" in content;
      if (documentUpdate && protocolMinor(protocol) < 4) {
        return { status: 409, body: problem(409, "incompatible_adapter", "Adapter incompatible", "this adapter does not accept a document") };
      }
      await arrivePageRace();
      return exclusivePage(id, async () => {
        const page = await readPage(id);
        if (!page || page.revision !== expected || (page.status !== "draft" && !(documentUpdate && page.status === "published"))) {
          await audit(auth.actor, capability, `page:${id}`, expected ?? null, "conflict");
          return { status: 409, body: problem(409, "conflict", "Conflict", "revision does not match or the page is not a draft") };
        }
        const record = content as { title: string; slug: string; body: string; summary?: string };
        const previousSlug = page.slug;
        if (record.slug !== previousSlug && !(await claimSlug(slugDir, record.slug, page.id))) {
          await audit(auth.actor, capability, `page:${id}`, expected, "slug_taken");
          return { status: 409, body: problem(409, "slug_taken", "Slug taken", "slug already exists") };
        }
        try {
          if (record.slug !== previousSlug && takeSlugFault()) throw new Error("injected slug fault");
          page.title = record.title;
          page.slug = record.slug;
          page.body = record.body;
          page.revision += 1;
          if (keepsPageSummary(protocol)) {
            if (record.summary !== undefined) page.summary = record.summary;
            else delete page.summary;
          }
          if (documentUpdate) page.document = (content as { document?: unknown }).document;
          const rejected = documentUpdate ? await commitDocument(page, "draft", allowsV2(req.headers)) : null;
          if (rejected) {
            await audit(auth.actor, capability, `page:${id}`, expected, "invalid_media_ref");
            return rejected;
          }
          if (!documentUpdate) await writePage(page);
        } catch (error) {
          if (record.slug !== previousSlug) await releaseSlug(slugDir, record.slug, page.id);
          throw error;
        }
        if (record.slug !== previousSlug) {
          try {
            await releaseSlug(slugDir, previousSlug, page.id);
          } catch {
            // The page file already has the new slug. Keeping the old lock is fail-closed.
          }
        }
        await audit(auth.actor, capability, `page:${id}`, page.revision, "updated");
        return { status: 200, body: project(page, allowsV2(req.headers)) };
      });
    });
    return;
  }
  if (method === "POST" && id && (url.pathname.endsWith("/publish") || url.pathname.endsWith("/archive"))) {
    const record = value.value as { expected_revision?: number };
    const keys = Object.keys(value.value as object);
    if (keys.length !== 1 || record.expected_revision === undefined) {
      await audit(auth.actor, capability, `page:${id}`, record.expected_revision ?? null, "invalid_payload");
      send(res, 422, "application/problem+json", problem(422, "invalid_payload", "Invalid payload", "publish requires only expected_revision"));
      return;
    }
    const observed = (await readPage(id))?.revision ?? null;
    if (url.pathname.endsWith("/publish")) await arrivePublish();
    await settle(res, auth.actor, capability, `page:${id}`, reservation, hash, async () => {
      await arrivePageRace();
      const applied = await exclusivePage(id, async () => {
        if (url.pathname.endsWith("/publish")) await raceHold("derive");
        const page = await readPage(id);
        if (!page || page.revision !== record.expected_revision) {
          await audit(auth.actor, capability, `page:${id}`, record.expected_revision ?? null, "conflict");
          return { status: 409, body: problem(409, "conflict", "Conflict", "revision does not match"), observed };
        }
        page.status = url.pathname.endsWith("/publish") ? "published" as const : "archived" as const;
        page.revision += 1;
        if (page.status === "published" && (page.bodyFormat === "document_v1" || page.bodyFormat === "document_v2")) {
          page.publishedDocument = page.document;
          const rejected = await commitDocument(page, "published", true);
          if (rejected) return rejected;
        } else {
          await writePage(page);
        }
        await audit(auth.actor, capability, `page:${id}`, page.revision, page.status);
        return { status: 200, body: project(page, allowsV2(req.headers)), observed };
      });
      return applied;
    });
    return;
  }
  send(res, 404, "application/problem+json", problem(404, "not_found", "Not found", "route does not exist"));
}

async function settle(
  res: ServerResponse,
  actor: string,
  capability: string,
  resource: string,
  file: string,
  hash: string,
  effect: () => Promise<{ status: number; body: unknown; observed?: number | null }>,
): Promise<void> {
  const decision = await reserve(file, hash, failReserve);
  if (decision.kind === "replay") {
    const type = decision.status === 200 || decision.status === 201 ? "application/json" : "application/problem+json";
    send(res, decision.status, type, decision.response);
    return;
  }
  if (decision.kind === "mismatch") {
    await audit(actor, capability, resource, null, "idempotency_mismatch");
    send(res, 409, "application/problem+json", problem(409, "idempotency_mismatch", "Idempotency mismatch", "key was reused with a different body"));
    return;
  }
  if (decision.kind === "pending") {
    send(res, 409, "application/problem+json", problem(409, "idempotency_pending", "Idempotency pending", "a previous attempt did not finish; no second effect was applied"));
    return;
  }
  if (decision.kind === "unavailable") {
    send(res, 503, "application/problem+json", problem(503, "idempotency_unavailable", "Idempotency unavailable", "the reservation failed before a page write"));
    return;
  }
  let outcome: { status: number; body: unknown; observed?: number | null };
  try {
    outcome = await effect();
  } catch (error) {
    await abortReservation(file);
    throw error;
  }
  try {
    await complete(file, hash, outcome.status, outcome.body);
  } catch {
    send(res, 503, "application/problem+json", problem(503, "idempotency_unavailable", "Idempotency unavailable", "the effect is stored but the response record failed; retry the same key"));
    return;
  }
  const type = outcome.status === 200 || outcome.status === 201 ? "application/json" : "application/problem+json";
  send(res, outcome.status, type, outcome.body, outcome.observed);
}

function requiredCapability(pathname: string, method: string): string {
  if (pathname.startsWith("/v1/moderation")) {
    if (pathname.endsWith("/decide")) return "moderation.decide";
    if (pathname.endsWith("/form-token") || method === "POST") return "moderation.submit";
    return "moderation.read";
  }
  if (method === "GET") return "page.read";
  if (pathname.endsWith("/publish")) return "page.publish";
  return "page.draft";
}

function pageId(pathname: string): string | null {
  const parts = pathname.split("/").filter(Boolean);
  if (parts[0] !== "v1" || parts[1] !== "pages" || !parts[2] || parts[2] === "validate") return null;
  return parts[2];
}

function protocolMinor(version: string): number {
  const match = /^1\.(\d+)/.exec(version);
  return match ? Number(match[1]) : 0;
}

function keepsPageSummary(version: string): boolean {
  return protocolMinor(version) >= 1;
}

function advertisedProtocol(requested: string | null): string {
  const cap = protocolMinor(protocol);
  const asked = requested !== null && /^1\.\d+$/.test(requested) ? Number(requested.slice(2)) : Math.min(cap, 1);
  return `1.${Math.min(cap, asked)}.0`;
}

function manifest(requested: string | null): unknown {
  const version = advertisedProtocol(requested);
  const minor = protocolMinor(version);
  const media = minor >= 2;
  const derive = minor >= 3;
  const document = minor >= 4;
  const moderation = minor >= 5;
  const pageSchemaName = version.startsWith("1.0") ? "1.0.0" : document ? "1.4.0" : "1.1.0";
  const capabilities = ["page.read", "page.draft", "page.publish"];
  if (media) capabilities.push("media.read", "media.upload", "media.archive");
  if (derive) capabilities.push("media.derive");
  if (document) capabilities.push("page.document");
  if (moderation) capabilities.push("moderation.read", "moderation.decide", "moderation.submit");
  const optional = keepsPageSummary(version) ? ["page.export"] : [];
  if (moderation) optional.push("moderation.submit_signals");
  return {
    protocol_version: version,
    adapter_version: "site-node-0.1.0",
    resources: media ? ["page", "media"] : ["page"],
    capabilities,
    optional_capabilities: optional,
    modules: [
      { id: "pages", title: "Pages", capability: "page.read" },
      ...(media ? [{ id: "media", title: "Media", capability: "media.read" }] : []),
      ...(document ? [{ id: "document", title: "Documents", capability: "page.document" }] : []),
      ...(moderation ? [{ id: "moderation", title: "Queue", capability: "moderation.read" }] : []),
    ],
    schemas: {
      page: `https://ua.invalid/schema/page-write-${pageSchemaName}.json`,
      ...(document ? { document: "https://ua.invalid/schema/document-v1.json" } : {}),
    },
    limits: { max_body_bytes: media ? 10 * 1024 * 1024 : 65536 },
    storage: "nested-content-id-json",
  };
}

function allowsV2(headers: IncomingMessage["headers"]): boolean {
  return header(headers, "x-ua-document") === "v2";
}

function project(page: PageFile, allowV2 = false): Record<string, unknown> {
  const out: Record<string, unknown> = {
    id: page.id,
    slug: page.slug,
    title: page.title,
    body: page.body,
    status: page.status,
    revision: page.revision,
  };
  if (keepsPageSummary(protocol) && page.summary !== undefined) out.summary = page.summary;
  if (protocolMinor(protocol) >= 4 && page.document !== undefined) {
    const projected = projectDocument(page.document, allowV2);
    out.document = projected.ok ? projected.value : page.document;
  }
  return out;
}

type Auth =
  | { ok: true; actor: string; capability: string; keyId: string }
  | { ok: false; status: number; code: string; title: string; detail: string; result: string; actor: string };

async function authenticate(
  method: string,
  pathAndQuery: string,
  body: Buffer,
  headers: IncomingMessage["headers"],
  idempotencyKey: string,
): Promise<Auth> {
  const read = (name: string) => {
    const value = headers[name];
    return typeof value === "string" ? value : undefined;
  };
  const keyId = read("ua-key-id");
  const actor = read("ua-actor") ?? "anonymous";
  const capability = read("ua-capability");
  const nonce = read("ua-nonce");
  const issuedAt = Number(read("ua-issued-at"));
  const expiresAt = Number(read("ua-expires-at"));
  const hash = read("ua-content-sha256");
  const signature = read("ua-signature");
  if (!keyId || !capability || !nonce || !hash || !signature || !Number.isFinite(issuedAt) || !Number.isFinite(expiresAt)) {
    return { ok: false, status: 401, code: "unauthenticated", title: "Unauthenticated", detail: "signature is missing", result: "unauthenticated", actor };
  }
  const now = Math.floor(Date.now() / 1000);
  const span = expiresAt - issuedAt;
  if (span < 1 || span > 60 || now < issuedAt || now >= expiresAt) {
    return { ok: false, status: 401, code: "unauthenticated", title: "Unauthenticated", detail: "signature window rejected", result: "unauthenticated", actor };
  }
  if (hash !== contentSha256(body)) {
    return { ok: false, status: 401, code: "unauthenticated", title: "Unauthenticated", detail: "content hash mismatch", result: "unauthenticated", actor };
  }
  const key = keys.find((item) => item.id === keyId && item.notBefore <= issuedAt && issuedAt < item.notAfter);
  if (!key) {
    return { ok: false, status: 401, code: "unauthenticated", title: "Unauthenticated", detail: "unknown signing key", result: "unauthenticated", actor };
  }
  if (!authority) {
    return { ok: false, status: 401, code: "unauthenticated", title: "Unauthenticated", detail: "authority is not configured", result: "unauthenticated", actor };
  }
  const input: SignInput = {
    keyId,
    issuedAt,
    expiresAt,
    nonce,
    actor,
    capability,
    method,
    authority,
    pathAndQuery,
    body,
    idempotencyKey,
  };
  let ok = false;
  try {
    ok = verify(key.secret, input, signature);
  } catch {
    ok = false;
  }
  if (!ok) {
    return { ok: false, status: 401, code: "unauthenticated", title: "Unauthenticated", detail: "signature does not match", result: "unauthenticated", actor };
  }
  const noncePath = path.join(nonceDir, `${createHash("sha256").update(nonce).digest("hex")}.json`);
  try {
    const handle = await open(noncePath, "wx", 0o600);
    await handle.writeFile(JSON.stringify({ expiresAt }));
    await handle.close();
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "EEXIST") {
      return { ok: false, status: 401, code: "replay", title: "Replay", detail: "nonce was already used", result: "replay", actor };
    }
    throw error;
  }
  return { ok: true, actor, capability, keyId };
}

async function readBody(req: IncomingMessage, limit = 65536): Promise<Uint8Array> {
  const chunks: Buffer[] = [];
  let total = 0;
  for await (const chunk of req) {
    const buf = Buffer.from(chunk);
    total += buf.length;
    if (total > limit) {
      const error = new Error("too large") as Error & { code?: string };
      error.code = "TOO_LARGE";
      throw error;
    }
    chunks.push(buf);
  }
  return Buffer.concat(chunks);
}

function header(headers: IncomingMessage["headers"], name: string): string | null {
  const value = headers[name];
  return typeof value === "string" ? value : null;
}

function parseJson(body: Buffer): { ok: true; value: unknown } | { ok: false } {
  try {
    return { ok: true, value: JSON.parse(body.toString("utf8")) as unknown };
  } catch {
    return { ok: false };
  }
}

function invalidJson(res: ServerResponse, actor: string): void {
  void audit(actor, "page.draft", "page", null, "invalid_json");
  send(res, 400, "application/problem+json", problem(400, "invalid_json", "Invalid JSON", "body is not json"));
}

function problem(status: number, code: string, title: string, detail: string): unknown {
  return { type: `urn:ua:problem:${code}`, title, status, detail, code };
}

function send(res: ServerResponse, status: number, contentType: string, body: unknown, observed?: number | null, csp?: string): void {
  const raw = JSON.stringify(body);
  const headers: Record<string, string | number> = { "content-type": contentType, "content-length": Buffer.byteLength(raw) };
  if (csp) headers["content-security-policy"] = csp;
  if (observed !== undefined && observed !== null) headers["x-ua-observed-revision"] = String(observed);
  res.writeHead(status, headers);
  res.end(raw);
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

async function commitDocument(page: PageFile, source: "draft" | "published", allowV2: boolean): Promise<{ status: number; body: unknown } | null> {
  if (page.document === undefined) return null;
  const checked = acceptDocument(page.document, allowV2);
  if (!checked.ok) return { status: 422, body: problem(422, checked.code, "Rejected document", checked.detail) };
  try {
    await withMediaLocks(root, checked.images.map((image) => image.media_id), async () => {
      for (const image of checked.images) {
        const media = await readMedia(root, image.media_id);
        const derivative = media
          ? await readDerivative(root, image.media_id, image.preset, { cx: 0, cy: 0, cw: 1_000_000, ch: 1_000_000 })
          : null;
        if (!media || media.meta.status !== "stored" || !derivative) throw new Error("invalid_media_ref");
      }
      for (const item of checked.plain) {
        const media = await readMedia(root, item.media_id);
        const mimeOk = item.kind === "gif"
          ? media?.meta.mime === "image/gif"
          : media?.meta.mime === "image/jpeg" || media?.meta.mime === "image/png" || media?.meta.mime === "image/webp";
        if (!media || media.meta.status !== "stored" || !mimeOk) throw new Error("invalid_media_ref");
      }
      const refs = await readRefFile(page.id);
      if (source === "draft") refs.draft = checked.images;
      else refs.published = checked.images;
      page.body = checked.text;
      page.bodyFormat = isRecord(page.document) && page.document.schema === "document/v2" ? "document_v2" : "document_v1";
      if (source === "published") page.publishedDocument = page.document;
      await writePage(page);
      await writeRefFile(page.id, refs);
    });
  } catch (error) {
    if (error instanceof Error && error.message === "invalid_media_ref") {
      return { status: 422, body: problem(422, "invalid_media_ref", "Invalid media ref", "the full-frame derivative is not stored") };
    }
    throw error;
  }
  return null;
}

async function readRefFile(pageId: string): Promise<{ draft: { media_id: string; preset: string }[]; published: { media_id: string; preset: string }[] }> {
  try {
    return JSON.parse(await readFile(path.join(root, "refs", `${pageId}.json`), "utf8")) as { draft: { media_id: string; preset: string }[]; published: { media_id: string; preset: string }[] };
  } catch {
    return { draft: [], published: [] };
  }
}

async function writeRefFile(pageId: string, refs: { draft: { media_id: string; preset: string }[]; published: { media_id: string; preset: string }[] }): Promise<void> {
  const dir = path.join(root, "refs");
  await mkdir(dir, { recursive: true });
  const finalPath = path.join(dir, `${pageId}.json`);
  const tmp = `${finalPath}.${randomUUID()}.tmp`;
  await writeFile(tmp, JSON.stringify(refs), { mode: 0o600 });
  await rename(tmp, finalPath);
}

async function listPages(): Promise<PageFile[]> {
  const names = await readdir(contentDir);
  const pages: PageFile[] = [];
  for (const name of names) {
    if (!name.endsWith(".json")) continue;
    pages.push(JSON.parse(await readFile(path.join(contentDir, name), "utf8")) as PageFile);
  }
  pages.sort((a, b) => a.slug.localeCompare(b.slug));
  return pages;
}

async function readPage(id: string): Promise<PageFile | null> {
  if (!/^[0-9a-f-]{36}$/.test(id)) return null;
  try {
    return JSON.parse(await readFile(path.join(contentDir, `${id}.json`), "utf8")) as PageFile;
  } catch {
    return null;
  }
}

async function writePage(page: PageFile): Promise<void> {
  const finalPath = path.join(contentDir, `${page.id}.json`);
  const tmp = `${finalPath}.${randomUUID()}.tmp`;
  await writeFile(tmp, JSON.stringify(page), { mode: 0o600 });
  await rename(tmp, finalPath);
}

async function audit(actor: string, capability: string, resource: string, revision: number | null, result: string): Promise<void> {
  await appendFile(auditPath, JSON.stringify({ actor, capability, resource, revision, result }) + "\n");
}

async function readAudit(): Promise<unknown[]> {
  try {
    const raw = await readFile(auditPath, "utf8");
    return raw.split("\n").filter(Boolean).map((line) => JSON.parse(line) as unknown);
  } catch {
    return [];
  }
}

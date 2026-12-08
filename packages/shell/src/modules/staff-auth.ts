import { t } from "../i18n.ts";
import { Api, ApiError, type StaffChallenge } from "../api.ts";
import { brandMark, wordmarkBand } from "../theme/brand.ts";

export const UA_STAFF_AUTH_CHUNK_SENTINEL = "UA_STAFF_AUTH_CHUNK_SENTINEL";

export async function mountUnauthenticated(root: Element, api: Api, done: () => Promise<void>): Promise<void> {
  mark(root);
  const pending = await api.staffPending();
  if (pending?.status === "enroll") {
    showEnroll(root, api, done);
    return;
  }
  if (pending?.status === "second_factor") {
    showChoose(root, api, pending, done);
    return;
  }
  await showLogin(root, api, done);
}

export async function mountManage(root: Element, api: Api): Promise<void> {
  mark(root);
  await showManage(root, api);
}

function mark(root: Element): void {
  if (root instanceof HTMLElement) root.dataset.chunk = UA_STAFF_AUTH_CHUNK_SENTINEL;
}

async function showLogin(root: Element, api: Api, done: () => Promise<void>): Promise<void> {
  document.title = t("auth.title");
  const config = await api.authConfig();
  const screen = frame(t("auth.title"));
  const error = alert();
  const params = new URLSearchParams(window.location.search);
  const authError = params.get("auth_error");
  if (authError === "forbidden") fail(error, t("auth.err.forbidden"));
  else if (authError === "gone") fail(error, t("auth.err.gone"));
  else if (authError) fail(error, t("auth.err.failed"));
  if (config.providers.includes("yandex")) screen.append(providerLink(t("auth.provider.yandex"), "/api/auth/yandex/start"));
  if (config.providers.includes("google")) screen.append(providerLink("Google", "/api/auth/google/start"));
  if (config.password) {
    const form = document.createElement("form");
    const login = field(t("auth.login"), "staff-login", "text");
    login.input.autocomplete = "username";
    login.input.required = true;
    login.input.spellcheck = false;
    const password = field(t("auth.password"), "staff-password", "password");
    password.input.autocomplete = "current-password";
    password.input.required = true;
    const submit = button(t("auth.submit"), "form");
    submit.type = "submit";
    form.append(login.label, password.label, submit);
    form.addEventListener("submit", (event) => {
      event.preventDefault();
      void api.staffLogin(login.input.value, password.input.value).then((challenge) => {
        if (challenge.status === "enroll") showEnroll(root, api, done);
        else showChoose(root, api, challenge, done);
      }).catch((reason: unknown) => fail(error, reason));
    });
    screen.append(form);
  }
  screen.append(error);
  place(root, screen);
  focusHeading(screen);
}

function providerLink(label: string, href: string): HTMLAnchorElement {
  const link = document.createElement("a");
  link.className = "quiet provider";
  link.href = href;
  link.textContent = label;
  return link;
}

function showChoose(root: Element, api: Api, challenge: StaffChallenge, done: () => Promise<void>): void {
  document.title = t("auth.doc.second");
  const screen = frame(t("auth.second.title"));
  screen.append(paragraph(t("auth.second.choose")));
  const choice = document.createElement("div");
  choice.className = "choice";
  const totp = button(t("auth.totp"), "primary");
  const passkey = button(t("auth.passkey"), "quiet");
  totp.disabled = !challenge.methods.includes("totp");
  passkey.disabled = !challenge.methods.includes("passkey");
  if (totp.disabled) totp.textContent = t("auth.totp.off");
  if (passkey.disabled) passkey.textContent = t("auth.passkey.off");
  const error = alert();
  totp.addEventListener("click", () => showTotp(root, api, done));
  passkey.addEventListener("click", () => {
    void runPasskey(api, () => api.staffPasskeyOptions(), (credential) => api.staffPasskey(credential))
      .then(() => done())
      .catch((reason: unknown) => fail(error, reason));
  });
  choice.append(totp, passkey);
  const recovery = document.createElement("form");
  const code = field(t("auth.recovery"), "staff-recovery", "text");
  code.input.autocomplete = "one-time-code";
  code.input.spellcheck = false;
  const use = button(t("auth.recovery.use"), "quiet");
  use.type = "submit";
  recovery.append(code.label, use);
  recovery.addEventListener("submit", (event) => {
    event.preventDefault();
    void api.staffRecovery(code.input.value).then(() => done()).catch((reason: unknown) => fail(error, reason));
  });
  screen.append(choice, recovery, error);
  place(root, screen);
  focusHeading(screen);
}

function showTotp(root: Element, api: Api, done: () => Promise<void>): void {
  document.title = t("auth.doc.code");
  const screen = frame(t("auth.totp"));
  screen.append(paragraph(t("auth.totp.hint")));
  const form = document.createElement("form");
  const code = field(t("auth.code"), "staff-totp", "text");
  code.input.inputMode = "numeric";
  code.input.autocomplete = "one-time-code";
  code.input.required = true;
  code.input.maxLength = 6;
  code.input.pattern = "[0-9]{6}";
  const submit = button(t("auth.confirm"), "form");
  submit.type = "submit";
  const error = alert();
  form.append(code.label, submit, error);
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    void api.staffTotp(code.input.value).then(() => done()).catch((reason: unknown) => fail(error, reason));
  });
  screen.append(form);
  place(root, screen);
  focusHeading(screen);
  code.input.focus();
}

function showEnroll(root: Element, api: Api, done: () => Promise<void>): void {
  document.title = t("auth.doc.enroll");
  const screen = frame(t("auth.enroll.title"));
  screen.append(paragraph(t("auth.enroll.hint")));
  const error = alert();
  const totp = button(t("auth.enroll.totp"), "primary");
  const passkey = button(t("auth.enroll.passkey"), "quiet");
  totp.addEventListener("click", () => {
    void api.staffEnrollTotpStart().then((started) => showTotpEnroll(root, api, started, done)).catch((reason: unknown) => fail(error, reason));
  });
  passkey.addEventListener("click", () => showPasskeyEnroll(root, api, done));
  screen.append(totp, passkey, error);
  place(root, screen);
  focusHeading(screen);
}

function showTotpEnroll(
  root: Element,
  api: Api,
  started: { otpauth_uri: string; qr_svg: string },
  done: () => Promise<void>,
): void {
  document.title = t("auth.doc.app");
  const screen = frame(t("auth.app.title"));
  screen.append(paragraph(t("auth.app.hint")));
  const frameBox = document.createElement("div");
  frameBox.className = "qr-frame";
  mountSvg(frameBox, started.qr_svg);
  const uri = field(t("auth.app.uri"), "staff-uri", "text");
  uri.input.readOnly = true;
  uri.input.value = started.otpauth_uri;
  uri.input.className = "secret-uri";
  const form = document.createElement("form");
  const code = field(t("auth.totp"), "staff-enroll-totp", "text");
  code.input.inputMode = "numeric";
  code.input.autocomplete = "one-time-code";
  code.input.required = true;
  code.input.maxLength = 6;
  const submit = button(t("auth.confirm"), "form");
  submit.type = "submit";
  const error = alert();
  form.append(code.label, submit, error);
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    void api.staffEnrollTotpFinish(code.input.value).then((result) => {
      if (result.recovery_codes.length > 0) showCodes(root, result.recovery_codes, () => done());
      else void done();
    }).catch((reason: unknown) => fail(error, reason));
  });
  screen.append(frameBox, uri.label, form);
  place(root, screen);
  focusHeading(screen);
}

function showPasskeyEnroll(root: Element, api: Api, done: () => Promise<void>): void {
  document.title = t("auth.doc.key");
  const screen = frame(t("auth.key.new"));
  screen.append(paragraph(t("auth.key.hint")));
  const form = document.createElement("form");
  const name = field(t("auth.key.name"), "staff-passkey-name", "text");
  name.input.value = t("auth.passkey");
  name.input.required = true;
  const submit = button(t("auth.key.create"), "primary");
  submit.type = "submit";
  const error = alert();
  form.append(name.label, submit, error);
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    void runPasskey(
      api,
      () => api.staffPasskeyRegisterOptions(),
      (credential) => api.staffPasskeyRegister(name.input.value, credential),
    ).then((result) => {
      const codes = result && "recovery_codes" in result ? result.recovery_codes : [];
      if (codes.length > 0) showCodes(root, codes, () => done());
      else void done();
    }).catch((reason: unknown) => fail(error, reason));
  });
  screen.append(form);
  place(root, screen);
  focusHeading(screen);
}

function showCodes(root: Element, codes: string[], done: () => void): void {
  document.title = t("auth.doc.codes");
  const screen = frame(t("auth.codes.title"));
  screen.append(paragraph(t("auth.codes.hint")));
  const list = document.createElement("ol");
  list.className = "codes";
  for (const code of codes) {
    const item = document.createElement("li");
    item.textContent = code;
    list.append(item);
  }
  const saved = button(t("auth.codes.saved"), "primary");
  saved.addEventListener("click", () => done());
  screen.append(list, saved);
  place(root, screen);
  focusHeading(screen);
}

async function showManage(root: Element, api: Api): Promise<void> {
  document.title = t("auth.doc.access");
  const factors = await api.staffFactors();
  const screen = document.createElement("section");
  screen.className = "factor-list";
  const heading = document.createElement("h2");
  heading.textContent = t("auth.factors.title");
  heading.tabIndex = -1;
  const error = alert();
  const totp = paragraph(factors.totp ? t("auth.factors.totpOn") : t("auth.factors.totpOff"));
  const connect = button(factors.totp ? t("auth.factors.reconnect") : t("auth.enroll.totp"), "primary");
  const revokeTotp = button(t("auth.factors.revokeTotp"), "danger");
  revokeTotp.disabled = !factors.totp;
  connect.addEventListener("click", () => {
    void guarded(api, error, async () => {
      const started = await api.staffEnrollTotpStart();
      showTotpEnroll(root, api, started, async () => showManage(root, api));
    });
  });
  revokeTotp.addEventListener("click", () => {
    void guarded(api, error, async () => {
      await api.staffRevokeTotp();
      await showManage(root, api);
    });
  });
  screen.append(heading, totp, connect, revokeTotp, paragraph(t("auth.factors.passkeys")));
  if (factors.passkeys.length === 0) screen.append(paragraph(t("auth.factors.noKeys")));
  for (const passkey of factors.passkeys) {
    const row = document.createElement("div");
    row.className = "factor-row";
    const name = paragraph(passkey.label);
    const revoke = button(t("auth.revoke"), "danger");
    revoke.addEventListener("click", () => {
      void guarded(api, error, async () => {
        await api.staffRevokePasskey(passkey.id);
        await showManage(root, api);
      });
    });
    row.append(name, revoke);
    screen.append(row);
  }
  const addKey = button(t("auth.key.new"), "quiet");
  addKey.addEventListener("click", () => showPasskeyEnroll(root, api, async () => showManage(root, api)));
  const regenerate = button(t("auth.factors.regenerate"), "quiet");
  regenerate.addEventListener("click", () => {
    void guarded(api, error, async () => {
      const result = await api.staffRegenerate();
      showCodes(root, result.recovery_codes, () => {
        void showManage(root, api);
      });
    });
  });
  screen.append(addKey, regenerate, error);
  if (factors.role === "owner" || factors.role === "admin") {
    screen.append(await staffForm(api, factors.login, error, () => showManage(root, api)));
  }
  const leave = button(t("auth.logout"), "quiet");
  leave.addEventListener("click", () => {
    void api.logout().then(() => {
      window.location.assign("/");
    });
  });
  screen.append(leave);
  root.replaceChildren(screen);
  heading.focus();
}

async function staffForm(api: Api, currentLogin: string, error: HTMLElement, refresh: () => Promise<void>): Promise<HTMLElement> {
  const block = document.createElement("form");
  const title = document.createElement("h2");
  title.textContent = t("staff.title");
  const list = document.createElement("div");
  const loaded = await api.staffList();
  for (const member of loaded.staff) {
    const row = document.createElement("div");
    row.className = "factor-row";
    row.append(paragraph(t("staff.row", { login: member.login, role: roleName(member.role), count: member.factor_count })));
    if (member.login !== currentLogin) {
      const remove = button(t("staff.remove"), "danger");
      remove.addEventListener("click", () => {
        void guarded(api, error, async () => {
          await api.staffRemove(member.id);
          await refresh();
        });
      });
      row.append(remove);
    }
    list.append(row);
  }
  const login = field(t("staff.newLogin"), "staff-new-login", "text");
  login.input.required = true;
  const role = document.createElement("label");
  role.textContent = t("staff.role");
  const select = document.createElement("select");
  select.id = "staff-new-role";
  for (const [value, label] of [["manager", t("staff.role.manager")], ["admin", t("staff.role.admin")], ["editor", t("staff.role.editor")], ["viewer", t("staff.role.viewer")], ["owner", t("staff.role.owner")]] as const) {
    const option = document.createElement("option");
    option.value = value;
    option.textContent = label;
    select.append(option);
  }
  role.append(select);
  const password = field(t("auth.password"), "staff-new-password", "password");
  password.input.autocomplete = "new-password";
  password.input.required = true;
  const add = button(t("staff.add"), "primary");
  add.type = "submit";
  block.append(title, list, login.label, role, password.label, paragraph(t("staff.passwordHint")), add);
  block.addEventListener("submit", (event) => {
    event.preventDefault();
    void guarded(api, error, async () => {
      await api.staffCreate({ login: login.input.value, role: select.value, password: password.input.value });
      password.input.value = "";
      await refresh();
    });
  });
  return block;
}

function roleName(role: string): string {
  if (role === "owner" || role === "admin") return t("role.admin");
  if (role === "manager") return t("role.manager");
  if (role === "editor") return t("role.editor");
  if (role === "viewer") return t("role.viewer");
  return role;
}

async function guarded(api: Api, error: HTMLElement, action: () => Promise<void>): Promise<void> {
  try {
    await action();
  } catch (reason) {
    if (problemCode(reason) === "step_up_required") {
      const ok = await stepUp(error, api);
      if (!ok) return;
      try {
        await action();
        return;
      } catch (again) {
        fail(error, again);
        return;
      }
    }
    fail(error, reason);
  }
}

function stepUp(error: HTMLElement, api: Api): Promise<boolean> {
  const form = document.createElement("form");
  form.append(paragraph(t("auth.stepUp")));
  const code = field(t("auth.totp"), "staff-step-up", "text");
  code.input.inputMode = "numeric";
  code.input.autocomplete = "one-time-code";
  code.input.required = true;
  code.input.maxLength = 6;
  const submit = button(t("auth.confirm"), "primary");
  submit.type = "submit";
  form.append(code.label, submit);
  error.before(form);
  code.input.focus();
  return new Promise((resolve) => {
    form.addEventListener("submit", (event) => {
      event.preventDefault();
      void api.staffStepUpTotp(code.input.value).then(() => {
        form.remove();
        resolve(true);
      }).catch((reason: unknown) => {
        fail(error, reason);
        resolve(false);
      });
    });
  });
}

async function runPasskey<T>(
  api: Api,
  options: () => Promise<unknown>,
  finish: (credential: unknown) => Promise<T>,
): Promise<T> {
  if (!window.PublicKeyCredential) throw new Error("passkey");
  const request = await options();
  const publicKey = creationOrRequest(request);
  const credential = publicKey.kind === "create"
    ? await navigator.credentials.create({ publicKey: publicKey.options })
    : await navigator.credentials.get({ publicKey: publicKey.options });
  if (!(credential instanceof PublicKeyCredential)) throw new Error("passkey");
  return finish(credentialJson(credential));
}

function creationOrRequest(value: unknown): { kind: "create"; options: PublicKeyCredentialCreationOptions } | { kind: "get"; options: PublicKeyCredentialRequestOptions } {
  if (!value || typeof value !== "object" || !("publicKey" in value)) throw new Error("passkey");
  const publicKey = (value as { publicKey: Record<string, unknown> }).publicKey;
  const challenge = bytes(publicKey.challenge);
  if ("user" in publicKey) {
    const user = publicKey.user as { id: unknown; name: string; displayName: string };
    const params = Array.isArray(publicKey.pubKeyCredParams) ? publicKey.pubKeyCredParams as PublicKeyCredentialParameters[] : [];
    return {
      kind: "create",
      options: {
        challenge,
        rp: publicKey.rp as PublicKeyCredentialRpEntity,
        user: { id: bytes(user.id), name: user.name, displayName: user.displayName },
        pubKeyCredParams: params,
        timeout: numberOr(publicKey.timeout),
        attestation: publicKey.attestation as AttestationConveyancePreference | undefined,
        authenticatorSelection: publicKey.authenticatorSelection as AuthenticatorSelectionCriteria | undefined,
        excludeCredentials: credentials(publicKey.excludeCredentials),
      },
    };
  }
  return {
    kind: "get",
    options: {
      challenge,
      timeout: numberOr(publicKey.timeout),
      rpId: typeof publicKey.rpId === "string" ? publicKey.rpId : undefined,
      allowCredentials: credentials(publicKey.allowCredentials),
      userVerification: publicKey.userVerification as UserVerificationRequirement | undefined,
    },
  };
}

function credentials(value: unknown): PublicKeyCredentialDescriptor[] | undefined {
  if (!Array.isArray(value)) return undefined;
  return value.map((item) => {
    const record = item as { id: unknown; type?: string; transports?: AuthenticatorTransport[] };
    return { id: bytes(record.id), type: "public-key", transports: record.transports };
  });
}

function credentialJson(credential: PublicKeyCredential): unknown {
  const response = credential.response;
  if (response instanceof AuthenticatorAttestationResponse) {
    return {
      id: credential.id,
      rawId: encode(credential.rawId),
      type: credential.type,
      response: {
        clientDataJSON: encode(response.clientDataJSON),
        attestationObject: encode(response.attestationObject),
      },
      clientExtensionResults: {},
    };
  }
  if (response instanceof AuthenticatorAssertionResponse) {
    const body: Record<string, string> = {
      clientDataJSON: encode(response.clientDataJSON),
      authenticatorData: encode(response.authenticatorData),
      signature: encode(response.signature),
    };
    if (response.userHandle) body.userHandle = encode(response.userHandle);
    return {
      id: credential.id,
      rawId: encode(credential.rawId),
      type: credential.type,
      response: body,
      clientExtensionResults: {},
    };
  }
  throw new Error("passkey");
}

function bytes(value: unknown): ArrayBuffer {
  if (typeof value !== "string") throw new Error("passkey");
  const padded = value.replace(/-/g, "+").replace(/_/g, "/") + "=".repeat((4 - (value.length % 4)) % 4);
  const binary = atob(padded);
  const out = new ArrayBuffer(binary.length);
  const view = new Uint8Array(out);
  for (let index = 0; index < binary.length; index += 1) view[index] = binary.charCodeAt(index);
  return out;
}

function encode(value: ArrayBuffer): string {
  const bytes = new Uint8Array(value);
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
}

function numberOr(value: unknown): number | undefined {
  return typeof value === "number" ? value : undefined;
}

function frame(title: string): HTMLElement {
  const screen = document.createElement("section");
  screen.className = "auth-screen";
  const heading = document.createElement("h1");
  heading.className = "word";
  heading.tabIndex = -1;
  heading.textContent = title;
  screen.append(heading);
  return screen;
}

function place(root: Element, screen: HTMLElement): void {
  if (root.closest(".desk")) {
    root.replaceChildren(screen);
    return;
  }
  root.replaceChildren(desk(screen));
}

function desk(screen: HTMLElement): HTMLElement {
  const shell = document.createElement("div");
  shell.className = "auth-desk";
  const top = document.createElement("header");
  top.className = "site-head";
  top.classList.add("auth-head");
  top.append(brandMark(), document.createElement("span"));
  shell.append(top, screen, wordmarkBand());
  return shell;
}

function paragraph(text: string): HTMLParagraphElement {
  const node = document.createElement("p");
  node.textContent = text;
  return node;
}

function field(labelText: string, id: string, type: string): { label: HTMLLabelElement; input: HTMLInputElement } {
  const label = document.createElement("label");
  label.htmlFor = id;
  label.textContent = labelText;
  const input = document.createElement("input");
  input.id = id;
  input.name = id;
  input.type = type;
  label.append(input);
  return { label, input };
}

function button(text: string, kind: "primary" | "quiet" | "danger" | "form"): HTMLButtonElement {
  const node = document.createElement("button");
  node.type = "button";
  node.className = kind;
  node.textContent = text;
  return node;
}

function alert(): HTMLParagraphElement {
  const node = document.createElement("p");
  node.className = "denied";
  node.role = "alert";
  node.hidden = true;
  return node;
}

function fail(node: HTMLElement, reason: unknown): void {
  node.hidden = false;
  node.textContent = typeof reason === "string" ? reason : message(reason);
}

function message(reason: unknown): string {
  const code = problemCode(reason);
  if (code === "invalid_credentials") return t("auth.err.invalid");
  if (code === "csrf") return t("auth.err.csrf");
  if (code === "step_up_required") return t("auth.stepUp");
  if (code === "last_factor") return t("auth.err.lastFactor");
  if (code === "last_owner" || code === "last_admin") return t("auth.err.lastAdmin");
  if (code === "self_remove") return t("auth.err.self");
  if (code === "unavailable") return t("auth.err.unavailable");
  if (reason instanceof Error && reason.message === "passkey") return t("auth.err.noPasskey");
  return t("auth.err.generic");
}

function problemCode(reason: unknown): string {
  if (reason instanceof ApiError && reason.payload && typeof reason.payload === "object" && "code" in reason.payload) {
    const code = (reason.payload as { code?: unknown }).code;
    return typeof code === "string" ? code : "";
  }
  return "";
}

function focusHeading(screen: HTMLElement): void {
  const heading = screen.querySelector("h1");
  if (heading instanceof HTMLElement) heading.focus();
}

function mountSvg(host: HTMLElement, svg: string): void {
  const parsed = new DOMParser().parseFromString(svg, "image/svg+xml");
  if (parsed.documentElement.nodeName.toLowerCase() !== "svg") return;
  host.replaceChildren(document.importNode(parsed.documentElement, true));
}

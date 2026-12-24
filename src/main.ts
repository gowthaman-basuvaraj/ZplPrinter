import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { ask, open } from "@tauri-apps/plugin-dialog";

type Unit = "in" | "cm" | "mm";
type FileType = "png" | "pdf";
type Renderer = "offline" | "labelary";

const RENDERER_HINTS: Record<Renderer, string> = {
  offline: "Labels are drawn on this computer. Fast, private and works without internet.",
  labelary: "Labels are sent to api.labelary.com. Needs internet; use it to compare against Labelary's output.",
};

interface Config {
  isOn: boolean;
  renderer: Renderer;
  density: number;
  width: number;
  height: number;
  unit: Unit;
  host: string;
  port: number;
  bufferSize: number;
  keepTcpSocket: boolean;
  saveLabels: boolean;
  fileType: FileType;
  path: string | null;
  counter: number;
}

interface Status {
  running: boolean;
  address: string | null;
}

interface PrintedLabel {
  id: number;
  image: string;
  widthIn: number;
  heightIn: number;
  density: number;
  renderer: Renderer;
  peer: string | null;
  savedTo: string | null;
  receivedAt: number;
}

interface Notice {
  level: "info" | "success" | "error";
  message: string;
}

const $ = <T extends HTMLElement = HTMLElement>(sel: string) => document.querySelector<T>(sel)!;

const ui = {
  power: $<HTMLInputElement>("#power"),
  statusTitle: $("#status-title"),
  statusDetail: $("#status-detail"),
  feed: $("#feed"),
  empty: $("#empty"),
  emptyHint: $("#empty-hint"),
  clear: $<HTMLButtonElement>("#btn-clear"),
  toasts: $("#toasts"),
  settings: $<HTMLDialogElement>("#settings"),
  settingsForm: $<HTMLFormElement>("#settings-form"),
  settingsError: $("#settings-error"),
  test: $<HTMLDialogElement>("#test"),
  testForm: $<HTMLFormElement>("#test-form"),
};

let config: Config;

// ---------- toasts ----------

function toast(message: string, level: Notice["level"] = "info", ms = 2500) {
  const el = document.createElement("div");
  el.className = `toast toast-${level}`;
  el.textContent = message;
  ui.toasts.prepend(el);
  while (ui.toasts.children.length > 4) ui.toasts.lastElementChild!.remove();
  const timeout = level === "error" ? ms * 3 : ms;
  setTimeout(() => {
    el.classList.add("leaving");
    el.addEventListener("animationend", () => el.remove(), { once: true });
  }, timeout);
}

// ---------- status ----------

function renderStatus(status: Status) {
  ui.power.checked = status.running;
  document.body.classList.toggle("online", status.running);
  if (status.running && status.address) {
    ui.statusTitle.textContent = "Online";
    ui.statusDetail.textContent = `Listening on ${status.address}`;
  } else {
    ui.statusTitle.textContent = "Offline";
    ui.statusDetail.textContent = "Printer is not listening";
  }
  const host = config.host === "0.0.0.0" ? "127.0.0.1" : config.host;
  ui.emptyHint.textContent = `printf '^XA^FO50,50^A0N,50^FDHello^FS^XZ' | nc ${host} ${config.port}`;
}

async function setPower(on: boolean) {
  ui.power.disabled = true;
  try {
    const status = await invoke<Status>("set_printer_on", { on });
    renderStatus(status);
    toast(on ? `Printer started on ${status.address}` : "Printer stopped", on ? "success" : "info");
  } catch (e) {
    renderStatus({ running: false, address: null });
    toast(String(e), "error");
  } finally {
    ui.power.disabled = false;
  }
}

// ---------- label feed ----------

const PREVIEW_WIDTH = 380;

function fmtSize(inches: number) {
  const unit = config.unit;
  const value = inches * { in: 1, cm: 2.54, mm: 25.4 }[unit];
  return `${+value.toFixed(2)}`;
}

function addLabel(label: PrintedLabel) {
  const card = document.createElement("article");
  card.className = "label-card";

  const paper = document.createElement("div");
  paper.className = "paper";
  const img = document.createElement("img");
  img.src = label.image;
  img.alt = `Label ${label.id}`;
  img.width = PREVIEW_WIDTH;
  img.height = Math.round(PREVIEW_WIDTH * (label.heightIn / label.widthIn));
  paper.append(img);

  const meta = document.createElement("div");
  meta.className = "label-meta";
  const time = new Date(label.receivedAt).toLocaleTimeString();
  const parts = [
    `#${String(label.id).padStart(6, "0")}`,
    `${fmtSize(label.widthIn)} × ${fmtSize(label.heightIn)} ${config.unit}`,
    `${label.density} dpmm`,
    label.renderer === "labelary" ? "Labelary" : "offline",
    time,
    label.peer ? `from ${label.peer}` : "test print",
  ];
  meta.textContent = parts.join(" · ");

  card.append(paper, meta);
  if (label.savedTo) {
    const saved = document.createElement("div");
    saved.className = "label-saved";
    saved.textContent = `Saved to ${label.savedTo}`;
    saved.title = label.savedTo;
    card.append(saved);
  }

  ui.feed.insertBefore(card, ui.empty.nextSibling);
  ui.feed.scrollTo({ top: 0, behavior: "smooth" });
  updateEmpty();
}

function labelCount() {
  return ui.feed.querySelectorAll(".label-card").length;
}

function updateEmpty() {
  const n = labelCount();
  ui.empty.hidden = n > 0;
  ui.clear.disabled = n === 0;
}

async function clearLabels() {
  const n = labelCount();
  if (!n) return;
  const noun = n === 1 ? "label" : "labels";
  const ok = await ask(`Remove ${n} ${noun} from the window?`, {
    title: "Clear labels",
    kind: "warning",
    okLabel: "Clear",
  });
  if (!ok) return;
  ui.feed.querySelectorAll(".label-card").forEach((el) => el.remove());
  updateEmpty();
  toast(`${n} ${noun} removed`);
}

// ---------- settings ----------

type FormField = HTMLInputElement | HTMLSelectElement;
const field = (name: string) => ui.settingsForm.elements.namedItem(name) as FormField;

function syncSaveOptions() {
  const enabled = (field("saveLabels") as HTMLInputElement).checked;
  ui.settingsForm.querySelectorAll<HTMLElement>(".save-opts input, .save-opts select, .save-opts button")
    .forEach((el) => ((el as HTMLInputElement).disabled = !enabled));
}

function syncRendererHint() {
  $("#renderer-hint").textContent = RENDERER_HINTS[field("renderer").value as Renderer];
}

function openSettings() {
  for (const [key, value] of Object.entries(config)) {
    const el = field(key);
    if (!el) continue;
    if (el instanceof HTMLInputElement && el.type === "checkbox") el.checked = Boolean(value);
    else el.value = value == null ? "" : String(value);
  }
  ui.settingsError.textContent = "";
  syncSaveOptions();
  syncRendererHint();
  ui.settings.showModal();
}

function readSettings(): Config {
  const num = (n: string) => Number(field(n).value);
  const checked = (n: string) => (field(n) as HTMLInputElement).checked;
  return {
    ...config,
    renderer: field("renderer").value as Renderer,
    density: num("density"),
    width: num("width"),
    height: num("height"),
    unit: field("unit").value as Unit,
    host: field("host").value.trim(),
    port: num("port"),
    bufferSize: num("bufferSize"),
    keepTcpSocket: checked("keepTcpSocket"),
    saveLabels: checked("saveLabels"),
    fileType: field("fileType").value as FileType,
    path: field("path").value || null,
  };
}

async function saveSettings(e: SubmitEvent) {
  e.preventDefault();
  const next = readSettings();
  try {
    const status = await invoke<Status>("save_config", { config: next });
    config = await invoke<Config>("get_config");
    renderStatus(status);
    ui.settings.close();
    toast("Settings saved", "success");
  } catch (err) {
    ui.settingsError.textContent = String(err);
  }
}

async function choosePath() {
  const dir = await open({ directory: true, title: "Save labels to…", defaultPath: config.path ?? undefined });
  if (typeof dir === "string") field("path").value = dir;
}

// ---------- test print ----------

async function testPrint(e: SubmitEvent) {
  e.preventDefault();
  const zpl = (ui.testForm.elements.namedItem("zpl") as HTMLTextAreaElement).value;
  ui.test.close();
  try {
    await invoke("print_zpl", { zpl });
  } catch (err) {
    toast(String(err), "error");
  }
}

// ---------- wiring ----------

function wireDialog(dialog: HTMLDialogElement) {
  dialog.querySelectorAll("[data-close]").forEach((b) => b.addEventListener("click", () => dialog.close()));
  // Close when clicking the backdrop.
  dialog.addEventListener("click", (e) => {
    if (e.target === dialog) dialog.close();
  });
}

async function init() {
  const win = getCurrentWindow();
  $("#win-min").addEventListener("click", () => win.minimize());
  $("#win-close").addEventListener("click", () => win.close());

  ui.power.addEventListener("change", () => setPower(ui.power.checked));
  ui.clear.addEventListener("click", clearLabels);
  $("#btn-settings").addEventListener("click", openSettings);
  $("#btn-test").addEventListener("click", () => ui.test.showModal());
  $("#btn-path").addEventListener("click", choosePath);
  field("saveLabels").addEventListener("change", syncSaveOptions);
  field("renderer").addEventListener("change", syncRendererHint);
  ui.settingsForm.addEventListener("submit", saveSettings);
  ui.testForm.addEventListener("submit", testPrint);
  wireDialog(ui.settings);
  wireDialog(ui.test);

  window.addEventListener("focus", () => document.body.classList.remove("blurred"));
  window.addEventListener("blur", () => document.body.classList.add("blurred"));

  await listen<PrintedLabel>("label", (e) => addLabel(e.payload));
  await listen<Notice>("notice", (e) => toast(e.payload.message, e.payload.level, 1500));

  config = await invoke<Config>("get_config");
  renderStatus(await invoke<Status>("get_status"));
  updateEmpty();
  if (config.isOn) await setPower(true);
}

init().catch((e) => toast(String(e), "error"));

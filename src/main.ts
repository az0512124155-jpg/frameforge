import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";

type Provider = "claude" | "gpt";
type Model = { provider: Provider; model: string; effort: string };
type Settings = {
  primary: Model; helper: Model; mode: string; research: boolean; research_model: string;
  render_on: string; samples: number; review_rounds: number;
};
type Question = { q: string; options: string[] };
type Answer = { q: string; a: string };
type Progress = { stage: string; message: string; progress: number | null; file: string | null };

const MODELS: Record<Provider, string[]> = {
  claude: ["claude-opus-5-6", "claude-fable-5-2", "claude-sonnet-5-6", "claude-haiku-5-5"],
  gpt: ["gpt-6.3-astra"],
};
const EFFORT = [["low", "נמוך"], ["medium", "בינוני"], ["high", "גבוה"], ["xhigh", "גבוה מאוד"], ["max", "מרבי"]];
const MAX_ROUNDS = 2;

const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;
const el = <K extends keyof HTMLElementTagNameMap>(tag: K, props: Partial<HTMLElementTagNameMap[K]> = {}, ...kids: (Node | string)[]) => {
  const e = Object.assign(document.createElement(tag), props);
  e.append(...kids);
  return e;
};

let settings: Settings;
let dir = "";
let reference = "";
let answers: Answer[] = [];
let asked: Question[] = [];
let round = 1;
let retry: () => void = () => {};

function step(id: string) {
  for (const s of ["briefStep", "questionStep", "workStep"]) $(s).hidden = s !== id;
  const h = $(id).querySelector("h1")!;
  h.tabIndex = -1;
  h.focus();
}

function busy(title: string) {
  $("workTitle").textContent = title;
  $("now").textContent = "";
  $("now").className = "";
  $("bar").hidden = false;
  $("bar").removeAttribute("value");
  $("cancel").hidden = false;
  for (const b of ["folder", "again", "retry"]) $(b).hidden = true;
  step("workStep");
}

function failed(e: unknown, again: () => void) {
  $("workTitle").textContent = "העבודה נעצרה";
  $("now").textContent = String(e);
  $("now").className = "error";
  $("bar").hidden = $("cancel").hidden = true;
  $("folder").hidden = !dir;
  $("retry").hidden = $("again").hidden = false;
  retry = again;
}

const brief = () => $<HTMLTextAreaElement>("brief").value.trim();

async function start() {
  busy("מתחילים");
  try {
    dir = await invoke<string>("new_project");
    answers = [];
    round = 1;
    if (reference) await invoke("analyze", { dir, reference });
  } catch (e) { return failed(e, start); }
  await nextQuestions();
}

async function nextQuestions() {
  busy("מכינים שאלות");
  try {
    asked = round > MAX_ROUNDS ? [] : await invoke<Question[]>("questions", { dir, brief: brief(), answers, round });
  } catch (e) { return failed(e, nextQuestions); }
  if (!asked.length) return film();
  $("questions").replaceChildren(...asked.map((q, i) => {
    const other = el("input", { type: "text", name: `other${i}`, ariaLabel: "תשובה אחרת", placeholder: "תשובה אחרת" });
    other.oninput = () => { if (other.value) box.querySelectorAll<HTMLInputElement>("[type=radio]").forEach(r => (r.checked = false)); };
    const box = el("fieldset", {}, el("legend", { textContent: q.q }),
      ...q.options.map(o => {
        const r = el("input", { type: "radio", name: `q${i}`, value: o });
        r.onchange = () => (other.value = "");
        return el("label", {}, r, o);
      }), other);
    return box;
  }));
  step("questionStep");
}

function collect() {
  const f = new FormData($<HTMLFormElement>("questionStep"));
  asked.forEach((q, i) => {
    const a = String(f.get(`other${i}`) || f.get(`q${i}`) || "").trim();
    answers.push({ q: q.q, a: a || "לבחירת הבמאי" });
  });
  round++;
}

async function film() {
  busy("יוצרים את הסרטון");
  $("stage").replaceChildren();
  try {
    const file = await invoke<string>("make_film", { dir, brief: brief(), answers });
    $("workTitle").textContent = "הסרטון מוכן";
    $("bar").hidden = $("cancel").hidden = true;
    $("folder").hidden = $("again").hidden = false;
    $("stage").replaceChildren(el("video", { src: convertFileSrc(file), controls: true }));
  } catch (e) { failed(e, film); }
}

function modelPicker(key: "primary" | "helper", title: string) {
  const m = settings[key];
  const provider = el("select", {}, new Option("Claude", "claude"), new Option("GPT", "gpt"));
  const list = el("datalist", { id: `${key}List` });
  const model = el("input", { dir: "ltr", value: m.model, required: true });
  model.setAttribute("list", list.id);
  const effort = el("select", {}, ...EFFORT.map(([v, t]) => new Option(t, v)));
  const fill = () => list.replaceChildren(...MODELS[provider.value as Provider].map(x => new Option(x, x)));
  provider.value = m.provider;
  effort.value = m.effort;
  fill();
  provider.onchange = () => { fill(); model.value = MODELS[provider.value as Provider][0]; };
  return {
    node: el("fieldset", {}, el("legend", { textContent: title }), el("label", {}, "חברה", provider), el("label", {}, "מודל", model, list), el("label", {}, "רמת מאמץ", effort)),
    read: (): Model => ({ provider: provider.value as Provider, model: model.value.trim(), effort: effort.value }),
  };
}

let pickers: ReturnType<typeof modelPicker>[] = [];
const radio = (name: string) => document.querySelector<HTMLInputElement>(`#settings [name=${name}]:checked`)!.value;
const setRadio = (name: string, v: string) => (document.querySelector<HTMLInputElement>(`#settings [name=${name}][value=${v}]`)!.checked = true);

function showTeam() {
  const { primary: p, helper: h, mode } = settings;
  $("team").textContent = mode === "solo" ? p.model : `${p.model} + ${h.model}`;
}

async function openSettings() {
  pickers = [modelPicker("primary", "מודל ראשי"), modelPicker("helper", "מודל עוזר")];
  $("models").replaceChildren(...pickers.map(p => p.node));
  setRadio("mode", settings.mode);
  setRadio("render", settings.render_on);
  $<HTMLInputElement>("research").checked = settings.research;
  $<HTMLInputElement>("researchModel").value = settings.research_model;
  $<HTMLSelectElement>("samples").value = String(settings.samples);
  $<HTMLSelectElement>("rounds").value = String(settings.review_rounds);
  $("settingsError").textContent = "";
  $<HTMLDialogElement>("settings").showModal();
  const tools = await invoke<{ name: string; path: string | null }[]>("list_tools");
  $("tools").replaceChildren(...tools.map(t => el("li", { className: t.path ? "ok" : "missing" }, el("bdi", { textContent: t.name }), t.path ? " מותקן" : " לא נמצא")));
  const models = await invoke<string[]>("opencode_models");
  $("ocModels").replaceChildren(...models.map(m => new Option(m, m)));
}

$("save").onclick = async () => {
  const next: Settings = {
    primary: pickers[0].read(), helper: pickers[1].read(), mode: radio("mode"), render_on: radio("render"),
    research: $<HTMLInputElement>("research").checked, research_model: $<HTMLInputElement>("researchModel").value.trim(),
    samples: Number($<HTMLSelectElement>("samples").value), review_rounds: Number($<HTMLSelectElement>("rounds").value),
  };
  if (!next.primary.model || !next.helper.model || (next.research && !next.research_model)) {
    $("settingsError").textContent = "צריך לבחור מודל בכל שדה פעיל";
    return;
  }
  try {
    await invoke("save_settings", { settings: next });
    settings = next;
    showTeam();
    $<HTMLDialogElement>("settings").close();
  } catch (e) { $("settingsError").textContent = `השמירה נכשלה: ${e}`; }
};

function setReference(path: string) {
  reference = path;
  $("refName").textContent = path ? path.split(/[\\/]/).pop()! : "סרטון או תמונה, לא חובה";
  $("clearRef").hidden = !path;
}

$("openSettings").onclick = openSettings;
$("pickRef").onclick = async () => {
  const f = await open({ filters: [{ name: "סרטון או תמונה", extensions: ["mp4", "mov", "webm", "mkv", "png", "jpg", "jpeg", "webp"] }] });
  if (typeof f === "string") setReference(f);
};
$("clearRef").onclick = () => setReference("");
$("briefStep").onsubmit = e => { e.preventDefault(); if (brief()) start(); };
$("questionStep").onsubmit = e => { e.preventDefault(); collect(); nextQuestions(); };
$("skip").onclick = () => { collect(); film(); };
$("cancel").onclick = () => { $("now").textContent = "מבטל"; invoke("cancel"); };
$("folder").onclick = () => invoke("open_folder", { dir }).catch(e => ($("now").textContent = String(e)));
$("again").onclick = () => { $("stage").replaceChildren(); $("log").replaceChildren(); step("briefStep"); };
$("retry").onclick = () => retry();

await listen<Progress>("progress", ({ payload: p }) => {
  $("now").textContent = p.message;
  const bar = $<HTMLProgressElement>("bar");
  if (p.progress === null) {
    bar.removeAttribute("value");
    $("log").append(el("li", { textContent: p.message }));
  } else bar.value = p.progress;
  if (p.file && p.stage === "preview") $("stage").replaceChildren(el("img", { src: convertFileSrc(p.file), alt: "פריימים מהתצוגה המקדימה לפי סדר הזמן" }));
});
settings = await invoke<Settings>("get_settings");
showTeam();

import "@fontsource-variable/rubik";
import "./style.css";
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
type Plan = { title?: string; mood?: string; duration: number; width: number; height: number; shots: { start: number; end: number; label?: string; action: string }[] };
type Film = { dir: string; film: string; poster: string | null; plan: Plan };

const MODELS: Record<Provider, string[]> = {
  claude: ["claude-opus-5-6", "claude-fable-5-2", "claude-sonnet-5-6", "claude-haiku-5-5"],
  gpt: ["gpt-6.3-astra"],
};
const EFFORT = [["low", "נמוך"], ["medium", "בינוני"], ["high", "גבוה"], ["xhigh", "גבוה מאוד"], ["max", "מרבי"]];
const STAGES = [["research", "מחקר"], ["plan", "תסריט"], ["scene", "סצנה"], ["audio", "סאונד"], ["review", "ביקורת"], ["render", "רינדור"], ["finish", "עריכה"]];
const RATIOS: Record<string, [string, number]> = { "16:9": ["רוחבי", 16 / 9], "9:16": ["אנכי", 9 / 16], "1:1": ["ריבועי", 1] };
const MAX_ROUNDS = 2;

const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;
const el = <K extends keyof HTMLElementTagNameMap>(tag: K, props: Record<string, unknown> = {}, ...kids: (Node | string)[]) => {
  const e = Object.assign(document.createElement(tag), props);
  e.append(...kids);
  return e;
};
const time = (s: number) => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, "0")}`;

// Kept here because the slate leaves the document while a film or a preview is in the viewer.
const slate = $("slate"), now = $("now"), look = $("look");

let settings: Settings;
let dir = "";
let reference = "";
let working = false;
let answers: Answer[] = [];
let asked: Question[] = [];
let picks: string[] = [];
let round = 1;
let retry: () => void = () => {};
let films: Film[] = [];
let shown = ""; // folder of the film on screen
let timer = 0;

/* Views */

function show(view: "compose" | "ask" | "studio") {
  for (const v of ["compose", "ask", "studio"]) $(v).hidden = v !== view;
  const current = view === "studio" ? shown : "";
  document.querySelectorAll<HTMLElement>("#library .film").forEach(b => b.ariaCurrent = String(b.dataset.dir === current));
  $("live").ariaCurrent = String(working && (view !== "studio" || shown === dir));
}

function setWorking(on: boolean) {
  working = on;
  $("live").hidden = !on;
  $<HTMLButtonElement>("newFilm").disabled = on;
}

/* Library */

async function loadLibrary() {
  films = await invoke<Film[]>("library");
  $("library").replaceChildren(...films.map(f => {
    const thumb = el("span", { className: "thumb" });
    if (f.poster) thumb.append(el("img", { src: convertFileSrc(f.poster), alt: "" }));
    const b = el("button", { className: "film", type: "button" }, thumb, el("span", {}, el("b", { textContent: f.plan.title || "ללא שם" }), el("small", { textContent: time(f.plan.duration) })));
    b.dataset.dir = f.dir;
    b.onclick = () => showFilm(f);
    return b;
  }));
  if (!films.length) $("library").append(el("p", { textContent: "הסרטונים שתיצור יישמרו כאן." }));
}

function showFilm(f: Film) {
  shown = f.dir;
  $("studio").className = "view finished";
  $("filmTitle").textContent = f.plan.title || "ללא שם";
  $("clock").textContent = `${f.plan.width}×${f.plan.height}, ${f.plan.duration} שניות`;
  $("folder").hidden = false;
  $("cancel").hidden = $("retry").hidden = $("bar").hidden = true;
  const video = el("video", { src: convertFileSrc(f.film), controls: true });
  if (f.poster) video.poster = convertFileSrc(f.poster);
  viewer(video);
  shots(f.plan, video);
  show("studio");
}

/* Compose */

const brief = () => $<HTMLTextAreaElement>("brief").value.trim();
const picked = (name: string) => document.querySelector<HTMLInputElement>(`input[name=${name}]:checked`)!.value;

function segment(id: string, options: [string, string | Node][], chosen: string) {
  $(id).append(el("div", {}, ...options.map(([value, label]) => el("label", {}, el("input", { type: "radio", name: id, value, checked: value === chosen, onchange: finder }), label))));
}

function finder() {
  const r = picked("ratio");
  $("frame").style.setProperty("--ratio", String(RATIOS[r][1]));
  $("frameRatio").textContent = r;
  $("frameTime").textContent = `0:00 / ${time(Number(picked("length")))}`;
  $("frameText").textContent = brief();
}

function setReference(path: string) {
  reference = path;
  $("refName").textContent = path ? path.split(/[\\/]/).pop()! : "סרטון או תמונה בסגנון שאהבת";
  $("clearRef").hidden = !path;
}

function showCrew() {
  const { primary: p, helper: h, mode, research, research_model } = settings;
  const member = (role: string, name: string) => el("span", {}, el("small", { textContent: role }), el("bdi", { textContent: name }));
  $("crew").replaceChildren(member("ראשי", p.model), ...(mode === "solo" ? [] : [member(mode === "collab" ? "שותף" : "מבקר", h.model)]),
    ...(research ? [member("מחקר", research_model.split("/").pop()!)] : []));
}

/* Questions */

async function start() {
  setWorking(true);
  begin("מכינים את הבריף");
  try {
    dir = shown = await invoke<string>("new_project");
    const voice = picked("voice");
    answers = [
      { q: "יחס תמונה", a: picked("ratio") },
      { q: "אורך", a: `${picked("length")} שניות` },
      { q: "קריינות", a: voice === "none" ? "ללא קריינות" : voice === "he" ? "בעברית" : "באנגלית" },
    ];
    round = 1;
    if (reference) await invoke("analyze", { dir, reference });
  } catch (e) { return failed(e, start); }
  await nextQuestions();
}

async function nextQuestions() {
  begin("מכינים לך שאלות");
  try {
    asked = round > MAX_ROUNDS ? [] : await invoke<Question[]>("questions", { dir, brief: brief(), answers, round });
  } catch (e) { return failed(e, nextQuestions); }
  if (!asked.length) return film();
  picks = [];
  question();
}

function question() {
  const i = picks.length;
  const q = asked[i];
  $("liveNow").textContent = "ממתין לתשובות שלך";
  $("askCount").textContent = `שאלה ${i + 1} מתוך ${asked.length}`;
  $("askText").textContent = q.q;
  $("options").replaceChildren(...q.options.map((o, n) => el("button", { type: "button", onclick: () => answer(o) }, el("kbd", { textContent: "אבגדהו"[n] ?? "" }), o)));
  $<HTMLInputElement>("other").value = "";
  $("back").hidden = !i;
  $("answers").replaceChildren(...[...answers, ...picks.map((a, n) => ({ q: asked[n].q, a }))].flatMap(x => [el("dt", { textContent: x.q }), el("dd", { textContent: x.a })]));
  show("ask");
  $("askText").focus();
}

function answer(a: string) {
  picks.push(a);
  if (picks.length < asked.length) return question();
  keepAnswers();
  nextQuestions();
}

function keepAnswers() {
  answers.push(...picks.map((a, i) => ({ q: asked[i].q, a })));
  picks = [];
  round++;
}

/* Production */

function begin(title: string) {
  $("studio").className = "view";
  shown = dir;
  $("filmTitle").textContent = title;
  now.textContent = look.textContent = $("clock").textContent = "";
  now.className = "";
  $("stages").replaceChildren();
  $("shots").replaceChildren();
  $("log").replaceChildren();
  $("bar").hidden = $("folder").hidden = $("retry").hidden = true;
  $("cancel").hidden = false;
  viewer(slate);
  show("studio");
  clearInterval(timer);
}

const viewer = (node: HTMLElement) => $("viewer").replaceChildren(node);

function shots(plan: Plan, video?: HTMLVideoElement) {
  $("shots").replaceChildren(...plan.shots.map((s, i) => {
    const body = [el("b", { textContent: `שוט ${i + 1}` }), el("small", { textContent: `${time(s.start)}–${time(s.end)}` }), el("span", { dir: "auto", textContent: s.label || s.action })];
    const li = el("li", {}, ...(video ? [el("button", { type: "button", onclick: () => { video.currentTime = s.start; video.play(); } }, ...body)] : body));
    li.style.flexGrow = String(Math.max(0.5, s.end - s.start));
    return li;
  }));
}

function mark(stage: string, finished: boolean) {
  const id = stage === "preview" ? "scene" : stage;
  const items = [...$("stages").children] as HTMLElement[];
  const at = items.findIndex(x => x.dataset.id === id);
  if (at < 0) return;
  if (id !== "audio") items.forEach((x, i) => {
    // Sound is made in parallel with the scene, so it only ends when it says so or when rendering starts.
    if (i < at && (x.dataset.id !== "audio" || at > 4)) x.className = "done";
    if (i > at && x.className === "on" && x.dataset.id !== "audio") x.className = "";
  });
  items[at].className = finished ? "done" : "on";
  items.forEach(x => (x.ariaCurrent = x.className === "on" ? "step" : null));
}

async function film() {
  begin("הסרטון שלך בהפקה");
  $("stages").replaceChildren(...STAGES.filter(([id]) => id !== "research" || settings.research).map(([id, name]) => {
    const li = el("li", {}, el("i"), name);
    li.dataset.id = id;
    return li;
  }));
  const t0 = Date.now();
  timer = setInterval(() => { if (shown === dir) $("clock").textContent = time((Date.now() - t0) / 1000); }, 1000);
  try {
    await invoke<string>("make_film", { dir, brief: brief(), answers });
    clearInterval(timer);
    setWorking(false);
    await loadLibrary();
    const f = films.find(x => x.dir === dir);
    if (f) showFilm(f);
  } catch (e) { failed(e, film); }
}

function failed(e: unknown, again: () => void) {
  clearInterval(timer);
  setWorking(false);
  shown = dir;
  $("filmTitle").textContent = "ההפקה נעצרה";
  now.textContent = String(e);
  now.className = "error";
  viewer(slate);
  $("bar").hidden = $("cancel").hidden = true;
  $("folder").hidden = !dir;
  $("retry").hidden = false;
  retry = () => { setWorking(true); again(); };
  show("studio");
}

function onProgress(p: Progress) {
  $("liveNow").textContent = p.message;
  if (shown !== dir) return;
  if (p.progress !== null) {
    $("bar").hidden = false;
    $<HTMLProgressElement>("bar").value = p.progress;
    now.textContent = p.message;
    mark(p.stage, false);
    return;
  }
  now.textContent = p.message;
  mark(p.stage, p.stage === "audio" && !!p.file);
  $("log").prepend(el("li", {}, el("time", { textContent: new Date().toLocaleTimeString("he", { hour: "2-digit", minute: "2-digit" }) }), el("span", { textContent: p.message })));
  if (p.stage === "plan" && p.file) invoke<Plan>("get_plan", { dir }).then(plan => {
    $("filmTitle").textContent = $("liveTitle").textContent = plan.title || "הסרטון שלך";
    look.textContent = plan.mood ?? "";
    shots(plan);
  }).catch(() => {});
  if (p.stage === "preview" && p.file) viewer(el("figure", {}, el("img", { src: convertFileSrc(p.file), alt: "פריימים מהסרטון לפי סדר הזמן" }), el("figcaption", { textContent: "טיוטה ברזולוציה נמוכה" })));
}

/* Settings */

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

async function openSettings() {
  pickers = [modelPicker("primary", "מודל ראשי"), modelPicker("helper", "מודל עוזר")];
  $("models").replaceChildren(...pickers.map(p => p.node));
  document.querySelector<HTMLInputElement>(`#settings [name=mode][value=${settings.mode}]`)!.checked = true;
  $<HTMLSelectElement>("renderOn").value = settings.render_on;
  $<HTMLInputElement>("research").checked = settings.research;
  $<HTMLInputElement>("researchModel").value = settings.research_model;
  $<HTMLSelectElement>("samples").value = String(settings.samples);
  $<HTMLSelectElement>("rounds").value = String(settings.review_rounds);
  $("settingsError").textContent = "";
  $<HTMLDialogElement>("settings").showModal();
  const tools = await invoke<{ name: string; path: string | null }[]>("list_tools");
  $("tools").replaceChildren(...tools.map(t => el("li", { className: t.path ? "" : "missing" }, el("bdi", { textContent: t.name }), el("small", { textContent: t.path ? "מותקן" : "לא נמצא" }))));
  const models = await invoke<string[]>("opencode_models");
  $("ocModels").replaceChildren(...models.map(m => new Option(m, m)));
}

$("save").onclick = async () => {
  const next: Settings = {
    primary: pickers[0].read(), helper: pickers[1].read(), mode: picked("mode"), render_on: $<HTMLSelectElement>("renderOn").value,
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
    showCrew();
    $<HTMLDialogElement>("settings").close();
  } catch (e) { $("settingsError").textContent = `השמירה נכשלה: ${e}`; }
};

/* Wiring */

segment("ratio", Object.entries(RATIOS).map(([r, [name, n]]) => {
  const shape = el("i");
  shape.style.setProperty("--ratio", String(n));
  return [r, el("span", {}, shape, name)];
}), "16:9");
segment("length", ["6", "8", "10", "15", "20"].map(s => [s, s]), "10");
segment("voice", [["he", "עברית"], ["en", "אנגלית"], ["none", "ללא"]], "he");
setReference("");
finder();

$("openSettings").onclick = openSettings;
$("brief").oninput = finder;
$("pickRef").onclick = async () => {
  const f = await open({ filters: [{ name: "סרטון או תמונה", extensions: ["mp4", "mov", "webm", "mkv", "png", "jpg", "jpeg", "webp"] }] });
  if (typeof f === "string") setReference(f);
};
$("clearRef").onclick = () => setReference("");
$("compose").onsubmit = e => { e.preventDefault(); if (brief() && !working) start(); };
$("newFilm").onclick = () => { show("compose"); $("brief").focus(); };
$("otherForm").onsubmit = e => { e.preventDefault(); const v = $<HTMLInputElement>("other").value.trim(); if (v) answer(v); };
$("back").onclick = () => { picks.pop(); question(); };
$("skip").onclick = () => { keepAnswers(); film(); };
$("cancel").onclick = () => { now.textContent = "עוצרים"; invoke("cancel"); };
$("folder").onclick = () => invoke("open_folder", { dir: shown }).catch(e => ($("clock").textContent = String(e)));
$("retry").onclick = () => retry();
$("live").onclick = () => {
  if (shown === dir) return show($("askText").textContent && picks.length < asked.length && $("stages").children.length === 0 ? "ask" : "studio");
  shown = dir;
  $("studio").className = "view";
  $("filmTitle").textContent = $("liveTitle").textContent;
  $("folder").hidden = $("retry").hidden = true;
  $("cancel").hidden = false;
  viewer(slate);
  now.textContent = $("liveNow").textContent;
  invoke<Plan>("get_plan", { dir }).then(p => shots(p)).catch(() => $("shots").replaceChildren());
  show($("stages").children.length ? "studio" : "ask");
};

await listen<Progress>("progress", e => onProgress(e.payload));
settings = await invoke<Settings>("get_settings");
showCrew();
await loadLibrary();

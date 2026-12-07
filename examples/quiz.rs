//! Build out/quiz.html: ear-training games for the sounds in the glossary.
//!
//! Run:  cargo run --release --example quiz && open out/quiz.html
//!
//! Four games (see `synth::quiz` for how each is built):
//!
//! - **What changed?** Two versions of a sound, one setting different.
//! - **Name it.** One sound, four words.
//! - **Take it apart.** Name each of a sound's six parts.
//! - **Match it.** Hear the targets for `synth match`.
//!
//! Every sound is rendered here ahead of time (a few hundred short WAVs);
//! the page is plain HTML and JavaScript that picks rounds from them, keeps
//! score, and serves the things you get wrong more often. Your progress is
//! kept in the browser (localStorage), so it survives regenerating the
//! page. A different `SEED` deals a fresh set of rounds.

use std::fmt::Write as _;
use std::path::Path;

use synth::quiz::ab::{self, Param};
use synth::quiz::name::{self, Term};
use synth::quiz::parts::{self, SECTIONS};
use synth::quiz::score;
use synth::quiz::{toml_diff, Rng, Sketch, RATE};

const OUT: &str = "out/quiz";
const SEED: u64 = 2026;
/// Base sounds per difficulty level for "What changed?": each gives 10
/// questions (5 settings × 2 directions).
const AB_SETS: usize = 8;
const NAME_ROUNDS_PER_TERM: usize = 3;
const PARTS_ROUNDS: usize = 40;

/// Renders sketches to WAV files and counts them.
struct Renderer {
    count: usize,
}

impl Renderer {
    /// Render `sketch` to out/quiz/`name`.wav; returns its path from the page.
    fn save(&mut self, name: &str, sketch: &Sketch) -> anyhow::Result<String> {
        write_wav16(&Path::new(OUT).join(format!("{name}.wav")), &sketch.render())?;
        self.count += 1;
        Ok(format!("quiz/{name}.wav"))
    }
}

/// 16-bit WAV: half the size of the float files elsewhere in out/, and
/// these sounds are already level-matched well below full scale. Stereo,
/// with the same samples in both channels, so every player puts it in both
/// ears.
fn write_wav16(path: &Path, samples: &[f32]) -> anyhow::Result<()> {
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: RATE as u32,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(path, spec)?;
    for &s in samples {
        let s = (s.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
        w.write_sample(s)?;
        w.write_sample(s)?;
    }
    w.finalize()?;
    Ok(())
}

/// A JavaScript string literal. `<` is escaped so nothing can close the
/// <script> tag early.
fn js(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '<' => out.push_str("\\u003c"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn list(items: impl IntoIterator<Item = String>) -> String {
    format!("[{}]", items.into_iter().collect::<Vec<_>>().join(","))
}

fn main() -> anyhow::Result<()> {
    // Start clean, so rounds from an older seed can't linger.
    let _ = std::fs::remove_dir_all(OUT);
    std::fs::create_dir_all(OUT)?;
    let mut rng = Rng::new(SEED);
    let mut r = Renderer { count: 0 };
    let mut data = String::from("const DATA = {\n");

    // What changed?
    let params = list(Param::ALL.iter().map(|p| {
        format!(
            "{{id:{},setting:{},more:{},less:{},listen:{},glossary:{}}}",
            js(p.id()),
            js(p.setting()),
            js(p.more()),
            js(p.less()),
            js(p.listen()),
            js(p.glossary())
        )
    }));
    let mut sets = Vec::new();
    for level in 1..=ab::LEVELS {
        for i in 0..AB_SETS {
            let set = ab::set(&mut rng, level);
            let base = r.save(&format!("ab_{level}_{i}_base"), &set.base)?;
            let mut raised = Vec::new();
            for (param, sketch) in &set.raised {
                let wav = r.save(&format!("ab_{level}_{i}_{}", param.id()), sketch)?;
                let (up, down) =
                    (toml_diff(&set.base.toml(), &sketch.toml()), toml_diff(&sketch.toml(), &set.base.toml()));
                raised.push(format!(
                    "{}:{{wav:{},up:{},down:{}}}",
                    param.id(),
                    js(&wav),
                    js(&up.join("; ")),
                    js(&down.join("; "))
                ));
            }
            sets.push(format!("{{level:{level},base:{},raised:{{{}}}}}", js(&base), raised.join(",")));
        }
    }
    writeln!(data, "ab:{{levels:{},params:{params},sets:{}}},", ab::LEVELS, list(sets))?;

    // Name it.
    let terms = Term::ALL
        .iter()
        .map(|t| format!("{}:{{name:{},means:{},glossary:{}}}", t.id(), js(t.name()), js(t.means()), js(t.glossary())))
        .collect::<Vec<_>>()
        .join(",");
    let mut rounds = Vec::new();
    for term in Term::ALL {
        for i in 0..NAME_ROUNDS_PER_TERM {
            let round = name::round(&mut rng, term);
            let wav = r.save(&format!("name_{}_{i}", term.id()), &round.sound)?;
            let without = r.save(&format!("name_{}_{i}_without", term.id()), &round.without)?;
            rounds.push(format!(
                "{{term:{},options:{},wav:{},without:{},diff:{},toml:{}}}",
                js(&term.id()),
                list(round.options.iter().map(|o| js(&o.id()))),
                js(&wav),
                js(&without),
                list(toml_diff(&round.without.toml(), &round.sound.toml()).iter().map(|l| js(l))),
                js(&round.sound.toml())
            ));
        }
    }
    writeln!(data, "name:{{terms:{{{terms}}},rounds:{}}},", list(rounds))?;

    // Take it apart.
    let sections = list(SECTIONS.iter().map(|s| {
        format!(
            "{{name:{},options:{},hints:{}}}",
            js(s.name),
            list(s.options.iter().map(|o| js(o))),
            list(s.hints.iter().map(|h| js(h)))
        )
    }));
    let mut shelf: Vec<Vec<String>> = SECTIONS.iter().map(|s| vec![String::new(); s.options.len()]).collect();
    for (s, o, sketch) in parts::shelf() {
        shelf[s][o] = js(&r.save(&format!("shelf_{s}_{o}"), &sketch)?);
    }
    let shelf = list(shelf.into_iter().map(list));
    let mut rounds = Vec::new();
    for i in 0..PARTS_ROUNDS {
        let (choice, sketch) = parts::random(&mut rng);
        let wav = r.save(&format!("parts_{i}"), &sketch)?;
        rounds.push(format!(
            "{{choice:{},wav:{},toml:{}}}",
            list(choice.iter().map(|c| c.to_string())),
            js(&wav),
            js(&sketch.toml())
        ));
    }
    writeln!(data, "parts:{{sections:{sections},shelf:{shelf},rounds:{}}},", list(rounds))?;

    // Match it.
    let starter = r.save("match_starter", &score::starter())?;
    let targets = list(score::targets().iter().map(|t| {
        let wav = r.save(&format!("match_{}", t.number), &t.sketch).expect("writing a target WAV");
        format!("{{n:{},differs:{},wav:{},toml:{}}}", t.number, t.differs, js(&wav), js(&t.sketch.toml()))
    }));
    writeln!(data, "match:{{matched:{},starter:{},targets:{targets}}},", score::MATCHED, js(&starter))?;
    data.push_str("};\n");

    let html = format!("{HEAD}<script>\n{data}{APP}</script>\n</body></html>\n");
    std::fs::write("out/quiz.html", html)?;
    println!("wrote out/quiz.html ({} sounds)", r.count);
    Ok(())
}

const HEAD: &str = r##"<!doctype html>
<html lang=en><head><meta charset=utf-8>
<meta name=viewport content="width=device-width, initial-scale=1">
<title>Ear Training</title>
<style>
:root { --bg: #fafaf8; --fg: #1d1d1b; --muted: #6b6b66; --card: #ffffff; --line: #e4e4df; --code: #f3f3ef;
        --accent: #0b5cad; --accent-ink: #ffffff; --good: #1d7a3a; --good-bg: #e3f3e7; --bad: #b3261e; --bad-bg: #fbe7e5; }
@media (prefers-color-scheme: dark) {
  :root { --bg: #161615; --fg: #ececea; --muted: #9a9a94; --card: #1f1f1e; --line: #33332f; --code: #262624;
          --accent: #6cb2ff; --accent-ink: #0d1a26; --good: #6fd08c; --good-bg: #17301f; --bad: #ff8a80; --bad-bg: #3a1b19; }
}
* { box-sizing: border-box; }
body { margin: 0 auto; max-width: 860px; padding: 24px 16px 64px; background: var(--bg); color: var(--fg);
       font: 15px/1.5 -apple-system, system-ui, sans-serif; }
h1 { margin: 0 0 4px; font-size: 22px; }
.sub, .muted { color: var(--muted); }
.sub { margin: 0 0 16px; }
a { color: inherit; }
nav.tabs { display: flex; gap: 4px; border-bottom: 1px solid var(--line); margin-bottom: 16px; overflow-x: auto; }
nav.tabs button { border: 0; background: none; color: var(--muted); padding: 8px 12px; font: inherit; cursor: pointer;
                  border-bottom: 2px solid transparent; white-space: nowrap; }
nav.tabs button.on { color: var(--fg); border-bottom-color: var(--accent); font-weight: 600; }
.card { background: var(--card); border: 1px solid var(--line); border-radius: 8px; padding: 16px; margin-bottom: 16px; }
.card h2 { margin: 0 0 8px; font-size: 17px; }
.card h3 { margin: 14px 0 8px; font-size: 15px; }
.meta { font-size: 13px; color: var(--muted); margin: 0 0 10px; }
button.btn { font: inherit; padding: 8px 14px; border-radius: 6px; border: 1px solid var(--line); background: var(--code);
             color: var(--fg); cursor: pointer; }
button.btn:hover:not(:disabled) { border-color: var(--accent); }
button.btn:disabled { cursor: default; opacity: 0.75; }
button.play { min-width: 96px; font-weight: 600; }
button.play.playing { background: var(--accent); color: var(--accent-ink); border-color: var(--accent); }
button.primary { background: var(--accent); color: var(--accent-ink); border-color: var(--accent); font-weight: 600; }
button.right { background: var(--good-bg); border-color: var(--good); color: var(--good); }
button.wrong { background: var(--bad-bg); border-color: var(--bad); color: var(--bad); }
.row { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; }
.answers { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 8px; }
.answers.four { grid-template-columns: repeat(2, minmax(0, 1fr)); }
.feedback { margin-top: 14px; padding: 12px 14px; border-radius: 6px; border: 1px solid var(--line); }
.feedback.good { background: var(--good-bg); border-color: var(--good); }
.feedback.bad { background: var(--bad-bg); border-color: var(--bad); }
.feedback p { margin: 0 0 8px; }
.verdict { font-weight: 600; }
code, pre { font-family: ui-monospace, Menlo, monospace; font-size: 13px; }
code { background: var(--code); border-radius: 4px; padding: 1px 5px; }
pre { background: var(--code); border-radius: 6px; padding: 10px 12px; overflow-x: auto; margin: 8px 0; }
.section { display: grid; grid-template-columns: 110px minmax(0, 1fr); gap: 8px; align-items: start; padding: 8px 0;
           border-top: 1px solid var(--line); }
.section:first-of-type { border-top: 0; }
.section .name { font-weight: 600; padding-top: 6px; }
.chips { display: flex; flex-wrap: wrap; gap: 6px; }
.chips button { font: inherit; font-size: 14px; padding: 5px 10px; border-radius: 999px; border: 1px solid var(--line);
                background: var(--code); color: var(--fg); cursor: pointer; }
.chips button.picked { background: var(--accent); color: var(--accent-ink); border-color: var(--accent); }
.chips button.right { background: var(--good-bg); border-color: var(--good); color: var(--good); }
.chips button.wrong { background: var(--bad-bg); border-color: var(--bad); color: var(--bad); }
.result { font-size: 14px; margin-top: 6px; }
.stats { display: grid; grid-template-columns: 130px minmax(0, 1fr) 52px; gap: 4px 10px; align-items: center; font-size: 13px; }
.bar { height: 8px; border-radius: 4px; background: var(--code); overflow: hidden; }
.bar span { display: block; height: 100%; background: var(--accent); }
.target { display: grid; grid-template-columns: auto minmax(0, 1fr); gap: 6px 14px; align-items: center; padding: 10px 0;
          border-top: 1px solid var(--line); }
.target:first-of-type { border-top: 0; }
details summary { cursor: pointer; color: var(--muted); font-size: 13px; }
.keys { font-size: 12px; color: var(--muted); margin: 8px 0 0; }
.toast { color: var(--good); font-weight: 600; }
@media (max-width: 560px) {
  .answers, .answers.four { grid-template-columns: 1fr; }
  .section { grid-template-columns: minmax(0, 1fr); }
  .stats { grid-template-columns: 100px minmax(0, 1fr) 44px; }
}
</style></head><body>
<h1>Ear training</h1>
<p class=sub>Hear a sound, name what's in it: the skill for rebuilding sounds you hear in songs. Every sound
here was made by this synth from a patch, so after each answer you see the patch settings behind it.
Sounds are level-matched, so loudness is never the clue. Headphones help with the low end.
<a href="glossary.html">Glossary</a> · <a href="index.html">Gallery</a></p>
<nav class=tabs id=tabs></nav>
<main id=app></main>
"##;

const APP: &str = r##"
// ---- Saved progress (per browser; survives regenerating the page) ----
const KEY = "synth-quiz-v1";
const fresh = () => ({ tab: "ab", ab: { level: 1, streak: 0, misses: 0, stats: {} },
                       name: { stats: {} }, parts: { stats: {} }, matched: {} });
let S = fresh();
try { const saved = JSON.parse(localStorage.getItem(KEY)); if (saved) S = Object.assign(fresh(), saved); } catch (e) {}
function save() { try { localStorage.setItem(KEY, JSON.stringify(S)); } catch (e) {} }
function tally(stats, id, right) {
  const s = stats[id] || [0, 0];
  stats[id] = [s[0] + (right ? 1 : 0), s[1] + 1];
  save();
}

// ---- Helpers ----
const $ = (html) => { const t = document.createElement("template"); t.innerHTML = html.trim(); return t.content.firstChild; };
const esc = (s) => String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
const pick = (xs) => xs[Math.floor(Math.random() * xs.length)];
// Laplace-smoothed accuracy, so one early miss doesn't dominate.
const accuracy = (stats, id) => { const s = stats[id] || [0, 0]; return (s[0] + 1) / (s[1] + 2); };
// Weighted pick: things you miss come up more often (up to 4x).
function weakest(stats, ids) {
  const w = ids.map((id) => 1 + 3 * (1 - accuracy(stats, id)));
  let r = Math.random() * w.reduce((a, b) => a + b, 0);
  for (let i = 0; i < ids.length; i++) { r -= w[i]; if (r <= 0) return ids[i]; }
  return ids[ids.length - 1];
}
function statsTable(stats, rows) {
  const lines = rows.map(([id, label]) => {
    const [r, t] = stats[id] || [0, 0];
    const pct = t ? Math.round((100 * r) / t) : 0;
    return `<span>${esc(label)}</span><div class=bar><span style="width:${pct}%"></span></div><span>${t ? `${r}/${t}` : "–"}</span>`;
  });
  return `<div class=stats>${lines.join("")}</div>`;
}
const glossary = (anchor, text) => `<a href="glossary.html#${anchor}" target=_blank>${esc(text)}</a>`;

// ---- Audio: one sound at a time ----
const player = { audio: null, button: null };
function stop() {
  if (player.audio) { player.audio.pause(); }
  if (player.button) player.button.classList.remove("playing");
  player.audio = player.button = null;
}
// Play `src` from `button`, or stop it if it's already playing. With
// `keepTime`, start where the sound that's stopping was: switching between
// A and B mid-phrase, like an A/B button on a plugin.
function play(src, button, keepTime) {
  if (player.button === button) { stop(); return; }
  const t = keepTime && player.audio ? player.audio.currentTime : 0;
  stop();
  const a = new Audio(src);
  a.currentTime = t;
  a.addEventListener("ended", () => { if (player.audio === a) stop(); });
  a.play().catch(() => {});
  player.audio = a; player.button = button;
  button.classList.add("playing");
}
function playButton(label, src, keepTime) {
  const b = $(`<button class="btn play">▶ ${esc(label)}</button>`);
  b.onclick = () => play(src, b, keepTime);
  return b;
}

// ---- Tabs ----
const TABS = [["ab", "What changed?"], ["name", "Name it"], ["parts", "Take it apart"], ["match", "Match it"]];
let keyHandler = null;
document.addEventListener("keydown", (e) => {
  if (e.metaKey || e.ctrlKey || e.altKey || (e.target.closest && e.target.closest("input, textarea"))) return;
  if (keyHandler && keyHandler(e.key)) e.preventDefault();
});
function show(tab) {
  stop();
  S.tab = tab; save();
  const nav = document.getElementById("tabs");
  nav.innerHTML = "";
  for (const [id, label] of TABS) {
    const b = $(`<button class="${id === tab ? "on" : ""}">${esc(label)}</button>`);
    b.onclick = () => show(id);
    nav.append(b);
  }
  const app = document.getElementById("app");
  app.innerHTML = "";
  keyHandler = null;
  ({ ab: abRound, name: nameRound, parts: partsRound, match: matchPage })[tab](app);
}

// ---- What changed? ----
function abRound(app) {
  const st = S.ab;
  const P = DATA.ab.params;
  const set = pick(DATA.ab.sets.filter((s) => s.level === st.level));
  const param = weakest(st.stats, P.map((p) => p.id));
  const p = P.find((x) => x.id === param);
  const up = Math.random() < 0.5; // B has more of it (A = base, B = raised)
  const raised = set.raised[param];
  const [srcA, srcB] = up ? [set.base, raised.wav] : [raised.wav, set.base];

  const card = $(`<div class=card>
    <h2>What's different about B?</h2>
    <p class=meta>Level ${st.level} of ${DATA.ab.levels} · ${["big", "medium", "small"][st.level - 1]} differences ·
       streak ${st.streak} (3 in a row moves up a level)</p>
    <div class=row id=ab></div>
    <p class=keys>Keys: A and B play; switch while it plays to compare the same moment. Enter: next.</p>
    <h3>B is…</h3>
    <div class=answers id=answers></div>
    <div id=feedback></div>
  </div>`);
  const a = playButton("A", srcA, true), b = playButton("B", srcB, true);
  card.querySelector("#ab").append(a, b);
  const answers = card.querySelector("#answers");
  const buttons = [];
  for (const q of P) {
    for (const more of [true, false]) {
      const btn = $(`<button class=btn>${esc(more ? q.more : q.less)}</button>`);
      btn.onclick = () => answer(q.id, more, btn);
      buttons.push([q.id, more, btn]);
      answers.append(btn);
    }
  }
  let next = null;
  function answer(guess, guessMore, btn) {
    const right = guess === param && guessMore === up;
    for (const [id, more, x] of buttons) {
      x.disabled = true;
      if (id === param && more === up) x.classList.add("right");
    }
    if (!right) btn.classList.add("wrong");
    tally(st.stats, param, right);
    let toast = "";
    if (right) {
      st.streak++; st.misses = 0;
      if (st.streak >= 3 && st.level < DATA.ab.levels) { st.level++; st.streak = 0; toast = `Level up: now level ${st.level}.`; }
    } else {
      st.streak = 0; st.misses++;
      if (st.misses >= 2 && st.level > 1) { st.level--; st.misses = 0; toast = `Back to level ${st.level} for a bit.`; }
    }
    save();
    const fb = $(`<div class="feedback ${right ? "good" : "bad"}">
      <p class=verdict>${right ? "Right" : "Not quite"}: B is ${esc(up ? p.more : p.less)}.</p>
      <p>In the patch, A → B: <code>${esc(up ? raised.up : raised.down)}</code></p>
      <p>${esc(p.listen)} ${glossary(p.glossary, "Glossary")}</p>
      ${toast ? `<p class=toast>${esc(toast)}</p>` : ""}
    </div>`);
    if (!right) {
      const g = P.find((x) => x.id === guess);
      const r = set.raised[guess];
      const [ga, gb] = guessMore ? [set.base, r.wav] : [r.wav, set.base];
      fb.append($(`<p>What "B is ${esc(guessMore ? g.more : g.less)}" sounds like, from the same starting sound:</p>`));
      const row = $(`<div class=row></div>`);
      row.append(playButton("A", ga, true), playButton("B", gb, true));
      fb.append(row);
    }
    const n = $(`<p style="margin-top:10px"><button class="btn primary">Next round</button></p>`);
    next = () => abRound(clear(app));
    n.querySelector("button").onclick = next;
    fb.append(n);
    card.querySelector("#feedback").append(fb);
  }
  keyHandler = (k) => {
    if (k === "a" || k === "A") { play(srcA, a, true); return true; }
    if (k === "b" || k === "B") { play(srcB, b, true); return true; }
    if (k === "Enter" && next) { next(); return true; }
    return false;
  };
  app.append(card);
  app.append(statsCard("Your ear so far", st.stats, P.map((q) => [q.id, q.id])));
}

function clear(app) { stop(); app.innerHTML = ""; return app; }
function statsCard(title, stats, rows) {
  const c = $(`<div class=card><h2>${esc(title)}</h2><p class=meta>Right / tries. The ones you miss come up more often.</p></div>`);
  c.append($(statsTable(stats, rows)));
  return c;
}

// ---- Name it ----
function nameRound(app) {
  const st = S.name;
  const T = DATA.name.terms;
  const term = weakest(st.stats, Object.keys(T));
  const round = pick(DATA.name.rounds.filter((r) => r.term === term));
  const card = $(`<div class=card>
    <h2>Which word fits this sound best?</h2>
    <p class=meta>Each sound starts plain and gets one quality, strongly. The other three words don't fit it.</p>
    <div class=row id=play></div>
    <p class=keys>Keys: Space plays, 1–4 answer, Enter: next.</p>
    <div class="answers four" id=answers style="margin-top:12px"></div>
    <div id=feedback></div>
  </div>`);
  const playBtn = playButton("Play", round.wav);
  card.querySelector("#play").append(playBtn);
  const answers = card.querySelector("#answers");
  const buttons = round.options.map((id) => {
    const b = $(`<button class=btn>${esc(T[id].name)}</button>`);
    b.onclick = () => answer(id, b);
    answers.append(b);
    return [id, b];
  });
  let next = null;
  function answer(guess, btn) {
    const right = guess === term;
    for (const [id, b] of buttons) { b.disabled = true; if (id === term) b.classList.add("right"); }
    if (!right) btn.classList.add("wrong");
    tally(st.stats, term, right);
    const t = T[term];
    const fb = $(`<div class="feedback ${right ? "good" : "bad"}">
      <p class=verdict>${right ? "Right" : "Not quite"}: ${esc(t.name)}.</p>
      <p>${esc(t.means)} ${glossary(t.glossary, "Glossary")}</p>
      ${!right ? `<p>You chose <b>${esc(T[guess].name)}</b>: ${esc(T[guess].means)} ${glossary(T[guess].glossary, "Glossary")}</p>` : ""}
      <p>What made it, added to the plain sound:</p>
      <pre>${round.diff.map(esc).join("\n")}</pre>
      <p>Compare it with the plain sound it started from:</p>
    </div>`);
    const row = $(`<div class=row></div>`);
    row.append(playButton(`with ${t.name}`, round.wav, true), playButton("without", round.without, true));
    fb.append(row);
    fb.append($(`<details><summary>The whole patch</summary><pre>${esc(round.toml)}</pre></details>`));
    const n = $(`<p style="margin-top:10px"><button class="btn primary">Next round</button></p>`);
    next = () => nameRound(clear(app));
    n.querySelector("button").onclick = next;
    fb.append(n);
    card.querySelector("#feedback").append(fb);
  }
  keyHandler = (k) => {
    if (k === " ") { play(round.wav, playBtn); return true; }
    const i = "1234".indexOf(k);
    if (i >= 0 && !next) { buttons[i][1].click(); return true; }
    if (k === "Enter" && next) { next(); return true; }
    return false;
  };
  app.append(card);
  app.append(statsCard("Your ear so far", st.stats, Object.keys(T).map((id) => [id, T[id].name])));
}

// ---- Take it apart ----
function partsRound(app) {
  const st = S.parts;
  const SEC = DATA.parts.sections;
  const round = pick(DATA.parts.rounds);
  const picks = SEC.map(() => null);
  const card = $(`<div class=card>
    <h2>Take this sound apart</h2>
    <p class=meta>Name each of its six parts, the way you'd rebuild it on the synth. Hover a choice for what it sounds like.</p>
    <div class=row id=play></div>
    <p class=keys>Keys: Space plays, Enter checks / next.</p>
    <div id=form style="margin-top:8px"></div>
    <p><button class="btn primary" id=check disabled>Check</button></p>
    <div id=feedback></div>
  </div>`);
  const playBtn = playButton("Play", round.wav);
  card.querySelector("#play").append(playBtn);
  const form = card.querySelector("#form");
  const check = card.querySelector("#check");
  const chipRows = SEC.map((sec, i) => {
    const row = $(`<div class=section><div class=name>${esc(sec.name)}</div><div><div class=chips></div><div class=result></div></div></div>`);
    const chips = sec.options.map((o, j) => {
      const c = $(`<button title="${esc(sec.hints[j])}">${esc(o)}</button>`);
      c.onclick = () => {
        if (done) return;
        picks[i] = j;
        chips.forEach((x, k) => x.classList.toggle("picked", k === j));
        check.disabled = picks.includes(null);
      };
      row.querySelector(".chips").append(c);
      return c;
    });
    form.append(row);
    return { row, chips };
  });
  let done = false, next = null;
  check.onclick = () => {
    if (done || picks.includes(null)) return;
    done = true;
    check.remove();
    let score = 0;
    SEC.forEach((sec, i) => {
      const truth = round.choice[i], guess = picks[i];
      const right = truth === guess;
      if (right) score++;
      tally(st.stats, sec.name, right);
      const { row, chips } = chipRows[i];
      chips.forEach((c, k) => { c.classList.remove("picked"); if (k === truth) c.classList.add("right"); });
      if (!right) chips[guess].classList.add("wrong");
      const result = row.querySelector(".result");
      if (right) {
        result.innerHTML = `✓ ${esc(sec.hints[truth])}`;
      } else {
        result.innerHTML = `✗ It's <b>${esc(sec.options[truth])}</b>: ${esc(sec.hints[truth])}. On a plain sound: `;
        const r = $(`<div class=row style="margin-top:6px"></div>`);
        r.append(playButton(`yours: ${sec.options[guess]}`, DATA.parts.shelf[i][guess], true),
                 playButton(`answer: ${sec.options[truth]}`, DATA.parts.shelf[i][truth], true));
        result.append(r);
      }
    });
    const fb = $(`<div class="feedback ${score >= 5 ? "good" : "bad"}">
      <p class=verdict>${score} of 6 parts right.</p>
      <p>The patch (paste it into a file and <code>synth play</code> it):</p>
      <pre>${esc(round.toml)}</pre>
    </div>`);
    const n = $(`<p><button class="btn primary">Next sound</button></p>`);
    next = () => partsRound(clear(app));
    n.querySelector("button").onclick = next;
    fb.append(n);
    card.querySelector("#feedback").append(fb);
  };
  keyHandler = (k) => {
    if (k === " ") { play(round.wav, playBtn); return true; }
    if (k === "Enter") { if (next) next(); else check.click(); return true; }
    return false;
  };
  app.append(card);
  app.append(statsCard("Your ear so far", st.stats, SEC.map((s) => [s.name, s.name])));
}

// ---- Match it ----
function matchPage(app) {
  const M = DATA.match;
  const intro = $(`<div class=card>
    <h2>Match it</h2>
    <p>Each target is the plain sound below with some of its six parts changed (the same parts as
       <i>Take it apart</i>). Rebuild it by editing a patch file while you play:</p>
    <pre>cargo run --release --bin synth -- match 1</pre>
    <p>That writes <code>patches/match.toml</code> (the plain sound) and opens the play window. Each time you
       save the file, the terminal shows a score out of 100 (tone, shape, movement) and hints. <b>Enter</b> in
       the window switches between hearing the target and your patch. ${M.matched} or more counts as matched.
       <code>--reset</code> starts the file over; <code>--reveal</code> prints the answer.</p>
    <div class=row id=starter></div>
  </div>`);
  intro.querySelector("#starter").append(playButton("the plain starting sound", M.starter));
  app.append(intro);
  const list = $(`<div class=card><h2>Targets</h2><p class=meta>Tick one off when you've matched it.</p></div>`);
  for (const t of M.targets) {
    const row = $(`<div class=target>
      <div class=row></div>
      <div><b>Target ${t.n}</b> <span class=muted>· ${t.differs} of 6 parts differ</span>
        <label style="margin-left:8px;font-size:13px"><input type=checkbox ${S.matched[t.n] ? "checked" : ""}> matched</label>
        <div><code>synth match ${t.n}</code></div>
        <details><summary>Spoiler: the target's patch</summary><pre>${esc(t.toml)}</pre></details>
      </div>
    </div>`);
    row.querySelector(".row").append(playButton("target", t.wav));
    row.querySelector("input").onchange = (e) => { S.matched[t.n] = e.target.checked; save(); };
    list.append(row);
  }
  app.append(list);
  const reset = $(`<div class=card><h2>Progress</h2><p class=meta>Scores and levels live in this browser only.</p>
    <button class=btn>Reset all progress</button></div>`);
  reset.querySelector("button").onclick = () => {
    const b = reset.querySelector("button");
    if (b.dataset.armed) { S = fresh(); save(); show("match"); }
    else { b.dataset.armed = 1; b.textContent = "Click again to reset everything"; }
  };
  app.append(reset);
}

show(TABS.some(([id]) => id === S.tab) ? S.tab : "ab");
"##;

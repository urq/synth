//! Build out/index.html: one page showing every rendered sound and plot.
//!
//! Run:  cargo run --example gallery && open out/index.html
//!
//! Files are grouped into cards by name: `saw.wav`, `saw_wave.png` and
//! `saw_spectrum.png` all become one "saw" card with an audio player and
//! both plots. Folders (out/01b, out/03, …) become sections.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const OUT: &str = "out";
/// Plot-name suffixes, in the order they're shown on a card.
const PLOT_KINDS: [&str; 3] = ["_wave", "_samples", "_spectrum"];

#[derive(Default)]
struct Card {
    wav: Option<String>,
    plots: Vec<(usize, String)>, // (PLOT_KINDS index, path) for sorting
}

fn main() -> anyhow::Result<()> {
    // section name → card name → card
    let mut sections: BTreeMap<String, BTreeMap<String, Card>> = BTreeMap::new();
    for path in files_under(Path::new(OUT))? {
        let rel = path.strip_prefix(OUT)?.to_string_lossy().replace('\\', "/");
        let section = path
            .parent()
            .and_then(|p| p.strip_prefix(OUT).ok())
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        // The glossary and the ear-training games have their own pages.
        if section == "glossary" || section == "quiz" {
            continue;
        }
        let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        match path.extension().and_then(|e| e.to_str()) {
            Some("wav") => sections.entry(section).or_default().entry(stem).or_default().wav = Some(rel),
            Some("png") => {
                let (name, kind) = PLOT_KINDS
                    .iter()
                    .enumerate()
                    .find_map(|(i, k)| stem.strip_suffix(k).map(|n| (n.to_string(), i)))
                    .unwrap_or((stem.clone(), PLOT_KINDS.len()));
                sections.entry(section).or_default().entry(name).or_default().plots.push((kind, rel));
            }
            _ => {}
        }
    }

    let mut html = String::from(HEAD);
    for (section, cards) in &sections {
        let title = if section.is_empty() { "out/" } else { section.as_str() };
        writeln!(html, "<h2>{title}</h2><div class=grid>")?;
        for (name, card) in cards {
            writeln!(html, "<section class=card><h3>{name}</h3>")?;
            if let Some(wav) = &card.wav {
                writeln!(html, "<audio controls preload=none src=\"{wav}\"></audio>")?;
            }
            let mut plots = card.plots.clone();
            plots.sort();
            for (_, png) in plots {
                writeln!(html, "<a href=\"{png}\"><img loading=lazy src=\"{png}\" alt=\"{png}\"></a>")?;
            }
            writeln!(html, "</section>")?;
        }
        writeln!(html, "</div>")?;
    }
    html.push_str("</body></html>\n");

    let index = Path::new(OUT).join("index.html");
    std::fs::write(&index, html)?;
    let n: usize = sections.values().map(|c| c.len()).sum();
    println!("wrote {} ({n} sounds/plots in {} sections)", index.display(), sections.len());
    Ok(())
}

fn files_under(dir: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            out.extend(files_under(&path)?)
        } else {
            out.push(path)
        }
    }
    out.sort();
    Ok(out)
}

const HEAD: &str = r#"<!doctype html>
<html lang=en><head><meta charset=utf-8>
<meta name=viewport content="width=device-width, initial-scale=1">
<title>Synth Gallery</title>
<style>
:root { --bg: #fafaf8; --fg: #1d1d1b; --muted: #6b6b66; --card: #ffffff; --line: #e4e4df; }
@media (prefers-color-scheme: dark) {
  :root { --bg: #161615; --fg: #ececea; --muted: #9a9a94; --card: #1f1f1e; --line: #33332f; }
  img { filter: invert(0.92) hue-rotate(180deg); }
}
* { box-sizing: border-box; }
body { margin: 0 auto; max-width: 1400px; padding: 24px 16px 64px; background: var(--bg); color: var(--fg);
       font: 15px/1.5 -apple-system, system-ui, sans-serif; }
h1 { margin: 0 0 4px; font-size: 22px; }
.sub { color: var(--muted); margin: 0 0 24px; }
h2 { margin: 32px 0 12px; font-size: 17px; font-family: ui-monospace, monospace; border-bottom: 1px solid var(--line); padding-bottom: 6px; }
.grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(min(100%, 560px), 1fr)); gap: 16px; }
.card { background: var(--card); border: 1px solid var(--line); border-radius: 8px; padding: 12px 14px; }
.card h3 { margin: 0 0 8px; font-size: 15px; font-family: ui-monospace, monospace; }
audio { width: 100%; height: 36px; margin-bottom: 8px; }
img { width: 100%; display: block; border-radius: 4px; margin-top: 6px; }
</style></head><body>
<h1>Synth gallery</h1>
<p class=sub>Everything in <code>out/</code>. Regenerate with <code>cargo run --example gallery</code>. Click a plot for full size. See also the <a href="glossary.html">sound glossary</a> and the <a href="quiz.html">ear-training games</a>.</p>
"#;

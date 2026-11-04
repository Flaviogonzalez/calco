//! Cómo salen los hallazgos: JSONL (uno por línea, para analizar), texto (agrupado por
//! documento y página, para leer) y un resumen que los cuenta en muchos documentos.

use crate::{Finding, Level, Subject};
use serde::Serialize;
use std::collections::BTreeMap;
use std::io::Write;

/// Un hallazgo por línea, en JSON.
pub fn jsonl(out: &mut impl Write, findings: &[Finding]) -> std::io::Result<()> {
    for f in findings {
        writeln!(out, "{}", serde_json::to_string(f)?)?;
    }
    Ok(())
}

fn level(l: Level) -> &'static str {
    match l {
        Level::Info => "info ",
        Level::Warn => "WARN ",
        Level::Error => "ERROR",
    }
}

/// Los hallazgos de un documento, para leer: primero los del documento, después página por
/// página, cada uno con su nivel, sonda y tipo.
pub fn text(out: &mut impl Write, subject: &Subject, findings: &[Finding]) -> std::io::Result<()> {
    writeln!(out, "== {}", subject.provenance.as_deref().unwrap_or("?"))?;
    writeln!(out, "   origen {}  documento {}", subject.origin, subject.document_hash)?;
    let mut sorted: Vec<&Finding> = findings.iter().collect();
    sorted.sort_by_key(|f| f.page.unwrap_or(0));
    let mut page = None;
    for f in sorted {
        if f.page != page {
            page = f.page;
            if let Some(p) = page {
                writeln!(out, "-- página {p}")?;
            }
        }
        let mut lines = f.message.lines();
        writeln!(out, "   {} {}/{}: {}", level(f.level), f.probe, f.kind, lines.next().unwrap_or(""))?;
        for l in lines {
            writeln!(out, "         {l}")?;
        }
    }
    Ok(())
}

/// Los hallazgos contados en muchos documentos.
#[derive(Debug, Default, Serialize)]
pub struct Summary {
    pub documents: usize,
    pub pages: usize,
    /// Cuántos hallazgos por `sonda/tipo` y nivel.
    pub counts: BTreeMap<String, BTreeMap<Level, usize>>,
    /// En cuántas hojas ganó cada estrategia, cuando hubo algo que decidir.
    pub winners: BTreeMap<String, usize>,
    /// Hojas donde todas las estrategias proponen lo mismo.
    pub unanimous: usize,
    /// Hojas donde las de menos faltas leen lo mismo con otro formato.
    pub equivalent: usize,
    /// Hojas con lecturas distintas que el juez no distingue (en cuarentena).
    pub ties: usize,
    /// En los empates y equivalencias, cuántas diferencias de cada tipo hay entre las lecturas.
    pub tie_diffs: BTreeMap<String, usize>,
    /// Las faltas de las ganadoras por `estrategia/criterio`: (hojas, faltas).
    pub faults: BTreeMap<String, (usize, usize)>,
    /// Los documentos con más avisos y errores: (origen, avisos, errores).
    pub worst: Vec<(String, usize, usize)>,
}

impl Summary {
    pub fn add(&mut self, subject: &Subject, findings: &[Finding]) {
        self.documents += 1;
        self.pages += subject.pages().len();
        for f in findings {
            *self.counts.entry(format!("{}/{}", f.probe, f.kind)).or_default().entry(f.level).or_default() += 1;
            if f.probe == "strategies" && f.kind == "tie_diff" {
                for d in f.data.get("diffs").and_then(|d| d.as_array()).into_iter().flatten() {
                    if let Some(k) = d.get("kind").and_then(|k| k.as_str()) {
                        *self.tie_diffs.entry(k.into()).or_default() += 1;
                    }
                }
            }
            if f.probe == "strategies" && f.kind == "faults" {
                let key = format!("{}/{}", f.data.get("strategy").and_then(|x| x.as_str()).unwrap_or("?"), f.data.get("criterion").and_then(|x| x.as_str()).unwrap_or("?"));
                let e = self.faults.entry(key).or_default();
                e.0 += 1;
                e.1 += f.data.get("details").and_then(|d| d.as_array()).map_or(0, Vec::len);
            }
            if f.probe == "strategies" && matches!(f.kind.as_str(), "decision" | "tie" | "equivalent") {
                match f.data.pointer("/verdict/kind").and_then(|k| k.as_str()) {
                    Some("unanimous") => self.unanimous += 1,
                    Some("tied") => self.ties += 1,
                    Some("equivalent") => self.equivalent += 1,
                    _ => {
                        if let Some(w) = f.data.get("winner").and_then(|w| w.as_str()) {
                            *self.winners.entry(w.into()).or_default() += 1;
                        }
                    }
                }
            }
        }
        let warns = findings.iter().filter(|f| f.level == Level::Warn).count();
        let errors = findings.iter().filter(|f| f.level == Level::Error).count();
        let name = subject.provenance.as_deref().map_or_else(|| subject.origin.to_string(), |p| p.rsplit(['/', '\\']).next().unwrap_or(p).to_string());
        self.worst.push((name, warns, errors));
        self.worst.sort_by(|a, b| (b.2 + b.1).cmp(&(a.2 + a.1)).then(a.0.cmp(&b.0)));
        self.worst.truncate(10);
    }

    pub fn text(&self, out: &mut impl Write) -> std::io::Result<()> {
        writeln!(out, "{} documentos, {} hojas", self.documents, self.pages)?;
        if self.unanimous + self.equivalent + self.ties + self.winners.values().sum::<usize>() > 0 {
            let w = self.winners.iter().map(|(n, c)| format!("{n} {c}")).collect::<Vec<_>>().join(", ");
            writeln!(out, "juez: unanimidad en {}, decidió en {} ({w}), equivalentes en {}, empate (cuarentena) en {}", self.unanimous, self.winners.values().sum::<usize>(), self.equivalent, self.ties)?;
        }
        if !self.tie_diffs.is_empty() {
            writeln!(out, "diferencias en los empates: {}", self.tie_diffs.iter().map(|(k, n)| format!("{k} {n}")).collect::<Vec<_>>().join(", "))?;
        }
        if !self.faults.is_empty() {
            writeln!(out, "faltas de las ganadoras: {}", self.faults.iter().map(|(k, (p, n))| format!("{k} {n} en {p} hojas")).collect::<Vec<_>>().join(", "))?;
        }
        writeln!(out, "{:<34} {:>7} {:>7} {:>7}", "sonda/tipo", "info", "warn", "error")?;
        for (k, by) in &self.counts {
            let n = |l| by.get(&l).copied().unwrap_or(0);
            writeln!(out, "{:<34} {:>7} {:>7} {:>7}", k, n(Level::Info), n(Level::Warn), n(Level::Error))?;
        }
        if self.worst.iter().any(|w| w.1 + w.2 > 0) {
            writeln!(out, "más avisos:")?;
            for (name, w, e) in self.worst.iter().filter(|w| w.1 + w.2 > 0) {
                writeln!(out, "  {w:>5} avisos {e:>5} errores  {name}")?;
            }
        }
        Ok(())
    }
}

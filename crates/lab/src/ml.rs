//! Modelos chicos para clasificación binaria, sin dependencias: regresión logística y
//! gradient boosting con árboles de poca profundidad. Alcanzan para medir si aprender una
//! decisión mejora a una regla escrita a mano; no pretenden ser rápidos ni completos.

/// Muestras: una fila de características por ejemplo y su etiqueta.
pub struct Data {
    pub x: Vec<Vec<f32>>,
    pub y: Vec<bool>,
}

impl Data {
    pub fn new() -> Self {
        Data { x: Vec::new(), y: Vec::new() }
    }
    pub fn push(&mut self, x: Vec<f32>, y: bool) {
        self.x.push(x);
        self.y.push(y);
    }
    pub fn len(&self) -> usize {
        self.y.len()
    }
    pub fn is_empty(&self) -> bool {
        self.y.is_empty()
    }
}

impl Default for Data {
    fn default() -> Self {
        Self::new()
    }
}

fn sigmoid(z: f32) -> f32 {
    1.0 / (1.0 + (-z).exp())
}

/// Regresión logística con características estandarizadas, entrenada por descenso de
/// gradiente en lotes completos.
pub struct Logistic {
    mean: Vec<f32>,
    std: Vec<f32>,
    w: Vec<f32>,
    b: f32,
}

impl Logistic {
    pub fn fit(d: &Data, epochs: usize, lr: f32) -> Self {
        let n = d.len() as f32;
        let k = d.x[0].len();
        let mut mean = vec![0.0; k];
        let mut std = vec![0.0; k];
        for r in &d.x {
            for j in 0..k {
                mean[j] += r[j] / n;
            }
        }
        for r in &d.x {
            for j in 0..k {
                std[j] += (r[j] - mean[j]).powi(2) / n;
            }
        }
        for s in &mut std {
            *s = s.sqrt().max(1e-6);
        }
        let xs: Vec<Vec<f32>> = d.x.iter().map(|r| (0..k).map(|j| (r[j] - mean[j]) / std[j]).collect()).collect();
        let (mut w, mut b) = (vec![0.0f32; k], 0.0f32);
        for _ in 0..epochs {
            let mut gw = vec![0.0f32; k];
            let mut gb = 0.0f32;
            for (r, &y) in xs.iter().zip(&d.y) {
                let p = sigmoid(r.iter().zip(&w).map(|(a, b)| a * b).sum::<f32>() + b);
                let e = p - if y { 1.0 } else { 0.0 };
                for j in 0..k {
                    gw[j] += e * r[j];
                }
                gb += e;
            }
            for j in 0..k {
                w[j] -= lr * gw[j] / n;
            }
            b -= lr * gb / n;
        }
        Logistic { mean, std, w, b }
    }

    pub fn prob(&self, x: &[f32]) -> f32 {
        let z: f32 = x.iter().enumerate().map(|(j, v)| (v - self.mean[j]) / self.std[j] * self.w[j]).sum::<f32>() + self.b;
        sigmoid(z)
    }

    pub fn weights(&self) -> &[f32] {
        &self.w
    }
}

#[derive(Debug, Clone)]
enum Node {
    Leaf(f32),
    Split { feature: usize, at: f32, left: Box<Node>, right: Box<Node> },
}

impl Node {
    fn eval(&self, x: &[f32]) -> f32 {
        match self {
            Node::Leaf(v) => *v,
            Node::Split { feature, at, left, right } => {
                if x[*feature] <= *at {
                    left.eval(x)
                } else {
                    right.eval(x)
                }
            }
        }
    }
}

/// Gradient boosting para pérdida logística, con árboles de regresión de profundidad fija.
/// Los cortes candidatos son cuantiles de cada característica (como los histogramas de
/// LightGBM), así que entrenar es lineal en las muestras por ronda.
pub struct Boosted {
    base: f32,
    lr: f32,
    trees: Vec<Node>,
    /// Ganancia acumulada por característica: qué miró el modelo.
    pub gain: Vec<f32>,
}

const BINS: usize = 32;

impl Boosted {
    pub fn fit(d: &Data, rounds: usize, depth: usize, lr: f32) -> Self {
        let k = d.x[0].len();
        let pos = d.y.iter().filter(|y| **y).count() as f32;
        let prior = (pos / d.len() as f32).clamp(1e-4, 1.0 - 1e-4);
        let base = (prior / (1.0 - prior)).ln();
        // Cortes candidatos por característica.
        let cuts: Vec<Vec<f32>> = (0..k)
            .map(|j| {
                let mut v: Vec<f32> = d.x.iter().map(|r| r[j]).collect();
                v.sort_by(f32::total_cmp);
                let mut c: Vec<f32> = (1..BINS).map(|q| v[q * (v.len() - 1) / BINS]).collect();
                c.dedup();
                c
            })
            .collect();
        let mut f = vec![base; d.len()];
        let mut trees = Vec::new();
        let mut gain = vec![0.0; k];
        let idx: Vec<usize> = (0..d.len()).collect();
        for _ in 0..rounds {
            let g: Vec<f32> = f.iter().zip(&d.y).map(|(fi, &y)| sigmoid(*fi) - if y { 1.0 } else { 0.0 }).collect();
            let h: Vec<f32> = f.iter().map(|fi| {
                let p = sigmoid(*fi);
                (p * (1.0 - p)).max(1e-6)
            }).collect();
            let tree = grow(d, &idx, &g, &h, &cuts, depth, &mut gain);
            for (i, fi) in f.iter_mut().enumerate() {
                *fi += lr * tree.eval(&d.x[i]);
            }
            trees.push(tree);
        }
        Boosted { base, lr, trees, gain }
    }

    pub fn prob(&self, x: &[f32]) -> f32 {
        sigmoid(self.base + self.lr * self.trees.iter().map(|t| t.eval(x)).sum::<f32>())
    }
}

const LAMBDA: f32 = 1.0;

fn grow(d: &Data, idx: &[usize], g: &[f32], h: &[f32], cuts: &[Vec<f32>], depth: usize, gain: &mut [f32]) -> Node {
    let (sg, sh): (f32, f32) = idx.iter().fold((0.0, 0.0), |(a, b), &i| (a + g[i], b + h[i]));
    let leaf = Node::Leaf(-sg / (sh + LAMBDA));
    if depth == 0 || idx.len() < 20 {
        return leaf;
    }
    let parent = sg * sg / (sh + LAMBDA);
    let mut best: Option<(f32, usize, f32)> = None;
    for (j, cs) in cuts.iter().enumerate() {
        // Histograma de g y h por intervalo de corte.
        let mut hg = vec![0.0f32; cs.len() + 1];
        let mut hh = vec![0.0f32; cs.len() + 1];
        for &i in idx {
            let b = cs.partition_point(|c| *c < d.x[i][j]);
            hg[b] += g[i];
            hh[b] += h[i];
        }
        let (mut lg, mut lh) = (0.0, 0.0);
        for (b, c) in cs.iter().enumerate() {
            lg += hg[b];
            lh += hh[b];
            let (rg, rh) = (sg - lg, sh - lh);
            if lh < 1.0 || rh < 1.0 {
                continue;
            }
            let gn = lg * lg / (lh + LAMBDA) + rg * rg / (rh + LAMBDA) - parent;
            if best.is_none_or(|(bg, _, _)| gn > bg) {
                best = Some((gn, j, *c));
            }
        }
    }
    match best {
        Some((gn, j, at)) if gn > 1e-3 => {
            gain[j] += gn;
            let (l, r): (Vec<usize>, Vec<usize>) = idx.iter().partition(|&&i| d.x[i][j] <= at);
            Node::Split { feature: j, at, left: Box::new(grow(d, &l, g, h, cuts, depth - 1, gain)), right: Box::new(grow(d, &r, g, h, cuts, depth - 1, gain)) }
        }
        _ => leaf,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_models_learn_a_threshold_and_an_xor() {
        let mut d = Data::new();
        for i in 0..400 {
            let a = (i % 20) as f32 / 20.0;
            let b = (i / 20) as f32 / 20.0;
            d.push(vec![a, b], (a > 0.5) != (b > 0.5));
        }
        let gb = Boosted::fit(&d, 50, 3, 0.3);
        let acc = d.x.iter().zip(&d.y).filter(|(x, y)| (gb.prob(x) > 0.5) == **y).count();
        assert!(acc > 380, "xor con árboles: {acc}");
        let mut t = Data::new();
        for i in 0..200 {
            let a = i as f32 / 200.0;
            t.push(vec![a], a > 0.3);
        }
        let lr = Logistic::fit(&t, 2000, 1.0);
        let acc = t.x.iter().zip(&t.y).filter(|(x, y)| (lr.prob(x) > 0.5) == **y).count();
        assert!(acc > 190, "umbral con logística: {acc}");
    }
}

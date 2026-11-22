//! Argumentos: posicionales y `--clave valor`.

use std::collections::BTreeMap;

pub struct Args {
    pub pos: Vec<String>,
    flags: BTreeMap<String, Vec<String>>,
}

impl Args {
    /// Una bandera toma los valores que la siguen hasta la próxima bandera (para `--batch a b`);
    /// todo lo anterior a la primera bandera es posicional.
    pub fn parse(raw: &[String]) -> Self {
        let mut pos = Vec::new();
        let mut flags: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut current: Option<String> = None;
        for a in raw {
            if let Some(name) = a.strip_prefix("--") {
                flags.entry(name.to_string()).or_default();
                current = Some(name.to_string());
            } else if let Some(c) = &current {
                flags.get_mut(c).expect("creada").push(a.clone());
            } else {
                pos.push(a.clone());
            }
        }
        Args { pos, flags }
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.flags.get(name).and_then(|v| v.first()).map(String::as_str)
    }

    pub fn all(&self, name: &str) -> &[String] {
        self.flags.get(name).map_or(&[], Vec::as_slice)
    }

    pub fn has(&self, name: &str) -> bool {
        self.flags.contains_key(name)
    }

    pub fn usize(&self, name: &str) -> Option<usize> {
        self.get(name).and_then(|v| v.parse().ok())
    }

    /// `1,2,4,8`.
    pub fn list(&self, name: &str, default: &[usize]) -> Vec<usize> {
        self.get(name).map_or_else(|| default.to_vec(), |v| v.split(',').filter_map(|x| x.trim().parse().ok()).collect())
    }
}

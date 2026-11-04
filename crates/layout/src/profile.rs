//! El perfil: qué estrategias corren y con qué criterios decide el juez. El repertorio
//! (lectores, estrategias, criterios) es del engine; el perfil lo elige quien lo usa, porque
//! qué lectura conviene cuando la hoja admite más de una depende de qué se está midiendo (ver
//! `docs/inventario-layout.md`).
//!
//! El nombre del perfil entra en el nombre del reconstructor, y por eso en el linaje: el mismo
//! PDF leído con otro perfil es otro documento.

use crate::{Judge, Strategies};

/// Los criterios que leen cómo se dibuja la hoja, válidos para cualquier documento, y las
/// convenciones tipográficas generales (`prose`, `spacing`), en el orden de prioridad de hoy.
const GENERAL: &[&str] = &["coverage", "phrases", "rulings", "columns", "prose", "gutters", "fit", "astride", "split", "spacing", "simplicity"];

/// Los de [`GENERAL`] más los que toman las cantidades como evidencia de una tabla
/// (`interior` a `packed`, `stacked`). Van antes que `gutters` y `fit`: entre una tabla mal
/// cortada y un párrafo que cruza un canal, en un estado contable preocupa más lo primero.
const ESTADOS_CONTABLES: &[&str] = &["coverage", "phrases", "rulings", "columns", "prose", "interior", "dangling", "continuity", "headed", "orphans", "packed", "gutters", "fit", "astride", "stacked", "split", "spacing", "simplicity"];

pub struct Profile {
    name: &'static str,
    strategies: Strategies,
    judge: Judge,
}

impl Profile {
    /// Los perfiles que se pueden elegir por nombre; el primero es el de por defecto.
    pub const NAMES: &[&str] = &["estados-contables", "general"];

    /// El perfil llamado `name`, si existe.
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "estados-contables" => Some(Self::estados_contables()),
            "general" => Some(Self::general()),
            _ => None,
        }
    }

    /// El perfil con que se calibró el repertorio, sobre el corpus CNV: todas las estrategias
    /// y todos los criterios.
    pub fn estados_contables() -> Self {
        Profile { name: "estados-contables", strategies: Strategies::standard(), judge: judge(ESTADOS_CONTABLES) }
    }

    /// Para documentos que no son estados contables: sin los criterios que deciden por
    /// cantidades y sin `linear`, que existe como referencia. Las demás estrategias todavía
    /// buscan tablas por números (falta repertorio para otros géneros, ver el inventario).
    pub fn general() -> Self {
        Profile { name: "general", strategies: Strategies::standard().without("linear"), judge: judge(GENERAL) }
    }

    /// El perfil del documento que armó el reconstructor `generated_by` (el `generated_by` del
    /// linaje: `layout@0.1.0:general | front@0.1.0`). Si no lo dice, el de por defecto.
    pub fn of_reconstructor(generated_by: &str) -> Option<Self> {
        let layout = generated_by.split(" | ").find(|s| s.starts_with("layout@"))?;
        match layout.split_once(':') {
            Some((_, name)) => Self::named(name),
            None => Some(Self::default()),
        }
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    pub fn strategies(&self) -> &Strategies {
        &self.strategies
    }

    pub fn judge(&self) -> &Judge {
        &self.judge
    }
}

impl Default for Profile {
    fn default() -> Self {
        Self::estados_contables()
    }
}

/// Las listas de este módulo solo nombran criterios que existen.
fn judge(names: &[&str]) -> Judge {
    Judge::new(names.iter().copied()).expect("criterios del perfil")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_named_profile_builds() {
        for name in Profile::NAMES {
            assert_eq!(Profile::named(name).unwrap().name(), *name);
        }
    }

    #[test]
    fn general_is_estados_contables_without_quantity_criteria() {
        let balance = Profile::estados_contables().judge().names();
        let general = Profile::general().judge().names();
        let kept: Vec<&str> = balance.into_iter().filter(|n| general.contains(n)).collect();
        assert_eq!(kept, general, "general conserva el orden de estados-contables");
    }

    #[test]
    fn profile_from_lineage() {
        assert_eq!(Profile::of_reconstructor("layout@0.1.0:general | front@0.1.0").unwrap().name(), "general");
        assert_eq!(Profile::of_reconstructor("layout@0.1.0 | front@0.1.0").unwrap().name(), "estados-contables");
        assert!(Profile::of_reconstructor("adapter-docx@0.1.0 | front@0.1.0").is_none());
        assert!(Profile::of_reconstructor("layout@0.1.0:nada | front@0.1.0").is_none());
    }
}

//! Un léxico: las palabras que se esperan en un corpus. Es un recurso que pone quien usa la
//! librería, nunca la librería: un léxico de balances en español no sirve para contratos en
//! inglés.
//!
//! Sirve para dos cosas distintas, y la librería no confunde cuál es cuál. Como **señal**
//! ([`Lexicon::coverage`]), dice cuántas palabras de una superficie conoce; la política decide
//! qué hacer con eso. Como **criterio de aceptación** de una estrategia (por ejemplo,
//! [`crate::pdf::gid::repair_mac`]), le dice si su resultado se lee.

use crate::ir::Normal;
use crate::signals::letter_word;
use std::collections::HashSet;

#[derive(Debug, Clone, Default)]
pub struct Lexicon {
    words: HashSet<String>,
}

/// Cuántas palabras juzgables tiene un texto y cuántas conoce el léxico.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Coverage {
    pub letter_words: usize,
    pub known: usize,
}

impl Coverage {
    /// En [0, 1]; 0 si no hay palabras para juzgar.
    pub fn ratio(&self) -> f64 {
        if self.letter_words == 0 { 0.0 } else { self.known as f64 / self.letter_words as f64 }
    }
}

impl Lexicon {
    /// Una palabra por línea; se guardan en minúscula.
    pub fn from_lines(text: &str) -> Self {
        Lexicon { words: text.lines().map(|l| l.trim().to_lowercase()).filter(|l| !l.is_empty()).collect() }
    }

    pub fn len(&self) -> usize {
        self.words.len()
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    pub fn contains(&self, word: &str) -> bool {
        self.words.contains(word)
    }

    /// Sobre las palabras de una superficie normalizada.
    pub fn coverage(&self, n: &Normal) -> Coverage {
        self.count(n.words().filter_map(|w| letter_word(&w.text)))
    }

    /// Sobre un texto suelto, separado por espacios. Solo cuenta palabras hechas únicamente de
    /// letras: un texto todavía sin reparar mezcla letras y códigos.
    pub fn coverage_of_text(&self, text: &str) -> Coverage {
        self.count(text.split_whitespace().filter_map(letter_word).filter(|w| w.chars().all(char::is_alphabetic)))
    }

    fn count(&self, words: impl Iterator<Item = String>) -> Coverage {
        let mut c = Coverage::default();
        for w in words {
            c.letter_words += 1;
            c.known += self.words.contains(&w) as usize;
        }
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_counts_known_words_in_lowercase() {
        let lex = Lexicon::from_lines("estados\nfinancieros\n\n Patrimonio \n");
        assert_eq!(lex.len(), 3);
        let c = lex.coverage_of_text("Estados financieros xqzv de 2026 patrimonio");
        assert_eq!((c.letter_words, c.known), (4, 3));
        assert_eq!(c.ratio(), 0.75);
        assert_eq!(Lexicon::default().coverage_of_text("").ratio(), 0.0);
    }
}

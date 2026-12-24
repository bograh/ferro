use std::collections::HashMap;

/// An interned identifier. Compare symbols instead of strings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Symbol(pub u32);

impl Symbol {
    /// The names of the prelude variants, `Some`, `None`, `Ok` and `Err`.
    /// Every interner has them at these fixed ids, so the built-in enums
    /// can be made without one.
    pub const SOME: Symbol = Symbol(0);
    pub const NONE: Symbol = Symbol(1);
    pub const OK: Symbol = Symbol(2);
    pub const ERR: Symbol = Symbol(3);

    /// How many symbols a new interner already holds.
    pub const PREDEFINED: u32 = 4;
}

#[derive(Debug)]
pub struct Interner {
    map: HashMap<String, Symbol>,
    strings: Vec<String>,
}

impl Default for Interner {
    fn default() -> Self {
        Interner::new()
    }
}

impl Interner {
    /// An interner holding the predefined symbols (see `Symbol::SOME`).
    pub fn new() -> Interner {
        let mut interner = Interner {
            map: HashMap::new(),
            strings: vec![],
        };
        for name in ["Some", "None", "Ok", "Err"] {
            interner.intern(name);
        }
        debug_assert_eq!(interner.strings.len() as u32, Symbol::PREDEFINED);
        interner
    }

    pub fn intern(&mut self, s: &str) -> Symbol {
        if let Some(&sym) = self.map.get(s) {
            return sym;
        }
        let sym = Symbol(self.strings.len() as u32);
        self.strings.push(s.to_string());
        self.map.insert(s.to_string(), sym);
        sym
    }

    /// The symbol for `s` if it has been interned.
    pub fn find(&self, s: &str) -> Option<Symbol> {
        self.map.get(s).copied()
    }

    pub fn get(&self, sym: Symbol) -> &str {
        &self.strings[sym.0 as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interning_is_stable() {
        let mut i = Interner::new();
        let a = i.intern("foo");
        let b = i.intern("bar");
        assert_eq!(i.intern("foo"), a);
        assert_ne!(a, b);
        assert_eq!(i.get(b), "bar");
        assert_eq!(i.find("foo"), Some(a));
        assert_eq!(i.find("baz"), None);
    }

    #[test]
    fn prelude_variants_are_predefined() {
        let mut i = Interner::new();
        assert_eq!(i.intern("Some"), Symbol::SOME);
        assert_eq!(i.get(Symbol::NONE), "None");
        assert_eq!(i.find("Ok"), Some(Symbol::OK));
        assert_eq!(i.get(Symbol::ERR), "Err");
        assert_eq!(i.intern("x"), Symbol(Symbol::PREDEFINED));
    }
}

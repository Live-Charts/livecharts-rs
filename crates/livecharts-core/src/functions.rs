//! Host functions (SPEC.md 4a, tier 3): a spec names a function as `"@name"` wherever it takes a template (axis
//! labelers, date and time formatters), and the host registers that function in its own language. The engine calls
//! it per label with the names a template there would see (`value`; for points, later, `index`, `model`...), and
//! the function returns the text, a number, or another value of the expression language.
//!
//! The registry belongs to the engine ([`crate::Engine::functions`]). A spec is bound to the functions registered
//! when it loads: a `"@name"` that no host registered fails the load with an error that names it. Registering a name
//! again replaces the function for specs loaded afterwards. A function gets only immutable inputs (its [`Args`]),
//! never the engine, so it cannot call back into the engine while the engine runs it.

use crate::expr::Val;
use std::collections::HashMap;
use std::rc::Rc;

/// What a host function reads: the names of the label or point it is called for, as an expression reads them
/// (`get("value")`, `get("model.name")`).
pub struct Args<'a> {
    names: &'a dyn Fn(&str, Option<&str>) -> Result<Val, String>,
}

impl<'a> Args<'a> {
    pub fn new(names: &'a dyn Fn(&str, Option<&str>) -> Result<Val, String>) -> Self {
        Args { names }
    }

    /// The value of a name ("value", "model.name"); an error for a name this context does not have.
    pub fn get(&self, name: &str) -> Result<Val, String> {
        match name.split_once('.') {
            Some((head, member)) => (self.names)(head, Some(member)),
            None => (self.names)(name, None),
        }
    }
}

/// A registered function: the label's names in, a value out (text is used as it is; any other value as an
/// expression's result would be, `object.ToString()`). An error fails the label as an exception in a C# formatter
/// would. Shared by the registry and every template bound to it (`Rc`: the closure is immutable, and a template
/// keeps the function it was bound to after the host replaces or removes it).
pub type HostFunction = Rc<dyn Fn(&Args) -> Result<Val, String>>;

/// The host functions registered so far.
#[derive(Default, Clone)]
pub struct Functions {
    map: HashMap<String, HostFunction>,
}

/// A function name: ASCII letters, digits and '_', not starting with a digit.
fn check_name(name: &str) -> Result<(), String> {
    let mut chars = name.chars();
    let ok = chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if ok {
        Ok(())
    } else {
        Err(format!("'@{name}' is not a host function name (letters, digits and '_', not starting with a digit)"))
    }
}

impl Functions {
    /// Registers `f` as `"@name"` (`name` without the '@') for the specs loaded from now on. An error for a name that
    /// is not one.
    pub fn register(&mut self, name: &str, f: impl Fn(&Args) -> Result<Val, String> + 'static) -> Result<(), String> {
        check_name(name)?;
        self.map.insert(name.to_string(), Rc::new(f));
        Ok(())
    }

    /// Removes a function; returns whether it was registered. Specs already loaded keep the function they bound.
    pub fn unregister(&mut self, name: &str) -> bool {
        self.map.remove(name).is_some()
    }

    /// The function registered as `name`, or the load error that names it.
    pub fn lookup(&self, name: &str) -> Result<HostFunction, String> {
        check_name(name)?;
        self.map.get(name).cloned().ok_or_else(|| {
            format!(
                "the host function '@{name}' is not registered: the host must register it (register_function) \
                 before the spec loads"
            )
        })
    }
}

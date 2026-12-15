//! Host functions (SPEC.md 4a, tier 3): a spec names a function as `"@name"` wherever it takes a template (axis
//! labelers, date and time formatters), and the host registers that function in its own language. The engine calls
//! it per label with the names a template there would see (`value`; for points, later, `index`, `model`...), and
//! the function returns the text, a number, or another value of the expression language.
//!
//! The registry belongs to the engine's thread, as the engine does. A spec is bound to the functions registered when
//! it loads: a `"@name"` that no host registered fails the load with an error that names it. Registering a name
//! again replaces the function for specs loaded afterwards.

use crate::expr::Val;
use std::cell::RefCell;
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
/// would. `Rc`: the host's closure, shared by the registry and the call in progress (it may unregister itself).
pub type HostFunction = Rc<dyn Fn(&Args) -> Result<Val, String>>;

thread_local! {
    static FUNCTIONS: RefCell<HashMap<String, HostFunction>> = RefCell::new(HashMap::new());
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

/// Registers `f` as `"@name"` (`name` without the '@') for the specs loaded from now on, on this thread. An error
/// for a name that is not one.
pub fn register_function(name: &str, f: impl Fn(&Args) -> Result<Val, String> + 'static) -> Result<(), String> {
    check_name(name)?;
    FUNCTIONS.with(|m| m.borrow_mut().insert(name.to_string(), Rc::new(f)));
    Ok(())
}

/// Removes a function; returns whether it was registered. Specs already loaded keep the function they bound.
pub fn unregister_function(name: &str) -> bool {
    FUNCTIONS.with(|m| m.borrow_mut().remove(name).is_some())
}

/// The function registered as `name`, or the load error that names it.
pub fn lookup(name: &str) -> Result<HostFunction, String> {
    check_name(name)?;
    FUNCTIONS.with(|m| m.borrow().get(name).cloned()).ok_or_else(|| {
        format!(
            "the host function '@{name}' is not registered: the host must register it (register_function) before \
             the spec loads"
        )
    })
}

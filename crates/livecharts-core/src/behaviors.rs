//! The spec's behaviors (SPEC.md 5d; oracle/LiveChartsSpec/Runtime.cs): `"on": {"pointerDown": [ops]}` runs update
//! operations when an event is raised, with `forEach`, `if` and a small `state`; `"watch"` raises `propertyChanged`
//! for the properties an operation sets.
//!
//! Messages in, state out: nothing here is a callback. A chart raises its events as values (its `events` list);
//! when the engine call that raised them returns from the chart, the engine moves each one to the document's outbox
//! (which the host drains) and runs the operations its handler lists, on the document, in order. A handler's
//! operations can raise events in turn (a watched property); those run before the next sibling event, as the
//! oracle's synchronous handlers do, up to the oracle's depth (five levels).

use crate::expr::{Expr, Val};
use crate::json::Json;

type R<T> = Result<T, String>;

/// How deep handlers run: an event raised by the operations of a handler five levels down is queued, not handled
/// (Runtime.Handle: `_handling > 4`).
pub const MAX_DEPTH: usize = 4;

/// A document's behaviors: the handlers by event ("name" or "name@chartId"), the state and the watched properties.
#[derive(Default)]
pub struct Behaviors {
    pub handlers: Vec<(String, Json)>,
    pub state: Vec<(String, Json)>,
    /// (object id, its watched properties, lowercase).
    pub watch: Vec<(String, Vec<String>)>,
}

impl Behaviors {
    /// The behaviors of a spec: the root's "on", "state" and "watch", and each layout entry's "on" (its handlers
    /// take "@" and the chart's id unless their name has one). None when the spec has none.
    pub fn from_spec(root: &Json) -> R<Option<Box<Behaviors>>> {
        let mut b = Behaviors::default();
        if let Some(on) = root.get("on") {
            for (name, ops) in on.as_obj().ok_or("'on' must be an object")? {
                b.set_handler(name.clone(), ops.clone());
            }
        }
        if let Some(Json::Arr(layout)) = root.get("charts") {
            for (i, c) in layout.iter().enumerate() {
                let Some(on) = c.get("on") else { continue };
                let id = c.get("id").and_then(|x| x.as_str()).map(String::from);
                let id = id.unwrap_or_else(|| format!("chart{i}"));
                for (name, ops) in on.as_obj().ok_or("'on' must be an object")? {
                    let key = if name.contains('@') { name.clone() } else { format!("{name}@{id}") };
                    b.set_handler(key, ops.clone());
                }
            }
        }
        if let Some(state) = root.get("state") {
            b.state = state.as_obj().ok_or("'state' must be an object")?.clone();
        }
        if let Some(watch) = root.get("watch") {
            for w in watch.as_arr().ok_or("'watch' must be an array")? {
                let target = w.get("target").and_then(|t| t.as_str()).ok_or("a watch needs a \"target\" id")?;
                let props = w
                    .get("properties")
                    .and_then(|p| p.as_arr())
                    .ok_or("a watch needs \"properties\"")?
                    .iter()
                    .filter_map(|p| p.as_str().map(|p| p.to_ascii_lowercase()))
                    .collect();
                b.watch.push((target.to_string(), props));
            }
        }
        if b.handlers.is_empty() && b.state.is_empty() && b.watch.is_empty() {
            return Ok(None);
        }
        Ok(Some(Box::new(b)))
    }

    /// A dictionary's indexer: a later handler with the same key replaces the earlier one.
    fn set_handler(&mut self, key: String, ops: Json) {
        match self.handlers.iter_mut().find(|(k, _)| *k == key) {
            Some((_, o)) => *o = ops,
            None => self.handlers.push((key, ops)),
        }
    }

    /// The handler of an event: "name@chart" first, then "name".
    pub fn handler(&self, name: &str, chart: Option<&str>) -> Option<&Json> {
        if let Some(c) = chart {
            let key = format!("{name}@{c}");
            if let Some((_, ops)) = self.handlers.iter().find(|(k, _)| *k == key) {
                return Some(ops);
            }
        }
        self.handlers.iter().find(|(k, _)| k == name).map(|(_, ops)| ops)
    }

    /// Whether `property` of the object `target` is watched (case-insensitive, as the oracle's set).
    pub fn watches(&self, target: &str, property: &str) -> bool {
        let p = property.to_ascii_lowercase();
        self.watch.iter().any(|(t, props)| t == target && props.contains(&p))
    }

    /// The "state" operation: its "set" values replace the state's (`SpecModel.Read`: plain JSON values).
    pub fn set_state(&mut self, set: &Json) -> R<()> {
        for (k, v) in set.as_obj().ok_or("'state' needs a \"set\" object")? {
            match self.state.iter_mut().find(|(s, _)| s == k) {
                Some((_, old)) => *old = v.clone(),
                None => self.state.push((k.clone(), v.clone())),
            }
        }
        Ok(())
    }

    /// The operations a handler runs for an event: every "=expr" string evaluated first, against the event, the
    /// state as it is before they run, the document's objects (`ids.<id>.<property>`, read by `ids`) and in an
    /// operation with "forEach" (one copy per item, "forEach" removed) the item.
    pub fn resolve(&self, ops: &Json, event: &Json, now: i64, ids: Ids) -> R<Vec<Json>> {
        let state = Json::Obj(self.state.clone());
        let list: Vec<&Json> = match ops {
            Json::Arr(a) => a.iter().collect(),
            o => vec![o],
        };
        let mut out = Vec::with_capacity(list.len());
        for op in list {
            match op.get("forEach") {
                Some(fe) => {
                    let text = fe.as_str().ok_or("'forEach' must be an expression")?;
                    let items = match evaluate(text, &Scope { event, state: &state, ids, item: None }, now)? {
                        Json::Arr(a) => a,
                        Json::Null => Vec::new(),
                        _ => return Err("'forEach' must give a list".into()),
                    };
                    for item in items.iter() {
                        let scope = Scope { event, state: &state, ids, item: Some(item) };
                        let Json::Obj(o) = map_strings(op, &scope, now)? else { unreachable!("an operation") };
                        out.push(Json::Obj(o.into_iter().filter(|(k, _)| k != "forEach").collect()));
                    }
                }
                None => out.push(map_strings(op, &Scope { event, state: &state, ids, item: None }, now)?),
            }
        }
        Ok(out)
    }
}

/// A property of a document object by its id (`ids.<id>.<property>`), as the engine reads it now.
pub type Ids<'a> = &'a dyn Fn(&str, &str) -> R<Json>;

/// What a behavior's expressions see.
struct Scope<'a> {
    event: &'a Json,
    state: &'a Json,
    ids: Ids<'a>,
    item: Option<&'a Json>,
}

impl Scope<'_> {
    fn root(&self, name: &str) -> R<&Json> {
        match name {
            "event" => Ok(self.event),
            "state" => Ok(self.state),
            "item" => Ok(self.item.unwrap_or(&Json::Null)),
            _ => Err(format!("unknown name '{name}' in a behavior (event, ids, state, item)")),
        }
    }

    /// Templates.Member of a name: `ids.<id>.<property>...` reads the object's property, the other names are JSON.
    fn lookup(&self, head: &str, member: Option<&str>) -> R<Json> {
        if head != "ids" {
            return path(self.root(head)?, member);
        }
        let mut parts = member.unwrap_or("").splitn(3, '.');
        let id = parts.next().unwrap_or("");
        let Some(property) = parts.next() else {
            return Err("reading a whole object by id ('ids') in a behavior is not in the Rust port yet".into());
        };
        path(&(self.ids)(id, property)?, parts.next())
    }
}

/// A copy of `v` with every string that starts with '=' replaced by its value (Runtime.MapStrings).
fn map_strings(v: &Json, scope: &Scope, now: i64) -> R<Json> {
    Ok(match v {
        Json::Obj(o) => {
            let mut out = Vec::with_capacity(o.len());
            for (k, x) in o {
                out.push((k.clone(), map_strings(x, scope, now)?));
            }
            Json::Obj(out)
        }
        Json::Arr(a) => Json::Arr(a.iter().map(|x| map_strings(x, scope, now)).collect::<R<_>>()?),
        Json::Str(s) if s.starts_with('=') => evaluate(s, scope, now)?,
        x => x.clone(),
    })
}

/// Templates.Evaluate then Runtime.ToJson: a bare name gives what it names (an object or a list too), any other
/// expression a value.
fn evaluate(text: &str, scope: &Scope, now: i64) -> R<Json> {
    let e = Expr::parse(text)?;
    if let Expr::Name(head, member) = &e {
        return scope.lookup(head, member.as_deref());
    }
    let names = |h: &str, m: Option<&str>| -> R<Val> { value(&scope.lookup(h, m)?) };
    Ok(match e.eval(&names, now)? {
        Val::Null => Json::Null,
        Val::Num(n) if n.is_finite() => Json::Num(n),
        Val::Num(_) => Json::Null,
        Val::Bool(b) => Json::Bool(b),
        Val::Str(s) => Json::Str(s.to_string()),
        Val::Date(t) => Json::Str(crate::format::date_time(t, "yyyy'-'MM'-'dd'T'HH':'mm':'ss'.'fffffff")?),
        Val::Span(t) => Json::Str(crate::format::time_span(t, "")?),
    })
}

/// Templates.Member over JSON: "a.b.0" (objects by key, null for a missing one; lists by index, negative from the
/// end).
fn path(root: &Json, member: Option<&str>) -> R<Json> {
    let mut cur = root;
    for part in member.into_iter().flat_map(|m| m.split('.')) {
        cur = match cur {
            Json::Null => return Ok(Json::Null),
            Json::Obj(o) => match o.iter().find(|(k, _)| k == part) {
                Some((_, v)) => v,
                None => return Ok(Json::Null),
            },
            Json::Arr(a) => match part.parse::<i64>() {
                Ok(i) => {
                    let k = if i < 0 { a.len() as i64 + i } else { i };
                    usize::try_from(k).ok().and_then(|k| a.get(k)).ok_or("an array index out of range")?
                }
                Err(_) => return Err(format!("a list has no member '{part}'")),
            },
            _ => return Err(format!("a value has no member '{part}'")),
        };
    }
    Ok(cur.clone())
}

/// A JSON value as a value of the expression language (a list's or an object's value is an error).
fn value(v: &Json) -> R<Val> {
    crate::expr::json_val(Some(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(s: &str) -> Json {
        crate::json::parse(s).unwrap()
    }

    fn no_ids(_: &str, _: &str) -> R<Json> {
        Ok(Json::Null)
    }

    #[test]
    fn handlers_resolve_expressions_and_for_each() {
        let root = json(
            r#"{"on": {"pointerDown": [{"op": "append", "target": "s", "values": [["=event.data.0", "=event.data.1 * 2"]]},
                {"op": "style", "forEach": "=event.points", "target": "=item.series", "index": "=item.index"}]},
                "state": {"big": false}}"#,
        );
        let b = Behaviors::from_spec(&root).unwrap().unwrap();
        let event = json(
            r#"{"event": "pointerDown", "chart": "c", "data": [1.5, 2], "points": [{"series": "a", "index": 3}, {"series": "b", "index": 0}]}"#,
        );
        let ops = b.resolve(b.handler("pointerDown", Some("c")).unwrap(), &event, 0, &no_ids).unwrap();
        let mut text = String::new();
        Json::Arr(ops).write(&mut text);
        assert_eq!(
            text,
            r#"[{"op":"append","target":"s","values":[[1.5,4]]},{"op":"style","target":"a","index":3},{"op":"style","target":"b","index":0}]"#
        );
    }

    #[test]
    fn chart_handlers_take_the_chart_id_and_state_changes() {
        let root = json(
            r#"{"charts": [{"id": "main", "on": {"pointerMove": {"op": "state", "set": {"n": "=state.n + 1"}}}}], "state": {"n": 1}}"#,
        );
        let mut b = Behaviors::from_spec(&root).unwrap().unwrap();
        assert!(b.handler("pointerMove", Some("other")).is_none());
        let ops = b.handler("pointerMove", Some("main")).unwrap().clone();
        let resolved = b.resolve(&ops, &json(r#"{"event": "pointerMove", "chart": "main"}"#), 0, &no_ids).unwrap();
        b.set_state(resolved[0].get("set").unwrap()).unwrap();
        assert_eq!(b.state, vec![("n".to_string(), Json::Num(2.0))]);
    }
}

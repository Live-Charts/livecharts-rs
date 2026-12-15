//! Visual states (LiveChartsCore/VisualStates): a series' named sets of property values (the theme's "Hover"),
//! applied to a point's visual and restored when they are cleared.

use crate::drawing::{Geom, Paint, Shadow};
use crate::motion::Pt;
use std::rc::Rc;

/// The drawn properties a state can set (DrawnGeometry's and BaseLabelGeometry's, by their C# name).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Prop {
    Opacity,
    ScaleTransform,
    /// DrawnGeometry.Fill / Stroke, BaseLabelGeometry.Paint (state properties without a motion).
    Fill,
    Stroke,
    Paint,
    TextSize,
    DropShadow,
}

impl Prop {
    /// Spec.FindProperty on a geometry (`label`: a label geometry): the property of a spec key.
    pub fn find(key: &str, label: bool) -> Option<Prop> {
        Some(match (key.to_ascii_lowercase().as_str(), label) {
            ("opacity", _) => Prop::Opacity,
            ("scaletransform", _) => Prop::ScaleTransform,
            ("dropshadow", _) => Prop::DropShadow,
            ("fill", false) => Prop::Fill,
            ("stroke", false) => Prop::Stroke,
            ("paint", true) => Prop::Paint,
            ("textsize", true) => Prop::TextSize,
            _ => return None,
        })
    }
}

/// A setter's value.
#[derive(Clone)]
pub enum Value {
    F32(f32),
    Pt(Pt),
    Paint(Option<Rc<Paint>>),
    Shadow(Option<Shadow>),
}

/// DrawnPropertiesDictionary: the setters (in their dictionary's order) and who defined them.
#[derive(Clone)]
pub struct State {
    pub name: String,
    pub setters: Vec<(Prop, Value)>,
    /// Defined by the theme (`_isInternalSet`), not by the user.
    pub internal: bool,
}

/// VisualStatesDictionary (a series' states, by name).
#[derive(Clone, Default)]
pub struct VisualStates {
    pub states: Vec<State>,
}

/// Animatable._statesTracker.
#[derive(Default)]
pub struct StatesTracker {
    /// ActiveStates (a set) and ActiveStatesList (in activation order): one list here.
    active: Vec<String>,
    /// OriginalValues, by property (a dictionary: insertion order).
    originals: Vec<(Prop, Value)>,
}

fn get(g: &Geom, p: Prop) -> Value {
    // the motion's target (ToValue): a property mid-animation restores to where it was heading
    match p {
        Prop::Opacity => Value::F32(g.opacity.to_value()),
        Prop::ScaleTransform => Value::Pt(g.scale.to_value()),
        Prop::TextSize => Value::F32(g.text_size.to_value()),
        Prop::DropShadow => Value::Shadow(g.drop_shadow.to_value()),
        Prop::Fill => Value::Paint(g.fill.borrow().clone()),
        Prop::Stroke => Value::Paint(g.stroke.borrow().clone()),
        Prop::Paint => Value::Paint(g.with_label(|l| l.paint.clone())),
    }
}

fn set(g: &Geom, p: Prop, v: &Value) {
    match (p, v) {
        (Prop::Opacity, Value::F32(x)) => g.set_opacity(*x),
        (Prop::ScaleTransform, Value::Pt(x)) => g.set_scale(*x),
        (Prop::TextSize, Value::F32(x)) => g.set_text_size(*x),
        (Prop::DropShadow, Value::Shadow(x)) => g.drop_shadow.set(*x, &g.valid),
        (Prop::Fill | Prop::Paint, Value::Paint(x)) => g.set_fill(x.clone()),
        (Prop::Stroke, Value::Paint(x)) => g.set_stroke(x.clone()),
        _ => {}
    }
}

impl VisualStates {
    fn get(&self, name: &str) -> Option<&State> {
        self.states.iter().find(|s| s.name == name)
    }

    /// SetterExtensions.HasState: a theme state never replaces a user's.
    pub fn has_state(&mut self, state: State) {
        match self.states.iter().position(|s| s.name == state.name) {
            Some(i) => {
                let existing = &self.states[i];
                if existing.internal == state.internal || (existing.internal && !state.internal) {
                    self.states[i] = state;
                }
            }
            None => self.states.push(state),
        }
    }

    /// VisualStatesDictionary.SetState (a state that is not defined throws in C#: callers check `has`).
    pub fn set_state(&self, name: &str, g: &Geom) {
        let Some(state) = self.get(name) else { return };
        let mut tracker = g.states.borrow_mut();
        let t = tracker.get_or_insert_with(Default::default);
        for (p, v) in state.setters.iter() {
            if !t.originals.iter().any(|(q, _)| q == p) {
                t.originals.push((*p, get(g, *p)));
            }
            set(g, *p, v);
        }
        if !t.active.iter().any(|a| a == name) {
            t.active.push(name.to_string());
        }
    }

    /// VisualStatesDictionary.ClearState: each property goes back to the last other active state's value, or to
    /// its original value.
    pub fn clear_state(&self, name: &str, g: &Geom) {
        let mut tracker = g.states.borrow_mut();
        let Some(t) = tracker.as_mut() else { return };
        if !t.active.iter().any(|a| a == name) {
            return;
        }
        let Some(state) = self.get(name) else { return };
        for &(p, _) in state.setters.iter() {
            let mut value = None;
            for other in t.active.iter().rev() {
                if other == name {
                    continue;
                }
                if let Some(v) = self.get(other).and_then(|s| s.setters.iter().find(|(q, _)| *q == p)) {
                    value = Some(v.1.clone());
                    break;
                }
            }
            if value.is_none() {
                if let Some(i) = t.originals.iter().position(|(q, _)| *q == p) {
                    value = Some(t.originals.remove(i).1);
                }
            }
            if let Some(v) = value {
                set(g, p, &v);
            }
        }
        t.active.retain(|a| a != name);
    }

    /// The VisualStatesDictionary indexer's setter: defines or replaces a state.
    pub fn insert(&mut self, state: State) {
        match self.states.iter().position(|s| s.name == state.name) {
            Some(i) => self.states[i] = state,
            None => self.states.push(state),
        }
    }

    pub fn has(&self, name: &str) -> bool {
        self.get(name).is_some()
    }
}

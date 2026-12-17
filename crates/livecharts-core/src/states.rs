//! Visual states (LiveChartsCore/VisualStates): a series' named sets of property values (the theme's "Hover"),
//! applied to a point's visual and restored when they are cleared.

use crate::drawing::Shadow;
use crate::motion::Pt;
use crate::scene::{GeomId, Marker, PaintId, Scene};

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
    /// DoughnutGeometry.PushOut (the pie theme's hover state).
    PushOut,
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
            ("pushout", false) => Prop::PushOut,
            _ => return None,
        })
    }
}

/// A setter's value.
#[derive(Clone)]
pub enum Value {
    F32(f32),
    Pt(Pt),
    Paint(Option<PaintId>),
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

impl StatesTracker {
    /// ActiveStates.Contains.
    pub fn is_active(&self, name: &str) -> bool {
        self.active.iter().any(|a| a == name)
    }
}

impl Value {
    fn trace(&self, m: &mut Marker) {
        if let Value::Paint(p) = self {
            m.paint_opt(*p);
        }
    }
}

impl State {
    /// The paints the state's setters hold.
    pub fn trace(&self, m: &mut Marker) {
        self.setters.iter().for_each(|(_, v)| v.trace(m));
    }
}

impl StatesTracker {
    /// The original values it keeps (paints).
    pub fn trace(&self, m: &mut Marker) {
        self.originals.iter().for_each(|(_, v)| v.trace(m));
    }
}

fn get(sc: &Scene, g: GeomId, p: Prop) -> Value {
    let g = &sc.geoms[g];
    // the motion's target (ToValue): a property mid-animation restores to where it was heading
    match p {
        Prop::Opacity => Value::F32(g.opacity.to_value()),
        Prop::ScaleTransform => Value::Pt(g.scale.to_value()),
        Prop::TextSize => Value::F32(g.text_size.to_value()),
        Prop::DropShadow => Value::Shadow(g.drop_shadow_target()),
        Prop::Fill => Value::Paint(g.fill),
        Prop::Stroke => Value::Paint(g.stroke),
        Prop::Paint => Value::Paint(g.label_ref().paint),
        Prop::PushOut => Value::F32(g.dtarget(crate::drawing::DProp::PushOut)),
    }
}

fn set(sc: &mut Scene, g: GeomId, p: Prop, v: &Value) {
    match (p, v) {
        (Prop::Opacity, Value::F32(x)) => sc.geoms[g].set_opacity(*x),
        (Prop::ScaleTransform, Value::Pt(x)) => sc.geoms[g].set_scale(*x),
        (Prop::TextSize, Value::F32(x)) => sc.geoms[g].set_text_size(*x),
        (Prop::DropShadow, Value::Shadow(x)) => sc.geoms[g].set_drop_shadow(*x),
        (Prop::Fill | Prop::Paint, Value::Paint(x)) => sc.set_fill(g, *x),
        (Prop::Stroke, Value::Paint(x)) => sc.set_stroke(g, *x),
        (Prop::PushOut, Value::F32(x)) => sc.geoms[g].dset(crate::drawing::DProp::PushOut, *x),
        _ => {}
    }
}

impl VisualStates {
    /// The paints the states' setters hold.
    pub fn trace(&self, m: &mut Marker) {
        self.states.iter().for_each(|s| s.trace(m));
    }

    /// The value a state sets a property to (the state's DrawnPropertiesDictionary.TryGetValue).
    pub fn setter(&self, name: &str, prop: Prop) -> Option<&Value> {
        self.get(name)?.setters.iter().find(|(p, _)| *p == prop).map(|(_, v)| v)
    }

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
    pub fn set_state(&self, name: &str, sc: &mut Scene, g: GeomId) {
        let Some(state) = self.get(name) else { return };
        let mut t = sc.geoms[g].states.take().unwrap_or_default();
        for (p, v) in state.setters.iter() {
            if !t.originals.iter().any(|(q, _)| q == p) {
                t.originals.push((*p, get(sc, g, *p)));
            }
            set(sc, g, *p, v);
        }
        if !t.active.iter().any(|a| a == name) {
            t.active.push(name.to_string());
        }
        sc.geoms[g].states = Some(t);
    }

    /// VisualStatesDictionary.ClearState: each property goes back to the last other active state's value, or to
    /// its original value.
    pub fn clear_state(&self, name: &str, sc: &mut Scene, g: GeomId) {
        let Some(mut t) = sc.geoms[g].states.take() else { return };
        self.clear_tracked(name, sc, g, &mut t);
        sc.geoms[g].states = Some(t);
    }

    fn clear_tracked(&self, name: &str, sc: &mut Scene, g: GeomId, t: &mut StatesTracker) {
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
                set(sc, g, p, &v);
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

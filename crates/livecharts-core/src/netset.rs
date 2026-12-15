//! .NET HashSet<T> / Dictionary<K, V> enumeration order, which LiveCharts' draw order depends on (a paint's
//! geometries, a zone's paints, an axis' separators): entries enumerate in slot order; a removed entry frees its
//! slot, and the next insertion reuses the most recently freed slot (the free list is LIFO); Clear starts over.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

#[derive(Default)]
pub struct IdHasher(u64);

impl Hasher for IdHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = (self.0.rotate_left(5) ^ *b as u64).wrapping_mul(0x517cc1b727220a95);
        }
    }
    fn write_u32(&mut self, i: u32) {
        self.0 = (i as u64).wrapping_mul(0x9E3779B97F4A7C15);
    }
    fn write_u64(&mut self, i: u64) {
        self.0 = i.wrapping_mul(0x9E3779B97F4A7C15);
    }
}

pub type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<IdHasher>>;

pub struct NetMap<K: std::hash::Hash + Eq + Clone, V> {
    entries: Vec<Option<(K, V)>>,
    free: Vec<usize>,
    index: FastMap<K, usize>,
    /// The most entries the map has held: once entries were removed, the index keeps room for twice as many (see
    /// [`NetMap::add`]).
    peak: u32,
    /// The peak the index was last sized for; [`NOT_CHURNED`] until an entry is removed (a map filled once keeps the
    /// table's own sizes).
    sized_for: u32,
}

const NOT_CHURNED: u32 = u32::MAX;

impl<K: std::hash::Hash + Eq + Clone, V> Default for NetMap<K, V> {
    fn default() -> Self {
        NetMap { entries: Vec::new(), free: Vec::new(), index: FastMap::default(), peak: 0, sized_for: NOT_CHURNED }
    }
}

impl<K: std::hash::Hash + Eq + Clone, V> NetMap<K, V> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds when absent; returns false when the key is already there (HashSet.Add).
    pub fn add(&mut self, k: K, v: V) -> bool {
        if self.index.contains_key(&k) {
            return false;
        }
        // A hash table grows when its removed entries use up its free room while it is over half full, so a map
        // whose keys keep changing (a paint's geometries) would grow at a moment that depends on where the keys
        // hash. Once the map has removed entries, it is sized for twice its peak whenever the peak rises: then,
        // full of removed entries, it rehashes in place, and only a new peak grows it.
        let n = self.index.len() as u32 + 1;
        if n > self.peak {
            self.peak = n;
        }
        if self.sized_for < self.peak {
            self.sized_for = self.peak;
            let want = 2 * self.peak as usize;
            if self.index.capacity() < want {
                self.index.reserve(want - self.index.len());
            }
        }
        let slot = if let Some(s) = self.free.pop() {
            self.entries[s] = Some((k.clone(), v));
            s
        } else {
            self.entries.push(Some((k.clone(), v)));
            self.entries.len() - 1
        };
        self.index.insert(k, slot);
        true
    }

    pub fn remove(&mut self, k: &K) -> Option<V> {
        let slot = self.index.remove(k)?;
        if self.sized_for == NOT_CHURNED {
            self.sized_for = 0;
        }
        let (_, v) = self.entries[slot].take().unwrap();
        self.free.push(slot);
        Some(v)
    }

    pub fn get(&self, k: &K) -> Option<&V> {
        self.index.get(k).map(|&s| &self.entries[s].as_ref().unwrap().1)
    }

    pub fn get_mut(&mut self, k: &K) -> Option<&mut V> {
        let s = *self.index.get(k)?;
        self.entries[s].as_mut().map(|e| &mut e.1)
    }

    pub fn contains(&self, k: &K) -> bool {
        self.index.contains_key(k)
    }

    pub fn len(&self) -> usize {
        self.index.len()
    }

    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.free.clear();
        self.index.clear();
    }

    pub fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.entries.iter().filter_map(|e| e.as_ref().map(|(k, v)| (k, v)))
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.iter().map(|(_, v)| v)
    }
}

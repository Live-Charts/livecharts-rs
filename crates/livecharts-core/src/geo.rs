//! Map data and projections (LiveChartsCore.Geo): a GeoJSON file parsed into lands (MapLayer.AddFile), and the
//! projectors that place a longitude and a latitude on the chart (Maps.BuildProjector: MercatorProjector,
//! OrthographicProjector, ControlCoordinatesProjector).
//!
//! A parsed map ([`GeoMap`]) is immutable: the engine keeps the maps a host registered by name, and every chart that
//! shows one shares it (ARCHITECTURE.md, "What is still shared, and why"). What a chart draws of it (a geometry per
//! land contour, the heat paints) is the chart's own ([`crate::map::MapView`]).

use crate::json::Json;
use std::collections::HashMap;

/// LandData: one ring of a polygon, its coordinates (longitude, latitude) and the hypotenuse of its bounds.
pub struct LandData {
    pub coordinates: Box<[(f64, f64)]>,
    pub bounds_hypotenuse: f64,
}

/// LandDefinition: a feature, its names and its rings (largest bounds first).
pub struct LandDefinition {
    pub short_name: String,
    pub name: String,
    pub set_of: String,
    pub data: Vec<LandData>,
}

/// A DrawnMap's "default" layer: its lands, in the order they were added (the order of the dictionary
/// MapFactory and FindLandAt enumerate), by key.
pub struct GeoMap {
    pub lands: Vec<LandDefinition>,
    keys: HashMap<String, usize>,
}

impl GeoMap {
    /// DrawnMap(StreamReader): System.Text.Json reads the file (GeoJsonFile, camelCase keys), then MapLayer.AddFile
    /// keeps the Polygon and MultiPolygon features. The coordinates are read as JsonElement.GetDouble reads them
    /// (correctly rounded, as `str::parse::<f64>`).
    pub fn parse(text: &str) -> Result<GeoMap, String> {
        let root = crate::json::parse(text)?;
        GeoMap::from_json(&root)
    }

    pub fn from_json(root: &Json) -> Result<GeoMap, String> {
        let features = match root.get("features") {
            Some(Json::Arr(a)) => a,
            _ => {
                return Err("The Features property is required to build a DrawnMap instance. Ensure the property is \
                            not null."
                    .into())
            }
        };
        let mut map = GeoMap { lands: Vec::new(), keys: HashMap::new() };
        for (feature_index, feature) in features.iter().enumerate() {
            let Some(geometry) = feature.get("geometry") else { continue };
            let Some(coordinates) = geometry.get("coordinates") else { continue };
            if coordinates.is_null() {
                continue;
            }
            let Some(polygons) = read_polygons(geometry.get("type").and_then(|t| t.as_str()), coordinates)? else {
                continue;
            };
            let properties = feature.get("properties");
            let name = property(properties, "name").unwrap_or_else(|| format!("feature_{feature_index}"));
            let short_name = property(properties, "shortName").unwrap_or_else(|| name.clone());
            let set_of = property(properties, "setOf").unwrap_or_else(|| "?".to_string());
            let mut data: Vec<LandData> = polygons.into_iter().flatten().map(land_data).collect();
            // OrderByDescending(x => x.BoundsHypotenuse): a stable sort
            data.sort_by(|a, b| {
                b.bounds_hypotenuse.partial_cmp(&a.bounds_hypotenuse).unwrap_or(std::cmp::Ordering::Equal)
            });
            let key = if map.keys.contains_key(&short_name) {
                format!("{short_name}_{feature_index}")
            } else {
                short_name.clone()
            };
            if map.keys.contains_key(&key) {
                // Dictionary.Add throws on a key it already has
                return Err(format!("An item with the same key has already been added. Key: {key}"));
            }
            map.keys.insert(key, map.lands.len());
            map.lands.push(LandDefinition { short_name, name, set_of, data });
        }
        Ok(map)
    }

    /// DrawnMap.FindLand: the land with this key in the default layer.
    pub fn find_land(&self, short_name: &str) -> Option<usize> {
        self.keys.get(short_name).copied()
    }

    /// How many contours (LandData) the map has: one geometry each.
    pub fn contours(&self) -> usize {
        self.lands.iter().map(|l| l.data.len()).sum()
    }
}

/// LandData(coordinates).
fn land_data(ring: Vec<(f64, f64)>) -> LandData {
    let (mut max0, mut max1) = (f64::MIN, f64::MIN);
    let (mut min0, mut min1) = (f64::MAX, f64::MAX);
    for &(x, y) in ring.iter() {
        if x > max0 {
            max0 = x;
        }
        if x < min0 {
            min0 = x;
        }
        if y > max1 {
            max1 = y;
        }
        if y < min1 {
            min1 = y;
        }
    }
    // Math.Sqrt(Math.Pow(dx, 2) + Math.Pow(dy, 2))
    let h = ((max0 - min0).powf(2.0) + (max1 - min1).powf(2.0)).sqrt();
    LandData { coordinates: ring.into_boxed_slice(), bounds_hypotenuse: h }
}

/// MapLayer.TryReadPolygons: a Polygon as a one-polygon MultiPolygon; other geometries are skipped.
fn read_polygons(kind: Option<&str>, coordinates: &Json) -> Result<Option<Vec<Vec<Vec<(f64, f64)>>>>, String> {
    let Json::Arr(a) = coordinates else { return Ok(None) };
    match kind {
        Some("Polygon") => Ok(Some(vec![read_polygon(coordinates)?])),
        Some("MultiPolygon") => Ok(Some(a.iter().map(read_polygon).collect::<Result<_, _>>()?)),
        _ => Ok(None),
    }
}

/// MapLayer.ReadPolygon: rings of points; a point's first two numbers are its longitude and latitude.
fn read_polygon(v: &Json) -> Result<Vec<Vec<(f64, f64)>>, String> {
    let rings = v.as_arr().ok_or("The requested operation requires an element of type 'Array'")?;
    let mut out = Vec::with_capacity(rings.len());
    for ring in rings {
        let points = ring.as_arr().ok_or("The requested operation requires an element of type 'Array'")?;
        let mut r = Vec::with_capacity(points.len());
        for p in points {
            let c = p.as_arr().ok_or("The requested operation requires an element of type 'Array'")?;
            let num = |i: usize| -> Result<f64, String> {
                match c.get(i) {
                    Some(Json::Num(n)) => Ok(*n),
                    Some(_) => Err("The requested operation requires an element of type 'Number'".into()),
                    None => Err("Index was outside the bounds of the array.".into()),
                }
            };
            r.push((num(0)?, num(1)?));
        }
        out.push(r);
    }
    Ok(out)
}

/// MapLayer.GetProperty: the exact key, else the first key equal ignoring case; a string lowercased (invariant), a
/// number's text, true or false.
fn property(properties: Option<&Json>, key: &str) -> Option<String> {
    let Some(Json::Obj(p)) = properties else { return None };
    let value = p
        .iter()
        .rev() // a repeated key: the dictionary keeps the last one
        .find(|(k, _)| k == key)
        .or_else(|| p.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)))
        .map(|(_, v)| v)?;
    match value {
        Json::Str(s) => Some(s.to_lowercase()),
        Json::Num(n) => Some(crate::format::double_default(*n).to_lowercase()),
        Json::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// MapProjection.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Projection {
    Default,
    Mercator,
    Orthographic,
}

impl Projection {
    pub fn parse(s: &str) -> Option<Projection> {
        Some(match s.to_ascii_lowercase().as_str() {
            "default" => Projection::Default,
            "mercator" => Projection::Mercator,
            "orthographic" => Projection::Orthographic,
            _ => return None,
        })
    }
}

/// A MapProjector.
#[derive(Clone, Copy, Debug)]
pub enum Projector {
    /// ControlCoordinatesProjector: longitude and latitude linear in the control.
    Control { w: f32, h: f32, ox: f32, oy: f32, min_lat: f64, max_lat: f64, min_lon: f64, max_lon: f64 },
    /// MercatorProjector.
    Mercator { w: f32, h: f32, ox: f32, oy: f32, min_lon: f64, max_lon: f64, min_lat_merc_n: f64, merc_n_range: f64 },
    /// OrthographicProjector: the globe seen from above (center_lon, center_lat).
    Orthographic(Ortho),
}

#[derive(Clone, Copy, Debug)]
pub struct Ortho {
    pub w: f32,
    pub h: f32,
    pub ox: f32,
    pub oy: f32,
    pub center_lon: f64,
    pub sin_center_lat: f64,
    pub cos_center_lat: f64,
    pub radius: f32,
    pub screen_center_x: f32,
    pub screen_center_y: f32,
}

const MERCATOR_DEFAULTS: [f64; 4] = [-65.0, 85.0, -180.0, 180.0];
const CONTROL_DEFAULTS: [f64; 4] = [-90.0, 90.0, -180.0, 180.0];

/// NormalizeBounds (both projectors): NaN takes the default, the ends are swapped when reversed, and an empty range
/// takes the defaults.
fn normalize_bounds(b: [f64; 4], d: [f64; 4]) -> [f64; 4] {
    let mut min_lat = if b[0].is_nan() { d[0] } else { b[0] };
    let mut max_lat = if b[1].is_nan() { d[1] } else { b[1] };
    let mut min_lon = if b[2].is_nan() { d[2] } else { b[2] };
    let mut max_lon = if b[3].is_nan() { d[3] } else { b[3] };
    if min_lat > max_lat {
        std::mem::swap(&mut min_lat, &mut max_lat);
    }
    if min_lon > max_lon {
        std::mem::swap(&mut min_lon, &mut max_lon);
    }
    let epsilon = f64::from_bits(1); // double.Epsilon
    if (min_lat - max_lat).abs() <= epsilon {
        min_lat = d[0];
        max_lat = d[1];
    }
    if (min_lon - max_lon).abs() <= epsilon {
        min_lon = d[2];
        max_lon = d[3];
    }
    [min_lat, max_lat, min_lon, max_lon]
}

/// MercatorProjector.MercN: Math.Log(Math.Tan(PI / 4 + latRad / 2), Math.E) (Math.Log(a, b) is Log(a) / Log(b)).
fn merc_n(latitude: f64) -> f64 {
    use std::f64::consts::{E, PI};
    let lat_rad = latitude * PI / 180.0;
    (PI / 4.0 + lat_rad / 2.0).tan().ln() / E.ln()
}

impl Projector {
    /// Maps.BuildProjector: the map keeps its preferred ratio inside the size, centered on the other axis.
    /// `bounds`: the view's MinLatitude, MaxLatitude, MinLongitude, MaxLongitude (NaN: the projection's default).
    pub fn build(
        projection: Projection,
        size: (f32, f32),
        base_offset: (f32, f32),
        center_lon: f64,
        center_lat: f64,
        bounds: [f64; 4],
    ) -> Projector {
        let ratio: [f32; 2] = match projection {
            Projection::Default => {
                let b = normalize_bounds(bounds, CONTROL_DEFAULTS);
                [(b[3] - b[2]) as f32, (b[1] - b[0]) as f32]
            }
            Projection::Orthographic => [1.0, 1.0],
            Projection::Mercator => {
                let b = normalize_bounds(bounds, MERCATOR_DEFAULTS);
                let merc_n_range = merc_n(b[1]) - merc_n(b[0]);
                let lon_range_radians = (b[3] - b[2]) * std::f64::consts::PI / 180.0;
                [(lon_range_radians / merc_n_range) as f32, 1.0]
            }
        };
        let mut map_size = [size.0, size.1];
        let normalized_w = map_size[0] / ratio[0];
        let normalized_h = map_size[1] / ratio[1];
        let (mut ox, mut oy) = base_offset;
        if normalized_w < normalized_h {
            let h = map_size[0] * ratio[1] / ratio[0];
            oy += (map_size[1] - h) * 0.5;
            map_size[1] = h;
        } else {
            let w = map_size[1] * ratio[0] / ratio[1];
            ox += (map_size[0] - w) * 0.5;
            map_size[0] = w;
        }
        let (w, h) = (map_size[0], map_size[1]);
        match projection {
            Projection::Default => {
                let b = normalize_bounds(bounds, CONTROL_DEFAULTS);
                Projector::Control { w, h, ox, oy, min_lat: b[0], max_lat: b[1], min_lon: b[2], max_lon: b[3] }
            }
            Projection::Orthographic => {
                let rad = center_lat * std::f64::consts::PI / 180.0;
                Projector::Orthographic(Ortho {
                    w,
                    h,
                    ox,
                    oy,
                    center_lon,
                    sin_center_lat: rad.sin(),
                    cos_center_lat: rad.cos(),
                    radius: w.min(h) / 2.0,
                    screen_center_x: w / 2.0 + ox,
                    screen_center_y: h / 2.0 + oy,
                })
            }
            Projection::Mercator => {
                let b = normalize_bounds(bounds, MERCATOR_DEFAULTS);
                let min_lat_merc_n = merc_n(b[0]);
                Projector::Mercator {
                    w,
                    h,
                    ox,
                    oy,
                    min_lon: b[2],
                    max_lon: b[3],
                    min_lat_merc_n,
                    merc_n_range: merc_n(b[1]) - min_lat_merc_n,
                }
            }
        }
    }

    /// (XOffset, YOffset, MapWidth, MapHeight).
    pub fn rect(&self) -> (f32, f32, f32, f32) {
        match *self {
            Projector::Control { w, h, ox, oy, .. } | Projector::Mercator { w, h, ox, oy, .. } => (ox, oy, w, h),
            Projector::Orthographic(o) => (o.ox, o.oy, o.w, o.h),
        }
    }

    /// MapProjector.IsVisible: only the orthographic projector hides points (the far side of the globe).
    #[inline]
    pub fn is_visible(&self, longitude: f64, latitude: f64) -> bool {
        match self {
            Projector::Orthographic(o) => o.is_visible(longitude, latitude),
            _ => true,
        }
    }

    /// MapProjector.ToMap.
    #[inline]
    pub fn to_map(&self, longitude: f64, latitude: f64) -> (f32, f32) {
        match *self {
            Projector::Control { w, h, ox, oy, min_lat, max_lat, min_lon, max_lon } => (
                (ox as f64 + (longitude - min_lon) / (max_lon - min_lon) * w as f64) as f32,
                (oy as f64 + (max_lat - latitude) / (max_lat - min_lat) * h as f64) as f32,
            ),
            Projector::Mercator { w, h, ox, oy, min_lon, max_lon, min_lat_merc_n, merc_n_range } => {
                let merc_n = merc_n(latitude);
                let py = h as f64 - h as f64 * (merc_n - min_lat_merc_n) / merc_n_range;
                let x = ((longitude - min_lon) * (w as f64 / (max_lon - min_lon)) + ox as f64) as f32;
                (x, py as f32 + oy)
            }
            Projector::Orthographic(o) => o.to_map(longitude, latitude),
        }
    }
}

impl Ortho {
    pub fn is_visible(&self, longitude: f64, latitude: f64) -> bool {
        use std::f64::consts::PI;
        let lat_rad = latitude * PI / 180.0;
        let lon_diff = (longitude - self.center_lon) * PI / 180.0;
        let cos_c = self.sin_center_lat * lat_rad.sin() + self.cos_center_lat * lat_rad.cos() * lon_diff.cos();
        cos_c > 0.0
    }

    pub fn to_map(&self, longitude: f64, latitude: f64) -> (f32, f32) {
        use std::f64::consts::PI;
        let lat_rad = latitude * PI / 180.0;
        let lon_diff = (longitude - self.center_lon) * PI / 180.0;
        let (sin_lat, cos_lat) = (lat_rad.sin(), lat_rad.cos());
        let (sin_lon, cos_lon) = (lon_diff.sin(), lon_diff.cos());
        let r = self.radius as f64;
        let px = r * cos_lat * sin_lon;
        let py = r * (self.cos_center_lat * sin_lat - self.sin_center_lat * cos_lat * cos_lon);
        ((self.screen_center_x as f64 + px) as f32, (self.screen_center_y as f64 - py) as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAP: &str = r#"{"type": "FeatureCollection", "features": [
        {"type": "Feature", "properties": {"Name": "Big Land", "shortName": "BIG"},
         "geometry": {"type": "MultiPolygon", "coordinates": [[[[0, 0], [1, 0], [1, 1], [0, 0]]], [[[0, 0], [10, 0], [10, 10], [0, 0]]]]}},
        {"type": "Feature", "properties": {"name": "big"},
         "geometry": {"type": "Polygon", "coordinates": [[[0, 0], [2, 0], [2, 2], [0, 0]]]}},
        {"type": "Feature", "properties": {}, "geometry": {"type": "Point", "coordinates": [1, 2]}},
        {"type": "Feature", "geometry": {"type": "Polygon", "coordinates": [[[0.1, 0.2], [0.3, 0.4]]]}}
    ]}"#;

    /// MapLayer.AddFile: names lowercased (a key found ignoring case), the rings largest first, a repeated short name
    /// suffixed with the feature's index, non-polygons skipped, a nameless feature named by its index.
    #[test]
    fn parses_lands_as_map_layer_add_file() {
        let m = GeoMap::parse(MAP).unwrap();
        assert_eq!(m.lands.len(), 3);
        let big = &m.lands[0];
        assert_eq!((big.name.as_str(), big.short_name.as_str(), big.set_of.as_str()), ("big land", "big", "?"));
        assert_eq!(big.data[0].coordinates[1], (10.0, 0.0));
        assert_eq!(m.find_land("big"), Some(0));
        assert_eq!(m.find_land("big_1"), Some(1));
        assert_eq!(m.lands[2].name, "feature_3");
        assert_eq!(m.lands[2].data[0].coordinates[0], (0.1, 0.2));
        assert_eq!(m.contours(), 4);
    }

    /// Maps.BuildProjector: the Mercator map keeps its ratio, centered horizontally in a wide control.
    #[test]
    fn mercator_keeps_its_ratio() {
        let p = Projector::build(Projection::Mercator, (900.0, 600.0), (0.0, 0.0), 0.0, 0.0, [f64::NAN; 4]);
        let (ox, oy, w, h) = p.rect();
        assert!(ox > 0.0 && oy == 0.0 && h == 600.0 && w < 900.0);
        let (x, y) = p.to_map(-180.0, 85.0);
        assert!((x - ox).abs() < 1e-3 && y.abs() < 1e-3);
        let o = Projector::build(Projection::Orthographic, (900.0, 600.0), (0.0, 0.0), 0.0, 0.0, [f64::NAN; 4]);
        assert_eq!(o.rect(), (150.0, 0.0, 600.0, 600.0));
        assert!(o.is_visible(10.0, 10.0) && !o.is_visible(180.0, 0.0));
    }
}

//! Map and camera geometry. Positions are metres (east, north, up) around an origin.

pub const EARTH_RADIUS_M: f64 = 6_378_137.0;
pub type V3 = [f64; 3];

fn world_width(lat: f64) -> f64 {
    std::f64::consts::TAU * EARTH_RADIUS_M * lat.to_radians().cos()
}

/// A flat local frame, accurate to well under a metre over normal flight distances.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    pub lat: f64,
    pub lon: f64,
}

impl Frame {
    pub fn to_local(&self, lat: f64, lon: f64) -> (f64, f64) {
        let mut dlon = lon - self.lon;
        dlon -= (dlon / 360.0).round() * 360.0;
        let east = dlon.to_radians() * EARTH_RADIUS_M * self.lat.to_radians().cos();
        (east, (lat - self.lat).to_radians() * EARTH_RADIUS_M)
    }

    pub fn to_geo(&self, east: f64, north: f64) -> (f64, f64) {
        let lat = self.lat + (north / EARTH_RADIUS_M).to_degrees();
        (lat, self.lon + (east / EARTH_RADIUS_M / self.lat.to_radians().cos()).to_degrees())
    }
}

/// A web-map tile: column x from the west, row y from the north.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Tile {
    pub z: u8,
    pub x: u32,
    pub y: u32,
}

impl Tile {
    pub fn at(lat: f64, lon: f64, z: u8) -> Tile {
        let n = 2f64.powi(z as i32);
        let lat = lat.clamp(-85.05, 85.05).to_radians();
        let x = (lon + 180.0) / 360.0 * n;
        let y = (1.0 - lat.tan().asinh() / std::f64::consts::PI) / 2.0 * n;
        let cap = |v: f64| v.clamp(0.0, n - 1.0) as u32;
        Tile { z, x: cap(x), y: cap(y) }
    }

    /// Latitude and longitude of a point in the tile; (0, 0) is its north-west corner.
    pub fn point(&self, u: f64, v: f64) -> (f64, f64) {
        let n = 2f64.powi(self.z as i32);
        let y = std::f64::consts::PI * (1.0 - 2.0 * (self.y as f64 + v) / n);
        (y.sinh().atan().to_degrees(), (self.x as f64 + u) / n * 360.0 - 180.0)
    }

    /// Wrap longitude once at the tile centre. Wrapping each edge separately can stretch
    /// a distant tile across the entire flight when zoomed out.
    pub fn local_point(&self, frame: &Frame, u: f64, v: f64) -> V3 {
        let (lat, mid_lon) = self.point(0.5, v);
        let (mid_east, north) = frame.to_local(lat, mid_lon);
        let width = world_width(frame.lat) / 2f64.powi(self.z as i32);
        [mid_east + (u - 0.5) * width, north, 0.0]
    }

    pub fn children(&self) -> [Tile; 4] {
        let (z, x, y) = (self.z + 1, self.x * 2, self.y * 2);
        [Tile { z, x, y }, Tile { z, x: x + 1, y }, Tile { z, x, y: y + 1 }, Tile { z, x: x + 1, y: y + 1 }]
    }

    /// The tile `up` levels above, and the part of it this tile covers (left, top, size).
    pub fn ancestor(&self, up: u8) -> (Tile, [f32; 3]) {
        let n = 1u32 << up;
        let tile = Tile { z: self.z - up, x: self.x >> up, y: self.y >> up };
        (tile, [(self.x % n) as f32 / n as f32, (self.y % n) as f32 / n as f32, 1.0 / n as f32])
    }
}

/// Looks at `target` from `distance` metres. Angles in degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub target: V3,
    pub distance: f64,
    /// Compass direction the camera looks towards.
    pub yaw: f64,
    /// 90 looks straight down.
    pub pitch: f64,
}

/// A camera applied to a viewport: turns positions into screen points.
#[derive(Clone, Copy, Debug)]
pub struct View {
    eye: V3,
    forward: V3,
    right: V3,
    up: V3,
    pub focal: f64,
    center: (f64, f64),
    half: (f64, f64),
}

const HALF_FOV: f64 = 22.5;

pub fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn add(a: V3, b: V3, k: f64) -> V3 {
    [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k]
}

impl Camera {
    pub fn view(&self, center: (f64, f64), size: (f64, f64)) -> View {
        let ((ys, yc), (ps, pc)) = (self.yaw.to_radians().sin_cos(), self.pitch.to_radians().sin_cos());
        let forward = [ys * pc, yc * pc, -ps];
        View {
            eye: add(self.target, forward, -self.distance),
            forward,
            right: [yc, -ys, 0.0],
            up: [ys * ps, yc * ps, pc],
            focal: size.1 / 2.0 / HALF_FOV.to_radians().tan(),
            center,
            half: (size.0 / 2.0, size.1 / 2.0),
        }
    }
}

impl View {
    fn eye_space(&self, p: V3) -> V3 {
        let v = add(p, self.eye, -1.0);
        [dot(v, self.right), dot(v, self.up), dot(v, self.forward)]
    }

    /// Screen x, y and distance along the view, or `None` behind the camera.
    pub fn project(&self, p: V3) -> Option<(f64, f64, f64)> {
        let [x, y, depth] = self.eye_space(p);
        let near = self.eye[2].abs().max(1.0) * 0.02;
        (depth > near).then(|| (self.center.0 + x / depth * self.focal, self.center.1 - y / depth * self.focal, depth))
    }

    /// Where the ground (height 0) is under a screen point, if it is.
    pub fn ground(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        let (a, b) = ((x - self.center.0) / self.focal, (self.center.1 - y) / self.focal);
        let ray = add(add(self.forward, self.right, a), self.up, b);
        (ray[2] < -1e-6).then(|| {
            let k = -self.eye[2] / ray[2];
            (self.eye[0] + ray[0] * k, self.eye[1] + ray[1] * k)
        })
    }

    /// Whether a flat shape with these corners could be on screen.
    pub fn may_see(&self, corners: &[V3]) -> bool {
        let (w, h) = (self.half.0 / self.focal, self.half.1 / self.focal);
        let c: Vec<V3> = corners.iter().map(|p| self.eye_space(*p)).collect();
        let outside = |f: &dyn Fn(&V3) -> bool| c.iter().all(f);
        !(outside(&|p| p[2] <= 0.0)
            || outside(&|p| p[0] > w * p[2])
            || outside(&|p| p[0] < -w * p[2])
            || outside(&|p| p[1] > h * p[2])
            || outside(&|p| p[1] < -h * p[2]))
    }

    /// Distance from the eye to the nearest point of a box on the ground.
    pub fn distance_to_ground_box(&self, lo: (f64, f64), hi: (f64, f64)) -> f64 {
        let dx = self.eye[0] - self.eye[0].clamp(lo.0, hi.0);
        let dy = self.eye[1] - self.eye[1].clamp(lo.1, hi.1);
        (dx * dx + dy * dy + self.eye[2] * self.eye[2]).sqrt()
    }
}

/// The map tiles that cover the view, finer close to the camera. `max_px` is the largest size a
/// tile may reach on screen before its four children are used instead.
pub fn visible_tiles(frame: &Frame, cam: &Camera, view: &View, max_px: f64, max_zoom: u8) -> Vec<Tile> {
    let (lat, lon) = frame.to_geo(cam.target[0], cam.target[1]);
    // Start from tiles at least as large as everything worth drawing.
    let world = world_width(lat);
    let z = (world / (cam.distance * 12.0)).log2().floor().clamp(1.0, max_zoom as f64) as u8;
    let mid = Tile::at(lat, lon, z);
    let n = 1i64 << z;
    let mut stack: Vec<Tile> = Vec::new();
    for dy in -1..=1i64 {
        for dx in -1..=1i64 {
            let (x, y) = ((mid.x as i64 + dx).rem_euclid(n), mid.y as i64 + dy);
            if (0..n).contains(&y) {
                let t = Tile { z, x: x as u32, y: y as u32 };
                if !stack.contains(&t) {
                    stack.push(t);
                }
            }
        }
    }
    let mut out = Vec::new();
    while let Some(t) = stack.pop() {
        let corners = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|(u, v)| t.local_point(frame, u, v));
        if !view.may_see(&corners) {
            continue;
        }
        let range = |i: usize| {
            let v = corners.iter().map(|c| c[i]);
            (v.clone().fold(f64::MAX, f64::min), v.fold(f64::MIN, f64::max))
        };
        let ((w, e), (s, n)) = (range(0), range(1));
        let (lo, hi) = ((w, s), (e, n));
        let pixels = (hi.0 - lo.0) / view.distance_to_ground_box(lo, hi).max(0.1) * view.focal;
        if pixels > max_px && t.z < max_zoom && out.len() + stack.len() < 160 {
            stack.extend(t.children());
        } else {
            out.push(t);
        }
    }
    out
}

/// A round number near `v`: 1, 2 or 5 times a power of ten.
pub fn round_step(v: f64) -> f64 {
    let p = 10f64.powf(v.log10().floor());
    [1.0, 2.0, 5.0, 10.0].iter().map(|k| k * p).find(|s| *s >= v * 0.999).unwrap_or(10.0 * p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, tol: f64) {
        assert!((a - b).abs() < tol, "{a} vs {b}");
    }

    #[test]
    fn tiles_match_the_standard_scheme() {
        assert_eq!(Tile::at(51.5074, -0.1278, 15), Tile { z: 15, x: 16372, y: 10896 });
        let t = Tile::at(-35.3632, 149.1652, 17);
        let (n, w) = t.point(0.0, 0.0);
        let (s, e) = t.point(1.0, 1.0);
        assert!(s < -35.3632 && -35.3632 < n && w < 149.1652 && 149.1652 < e);
        for c in t.children() {
            assert_eq!(c.ancestor(1).0, t);
        }
        assert_eq!(t.children()[3].ancestor(1).1, [0.5, 0.5, 0.5]);
    }

    #[test]
    fn local_frame_round_trips() {
        let f = Frame { lat: -33.0, lon: 179.999 };
        let (e, n) = f.to_local(-33.01, -179.999);
        assert!(e > 0.0 && e < 300.0 && n < 0.0);
        let (lat, _) = f.to_geo(e, n);
        close(lat, -33.01, 1e-9);
    }

    #[test]
    fn looking_down_is_a_plain_north_up_map() {
        let cam = Camera { target: [10.0, 20.0, 0.0], distance: 100.0, yaw: 0.0, pitch: 90.0 };
        let v = cam.view((400.0, 300.0), (800.0, 600.0));
        let (x, y, _) = v.project([10.0, 20.0, 0.0]).unwrap();
        close(x, 400.0, 1e-6);
        close(y, 300.0, 1e-6);
        let east = v.project([20.0, 20.0, 0.0]).unwrap();
        let north = v.project([10.0, 30.0, 0.0]).unwrap();
        assert!(east.0 > 400.0 && (east.1 - 300.0).abs() < 1e-6);
        assert!(north.1 < 300.0 && (north.0 - 400.0).abs() < 1e-6);
    }

    #[test]
    fn ground_is_the_inverse_of_project() {
        let cam = Camera { target: [5.0, -8.0, 10.0], distance: 250.0, yaw: 130.0, pitch: 35.0 };
        let v = cam.view((400.0, 300.0), (800.0, 600.0));
        let (x, y, _) = v.project([40.0, 25.0, 0.0]).unwrap();
        let (e, n) = v.ground(x, y).unwrap();
        close(e, 40.0, 1e-6);
        close(n, 25.0, 1e-6);
        // Higher things appear higher on screen, and the sky has no ground.
        assert!(v.project([40.0, 25.0, 30.0]).unwrap().1 < y);
        let flat = Camera { pitch: 5.0, ..cam }.view((400.0, 300.0), (800.0, 600.0));
        assert!(flat.ground(400.0, 0.0).is_none());
    }

    #[test]
    fn tile_choice_covers_the_screen_without_exploding() {
        let frame = Frame { lat: -35.3632, lon: 149.1652 };
        for (distance, pitch) in
            [(50.0, 90.0), (500.0, 90.0), (500.0, 10.0), (5e4, 30.0), (2e5, 90.0), (2e6, 4.0), (2e6, 32.0), (3e6, 90.0)]
        {
            let cam = Camera { target: [0.0, 0.0, 0.0], distance, yaw: 30.0, pitch };
            let v = cam.view((500.0, 350.0), (1000.0, 700.0));
            let tiles = visible_tiles(&frame, &cam, &v, 256.0, 19);
            assert!(!tiles.is_empty() && tiles.len() < 240, "{distance} {pitch}: {}", tiles.len());
            let center = frame.to_geo(0.0, 0.0);
            assert!(tiles.iter().any(|t| Tile::at(center.0, center.1, t.z) == *t));
        }
    }

    #[test]
    fn wide_3d_view_does_not_pull_in_tiles_from_the_opposite_meridian() {
        let frame = Frame { lat: 15.0, lon: 0.0 };
        let cam = Camera { target: [0.0; 3], distance: 2e6, yaw: 0.0, pitch: 60.0 };
        let view = cam.view((500.0, 350.0), (1000.0, 700.0));
        let tiles = visible_tiles(&frame, &cam, &view, 256.0, 19);
        assert!(tiles.iter().any(|t| *t == Tile::at(frame.lat, frame.lon, t.z)));
        assert!(tiles.iter().all(|t| t.point(0.5, 0.5).1.abs() < 90.0));
    }

    #[test]
    fn steps() {
        assert_eq!((round_step(7.0), round_step(13.0), round_step(100.0)), (10.0, 20.0, 100.0));
    }
}

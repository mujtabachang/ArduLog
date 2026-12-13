//! Map pictures: downloaded in the background, kept on disk, drawn as textures.
//! Nothing is requested unless the user has chosen a map style.

use ardulog::geo::Tile;
use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Sent with each request, as the map providers require. Names the program, not the person.
const USER_AGENT: &str = concat!("ArduLog/", env!("CARGO_PKG_VERSION"));
const THREADS: usize = 4;
const MAX_TEXTURES: usize = 500;
const RETRY: Duration = Duration::from_secs(15);
const KEEP_ON_DISK: Duration = Duration::from_secs(60 * 60 * 24 * 60);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Layer {
    Streets,
    Imagery,
    Roads,
    Places,
    Topo,
}

impl Layer {
    fn url(self, t: Tile) -> String {
        let Tile { z, x, y } = t;
        let esri = |service: &str| {
            format!("https://server.arcgisonline.com/ArcGIS/rest/services/{service}/MapServer/tile/{z}/{y}/{x}?blankTile=false")
        };
        match self {
            Layer::Streets => format!("https://tile.openstreetmap.org/{z}/{x}/{y}.png"),
            Layer::Imagery => esri("World_Imagery"),
            Layer::Roads => esri("Reference/World_Transportation"),
            Layer::Places => esri("Reference/World_Boundaries_and_Places"),
            Layer::Topo => esri("World_Topo_Map"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MapStyle {
    Offline,
    Streets,
    Satellite,
    Hybrid,
    Topographic,
}

impl MapStyle {
    pub const ALL: [MapStyle; 5] =
        [MapStyle::Offline, MapStyle::Streets, MapStyle::Satellite, MapStyle::Hybrid, MapStyle::Topographic];

    pub fn name(self) -> &'static str {
        match self {
            MapStyle::Offline => "No map",
            MapStyle::Streets => "Streets",
            MapStyle::Satellite => "Satellite",
            MapStyle::Hybrid => "Hybrid",
            MapStyle::Topographic => "Topographic",
        }
    }

    pub fn from_name(s: &str) -> MapStyle {
        Self::ALL.into_iter().find(|m| m.name() == s).unwrap_or(MapStyle::Offline)
    }

    fn layers(self) -> &'static [Layer] {
        match self {
            MapStyle::Offline => &[],
            MapStyle::Streets => &[Layer::Streets],
            MapStyle::Satellite => &[Layer::Imagery],
            MapStyle::Hybrid => &[Layer::Imagery, Layer::Roads, Layer::Places],
            MapStyle::Topographic => &[Layer::Topo],
        }
    }

    pub fn credit(self) -> &'static str {
        match self {
            MapStyle::Offline => "",
            MapStyle::Streets => "© OpenStreetMap contributors",
            MapStyle::Satellite | MapStyle::Hybrid => "Esri, Maxar, Earthstar Geographics, and the GIS User Community",
            MapStyle::Topographic => "Esri, HERE, Garmin, FAO, USGS, and the GIS User Community",
        }
    }

    pub fn photo(self) -> bool {
        matches!(self, MapStyle::Satellite | MapStyle::Hybrid)
    }
}

type Key = (Layer, Tile);

enum Slot {
    Ready(TextureHandle, u64),
    /// The provider has no picture here; a coarser one is used.
    Missing,
    Failed(Instant),
}

enum Fetched {
    Image(ColorImage),
    Missing,
    Failed(String),
}

#[derive(Default)]
struct Jobs {
    queue: Vec<Key>,
    active: HashSet<Key>,
    closed: bool,
}

pub struct TileStore {
    slots: HashMap<Key, Slot>,
    jobs: Arc<(Mutex<Jobs>, Condvar)>,
    rx: Receiver<(Key, Fetched)>,
    started: Option<Sender<(Key, Fetched)>>,
    frame: u64,
    pub problem: Option<String>,
}

impl Default for TileStore {
    fn default() -> Self {
        let (tx, rx) = channel();
        TileStore { slots: HashMap::new(), jobs: Arc::default(), rx, started: Some(tx), frame: 0, problem: None }
    }
}

impl Drop for TileStore {
    fn drop(&mut self) {
        self.jobs.0.lock().unwrap().closed = true;
        self.jobs.1.notify_all();
    }
}

impl TileStore {
    /// Takes in finished downloads, then asks for what the current view still lacks.
    /// `tiles` should be sorted by importance.
    pub fn update(&mut self, ctx: &egui::Context, style: MapStyle, tiles: &[Tile]) {
        self.frame += 1;
        while let Ok((key, result)) = self.rx.try_recv() {
            let slot = match result {
                Fetched::Image(image) => {
                    self.problem = None;
                    let options = TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..TextureOptions::LINEAR };
                    Slot::Ready(ctx.load_texture(format!("{key:?}"), image, options), self.frame)
                }
                Fetched::Missing => Slot::Missing,
                Fetched::Failed(why) => {
                    self.problem = Some(why);
                    Slot::Failed(Instant::now())
                }
            };
            self.slots.insert(key, slot);
        }
        if style == MapStyle::Offline {
            self.jobs.0.lock().unwrap().queue.clear();
            return;
        }
        if let Some(tx) = self.started.take() {
            for _ in 0..THREADS {
                let (jobs, tx, ctx) = (self.jobs.clone(), tx.clone(), ctx.clone());
                std::thread::spawn(move || work(jobs, tx, ctx));
            }
        }
        let mut wanted: Vec<Key> = Vec::new();
        // A few coarse pictures first, so the ground is never left with holes while details load.
        let mut coarse: Vec<Tile> = Vec::new();
        for t in tiles {
            let c = t.ancestor(t.z.min(3)).0;
            if !coarse.contains(&c) {
                coarse.push(c);
            }
        }
        for layer in style.layers() {
            for t in coarse.iter().chain(tiles) {
                // Where the provider has no detailed picture, get the next coarser one instead.
                let mut key = (*layer, *t);
                while matches!(self.slots.get(&key), Some(Slot::Missing)) && key.1.z > 0 {
                    key.1 = key.1.ancestor(1).0;
                }
                let retry = match self.slots.get(&key) {
                    None => true,
                    Some(Slot::Failed(at)) => at.elapsed() > RETRY,
                    _ => false,
                };
                if retry && !wanted.contains(&key) {
                    wanted.push(key);
                }
            }
        }
        if self.slots.values().any(|s| matches!(s, Slot::Failed(_))) {
            ctx.request_repaint_after(RETRY);
        }
        wanted.reverse(); // threads take from the end
        let mut jobs = self.jobs.0.lock().unwrap();
        wanted.retain(|k| !jobs.active.contains(k));
        jobs.queue = wanted;
        drop(jobs);
        self.jobs.1.notify_all();
        self.forget_old();
    }

    fn forget_old(&mut self) {
        if self.slots.len() > MAX_TEXTURES {
            let mut ages: Vec<u64> = self.slots.values().filter_map(|s| if let Slot::Ready(_, f) = s { Some(*f) } else { None }).collect();
            ages.sort_unstable();
            let cut = ages.get(ages.len() / 3).copied().unwrap_or(0);
            let now = self.frame;
            self.slots.retain(|_, s| !matches!(s, Slot::Ready(_, f) if *f <= cut && *f + 2 < now));
        }
    }

    /// Textures for a tile, one per map layer, each with the part to show (left, top, size).
    /// Until a picture arrives, a coarser one already loaded stands in.
    pub fn pictures(&mut self, style: MapStyle, tile: Tile) -> Vec<(egui::TextureId, [f32; 3])> {
        let frame = self.frame;
        let mut out = Vec::new();
        for layer in style.layers() {
            for up in 0..=tile.z.min(7) {
                let (t, part) = tile.ancestor(up);
                if let Some(Slot::Ready(texture, used)) = self.slots.get_mut(&(*layer, t)) {
                    *used = frame;
                    out.push((texture.id(), part));
                    break;
                }
            }
        }
        out
    }
}

fn work(jobs: Arc<(Mutex<Jobs>, Condvar)>, tx: Sender<(Key, Fetched)>, ctx: egui::Context) {
    let agent: ureq::Agent =
        ureq::Agent::config_builder().user_agent(USER_AGENT).timeout_global(Some(Duration::from_secs(20))).build().into();
    loop {
        let key = {
            let mut j = jobs.0.lock().unwrap();
            loop {
                if j.closed {
                    return;
                }
                if let Some(k) = j.queue.pop() {
                    j.active.insert(k);
                    break k;
                }
                j = jobs.1.wait(j).unwrap();
            }
        };
        let result = fetch(&agent, key);
        let sent = tx.send((key, result));
        jobs.0.lock().unwrap().active.remove(&key);
        if sent.is_err() {
            return;
        }
        ctx.request_repaint();
    }
}

fn cache_file((layer, t): Key) -> Option<PathBuf> {
    Some(dirs::cache_dir()?.join("ArduLog/tiles").join(format!("{layer:?}/{}/{}/{}", t.z, t.x, t.y)))
}

fn decode(bytes: &[u8]) -> Option<ColorImage> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(size, &img))
}

fn fetch(agent: &ureq::Agent, key: Key) -> Fetched {
    let file = cache_file(key);
    let cached = file.as_ref().and_then(|f| std::fs::read(f).ok()).and_then(|b| decode(&b));
    let fresh = file
        .as_ref()
        .and_then(|f| f.metadata().ok()?.modified().ok()?.elapsed().ok())
        .is_some_and(|age| age < KEEP_ON_DISK);
    if let (Some(image), true) = (&cached, fresh) {
        return Fetched::Image(image.clone());
    }
    let answer = agent.get(key.0.url(key.1)).call().and_then(|mut r| r.body_mut().with_config().limit(4_000_000).read_to_vec());
    match answer {
        Ok(bytes) => match decode(&bytes) {
            Some(image) => {
                if let Some(f) = file {
                    let _ = std::fs::create_dir_all(f.parent().unwrap());
                    let _ = std::fs::write(f, &bytes);
                }
                Fetched::Image(image)
            }
            None => Fetched::Missing,
        },
        Err(ureq::Error::StatusCode(404)) => Fetched::Missing,
        // An old picture is better than none while offline.
        Err(e) => cached.map_or_else(|| Fetched::Failed(format!("Could not download the map: {e}")), Fetched::Image),
    }
}

//! The titles' pictures: asked for at the size they are drawn at, kept on
//! disk in the app's CacheStorage, decoded on worker threads, and asked
//! again a while later when the server couldn't give them.
//!
//! On disk a picture is kept under its title, its size and its tag: the
//! server gives a picture that changed another tag, so a new poster is a
//! new key and the old one is left for the system to take away.

use crate::api::Api;
use matte_http::Error;
use matte_storage::CacheStorage;
use slint::{Rgb8Pixel, Rgba8Pixel, SharedPixelBuffer};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// What a picture may take once decoded.
const MAX_DECODE_BYTES: u64 = 48 << 20;
/// How long after a failure a picture is asked for again, doubled at each
/// new failure up to `LAST_RETRY`.
const FIRST_RETRY: Duration = Duration::from_secs(5);
const LAST_RETRY: Duration = Duration::from_secs(120);
/// Jobs kept waiting: the oldest are dropped first, as they are likely
/// off screen by now.
const QUEUED: usize = 40;

/// Which of a title's pictures.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pic {
    Primary,
    Backdrop,
    /// Kept with its transparency, fitted in the size asked.
    Logo,
    /// A user's picture: `id` is the user's, a square crop.
    Avatar,
}

/// One picture: which, of which title, its tag, and its size in the
/// screen's pixels.
#[derive(Clone, Debug)]
pub struct Wanted {
    pub pic: Pic,
    pub id: String,
    pub tag: Option<String>,
    pub size: (u32, u32),
}

/// A picture decoded, still to be put in a `slint::Image` (on the UI
/// thread: they aren't `Send`).
pub enum Decoded {
    Rgb(SharedPixelBuffer<Rgb8Pixel>),
    Rgba(SharedPixelBuffer<Rgba8Pixel>),
}

impl Decoded {
    pub fn image(self) -> slint::Image {
        match self {
            Decoded::Rgb(b) => slint::Image::from_rgb8(b),
            Decoded::Rgba(b) => slint::Image::from_rgba8(b),
        }
    }
}

/// Whether asking again would give the same answer: the server has no
/// such picture, or refuses it. A network error, a timeout or a server
/// in trouble (5xx) may be gone in a moment.
pub fn lasting(e: &Error) -> bool {
    match e {
        Error::Status(408 | 429) => false,
        Error::Status(s) => (400..500).contains(s),
        Error::TooLarge => true,
        Error::Certificate | Error::Network(_) => false,
    }
}

impl Wanted {
    /// Its key in the cache; none without a tag, as it couldn't tell a new
    /// picture from the old one.
    fn disk_key(&self) -> Option<String> {
        let tag: String = self.tag.as_deref()?.chars().take(12).collect();
        let pic = match self.pic {
            Pic::Primary => 'p',
            Pic::Backdrop => 'b',
            Pic::Logo => 'l',
            Pic::Avatar => 'a',
        };
        Some(format!("{pic}{}-{tag}-{}x{}", self.id, self.size.0, self.size.1))
    }

    fn download(&self, api: &Api) -> Result<Vec<u8>, Error> {
        let (w, h) = self.size;
        let tag = self.tag.as_deref();
        match self.pic {
            Pic::Primary => api.poster(&self.id, tag, w, h),
            Pic::Backdrop => api.backdrop(&self.id, tag, w, h),
            Pic::Logo => api.logo(&self.id, tag, w),
            Pic::Avatar => api.avatar(&self.id, tag, w),
        }
    }

    fn decode(&self, data: &[u8]) -> Result<Decoded, String> {
        match self.pic {
            Pic::Primary | Pic::Backdrop | Pic::Avatar => decode_picture(data, self.size).map(Decoded::Rgb),
            Pic::Logo => decode_logo(data, self.size).map(Decoded::Rgba),
        }
    }

    /// The picture, from the disk if it was kept there, else from the
    /// server (and then kept). Blocks: on a worker thread. The outer error
    /// is the server's, the inner one the picture's.
    pub fn get(&self, api: &Api, cache: &CacheStorage) -> Result<Result<Decoded, String>, Error> {
        let key = self.disk_key();
        if let Some(key) = &key {
            if let Ok(Some(data)) = cache.get(key) {
                match self.decode(&data) {
                    Ok(d) => return Ok(Ok(d)),
                    // Damaged on the disk: fetched again.
                    Err(e) => {
                        log::info!("jellyfin: cached picture {key}: {e}");
                        let _ = cache.remove(key);
                    }
                }
            }
        }
        if self.pic == Pic::Avatar && self.tag.is_none() {
            return Ok(Err("no picture".into()));
        }
        let data = self.download(api)?;
        let decoded = self.decode(&data);
        if let (Some(key), Ok(_)) = (&key, &decoded) {
            if let Err(e) = cache.set(key, &data) {
                log::info!("jellyfin: can't cache picture {key}: {e}");
            }
        }
        Ok(decoded)
    }
}

/// Decode a picture and scale it to `size`, cropped in the middle.
pub fn decode_picture(data: &[u8], size: (u32, u32)) -> Result<SharedPixelBuffer<Rgb8Pixel>, String> {
    let mut r = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format().map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    r.limits(limits);
    let img = r.decode().map_err(|e| e.to_string())?;
    // Cropped first: scaling a very long picture whole would take far more
    // memory than decoding it.
    let (w, h) = (img.width().max(1), img.height().max(1));
    let cw = w.min((h * size.0 / size.1).max(1));
    let ch = h.min((w * size.1 / size.0).max(1));
    let img = img.crop_imm((w - cw) / 2, (h - ch) / 2, cw, ch);
    // The server mostly sends the size asked: nothing to scale then.
    let img = if (img.width(), img.height()) == size {
        img.into_rgb8()
    } else {
        img.resize_exact(size.0, size.1, image::imageops::FilterType::CatmullRom).into_rgb8()
    };
    Ok(SharedPixelBuffer::clone_from_slice(img.as_raw(), img.width(), img.height()))
}

/// Decode a logo and fit it in `size`, its proportions and transparency
/// kept.
fn decode_logo(data: &[u8], size: (u32, u32)) -> Result<SharedPixelBuffer<Rgba8Pixel>, String> {
    let mut r = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format().map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    r.limits(limits);
    let img = r.decode().map_err(|e| e.to_string())?;
    let img = img.resize(size.0, size.1, image::imageops::FilterType::CatmullRom).into_rgba8();
    Ok(SharedPixelBuffer::clone_from_slice(img.as_raw(), img.width(), img.height()))
}

/// Darken a page's backdrop where its text and shelf sit: towards the
/// left, the bottom and, a little, the top. Done once in the picture's
/// pixels: full-screen gradients drawn over it would be blended again at
/// every redraw.
pub fn shade_backdrop(p: &mut SharedPixelBuffer<Rgb8Pixel>) {
    let (w, h) = (p.width() as usize, p.height() as usize);
    if w == 0 {
        return;
    }
    let smooth = |t: f32| {
        let t = t.clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    // The design system's ground.
    let ground = [0x0B as f32, 0x0D as f32, 0x10 as f32];
    let rows: Vec<f32> = (0..h)
        .map(|y| {
            let v = y as f32 / h as f32;
            // Under the shelf, and a little under the top.
            let bottom = 0.94 * smooth((v - 0.38) / 0.42);
            let top = 0.5 * (1.0 - smooth(v / 0.22));
            bottom.max(top)
        })
        .collect();
    let columns: Vec<f32> = (0..w).map(|x| 0.94 * (1.0 - smooth((x as f32 / w as f32 - 0.28) / 0.5))).collect();
    for (row, &shade) in p.make_mut_slice().chunks_exact_mut(w).zip(&rows) {
        for (px, &column) in row.iter_mut().zip(&columns) {
            let d = column.max(shade);
            if d <= 0.0 {
                continue;
            }
            let mix = |c: u8, g: f32| (c as f32 * (1.0 - d) + g * d).round() as u8;
            *px = Rgb8Pixel { r: mix(px.r, ground[0]), g: mix(px.g, ground[1]), b: mix(px.b, ground[2]) };
        }
    }
}

/// Pictures that couldn't be had, by key: those that never will until
/// the next launch, and the others with when to ask again.
#[derive(Default)]
pub struct Failures {
    lasting: HashSet<String>,
    retry: HashMap<String, (Instant, u32)>,
}

impl Failures {
    /// Whether `key` is not to be asked for now.
    pub fn waiting(&self, key: &str, now: Instant) -> bool {
        self.lasting.contains(key) || self.retry.get(key).is_some_and(|(at, _)| now < *at)
    }

    /// `key` failed: how long until it is asked again, if it ever is.
    pub fn failed(&mut self, key: String, lasting: bool, now: Instant) -> Option<Duration> {
        if lasting {
            self.retry.remove(&key);
            self.lasting.insert(key);
            return None;
        }
        let (at, tries) = self.retry.entry(key).or_insert((now, 0));
        let wait = (FIRST_RETRY * 2u32.pow((*tries).min(5))).min(LAST_RETRY);
        (*at, *tries) = (now + wait, *tries + 1);
        Some(wait)
    }

    /// `key` is here at last.
    pub fn here(&mut self, key: &str) {
        self.retry.remove(key);
    }

    /// Those whose key starts with `prefix` are asked for again.
    pub fn forget(&mut self, prefix: &str) {
        self.lasting.retain(|k| !k.starts_with(prefix));
        self.retry.retain(|k, _| !k.starts_with(prefix));
    }

    pub fn clear(&mut self) {
        self.lasting.clear();
        self.retry.clear();
    }
}

struct Job {
    epoch: u64,
    api: Api,
    wanted: Wanted,
    key: String,
}

/// Why a picture isn't here.
pub struct Failed {
    pub why: String,
    /// Asking again would give the same.
    pub lasting: bool,
}

/// A picture done, well or not.
pub struct Done {
    pub epoch: u64,
    /// Where the app keeps it in memory.
    pub key: String,
    pub result: Result<Decoded, Failed>,
}

/// Threads that fetch and decode the pictures, the newest asked first:
/// the ones just come on screen. The pictures done wait together until
/// the UI thread takes them, so that it redraws once for all of them.
pub struct Workers {
    cache: CacheStorage,
    jobs: Mutex<Vec<Job>>,
    ready: Condvar,
    done: Mutex<Vec<Done>>,
    /// Tells the UI thread pictures are done; called when the first of a
    /// batch is.
    wake: Box<dyn Fn() + Send + Sync>,
}

impl Workers {
    pub fn start(n: usize, cache: CacheStorage, wake: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        let w = Arc::new(Self { cache, jobs: Mutex::default(), ready: Condvar::new(), done: Mutex::default(), wake: Box::new(wake) });
        for _ in 0..n {
            let w = w.clone();
            let _ = std::thread::Builder::new().name("pictures".into()).spawn(move || w.work());
        }
        w
    }

    /// Fetch and decode `wanted`, kept under `key`. Returns the key of the
    /// oldest job dropped to make room, if one was.
    pub fn ask(&self, epoch: u64, api: Api, wanted: Wanted, key: String) -> Option<String> {
        let mut jobs = self.jobs.lock().unwrap();
        let dropped = (jobs.len() >= QUEUED).then(|| jobs.remove(0).key);
        jobs.push(Job { epoch, api, wanted, key });
        self.ready.notify_one();
        dropped
    }

    /// The pictures done since the last call.
    pub fn take_done(&self) -> Vec<Done> {
        std::mem::take(&mut *self.done.lock().unwrap())
    }

    fn work(&self) {
        loop {
            let job = {
                let mut jobs = self.jobs.lock().unwrap();
                loop {
                    match jobs.pop() {
                        Some(j) => break j,
                        None => jobs = self.ready.wait(jobs).unwrap(),
                    }
                }
            };
            let result = match job.wanted.get(&job.api, &self.cache) {
                Ok(Ok(d)) => Ok(d),
                Ok(Err(why)) => Err(Failed { why, lasting: true }),
                Err(e) => Err(Failed { why: e.to_string(), lasting: lasting(&e) }),
            };
            let first = {
                let mut done = self.done.lock().unwrap();
                done.push(Done { epoch: job.epoch, key: job.key, result });
                done.len() == 1
            };
            if first {
                (self.wake)();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const POSTER: (u32, u32) = (232, 348);

    #[test]
    fn posters_fill_their_frame_and_damaged_ones_are_refused() {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(300, 100, image::Rgb([9, 8, 7])).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let p = decode_picture(png.get_ref(), POSTER).unwrap();
        assert_eq!((p.width(), p.height()), POSTER);
        let mut thin = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(1, 8000).write_to(&mut thin, image::ImageFormat::Png).unwrap();
        assert_eq!(decode_picture(thin.get_ref(), POSTER).unwrap().height(), POSTER.1);
        assert!(decode_picture(b"not a picture", POSTER).is_err());
    }

    #[test]
    fn a_picture_is_kept_by_its_tag_and_size() {
        let w = |tag: Option<&str>, size| Wanted { pic: Pic::Primary, id: "0123456789abcdef0123456789abcdef".into(), tag: tag.map(String::from), size };
        let a = w(Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"), POSTER).disk_key().unwrap();
        assert!(a.len() <= 80, "{a}");
        assert_ne!(Some(a.clone()), w(Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"), POSTER).disk_key(), "a new picture, a new key");
        assert_ne!(Some(a), w(Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"), (464, 696)).disk_key(), "another size, another key");
        assert_eq!(w(None, POSTER).disk_key(), None, "without a tag it isn't kept");
    }

    #[test]
    fn only_a_missing_picture_is_never_asked_again() {
        assert!(lasting(&Error::Status(404)));
        assert!(!lasting(&Error::Status(503)));
        assert!(!lasting(&Error::Status(429)));
        assert!(!lasting(&Error::Network("timed out".into())));
    }

    #[test]
    fn a_failed_picture_is_asked_again_later_and_later() {
        let mut f = Failures::default();
        let t = Instant::now();
        assert_eq!(f.failed("a".into(), false, t), Some(FIRST_RETRY));
        assert!(f.waiting("a", t));
        assert!(!f.waiting("a", t + FIRST_RETRY));
        assert_eq!(f.failed("a".into(), false, t), Some(FIRST_RETRY * 2));
        for _ in 0..10 {
            f.failed("a".into(), false, t);
        }
        assert_eq!(f.failed("a".into(), false, t), Some(LAST_RETRY));
        f.here("a");
        assert!(!f.waiting("a", t));
        assert_eq!(f.failed("b".into(), true, t), None);
        assert!(f.waiting("b", t + LAST_RETRY * 10));
        f.clear();
        assert!(!f.waiting("b", t));
    }

    #[test]
    fn a_backdrop_is_shaded_on_the_left_and_kept_on_the_right() {
        let mut p = SharedPixelBuffer::<Rgb8Pixel>::new(100, 100);
        p.make_mut_slice().fill(Rgb8Pixel { r: 200, g: 200, b: 200 });
        shade_backdrop(&mut p);
        let px = |x: usize, y: usize| p.as_slice()[y * 100 + x];
        assert!(px(0, 50).r < 30, "dark on the left");
        assert_eq!(px(99, 30).r, 200, "untouched on the right, mid-height");
    }
}

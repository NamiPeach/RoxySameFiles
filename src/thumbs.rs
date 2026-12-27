//! Маленькі картинки для списку. Читаються окремим потоком, щоб вікно не гальмувало.
use eframe::egui::{self, ColorImage, TextureHandle};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc;

pub const SIDE: u32 = 88;
/// `None` у другому полі: запит застарів, про нього треба забути.
type Done = (u32, Option<Option<ColorImage>>);
const QUEUE: usize = 40;

pub struct Thumbs {
    ask: mpsc::Sender<(u32, PathBuf)>,
    got: mpsc::Receiver<Done>,
    ready: HashMap<u32, Option<TextureHandle>>,
}

impl Thumbs {
    pub fn new(ctx: &egui::Context) -> Self {
        let (ask, todo) = mpsc::channel::<(u32, PathBuf)>();
        let (out, got) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut wait: Vec<(u32, PathBuf)> = vec![];
            loop {
                if wait.is_empty() {
                    let Ok(j) = todo.recv() else { return };
                    wait.push(j);
                }
                wait.extend(todo.try_iter());
                // Під час швидкого гортання найдавніші запити вже не потрібні.
                let old = wait.len().saturating_sub(QUEUE);
                for (id, _) in wait.drain(..old) {
                    let _ = out.send((id, None));
                }
                let (id, path) = wait.pop().unwrap();
                if out.send((id, Some(load(&path)))).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        Thumbs { ask, got, ready: HashMap::new() }
    }
    pub fn clear(&mut self, ctx: &egui::Context) {
        *self = Thumbs::new(ctx);
    }
    pub fn get(&mut self, ctx: &egui::Context, id: u32, path: impl FnOnce() -> PathBuf) -> Option<TextureHandle> {
        while let Ok((id, img)) = self.got.try_recv() {
            match img {
                Some(i) => self.ready.insert(id, i.map(|i| ctx.load_texture(format!("t{id}"), i, Default::default()))),
                None => self.ready.remove(&id),
            };
        }
        if let Some(t) = self.ready.get(&id) {
            return t.clone();
        }
        self.ready.insert(id, None);
        let _ = self.ask.send((id, path()));
        None
    }
}

fn load(path: &std::path::Path) -> Option<ColorImage> {
    let size = std::fs::metadata(path).ok()?.len();
    if size > 60 << 20 {
        return None;
    }
    let mut r = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let mut l = image::Limits::default();
    l.max_alloc = Some(400 << 20);
    r.limits(l);
    // Зламана картинка не має зупиняти решту.
    let img = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| r.decode().ok())).ok()??;
    let t = img.resize_to_fill(SIDE, SIDE, image::imageops::FilterType::Triangle).to_rgba8();
    Some(ColorImage::from_rgba_unmultiplied([SIDE as usize, SIDE as usize], &t))
}

//! Вікно програми.
use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Galley, Layout, Margin, Rect, RichText, ScrollArea, Sense, Stroke, Ui};
use same::folders::{self, Folders};
use same::remove::{self, Target};
use same::scan::{self, distinct, Group, Msg, Options, Progress, Tree, NONE};
use same::sys;
use same::tidy::{self, Job, Plan};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{mpsc::Receiver, Arc};

use crate::style::{look, Look, STRONG};
use crate::thumbs::Thumbs;

const SIZES: [(&str, u64); 4] = [("Будь-який розмір", 0), ("Від 1 МБ", 1 << 20), ("Від 10 МБ", 10 << 20), ("Від 100 МБ", 100 << 20)];
const KINDS: [&str; 7] = ["Усі файли", "Фото й картинки", "Відео", "Музика й звуки", "Документи", "Архіви й установники", "Інше"];
const ENDS: [&[&str]; 5] = [
    &["jpg", "jpeg", "jfif", "png", "gif", "webp", "bmp", "heic", "heif", "avif", "tif", "tiff", "raw", "dng", "cr2", "nef", "arw", "svg", "psd", "kra", "ico"],
    &["mp4", "mkv", "avi", "mov", "wmv", "webm", "m4v", "flv", "mts", "m2ts", "mpg", "mpeg", "3gp"],
    &["mp3", "flac", "wav", "ogg", "opus", "m4a", "aac", "wma", "aiff", "mid"],
    &["pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "txt", "rtf", "md", "csv", "epub", "djvu", "fb2", "wps", "one"],
    &["zip", "rar", "7z", "tar", "gz", "xz", "bz2", "zst", "iso", "img", "exe", "msi", "msix", "cab", "apk"],
];
const PICTURES: [&str; 7] = ["jpg", "jpeg", "jfif", "png", "gif", "webp", "bmp"];
const ROW: f32 = 58.0;
const HEAD: f32 = 34.0;
/// Більше карток за раз ніхто не гортає, а вікно вони гальмують.
const CARDS: usize = 300;

#[derive(PartialEq, Clone, Copy)]
enum Tab { Files, Folders }
#[derive(PartialEq, Clone, Copy)]
enum Row { Head(&'static str, usize), File(usize), Twins(usize), Pair(usize) }

pub struct App {
    disks: Vec<(sys::Disk, bool)>,
    places: Vec<PathBuf>,
    min: usize,
    programs: bool,
    kind: usize,
    query: String,
    tab: Tab,
    run: Option<(Arc<Progress>, Receiver<Msg>)>,
    last: Option<Arc<Progress>>,
    tree: Option<Arc<Tree>>,
    groups: Vec<Group>,
    folders: Option<Folders>,
    rows: Vec<(f32, Row)>,
    folder_rows: Vec<(f32, Row)>,
    file: Option<Row>,
    folder: Option<Row>,
    stale: bool,
    visited: bool,
    sorted: f64,
    thumbs: Thumbs,
    /// Шукали лише теки.
    only: bool,
    /// Чекаємо на «Так» або «Ні».
    ask: Option<Target>,
    /// Лишаємо одну копію: ось цю (номер файла або теки).
    one: Option<u32>,
    work: Option<Work>,
    tidy: Option<Tidy>,
    recount: Option<Receiver<Folders>>,
    /// Повідомлення внизу; true - щось не вийшло.
    note: Option<(String, bool)>,
}

/// Видалення, що триває.
struct Work {
    rx: Receiver<Option<Result<u64, String>>>,
    stop: Arc<AtomicBool>,
    total: usize,
    ok: usize,
    bad: usize,
    size: u64,
    err: Option<String>,
    /// Назва, якщо видаляли щось одне.
    name: Option<String>,
    folders: bool,
}

/// Вікно «Прибрати повтори».
struct Tidy { mains: Vec<(PathBuf, u64)>, main: Option<PathBuf>, plan: Option<Plan> }

/// Що натиснули праворуч.
enum Act { Ask(Target), No, Go(Vec<Job>), Keep(u32) }

/// Чи можна видалити те, що на картці.
struct Del<'a> { what: Target, keep: Vec<u32>, size: u64, no: Option<&'a str>, warn: Option<&'a str>, mark: Option<bool> }

pub fn size(n: u64) -> String {
    let (mut v, mut u) = (n as f64, 0);
    while v >= 1023.5 && u < 4 {
        v /= 1024.0;
        u += 1;
    }
    let s = if u > 0 && v < 9.95 { format!("{v:.1}").replace('.', ",") } else { format!("{v:.0}") };
    format!("{s} {}", ["Б", "КБ", "МБ", "ГБ", "ТБ"][u])
}
pub fn number(n: u64) -> String {
    let s = n.to_string();
    let mut o = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            o.push('\u{a0}');
        }
        o.push(c);
    }
    o
}
pub fn word<'a>(n: u64, one: &'a str, few: &'a str, many: &'a str) -> &'a str {
    match (n % 10, n % 100) {
        (_, 11..=14) => many,
        (1, _) => one,
        (2..=4, _) => few,
        _ => many,
    }
}
fn files(n: u64) -> String {
    format!("{} {}", number(n), word(n, "файл", "файли", "файлів"))
}
fn end(name: &str) -> String {
    name.rsplit_once('.').map_or(String::new(), |x| x.1.to_lowercase())
}
fn kind(name: &str) -> usize {
    let e = end(name);
    ENDS.iter().position(|l| l.contains(&e.as_str())).map_or(6, |i| i + 1)
}
fn strong(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(STRONG.into()))
}
/// Один рядок, що закінчується трьома крапками, якщо не влазить.
fn line(ui: &Ui, text: &str, font: FontId, color: Color32, width: f32) -> Arc<Galley> {
    let mut j = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    j.wrap = egui::text::TextWrapping::truncate_at_width(width.max(10.0));
    ui.fonts_mut(|f| f.layout_job(j))
}
fn dir_name(t: &Tree, d: u32) -> String {
    t.dirs[d as usize].name.to_string_lossy().into_owned()
}
fn item_name(t: &Tree, i: u32) -> String {
    t.items[i as usize].name.to_string_lossy().into_owned()
}
fn names(t: &Tree, dirs: &[u32]) -> String {
    let mut out: Vec<String> = vec![];
    for &d in dirs {
        let n = dir_name(t, d);
        if !out.iter().any(|o| o.to_lowercase() == n.to_lowercase()) {
            out.push(n);
        }
    }
    match out.len() {
        1 => out.remove(0),
        2 => format!("{} і {}", out[0], out[1]),
        n => format!("{}, {} і ще {}", out[0], out[1], n - 2),
    }
}

impl App {
    pub fn new(ctx: &egui::Context) -> Self {
        // Теки можна передати й у рядку запуску: перетягнути їх на значок програми.
        let places: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).filter(|p| p.is_dir()).collect();
        let tick = places.is_empty();
        App {
            disks: sys::disks().into_iter().map(|d| (d, tick)).collect(),
            places, min: 0, programs: false, kind: 0, query: String::new(), tab: Tab::Files, run: None, last: None, tree: None, groups: vec![], folders: None,
            rows: vec![], folder_rows: vec![], file: None, folder: None, stale: false, visited: false, sorted: 0.0, thumbs: Thumbs::new(ctx),
            only: false, ask: None, one: None, work: None, tidy: None, recount: None, note: None,
        }
    }

    fn roots(&self) -> Vec<PathBuf> {
        self.disks.iter().filter(|d| d.1).map(|d| d.0.root.clone()).chain(self.places.iter().cloned()).collect()
    }

    fn search(&mut self, ctx: &egui::Context, only: bool) {
        let opt = Options { roots: self.roots(), min: SIZES[self.min].1, programs: self.programs, folders: only };
        (self.only, self.ask, self.one, self.recount, self.note) = (only, None, None, None, None);
        self.tab = if only { Tab::Folders } else { Tab::Files };
        (self.groups, self.folders, self.tree, self.rows, self.folder_rows, self.file, self.folder) = (vec![], None, None, vec![], vec![], None, None);
        self.thumbs.clear(ctx);
        self.visited = self.tab == Tab::Folders;
        let c = ctx.clone();
        let (p, rx) = scan::start(opt, move || c.request_repaint_after(std::time::Duration::from_millis(60)));
        self.last = Some(p.clone());
        self.run = Some((p, rx));
    }

    fn news(&mut self, ctx: &egui::Context) {
        let Some((_, rx)) = &self.run else { return };
        let mut over = false;
        for m in rx.try_iter().take(5000) {
            match m {
                Msg::Tree(t) => self.tree = Some(t),
                Msg::Group(g) => self.groups.push(g),
                Msg::Folders(f) => self.folders = Some(f),
                Msg::Done => over = true,
            }
            self.stale = true;
        }
        if over {
            self.run = None;
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
        }
    }

    fn act(&mut self, ctx: &egui::Context, act: Act) {
        match act {
            Act::Ask(t) => (self.ask, self.one, self.note) = (Some(t), None, None),
            Act::Keep(i) => (self.ask, self.one, self.note) = (None, Some(i), None),
            Act::No => (self.ask, self.one) = (None, None),
            Act::Go(jobs) => self.go(ctx, jobs),
        }
    }

    /// Видалення йде окремим потоком: перед кожним кроком копії перевіряються ще раз.
    fn go(&mut self, ctx: &egui::Context, jobs: Vec<Job>) {
        (self.ask, self.one, self.note) = (None, None, None);
        let t = self.tree.clone().unwrap();
        let name = (jobs.len() == 1).then(|| match jobs[0].what { Target::File(i) => item_name(&t, i), Target::Dir(d) => dir_name(&t, d) });
        let folders = jobs.iter().any(|j| matches!(j.what, Target::Dir(_)));
        let (tx, rx) = std::sync::mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        self.work = Some(Work { rx, stop: stop.clone(), total: jobs.len(), ok: 0, bad: 0, size: 0, err: None, name, folders });
        let c = ctx.clone();
        std::thread::spawn(move || {
            for j in jobs {
                if stop.load(Relaxed) {
                    break;
                }
                let r = remove::remove(&t, j.what, &j.keep);
                // Відмова у вікні Windows зупиняє все, а не один файл.
                let halt = r.as_ref().is_err_and(|e| e == sys::STOPPED);
                let _ = tx.send(Some(r.map(|_| j.size)));
                c.request_repaint_after(std::time::Duration::from_millis(80));
                if halt {
                    break;
                }
            }
            let _ = tx.send(None);
            c.request_repaint();
        });
    }

    fn after_remove(&mut self, ctx: &egui::Context) {
        let mut over = false;
        if let Some(w) = &mut self.work {
            for m in w.rx.try_iter() {
                match m {
                    Some(Ok(z)) => (w.ok, w.size) = (w.ok + 1, w.size + z),
                    Some(Err(e)) => {
                        w.bad += 1;
                        w.err.get_or_insert(e);
                    }
                    None => over = true,
                }
            }
        }
        if over {
            let w = self.work.take().unwrap();
            let t = self.tree.clone().unwrap();
            let mut text = match (&w.name, w.ok) {
                (_, 0) => w.err.clone().unwrap_or_else(|| "Зупинено, нічого не видалено.".into()),
                (Some(n), _) => format!("«{n}» тепер у Кошику. Повернути можна звідти."),
                _ => format!("У Кошику {}, {}. Місце звільниться, коли очистиш Кошик.", if w.folders { count_dirs(w.ok as u64) } else { files(w.ok as u64) }, size(w.size)),
            };
            if w.ok > 0 && w.bad > 0 {
                text += &format!(" Не чіпав {}: {}", number(w.bad as u64), w.err.unwrap_or_default());
            }
            self.note = Some((text, w.ok == 0));
            if w.ok > 0 {
                for g in &mut self.groups {
                    if g.items.iter().any(|&i| !t.live(i)) {
                        g.items.retain(|&i| t.live(i));
                        g.extra = g.size * (distinct(&t, &g.items) as u64).saturating_sub(1);
                    }
                }
                let (tx, rx) = std::sync::mpsc::channel();
                let (min, c) = (SIZES[self.min].1, ctx.clone());
                std::thread::spawn(move || {
                    let _ = tx.send(folders::find(&t, min));
                    c.request_repaint();
                });
                self.recount = Some(rx);
                self.stale = true;
            }
        }
        if let Some(f) = self.recount.as_ref().and_then(|r| r.try_recv().ok()) {
            (self.folders, self.recount, self.stale) = (Some(f), None, true);
        }
    }

    fn open_tidy(&mut self) {
        let Some(t) = &self.tree else { return };
        let mains = if self.tab == Tab::Files {
            tidy::mains(t, self.shown_groups().map(|g| (g.items.iter().map(|&i| t.items[i as usize].dir).collect(), g.size)))
        } else {
            tidy::mains(t, self.shown_twins().map(|x| (x.dirs.clone(), x.size)))
        };
        self.tidy = Some(Tidy { mains, main: None, plan: None });
    }
    /// Прибираємо лише те, що зараз видно в списку.
    fn shown_groups(&self) -> impl Iterator<Item = &Group> {
        self.rows.iter().filter_map(|r| if let Row::File(g) = r.1 { Some(&self.groups[g]) } else { None })
    }
    fn shown_twins(&self) -> impl Iterator<Item = &folders::Twins> {
        self.folder_rows.iter().filter_map(|r| if let (Row::Twins(i), Some(f)) = (r.1, &self.folders) { f.twins.get(i) } else { None })
    }

    fn tidy_window(&mut self, ctx: &egui::Context) {
        let Some(mut w) = self.tidy.take() else { return };
        let dirs = self.tab == Tab::Folders;
        let (mut close, mut go) = (false, false);
        let r = egui::Modal::new(egui::Id::unique("tidy")).frame(Frame::popup(&ctx.global_style()).inner_margin(Margin::same(20))).show(ctx, |ui| {
            let l = look(ui);
            ui.set_width(560.0_f32.min(ctx.content_rect().width() - 60.0));
            ui.label(RichText::new("Прибрати повтори").size(20.0));
            let what = if dirs { "такі самі теки з інших місць підуть" } else { "такі самі файли з інших місць підуть" };
            ui.add(egui::Label::new(format!("Вибери головну теку. Усе в ній лишиться, а {what} в Кошик.")).wrap());
            let was = w.main.clone();
            for (p, _) in &w.mains {
                ui.radio_value(&mut w.main, Some(p.clone()), p.display().to_string());
            }
            if let Some(p) = w.main.as_ref().filter(|m| !w.mains.iter().any(|x| &x.0 == *m)).cloned() {
                ui.radio_value(&mut w.main, Some(p.clone()), p.display().to_string());
            }
            #[cfg(windows)]
            if ui.button("Інша тека…").clicked() {
                if let Some(p) = rfd::FileDialog::new().set_title("Головна тека: копії в ній лишаться").pick_folder() {
                    w.main = Some(p);
                }
            }
            if w.main != was {
                let t = self.tree.as_ref().unwrap();
                w.plan = w.main.as_ref().map(|m| match &self.folders {
                    Some(f) if dirs => tidy::dirs(t, &f.kids, self.shown_twins(), m),
                    _ => tidy::files(t, self.shown_groups(), m),
                });
            }
            ui.separator();
            let n = w.plan.as_ref().map_or(0, |p| p.jobs.len());
            match &w.plan {
                None => { ui.label(RichText::new("Поки нічого не вибрано.").color(l.weak)); }
                Some(p) => {
                    ui.label(if n == 0 { "Поза цією текою таких самих копій немає.".to_owned() } else { format!("У Кошик: {}, {}.", if dirs { count_dirs(n as u64) } else { files(n as u64) }, size(p.size)) });
                    let mut left = vec!["Повтори, яких немає в головній теці, лишаться як є.".to_owned()];
                    if p.programs > 0 { left.push(format!("Програми гуртом не чіпаю: {}.", number(p.programs as u64))); }
                    if p.no_bin > 0 { left.push(format!("Лежать на флешці, де немає Кошика, тому лишаться: {}.", number(p.no_bin as u64))); }
                    if !self.query.trim().is_empty() || (!dirs && self.kind > 0) { left.push("Враховано лише те, що зараз у списку: діє пошук або вид файлів.".to_owned()); }
                    for t in left {
                        ui.add(egui::Label::new(RichText::new(t).size(13.0).color(l.weak)).wrap());
                    }
                }
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                go = danger(ui, n > 0, "Так, прибрати").clicked();
                close = ui.button("Скасувати").clicked();
            });
        });
        if go {
            let jobs = w.plan.take().unwrap().jobs;
            self.go(ctx, jobs);
        } else if !close && !r.should_close() {
            self.tidy = Some(w);
        }
    }

    /// Складає списки ліворуч: за розміром, із фільтром і пошуком.
    fn sort(&mut self) {
        // Якщо вибране зникло, лишаємося на тому самому місці списку.
        let place = |rows: &[(f32, Row)], x: Option<Row>| rows.iter().position(|r| Some(r.1) == x).unwrap_or(0);
        let (at_file, at_folder) = (place(&self.rows, self.file), place(&self.folder_rows, self.folder));
        let Some(t) = &self.tree else { return };
        let q = self.query.trim().to_lowercase();
        let hit = |p: PathBuf| q.is_empty() || p.to_string_lossy().to_lowercase().contains(&q);
        let mut order: Vec<usize> = (0..self.groups.len())
            .filter(|&g| {
                let l = &self.groups[g].items;
                l.len() > 1 && (self.kind == 0 || kind(&item_name(t, l[0])) == self.kind) && (q.is_empty() || l.iter().any(|&i| hit(t.path(i))))
            })
            .collect();
        order.sort_by_key(|&g| (std::cmp::Reverse(self.groups[g].extra), self.groups[g].items[0]));
        self.rows = order.iter().enumerate().map(|(n, &g)| (n as f32 * ROW, Row::File(g))).collect();
        if !self.rows.iter().any(|r| Some(r.1) == self.file) {
            self.file = self.rows.get(at_file.min(self.rows.len().max(1) - 1)).map(|r| r.1);
        }
        self.folder_rows.clear();
        if let Some(f) = &self.folders {
            let tw: Vec<Row> = f.twins.iter().enumerate().filter(|(_, x)| x.dirs.iter().any(|&d| hit(t.dir_path(d)))).map(|x| Row::Twins(x.0)).collect();
            let pr: Vec<Row> = f.pairs.iter().enumerate().filter(|(_, x)| hit(t.dir_path(x.a)) || hit(t.dir_path(x.b))).map(|x| Row::Pair(x.0)).collect();
            let mut y = 0.0;
            for (title, list) in [("Повністю однакові", tw), ("Частково однакові", pr)] {
                if list.is_empty() {
                    continue;
                }
                for r in std::iter::once(Row::Head(title, list.len())).chain(list) {
                    self.folder_rows.push((y, r));
                    y += if matches!(r, Row::Head(..)) { HEAD } else { ROW };
                }
            }
        }
        if !self.folder_rows.iter().any(|r| Some(r.1) == self.folder) {
            let from = at_folder.min(self.folder_rows.len().max(1) - 1);
            let real = |r: &&(f32, Row)| !matches!(r.1, Row::Head(..));
            self.folder = self.folder_rows[from.min(self.folder_rows.len())..].iter().find(real).or(self.folder_rows.iter().rev().find(real)).map(|r| r.1);
        }
    }

    fn top(&mut self, ui: &mut Ui) {
        let l = look(ui);
        let busy = self.run.is_some();
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let b = |t: &str, fill, text| egui::Button::new(RichText::new(t).color(text)).fill(fill).min_size(vec2(120.0, 32.0));
                if busy {
                    let stopping = self.run.as_ref().is_some_and(|r| r.0.stop.load(Relaxed));
                    if ui.add_enabled(!stopping, b("Зупинити", l.card, ui.visuals().text_color())).clicked() {
                        self.run.as_ref().unwrap().0.stop.store(true, Relaxed);
                    }
                } else {
                    let ok = !self.roots().is_empty();
                    let first = "Спершу вибери диск або теку";
                    let r = ui.add_enabled(ok, b("Шукати файли", l.accent, l.on_accent).stroke(Stroke::NONE)).on_hover_text("Однакові файли, а наприкінці й однакові теки").on_disabled_hover_text(first);
                    if r.clicked() {
                        self.search(ui.ctx(), false);
                    }
                    let r = ui.add_enabled(ok, b("Шукати теки", l.card, ui.visuals().text_color())).on_hover_text("Лише теки: повністю однакові й ті, що трохи відрізняються").on_disabled_hover_text(first);
                    if r.clicked() {
                        self.search(ui.ctx(), true);
                    }
                }
                ui.add_enabled_ui(!busy, |ui| {
                    ui.with_layout(Layout::left_to_right(Align::Center).with_main_wrap(true), |ui| {
                        for (d, on) in &mut self.disks {
                            ui.checkbox(on, &d.label);
                            ui.label(RichText::new(size(d.used)).size(13.0).color(l.weak)).on_hover_text("Скільки на диску зайнято");
                            ui.add_space(8.0);
                        }
                        let mut drop = None;
                        for (i, p) in self.places.iter().enumerate() {
                            if ui.button(format!("{}  ×", p.display())).on_hover_text("Натисни, щоб прибрати зі списку пошуку").clicked() {
                                drop = Some(i);
                            }
                        }
                        if let Some(i) = drop {
                            self.places.remove(i);
                        }
                        #[cfg(windows)]
                        if ui.button("Вибрати теку…").clicked() {
                            if let Some(p) = rfd::FileDialog::new().set_title("Де шукати однакові файли й теки").pick_folder() {
                                // Вибрали теку, отже цікавить саме вона, а не цілі диски.
                                if self.places.is_empty() {
                                    self.disks.iter_mut().for_each(|d| d.1 = false);
                                }
                                if !self.places.contains(&p) {
                                    self.places.push(p);
                                }
                            }
                        }
                    });
                });
            });
        });
        ui.add_enabled_ui(!busy, |ui| {
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("least").selected_text(SIZES[self.min].0).width(136.0).show_ui(ui, |ui| {
                    for (i, s) in SIZES.iter().enumerate() {
                        ui.selectable_value(&mut self.min, i, s.0);
                    }
                });
                ui.add_space(8.0);
                ui.checkbox(&mut self.programs, "Також у програмах та іграх").on_hover_text("Program Files, AppData, ігри Steam та інших крамниць. Однакові файли там потрібні самим програмам, тому зазвичай їх краще не чіпати. Теку Windows програма не переглядає ніколи.");
            });
        });
    }

    fn bottom(&mut self, ui: &mut Ui) {
        let l = look(ui);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new("Видалене потрапляє в Кошик.").size(13.0).color(l.weak));
            if let Some(w) = &self.work {
                if w.total > 1 && ui.add_enabled(!w.stop.load(Relaxed), egui::Button::new("Зупинити")).clicked() {
                    w.stop.store(true, Relaxed);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    if w.total > 1 {
                        ui.add(egui::ProgressBar::new((w.ok + w.bad) as f32 / w.total as f32).desired_width(120.0).desired_height(6.0).fill(l.accent));
                    }
                    ui.label(if w.total > 1 { format!("Прибираю: {} із {}", number((w.ok + w.bad) as u64), number(w.total as u64)) } else { "Перевіряю копії й видаляю…".to_owned() });
                });
                return;
            }
            if let Some((text, bad)) = &self.note {
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let color = if *bad { red(ui) } else { ui.visuals().text_color() };
                    ui.add(egui::Label::new(RichText::new(text).color(color)).truncate()).on_hover_text(text);
                });
                return;
            }
            let Some(p) = &self.last else { return };
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let place = || p.place.lock().map(|s| s.clone()).unwrap_or_default();
                let seen = p.seen.load(Relaxed);
                if self.run.is_some() {
                    let text = if p.stop.load(Relaxed) {
                        "Зупиняю…".to_owned()
                    } else {
                        match p.stage.load(Relaxed) {
                            0 => format!("Переглядаю теки: {}. {}", files(seen), place()),
                            1 => {
                                let (d, a) = (p.done.load(Relaxed), p.total.load(Relaxed).max(1));
                                ui.add(egui::ProgressBar::new((d as f64 / a as f64) as f32).desired_width(120.0).desired_height(6.0).fill(l.accent));
                                format!("Порівнюю вміст: {} із {}. {}", size(d.min(a)), size(a), place())
                            }
                            _ => "Порівнюю теки…".to_owned(),
                        }
                    };
                    ui.add(egui::Label::new(text).truncate());
                    return;
                }
                let mut s = if p.stop.load(Relaxed) { "Зупинено, показано лише знайдене до того. ".to_owned() } else { String::new() };
                s += &format!("Переглянуто {}", files(seen));
                ui.label(s);
                let bad = p.unread.load(Relaxed);
                if bad > 0 {
                    ui.label(RichText::new(format!("Пропущено {}", number(bad))).color(l.weak)).on_hover_text(format!("Не вдалося прочитати: {}. Це системні теки, теки інших користувачів або файли, зайняті програмами.", number(bad)));
                }
                let cloud = p.cloud.load(Relaxed);
                if cloud > 0 {
                    ui.label(RichText::new(format!("У хмарі {}", number(cloud))).color(l.weak)).on_hover_text(format!("Лежать лише в хмарі: {}, {}. Щоб їх порівняти, довелося б завантажити.", files(cloud), size(p.cloud_bytes.load(Relaxed))));
                }
            });
        });
    }

    fn message(&self, ui: &mut Ui, title: &str, text: &str) {
        let (r, l) = (ui.max_rect(), look(ui));
        ui.painter().text(r.center() - vec2(0.0, 32.0), Align2::CENTER_BOTTOM, title, FontId::proportional(24.0), ui.visuals().text_color());
        let g = ui.painter().layout(text.to_owned(), FontId::proportional(14.0), l.weak, r.width() - 60.0);
        ui.painter().galley(pos2(r.center().x - g.size().x / 2.0, r.center().y - 20.0), g, l.weak);
    }

    fn tabs(&mut self, ui: &mut Ui) {
        let l = look(ui);
        ui.horizontal(|ui| {
            let count = |n: usize| number(n as u64);
            if self.only {
                ui.label(RichText::new(self.folders.as_ref().map_or("Однакові теки".to_owned(), |f| format!("Однакові теки  {}", count(f.twins.len() + f.pairs.len())))).font(strong(16.0)));
            }
            let folders = self.folders.as_ref().map(|f| f.twins.len() + f.pairs.len());
            if !self.only && ui.add(egui::Button::selectable(self.tab == Tab::Files, format!("Файли  {}", count(self.groups.iter().filter(|g| g.items.len() > 1).count())))).clicked() {
                self.tab = Tab::Files;
            }
            let mut t = RichText::new(folders.map_or("Теки".to_owned(), |n| format!("Теки  {}", count(n))));
            // Знайшлися однакові теки, а вкладку ще не відкривали: варто помітити.
            if self.tab == Tab::Files && !self.visited && self.folders.as_ref().is_some_and(|f| !f.twins.is_empty()) {
                let c = if ui.visuals().dark_mode { l.accent.lerp_to_gamma(Color32::WHITE, 0.55) } else { l.accent };
                t = t.font(strong(14.0)).color(c);
            }
            if !self.only {
                let r = ui.add_enabled(folders.is_some(), egui::Button::selectable(self.tab == Tab::Folders, t));
                let r = r.on_hover_text("Однакові теки разом з усім, що в них лежить").on_disabled_hover_text("Теки порівняються, коли закінчиться пошук");
                if r.clicked() {
                    self.tab = Tab::Folders;
                    self.visited = true;
                }
            }
            ui.add_space(8.0);
            let extra: u64 = match self.tab {
                Tab::Files => self.groups.iter().map(|g| g.extra).sum(),
                Tab::Folders => self.folders.as_ref().map_or(0, |f| f.twins.iter().map(|x| x.extra).sum()),
            };
            if extra > 0 {
                ui.label(format!("Повтори займають {}", size(extra)));
                let free = self.run.is_none() && self.work.is_none() && self.recount.is_none();
                if ui.add_enabled(free, egui::Button::new("Прибрати повтори…")).on_hover_text("Вибираєш головну теку, решта копій іде в Кошик").on_disabled_hover_text("Спершу дочекайся кінця").clicked() {
                    self.open_tidy();
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let e = egui::TextEdit::singleline(&mut self.query).hint_text("Пошук за назвою або текою").desired_width(212.0).margin(Margin::symmetric(10, 7));
                self.stale |= ui.add(e).changed();
                if self.tab == Tab::Files {
                    egui::ComboBox::from_id_salt("kind").selected_text(KINDS[self.kind]).width(170.0).show_ui(ui, |ui| {
                        for (i, k) in KINDS.iter().enumerate() {
                            self.stale |= ui.selectable_value(&mut self.kind, i, *k).changed();
                        }
                    });
                }
            });
        });
    }

    fn list(&mut self, ui: &mut Ui) {
        let l = look(ui);
        let t = self.tree.clone().unwrap();
        let rows = if self.tab == Tab::Files { &self.rows } else { &self.folder_rows };
        let height = |r: &Row| if matches!(r, Row::Head(..)) { HEAD } else { ROW };
        let full = rows.last().map_or(0.0, |r| r.0 + height(&r.1));
        let mut pick = None;
        let chosen = if self.tab == Tab::Files { self.file } else { self.folder };
        ScrollArea::vertical().id_salt(self.tab == Tab::Files).auto_shrink(false).show_viewport(ui, |ui, view| {
            ui.set_height(full);
            let (o, w) = (ui.max_rect().min, ui.available_width() - 10.0);
            let from = rows.partition_point(|r| r.0 + height(&r.1) < view.min.y);
            for (y, r) in rows[from..].iter().take_while(|r| r.0 < view.max.y) {
                let rect = Rect::from_min_size(o + vec2(0.0, *y), vec2(w, height(r) - 2.0));
                let text = ui.visuals().text_color();
                let (title, sub, right, thumb) = match *r {
                    Row::Head(title, n) => {
                        let g = line(ui, &format!("{title}  {}", number(n as u64)), strong(14.0), text, w);
                        ui.painter().galley(pos2(rect.min.x + 2.0, rect.max.y - g.size().y - 5.0), g, text);
                        continue;
                    }
                    Row::File(g) => {
                        let g = &self.groups[g];
                        let n = g.items.len() as u64;
                        (item_name(&t, g.items[0]), format!("{} {} по {}", number(n), word(n, "копія", "копії", "копій"), size(g.size)), size(g.extra), Some(g.items[0]))
                    }
                    Row::Twins(i) => {
                        let x = &self.folders.as_ref().unwrap().twins[i];
                        let n = x.dirs.len() as u64;
                        (names(&t, &x.dirs), format!("{} {}, у кожній {}", number(n), word(n, "тека", "теки", "тек"), files(x.files as u64)), size(x.extra), None)
                    }
                    Row::Pair(i) => {
                        let x = &self.folders.as_ref().unwrap().pairs[i];
                        let n = x.files as u64;
                        let more = (x.only[0].len() + x.only[1].len()) as u64;
                        let rest = if more > 0 { format!(", {} {}", number(more), word(more, "відрізняється", "відрізняються", "відрізняються")) } else { String::new() };
                        (names(&t, &[x.a, x.b]), format!("{} {}{rest}", files(n), word(n, "спільний", "спільні", "спільних")), size(x.size), None)
                    }
                };
                let resp = ui.interact(rect, ui.scope_id().with((*y as u32, self.tab == Tab::Files)), Sense::click());
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListBoxOption, true, chosen == Some(*r), format!("{title}, {sub}")));
                if resp.clicked() {
                    pick = Some(*r);
                }
                let p = ui.painter();
                if chosen == Some(*r) {
                    p.rect_filled(rect, CornerRadius::same(4), l.card);
                    p.rect_filled(Rect::from_min_size(rect.min + vec2(1.0, 19.0), vec2(3.0, 18.0)), CornerRadius::same(2), l.accent);
                } else if resp.hovered() {
                    p.rect_filled(rect, CornerRadius::same(4), l.hover);
                }
                if resp.has_focus() {
                    p.rect_stroke(rect, CornerRadius::same(4), Stroke::new(2.0, l.accent), egui::StrokeKind::Inside);
                }
                let mut x = rect.min.x + 14.0;
                if let Some(i) = thumb {
                    let tile = Rect::from_min_size(rect.min + vec2(12.0, 6.0), vec2(44.0, 44.0));
                    let e = end(&title);
                    let tex = if PICTURES.contains(&e.as_str()) { self.thumbs.get(ui.ctx(), i, || t.path(i)) } else { None };
                    match tex {
                        Some(tex) => {
                            ui.painter().image(tex.id(), tile, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                        }
                        None => {
                            ui.painter().rect_filled(tile, CornerRadius::same(4), if chosen == Some(*r) { l.panel } else { l.card });
                            let g = line(ui, &e.to_uppercase(), FontId::proportional(11.0), l.weak, 40.0);
                            ui.painter().galley(tile.center() - g.size() / 2.0, g, l.weak);
                        }
                    }
                    x += 54.0;
                }
                let g = line(ui, &right, FontId::proportional(14.0), text, 90.0);
                let edge = rect.max.x - 12.0 - g.size().x;
                ui.painter().galley(pos2(edge, rect.center().y - g.size().y / 2.0), g, text);
                let g = line(ui, &title, FontId::proportional(14.0), text, edge - x - 12.0);
                ui.painter().galley(pos2(x, rect.min.y + 9.0), g, text);
                let g = line(ui, &sub, FontId::proportional(12.0), l.weak, edge - x - 12.0);
                ui.painter().galley(pos2(x, rect.min.y + 31.0), g, l.weak);
            }
        });
        if pick.is_some() {
            (self.ask, self.one, self.note) = (None, None, None);
            if self.tab == Tab::Files { self.file = pick } else { self.folder = pick }
        }
    }

    /// Попередження для теки, в якій лежать програми. Шукаємо, лише коли вже питаємо про видалення.
    fn programs_in(&self, t: &Tree, f: &Folders, d: u32) -> Option<&'static str> {
        if self.ask != Some(Target::Dir(d)) { None } else { self.has_programs(t, f, d) }
    }
    fn has_programs(&self, t: &Tree, f: &Folders, d: u32) -> Option<&'static str> {
        let mut stack = vec![d];
        while let Some(x) = stack.pop() {
            if t.files_of(x).any(|i| remove::is_program(&item_name(t, i))) {
                return Some("У цій теці є файли програм. Якщо програма запускається звідси, вона перестане працювати.");
            }
            stack.extend(&f.kids[x as usize]);
        }
        None
    }

    fn details(&self, ui: &mut Ui) -> Option<Act> {
        let mut act = None;
        // Поки щось видаляється або перераховується, нових видалень не починаємо.
        let wait = if self.run.is_some() { Some("Спершу дочекайся кінця пошуку") } else if self.work.is_some() || self.recount.is_some() { Some("Хвилинку, ще триває попереднє") } else { None };
        let l = look(ui);
        let t = self.tree.as_ref().unwrap();
        let chosen = if self.tab == Tab::Files { self.file } else { self.folder };
        let title = |ui: &mut Ui, a: &str, b: String| {
            ui.add(egui::Label::new(RichText::new(a).size(20.0)).wrap());
            ui.add(egui::Label::new(RichText::new(b).color(l.weak)).wrap());
        };
        ScrollArea::vertical().id_salt(("info", format!("{:?}", chosen.map(|r| match r { Row::File(i) => (0, i), Row::Twins(i) => (1, i), Row::Pair(i) => (2, i), _ => (3, 0) })))).auto_shrink(false).show(ui, |ui| {
            match chosen {
                Some(Row::File(g)) => {
                    let g = &self.groups[g];
                    let n = g.items.len() as u64;
                    if g.items.len() < 2 {
                        return;
                    }
                    title(ui, &item_name(t, g.items[0]), format!("{} з однаковим вмістом, кожен {}. Повтори займають {}.", files(n), size(g.size), size(g.extra)));
                    let paths: Vec<PathBuf> = g.items.iter().map(|&i| t.path(i)).collect();
                    let rest = |keep: u32| g.items.iter().filter(|&&i| i != keep).map(|&i| Job { what: Target::File(i), keep: vec![keep], size: g.size }).collect();
                    let warn = g.items.iter().any(|&i| remove::is_program(&item_name(t, i))).then_some("Це файли програм. Без решти копій програма може не запуститися.");
                    act = keep_one(ui, self.one, wait, &g.items, &paths, warn, false, rest);
                    let time = |i: u32| t.items[i as usize].time;
                    for (k, &i) in g.items.iter().enumerate().take(CARDS) {
                        let (y, m, d) = sys::local_date(time(i));
                        let mut note = format!("змінено {d:02}.{m:02}.{y}");
                        if k == 0 && time(i) < time(g.items[1]) {
                            note += ", найдавніший";
                        }
                        if t.items[i as usize].link.load(Relaxed) != NONE && distinct(t, &g.items[..=k]) == distinct(t, &g.items[..k]) {
                            note += ". Є на диску ще й під іншим іменем, місця воно не займає";
                        }
                        let warn = remove::is_program(&item_name(t, i)).then_some("Це частина програми. Без неї програма може не запуститися.");
                        let del = Del { what: Target::File(i), keep: g.items.clone(), size: g.size, no: wait, warn, mark: self.one.map(|k| k == i) };
                        act = card(ui, &l, &item_name(t, i), Some(&t.dir_path(t.items[i as usize].dir).display().to_string()), &note, t.path(i), del, self.ask).or(act.take());
                    }
                    more(ui, &l, g.items.len());
                }
                Some(Row::Twins(i)) => {
                    let f = self.folders.as_ref().unwrap();
                    let x = &f.twins[i];
                    let n = x.dirs.len() as u64;
                    let mut about = format!("У кожній {}, разом {}. Повтори займають {}.", files(x.files as u64), size(x.size), size(x.extra));
                    if !x.same_names {
                        about += " Вміст той самий, але дещо всередині назване по-різному.";
                    }
                    title(ui, &format!("{} {}", number(n), word(n, "однакова тека", "однакові теки", "однакових тек")), about);
                    let paths: Vec<PathBuf> = x.dirs.iter().map(|&d| t.dir_path(d)).collect();
                    let rest = |keep: u32| x.dirs.iter().filter(|&&d| d != keep).map(|&d| Job { what: Target::Dir(d), keep: vec![keep], size: x.size }).collect();
                    let warn = if self.one.is_some() { self.has_programs(t, f, x.dirs[0]) } else { None };
                    act = keep_one(ui, self.one, wait, &x.dirs, &paths, warn, true, rest);
                    for &d in x.dirs.iter().take(CARDS) {
                        let p = t.dir_path(d);
                        let del = Del { what: Target::Dir(d), keep: x.dirs.iter().copied().filter(|&k| k != d).collect(), size: x.size, no: wait, warn: self.programs_in(t, f, d), mark: self.one.map(|k| k == d) };
                        act = card(ui, &l, &p.display().to_string(), None, "Усе, що тут є, лежить і в решті цих тек.", p.clone(), del, self.ask).or(act.take());
                    }
                    more(ui, &l, x.dirs.len());
                    ui.add_space(6.0);
                    egui::CollapsingHeader::new(format!("Що всередині: {}", files(x.files as u64))).id_salt(("in", i)).show(ui, |ui| inside(ui, &l, t, f, x.dirs[0], x.files as usize));
                }
                Some(Row::Pair(i)) => {
                    let f = self.folders.as_ref().unwrap();
                    let x = &f.pairs[i];
                    title(ui, "Дві теки, однакові частково", format!("Спільне: {}, {}. Нижче видно, чим вони відрізняються.", files(x.files as u64), size(x.size)));
                    for (k, d) in [x.a, x.b].into_iter().enumerate() {
                        let n = x.only[k].len() as u64;
                        let mut note = if n > 0 { format!("{}, {} немає в другій теці.", files(n), word(n, "якого", "яких", "яких")) } else if x.unsure[k] == 0 && !x.gap[k] { "Усе, що тут є, лежить і в другій теці.".to_owned() } else { "Зайвого не знайшлося.".to_owned() };
                        if x.unsure[k] > 0 {
                            note += &format!(" Не {}: {}, замалі для вибраного розміру або не прочиталися.", word(x.unsure[k] as u64, "порівнювався", "порівнювалися", "порівнювалися"), files(x.unsure[k] as u64));
                        }
                        if x.gap[k] {
                            note += " Частину цієї теки програма не переглядала.";
                        }
                        let p = t.dir_path(d);
                        let other = [x.b, x.a][k];
                        let holds = t.dir_path(other).starts_with(&p);
                        let no = wait.or(if n > 0 { Some("Тут є файли, яких немає в другій теці. Спершу перенеси їх") } else if holds { Some("Друга тека лежить усередині цієї") } else if x.gap[k] || x.unsure[k] > 0 { Some("Не все в цій теці вдалося порівняти") } else { None });
                        let del = Del { what: Target::Dir(d), keep: vec![other], size: x.size, no, warn: self.programs_in(t, f, d), mark: None };
                        act = card(ui, &l, &p.display().to_string(), None, &note, p.clone(), del, self.ask).or(act.take());
                        if n > 0 {
                            egui::CollapsingHeader::new(format!("Лише в цій теці: {}", files(n))).id_salt(("only", i, k)).default_open(true).show(ui, |ui| {
                                rows(ui, &l, t, &p, x.only[k].iter().copied(), x.only[k].len());
                            });
                            ui.add_space(6.0);
                        }
                    }
                }
                _ => {}
            }
        });
        act
    }
}

fn red(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode { Color32::from_rgb(255, 138, 128) } else { Color32::from_rgb(176, 32, 24) }
}

fn more(ui: &mut Ui, l: &Look, n: usize) {
    if n > CARDS {
        ui.label(RichText::new(format!("І ще {}", number((n - CARDS) as u64))).color(l.weak));
    }
}

/// Рядки з файлами: назва відкриває файл у Провіднику.
fn rows(ui: &mut Ui, l: &Look, t: &Tree, base: &std::path::Path, list: impl Iterator<Item = u32>, all: usize) {
    ui.spacing_mut().interact_size.y = 20.0;
    ui.spacing_mut().item_spacing.y = 4.0;
    for i in list.take(CARDS) {
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(size(t.items[i as usize].size)).size(13.0).color(l.weak));
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let p = t.path(i);
                    let name = RichText::new(p.strip_prefix(base).unwrap_or(&p).display().to_string()).size(13.0);
                    let r = ui.add(egui::Label::new(name).truncate().sense(Sense::click())).on_hover_text("Натисни, щоб показати в теці").on_hover_cursor(egui::CursorIcon::PointingHand);
                    if r.clicked() {
                        sys::reveal(&p);
                    }
                });
            });
        });
    }
    more(ui, l, all);
}

fn inside(ui: &mut Ui, l: &Look, t: &Tree, f: &Folders, root: u32, all: usize) {
    let (mut list, mut stack) = (vec![], vec![root]);
    while let Some(d) = stack.pop() {
        list.extend(t.files_of(d).filter(|&i| t.live(i)));
        if list.len() > CARDS {
            break;
        }
        stack.extend(f.kids[d as usize].iter().rev());
    }
    rows(ui, l, t, &t.dir_path(root), list.into_iter(), all);
}

fn danger(ui: &mut Ui, on: bool, text: &str) -> egui::Response {
    ui.add_enabled(on, egui::Button::new(RichText::new(text).color(Color32::WHITE)).fill(Color32::from_rgb(176, 32, 24)).stroke(Stroke::NONE))
}
fn count_dirs(n: u64) -> String {
    format!("{} {}", number(n), word(n, "тека", "теки", "тек"))
}

/// Рядок «Лишити одну, решту в Кошик» над картками.
#[allow(clippy::too_many_arguments)]
fn keep_one(ui: &mut Ui, one: Option<u32>, wait: Option<&str>, ids: &[u32], paths: &[PathBuf], warn: Option<&str>, dirs: bool, rest: impl Fn(u32) -> Vec<Job>) -> Option<Act> {
    let Some(keep) = one.filter(|k| wait.is_none() && ids.contains(k)) else {
        let r = ui.add_enabled(wait.is_none(), egui::Button::new("Лишити одну, решту в Кошик")).on_disabled_hover_text(wait.unwrap_or_default());
        return r.clicked().then(|| Act::Keep(ids[tidy::best(paths, None)]));
    };
    let mut act = None;
    let jobs = rest(keep);
    let (n, z) = (jobs.len() as u64, jobs.iter().map(|j| j.size).sum());
    ui.add(egui::Label::new(format!("Лишиться одна, обведена. У Кошик: {}, {}. Хочеш лишити іншу, натисни на ній «Лишити цю».", if dirs { count_dirs(n) } else { files(n) }, size(z))).wrap());
    if let Some(w) = warn {
        ui.add(egui::Label::new(RichText::new(w).color(red(ui))).wrap());
    }
    ui.horizontal(|ui| {
        if danger(ui, true, "Так, прибрати").clicked() {
            act = Some(Act::Go(jobs));
        }
        if ui.button("Ні").clicked() {
            act = Some(Act::No);
        }
    });
    act
}

#[allow(clippy::too_many_arguments)]
fn card(ui: &mut Ui, l: &Look, title: &str, path: Option<&str>, note: &str, full: PathBuf, del: Del, ask: Option<Target>) -> Option<Act> {
    let mut act = None;
    // Натискання на саму картку ловимо раніше за її вміст, інакше вона перекриє кнопку.
    let r = ui.scope_builder(egui::UiBuilder::new().sense(Sense::click()), |ui| {
        Frame::new().fill(l.card).stroke(if del.mark == Some(true) { Stroke::new(2.0, l.accent) } else { Stroke::new(1.0, l.line) }).corner_radius(CornerRadius::same(4)).inner_margin(Margin::symmetric(14, 9)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let id = match del.what { Target::File(i) | Target::Dir(i) => i };
                    match del.mark {
                        Some(true) => { ui.label(RichText::new("Лишиться").font(strong(14.0))); }
                        Some(false) => if ui.button("Лишити цю").clicked() { act = Some(Act::Keep(id)); },
                        None => {
                            let r = ui.add_enabled(del.no.is_none(), egui::Button::new("Видалити")).on_hover_text("Перенесе в Кошик").on_disabled_hover_text(del.no.unwrap_or_default());
                            if r.clicked() {
                                act = Some(Act::Ask(del.what));
                            }
                        }
                    }
                    if ui.button("Показати в теці").on_hover_text("Відкриє Провідник на цьому місці").clicked() {
                        sys::reveal(&full);
                    }
                    ui.add_space(6.0);
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.add(egui::Label::new(title).wrap());
                        if let Some(p) = path {
                            ui.add(egui::Label::new(RichText::new(p).size(13.0)).wrap());
                        }
                        ui.add(egui::Label::new(RichText::new(note).size(12.0).color(l.weak)).wrap());
                    });
                });
            });
            if ask == Some(del.what) && del.no.is_none() {
                ui.add_space(2.0);
                if let Some(w) = del.warn {
                    ui.add(egui::Label::new(RichText::new(w).color(red(ui))).wrap());
                }
                ui.horizontal(|ui| {
                    ui.label(if matches!(del.what, Target::Dir(_)) { "Перенести всю теку в Кошик?" } else { "Перенести цей файл у Кошик?" });
                    if danger(ui, true, "Так, видалити").clicked() {
                        act = Some(Act::Go(vec![Job { what: del.what, keep: del.keep.clone(), size: del.size }]));
                    }
                    if ui.button("Ні").clicked() {
                        act = Some(Act::No);
                    }
                });
            }
        });
    });
    r.response.context_menu(|ui| {
        if ui.button("Скопіювати шлях").clicked() {
            ui.ctx().copy_text(full.display().to_string());
            ui.close();
        }
    });
    act
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.news(ctx);
        self.after_remove(ctx);
        let now = ctx.input(|i| i.time);
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            (self.ask, self.one) = (None, None);
        }
        // Поки шукаємо, список перебудовується не частіше ніж двічі на секунду.
        if self.stale && (self.run.is_none() || now - self.sorted > 0.5) {
            self.sort();
            (self.stale, self.sorted) = (false, now);
        }
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let l = look(ui);
        self.tidy_window(ui.ctx());
        let bar = |x, y| Frame::new().fill(l.panel).inner_margin(Margin::symmetric(x, y));
        egui::Panel::top("top").frame(bar(16, 12)).show_separator_line(false).show(ui, |ui| self.top(ui));
        egui::Panel::bottom("bottom").frame(bar(16, 0)).exact_size(50.0).show_separator_line(false).show(ui, |ui| self.bottom(ui));
        egui::CentralPanel::default().frame(Frame::new().fill(ui.visuals().panel_fill).inner_margin(Margin { left: 16, right: 16, top: 12, bottom: 0 })).show(ui, |ui| {
            let busy = self.run.is_some();
            if self.last.is_none() {
                return self.message(ui, "Знайду однакові файли й теки", "Назва не має значення: порівнюється те, що всередині. Поки шукаю, файли тільки читаються. Видаляю лише те, що ти скажеш, і в Кошик.");
            }
            if self.groups.iter().all(|g| g.items.len() < 2) && self.folders.as_ref().is_none_or(|f| f.twins.is_empty() && f.pairs.is_empty()) {
                return match (busy, self.last.as_ref().is_some_and(|p| p.stop.load(Relaxed))) {
                    (true, _) if self.only => self.message(ui, "Шукаю однакові теки", "Результат з'явиться, коли все буде порівняно."),
                    (true, _) => self.message(ui, "Шукаю", "Знайдене з'являтиметься тут одразу, можна не чекати кінця."),
                    (_, true) => self.message(ui, "Зупинено", if self.only { "Теки порівнюються лише наприкінці, тому показати ще нічого." } else { "До цього моменту однакових файлів не знайшлося." }),
                    _ if self.only => self.message(ui, "Однакових тек немає", "Спробуй інший диск, теку або менший розмір."),
                    _ => self.message(ui, "Нічого однакового немає", "Спробуй інший диск, теку або менший розмір."),
                };
            }
            self.tabs(ui);
            ui.add_space(4.0);
            let rows = if self.tab == Tab::Files { &self.rows } else { &self.folder_rows };
            if rows.is_empty() {
                let (none, hunt) = (self.query.trim().is_empty(), self.tab == Tab::Folders);
                let text = if hunt && none { "Однакових тек немає." } else if self.groups.is_empty() && none { "Однакових файлів такого розміру немає. Подивись вкладку «Теки»." } else { "Нічого не підходить під цей пошук." };
                return self.message(ui, "", text);
            }
            let r = ui.available_rect_before_wrap();
            let cut = r.min.x + (r.width() * 0.42).clamp(300.0, 480.0);
            let mut a = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(r.min, pos2(cut - 8.0, r.max.y))));
            self.list(&mut a);
            let mut b = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(cut + 14.0, r.min.y), r.max)));
            if let Some(a) = self.details(&mut b) {
                self.act(ui.ctx(), a);
            }
        });
    }
}

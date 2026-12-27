//! Обхід дисків і порівняння вмісту. Дерево тек лишається в пам'яті, щоб потім порівняти самі теки.
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{mpsc, Arc, Mutex};

use crate::folders::{self, Folders};
use crate::sys;

pub const NONE: u32 = u32::MAX;
/// Скільки байтів з початку і з кінця читаємо, перш ніж читати файл повністю.
const EDGE: u64 = 64 * 1024;
const THREADS: usize = 4;

/// Теки програм та ігор: однакові файли там потрібні самим програмам.
const PROGRAMS: &[&str] = &[
    "program files", "program files (x86)", "programdata", "appdata", "windowsapps", "steamapps", "epic games", "riot games",
    "gog games", "xboxgames", "hoyoplay", "genshin impact", "genshin impact game", "node_modules", ".git", ".cargo", ".rustup",
    ".venv", "venv", "__pycache__",
];
/// Сюди не заходимо ніколи.
const NEVER: &[&str] = &["$recycle.bin", "system volume information"];
/// Ці дрібниці Windows і macOS створюють самі, на однаковість тек вони не впливають.
const LITTER: &[&str] = &["desktop.ini", "thumbs.db", ".ds_store"];

pub struct Dir {
    pub parent: u32,
    pub name: OsString,
    /// Не все всередині вдалося переглянути, тож назвати теку однаковою не можна.
    pub partial: bool,
    pub first: u32,
    pub count: u32,
}

pub struct Item {
    pub dir: u32,
    pub name: OsString,
    pub size: u64,
    pub time: i64,
    /// Номер вмісту: у файлів з однаковим вмістом він той самий.
    pub same: AtomicU32,
    /// Кілька імен одного файла на диску мають один номер.
    pub link: AtomicU32,
    pub litter: bool,
    pub bad: AtomicBool,
    /// Уже в Кошику.
    pub gone: AtomicBool,
}

#[derive(Default)]
pub struct Tree {
    pub dirs: Vec<Dir>,
    pub items: Vec<Item>,
}

impl Tree {
    /// Файл враховуємо: він на місці й це не службова дрібниця.
    pub fn live(&self, i: u32) -> bool {
        let it = &self.items[i as usize];
        !it.litter && !it.gone.load(Relaxed)
    }
    pub fn dir_path(&self, mut d: u32) -> PathBuf {
        let mut parts = vec![];
        while d != NONE {
            let dir = &self.dirs[d as usize];
            parts.push(dir.name.as_os_str());
            d = dir.parent;
        }
        parts.iter().rev().collect()
    }
    pub fn path(&self, i: u32) -> PathBuf {
        let it = &self.items[i as usize];
        self.dir_path(it.dir).join(&it.name)
    }
    pub fn files_of(&self, d: u32) -> std::ops::Range<u32> {
        let dir = &self.dirs[d as usize];
        dir.first..dir.first + dir.count
    }
}

/// Файли з однаковим вмістом.
pub struct Group {
    pub size: u64,
    pub items: Vec<u32>,
    /// Скільки місця займають зайві копії.
    pub extra: u64,
}

#[derive(Clone)]
pub struct Options {
    pub roots: Vec<PathBuf>,
    pub min: u64,
    pub programs: bool,
    /// Шукаємо лише теки: окремі файли показувати не треба.
    pub folders: bool,
}

#[derive(Default)]
pub struct Progress {
    pub stop: AtomicBool,
    pub seen: AtomicU64,
    pub unread: AtomicU64,
    pub cloud: AtomicU64,
    pub cloud_bytes: AtomicU64,
    pub total: AtomicU64,
    pub done: AtomicU64,
    /// 0 - обхід тек, 1 - порівняння вмісту, 2 - порівняння тек
    pub stage: AtomicUsize,
    pub place: Mutex<String>,
}

pub enum Msg {
    Tree(Arc<Tree>),
    Group(Group),
    Folders(Folders),
    Done,
}

pub fn start(opt: Options, on_news: impl Fn() + Send + Sync + 'static) -> (Arc<Progress>, mpsc::Receiver<Msg>) {
    let (tx, rx) = mpsc::channel();
    let p = Arc::new(Progress::default());
    let q = p.clone();
    std::thread::spawn(move || {
        run(&opt, &q, &|m| {
            let _ = tx.send(m);
            on_news();
        });
    });
    (p, rx)
}

pub fn run(opt: &Options, p: &Progress, send: &(dyn Fn(Msg) + Sync)) {
    // send викликають кілька потоків, тому Sync забезпечує м'ютекс
    let gate = Mutex::new(());
    let send = |m| {
        let _g = gate.lock().unwrap();
        send(m)
    };
    let tree = Arc::new(walk(opt, p));
    send(Msg::Tree(tree.clone()));
    p.stage.store(1, Relaxed);
    let wanted = folders::candidates(&tree, opt.min);
    compare(&tree, opt, &wanted, p, &send);
    if !p.stop.load(Relaxed) {
        p.stage.store(2, Relaxed);
        send(Msg::Folders(folders::find(&tree, opt.min)));
    }
    send(Msg::Done);
}

/// Шлях проходить через теку програм або ігор.
pub fn in_programs(p: &Path) -> bool {
    p.components().any(|c| PROGRAMS.contains(&lower(c.as_os_str()).as_str()))
}

fn lower(n: &OsStr) -> String {
    n.to_string_lossy().to_lowercase()
}

/// Прибирає повтори й теки, що вже лежать усередині інших вибраних.
fn clean_roots(roots: &[PathBuf]) -> Vec<PathBuf> {
    let key = |p: &Path| lower(p.as_os_str());
    let mut out: Vec<PathBuf> = vec![];
    let mut all: Vec<_> = roots.to_vec();
    all.sort_by_key(|p| p.components().count());
    for r in all {
        let k = PathBuf::from(key(&r));
        if !out.iter().any(|o| k.starts_with(key(o))) {
            out.push(r);
        }
    }
    out
}

fn walk(opt: &Options, p: &Progress) -> Tree {
    struct Shared {
        tree: Tree,
        todo: Vec<u32>,
        busy: usize,
    }
    let windows = sys::windows_dir().map(|w| lower(w.as_os_str()));
    let mut tree = Tree::default();
    let mut todo = vec![];
    for r in clean_roots(&opt.roots) {
        todo.push(tree.dirs.len() as u32);
        tree.dirs.push(Dir { parent: NONE, name: r.into_os_string(), partial: false, first: 0, count: 0 });
    }
    let shared = Mutex::new(Shared { tree, todo, busy: 0 });
    let work = || loop {
        if p.stop.load(Relaxed) {
            return;
        }
        let next = {
            let mut s = shared.lock().unwrap();
            match s.todo.pop() {
                Some(d) => {
                    s.busy += 1;
                    Some((d, s.tree.dir_path(d)))
                }
                None if s.busy == 0 => return,
                None => None,
            }
        };
        let Some((d, path)) = next else {
            std::thread::sleep(std::time::Duration::from_millis(1));
            continue;
        };
        if let Ok(mut place) = p.place.try_lock() {
            *place = path.display().to_string();
        }
        let (mut dirs, mut items, mut partial) = (vec![], vec![], false);
        match std::fs::read_dir(sys::long(&path)) {
            Err(_) => {
                p.unread.fetch_add(1, Relaxed);
                partial = true;
            }
            Ok(list) => {
                for e in list {
                    let Some((e, meta)) = e.ok().and_then(|e| e.metadata().ok().map(|m| (e, m))) else {
                        p.unread.fetch_add(1, Relaxed);
                        partial = true;
                        continue;
                    };
                    let name = e.file_name();
                    let low = lower(&name);
                    if meta.is_dir() && !sys::is_link(&meta) {
                        let full = lower(path.join(&name).as_os_str());
                        if NEVER.contains(&low.as_str()) || windows.as_ref() == Some(&full) || (!opt.programs && PROGRAMS.contains(&low.as_str())) {
                            partial = true;
                        } else {
                            dirs.push(name);
                        }
                    } else if meta.is_file() && !sys::is_link(&meta) {
                        p.seen.fetch_add(1, Relaxed);
                        if sys::in_cloud(&meta) {
                            p.cloud.fetch_add(1, Relaxed);
                            p.cloud_bytes.fetch_add(meta.len(), Relaxed);
                            partial = true;
                            continue;
                        }
                        let time = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |t| t.as_secs() as i64);
                        items.push(Item { dir: d, name, size: meta.len(), time, same: AtomicU32::new(NONE), link: AtomicU32::new(NONE), litter: LITTER.contains(&low.as_str()), bad: AtomicBool::new(false), gone: AtomicBool::new(false) });
                    } else {
                        // посилання: куди воно веде, не перевіряємо
                        partial = true;
                    }
                }
            }
        }
        let mut s = shared.lock().unwrap();
        s.tree.dirs[d as usize].partial = partial;
        s.tree.items.extend(items);
        for name in dirs {
            let id = s.tree.dirs.len() as u32;
            s.tree.dirs.push(Dir { parent: d, name, partial: false, first: 0, count: 0 });
            s.todo.push(id);
        }
        s.busy -= 1;
    };
    std::thread::scope(|sc| {
        for _ in 0..THREADS {
            sc.spawn(work);
        }
    });
    let mut s = shared.into_inner().unwrap();
    // Зупинили на півдорозі: недивлені теки не можна вважати порожніми.
    for d in s.todo {
        s.tree.dirs[d as usize].partial = true;
    }
    s.tree.items.sort_by(|a, b| a.dir.cmp(&b.dir).then_with(|| a.name.cmp(&b.name)));
    for (i, it) in s.tree.items.iter().enumerate() {
        let d = &mut s.tree.dirs[it.dir as usize];
        if d.count == 0 {
            d.first = i as u32;
        }
        d.count += 1;
    }
    s.tree
}

type Hash = [u8; 32];

fn read_edges(path: &Path, size: u64) -> std::io::Result<(Hash, Option<(u64, u64)>)> {
    let mut f = File::open(sys::long(path))?;
    let link = sys::link_id(&f);
    let mut h = blake3::Hasher::new();
    let mut buf = Vec::with_capacity(EDGE as usize);
    (&mut f).take(EDGE).read_to_end(&mut buf)?;
    h.update(&buf);
    if size > EDGE {
        f.seek(SeekFrom::Start(size.saturating_sub(EDGE).max(EDGE)))?;
        buf.clear();
        f.take(EDGE).read_to_end(&mut buf)?;
        h.update(&buf);
    }
    Ok((*h.finalize().as_bytes(), link))
}

fn read_all(path: &Path, p: &Progress, buf: &mut [u8]) -> std::io::Result<Option<Hash>> {
    let mut f = File::open(sys::long(path))?;
    let mut h = blake3::Hasher::new();
    loop {
        if p.stop.load(Relaxed) {
            return Ok(None);
        }
        let n = f.read(buf)?;
        if n == 0 {
            return Ok(Some(*h.finalize().as_bytes()));
        }
        h.update(&buf[..n]);
        p.done.fetch_add(n as u64, Relaxed);
    }
}

/// Дає кожному файлові номер вмісту. `wanted` - файли з тек, схожих між собою за розмірами.
fn compare(tree: &Tree, opt: &Options, wanted: &[bool], p: &Progress, send: &(dyn Fn(Msg) + Sync)) {
    let mut by_size: HashMap<u64, Vec<u32>> = HashMap::new();
    for (i, it) in tree.items.iter().enumerate() {
        if it.size > 0 && (it.size >= opt.min || wanted[i]) {
            by_size.entry(it.size).or_default().push(i as u32);
        }
    }
    let mut jobs: Vec<(u64, Vec<u32>)> = by_size.into_iter().filter(|(_, v)| v.len() > 1)
        // однакові файли в одній теці нічого не кажуть про схожість тек
        .filter(|(_, v)| !opt.folders || v.iter().any(|&i| tree.items[i as usize].dir != tree.items[v[0] as usize].dir))
        .collect();
    jobs.sort_by_key(|(size, v)| std::cmp::Reverse((size.saturating_mul(v.len() as u64 - 1), *size)));
    p.total.store(jobs.iter().map(|(s, v)| s * v.len() as u64).sum(), Relaxed);

    let next = AtomicUsize::new(0);
    let numbers = AtomicU32::new(0);
    let links: Mutex<HashMap<(u64, u64), u32>> = Mutex::default();
    let work = || {
        let mut buf = vec![0u8; 1 << 20];
        while let Some((size, ids)) = jobs.get(next.fetch_add(1, Relaxed)) {
            if p.stop.load(Relaxed) {
                return;
            }
            let fail = |i: u32| {
                p.unread.fetch_add(1, Relaxed);
                p.done.fetch_add(*size, Relaxed);
                tree.items[i as usize].bad.store(true, Relaxed);
            };
            let mut edges: HashMap<Hash, Vec<u32>> = HashMap::new();
            for &i in ids {
                if p.stop.load(Relaxed) {
                    return;
                }
                match read_edges(&tree.path(i), *size) {
                    Ok((h, link)) => {
                        if let Some(l) = link {
                            let id = *links.lock().unwrap().entry(l).or_insert(i);
                            tree.items[i as usize].link.store(id, Relaxed);
                        }
                        edges.entry(h).or_default().push(i);
                    }
                    Err(_) => fail(i),
                }
            }
            let mut found: Vec<Vec<u32>> = vec![];
            for (_, list) in edges {
                if list.len() < 2 || *size <= 2 * EDGE {
                    p.done.fetch_add(size * list.len() as u64, Relaxed);
                    found.push(list);
                    continue;
                }
                if let Ok(mut place) = p.place.try_lock() {
                    *place = tree.path(list[0]).display().to_string();
                }
                let mut full: HashMap<Hash, Vec<u32>> = HashMap::new();
                let mut read: HashMap<u32, Hash> = HashMap::new();
                for i in list {
                    // друге ім'я того самого файла читати ще раз нема потреби
                    let link = tree.items[i as usize].link.load(Relaxed);
                    if let Some(h) = read.get(&link).filter(|_| link != NONE) {
                        p.done.fetch_add(*size, Relaxed);
                        full.entry(*h).or_default().push(i);
                        continue;
                    }
                    match read_all(&tree.path(i), p, &mut buf) {
                        Ok(Some(h)) => {
                            read.insert(link, h);
                            full.entry(h).or_default().push(i);
                        }
                        Ok(None) => return,
                        Err(_) => fail(i),
                    }
                }
                found.extend(full.into_values());
            }
            for mut list in found.into_iter().filter(|l| l.len() > 1) {
                let n = numbers.fetch_add(1, Relaxed);
                for &i in &list {
                    tree.items[i as usize].same.store(n, Relaxed);
                }
                if *size >= opt.min && !opt.folders {
                    list.sort_by_key(|&i| tree.items[i as usize].time);
                    let extra = size * (distinct(tree, &list) as u64 - 1);
                    send(Msg::Group(Group { size: *size, items: list, extra }));
                }
            }
        }
    };
    std::thread::scope(|sc| {
        for _ in 0..THREADS {
            sc.spawn(work);
        }
    });
}

/// Скільки окремих файлів на диску серед цих імен.
pub fn distinct(tree: &Tree, list: &[u32]) -> usize {
    let mut seen = std::collections::HashSet::new();
    list.iter().filter(|&&i| { let l = tree.items[i as usize].link.load(Relaxed); l == NONE || seen.insert(l) }).count()
}

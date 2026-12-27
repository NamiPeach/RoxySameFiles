//! Порівняння тек. Однакові теки мають усередині ті самі файли в тих самих підтеках; назви значення не мають.
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::sync::atomic::Ordering::Relaxed;

use crate::scan::{Tree, NONE};

type Sig = [u8; 32];

/// Кілька повністю однакових тек.
pub struct Twins {
    pub dirs: Vec<u32>,
    pub files: u32,
    pub size: u64,
    pub extra: u64,
    /// Файли й підтеки ще й названі однаково.
    pub same_names: bool,
}

/// Дві теки, в яких однакова лише частина файлів. Рахуємо разом із підтеками.
pub struct Pair {
    pub a: u32,
    pub b: u32,
    /// Спільні файли.
    pub files: u32,
    pub size: u64,
    /// Файли, яких немає в другій теці: спершу з `a`, потім із `b`.
    pub only: [Vec<u32>; 2],
    /// Скільки файлів не порівнювали: замалі для вибраного розміру або не прочиталися.
    pub unsure: [u32; 2],
    /// Частину теки не переглядали: пропущені теки програм, посилання, хмара або помилка читання.
    pub gap: [bool; 2],
}

#[derive(Default)]
pub struct Folders {
    pub twins: Vec<Twins>,
    pub pairs: Vec<Pair>,
    /// Скільки всього файлів у теці разом із підтеками.
    pub count: Vec<u32>,
    /// Непорожні підтеки кожної теки.
    pub kids: Vec<Vec<u32>>,
}

struct Sums {
    kids: Vec<Vec<u32>>,
    /// Файли, що лежать у самій теці, без підтек.
    own: Vec<u32>,
    files: Vec<u32>,
    size: Vec<u64>,
    whole: Vec<bool>,
}

fn sums(t: &Tree) -> Sums {
    let n = t.dirs.len();
    let mut s = Sums { kids: vec![vec![]; n], own: vec![0; n], files: vec![0; n], size: vec![0; n], whole: vec![true; n] };
    // дочірня тека завжди має більший номер, тому йдемо з кінця
    for d in (0..n).rev() {
        s.whole[d] &= !t.dirs[d].partial;
        for i in t.files_of(d as u32) {
            let it = &t.items[i as usize];
            if t.live(i) {
                s.files[d] += 1;
                s.own[d] += 1;
                s.size[d] += it.size;
                s.whole[d] &= !it.bad.load(Relaxed);
            }
        }
        let p = t.dirs[d].parent;
        if p != NONE {
            let p = p as usize;
            s.files[p] += s.files[d];
            s.size[p] += s.size[d];
            s.whole[p] &= s.whole[d];
            // порожні підтеки не рахуємо
            if s.files[d] > 0 {
                s.kids[p].push(d as u32);
            }
        }
    }
    s
}

/// Підпис кожної теки з підписів її файлів і підтек.
fn signs(t: &Tree, s: &Sums, file: impl Fn(u32) -> [u8; 8], name: impl Fn(&OsStr) -> Vec<u8>) -> Vec<Sig> {
    let mut out = vec![[0u8; 32]; t.dirs.len()];
    for d in (0..t.dirs.len()).rev() {
        if !s.whole[d] || s.files[d] == 0 {
            continue;
        }
        let mut parts: Vec<Vec<u8>> = vec![];
        for i in t.files_of(d as u32) {
            if t.live(i) {
                parts.push([b"f", &file(i)[..], &name(&t.items[i as usize].name)].concat());
            }
        }
        for &k in &s.kids[d] {
            parts.push([b"d", &out[k as usize][..], &name(&t.dirs[k as usize].name)].concat());
        }
        parts.sort_unstable();
        let mut h = blake3::Hasher::new();
        for p in parts {
            h.update(&(p.len() as u32).to_le_bytes());
            h.update(&p);
        }
        out[d] = *h.finalize().as_bytes();
    }
    out
}

fn alike(s: &Sums, sig: &[Sig], min: u64) -> Vec<Vec<u32>> {
    let mut m: HashMap<Sig, Vec<u32>> = HashMap::new();
    for d in 0..sig.len() {
        // Тека, в якій лежить лише одна підтека, - обгортка. Покажемо саму підтеку.
        let wrap = s.own[d] == 0 && s.kids[d].len() == 1;
        if s.whole[d] && !wrap && s.size[d] > 0 && s.size[d] >= min {
            m.entry(sig[d]).or_default().push(d as u32);
        }
    }
    m.into_values().filter(|v| v.len() > 1).collect()
}

/// Файли з тек, які збігаються за розмірами файлів. Лише їх варто прочитати, щоб порівняти теки точно.
pub fn candidates(t: &Tree, min: u64) -> Vec<bool> {
    let s = sums(t);
    let sig = signs(t, &s, |i| t.items[i as usize].size.to_le_bytes(), |_| vec![]);
    let mut dirs = vec![false; t.dirs.len()];
    for d in alike(&s, &sig, min).into_iter().flatten() {
        dirs[d as usize] = true;
    }
    for d in 0..dirs.len() {
        let p = t.dirs[d].parent;
        if p != NONE && dirs[p as usize] {
            dirs[d] = true;
        }
    }
    t.items.iter().map(|i| dirs[i.dir as usize]).collect()
}

/// Номер вмісту. Файл без пари отримує такий, якого більше ні в кого немає; порожні файли однакові всі.
pub fn key(t: &Tree, i: u32) -> u64 {
    let it = &t.items[i as usize];
    let same = it.same.load(Relaxed);
    if it.size == 0 { u64::MAX } else if same != NONE { same as u64 } else { 1 << 40 | i as u64 }
}

pub fn find(t: &Tree, min: u64) -> Folders {
    let s = sums(t);
    let id = |i: u32| key(t, i).to_le_bytes();
    let sig = signs(t, &s, id, |_| vec![]);
    let named = signs(t, &s, id, |n| n.to_string_lossy().to_lowercase().into_bytes());
    let groups = alike(&s, &sig, min);

    // Підтеки однакових тек окремо не показуємо: про них уже сказано вище.
    let mut home = vec![NONE; t.dirs.len()];
    for (g, dirs) in groups.iter().enumerate() {
        for &d in dirs {
            home[d as usize] = g as u32;
        }
    }
    let inside = |dirs: &[u32]| {
        let up: HashSet<u32> = dirs.iter().map(|&d| t.dirs[d as usize].parent).collect();
        let first = match t.dirs[dirs[0] as usize].parent { NONE => NONE, p => home[p as usize] };
        first != NONE && up.len() == dirs.len() && up.iter().all(|&p| p != NONE && home[p as usize] == first)
    };
    let mut twins: Vec<Twins> = vec![];
    for mut dirs in groups.iter().filter(|g| !inside(g)).cloned() {
        dirs.sort_by_cached_key(|&d| t.dir_path(d));
        let d = dirs[0] as usize;
        let same_names = dirs.iter().all(|&x| named[x as usize] == named[d]);
        // файли, що лежать на диску один раз під кількома іменами, місця не додають
        let mut seen = HashSet::new();
        let mut real = 0u64;
        let mut stack = dirs.clone();
        while let Some(x) = stack.pop() {
            for i in t.files_of(x) {
                let it = &t.items[i as usize];
                let l = it.link.load(Relaxed);
                if t.live(i) && (l == NONE || seen.insert(l)) {
                    real += it.size;
                }
            }
            stack.extend(&s.kids[x as usize]);
        }
        twins.push(Twins { files: s.files[d], size: s.size[d], extra: real.saturating_sub(s.size[d]), same_names, dirs });
    }
    twins.sort_by_key(|x| std::cmp::Reverse((x.extra, x.files)));
    let pairs = partly(t, &s, &sig, min);
    Folders { twins, pairs, count: s.files, kids: s.kids }
}

/// Пара тек під час підрахунку.
#[derive(Default)]
struct Draft {
    /// Спільні файли, що лежать прямо в цих двох теках.
    direct: u32,
    shared: u32,
    size: u64,
    kids: Vec<(u32, u32)>,
}

fn partly(t: &Tree, s: &Sums, sig: &[Sig], min: u64) -> Vec<Pair> {
    let mut by_same: HashMap<u32, Vec<u32>> = HashMap::new();
    for (i, it) in t.items.iter().enumerate() {
        let n = it.same.load(Relaxed);
        if n != NONE && it.size >= min && t.live(i as u32) {
            by_same.entry(n).or_default().push(it.dir);
        }
    }
    let sizes: HashMap<u32, u64> = t.items.iter().map(|i| (i.same.load(Relaxed), i.size)).collect();
    let mut drafts: HashMap<(u32, u32), Draft> = HashMap::new();
    for (n, mut dirs) in by_same {
        dirs.sort_unstable();
        dirs.dedup();
        // файл, розкиданий по десятках тек, нічого про ці теки не каже
        if dirs.len() > 12 {
            continue;
        }
        for (k, &a) in dirs.iter().enumerate() {
            for &b in &dirs[k + 1..] {
                let d = drafts.entry((a, b)).or_default();
                d.direct += 1;
                d.shared += 1;
                d.size += sizes[&n];
            }
        }
    }
    let twin = |a: u32, b: u32| s.whole[a as usize] && s.whole[b as usize] && sig[a as usize] == sig[b as usize];
    let low = |x: u32| t.dirs[x as usize].name.to_string_lossy().to_lowercase();
    let named = |(a, b): (u32, u32)| low(a) == low(b);
    let above = |a: u32, mut b: u32| loop {
        b = t.dirs[b as usize].parent;
        if b == NONE || b == a {
            return b == a;
        }
    };
    // Йдемо від найглибших пар угору: у дочірньої теки номер завжди більший. Підтеки складаємо
    // до батьківської пари, якщо ті дві теки справді схожі, а не просто мають одну спільну підтеку.
    let mut heap: std::collections::BinaryHeap<(u32, (u32, u32))> = drafts.keys().map(|&k| (k.1, k)).collect();
    let mut show: HashMap<(u32, u32), (u32, u64)> = HashMap::new();
    while let Some((_, k)) = heap.pop() {
        let (a, b) = k;
        let d = &drafts[&k];
        let (shared, size) = (d.shared, d.size);
        let close = shared as u64 * 2 >= s.files[a as usize].min(s.files[b as usize]) as u64;
        let chain = d.kids.len() == 1 && named(d.kids[0]) && named(k);
        let good = close && (d.direct > 0 || d.kids.len() > 1 || chain);
        if !good && d.direct == 0 {
            continue;
        }
        if good {
            for kid in &d.kids {
                show.remove(kid);
            }
        }
        if !twin(a, b) {
            show.insert(k, (shared, size));
        }
        let (pa, pb) = (t.dirs[a as usize].parent, t.dirs[b as usize].parent);
        if pa == NONE || pb == NONE || pa == pb || pa == b || pb == a || above(pa, pb) || above(pb, pa) {
            continue;
        }
        let up = (pa.min(pb), pa.max(pb));
        if !drafts.contains_key(&up) {
            heap.push((up.1, up));
        }
        let e = drafts.entry(up).or_default();
        e.shared += shared;
        e.size += size;
        e.kids.push(k);
    }
    let mut list: Vec<((u32, u32), (u32, u64))> = show.into_iter().collect();
    list.sort_by_key(|&((a, b), (n, z))| (std::cmp::Reverse((z, n)), a, b));
    // Кілька однакових копій однієї теки дали б ту саму пару кілька разів.
    let face = |d: u32| if s.whole[d as usize] { sig[d as usize] } else { let mut x = [255u8; 32]; x[..4].copy_from_slice(&d.to_le_bytes()); x };
    let mut seen = HashSet::new();
    let mut out: Vec<Pair> = list
        .into_iter()
        .filter(|&((a, b), _)| {
            let (x, y) = (face(a), face(b));
            seen.insert(if x < y { (x, y) } else { (y, x) })
        })
        .take(2000)
        .map(|((a, b), _)| compare(t, s, min, a, b))
        .filter(|p| p.files > 1 || (0..2).any(|k| p.only[k].is_empty() && p.unsure[k] == 0 && !p.gap[k]))
        .collect();
    out.sort_by_key(|p| std::cmp::Reverse((p.size, p.files)));
    out
}

/// Точно порівнює дві теки: що спільне, а що є лише в одній.
fn compare(t: &Tree, s: &Sums, min: u64, a: u32, b: u32) -> Pair {
    let all = |d: u32, skip: u32| {
        let (mut out, mut stack) = (vec![], vec![d]);
        while let Some(x) = stack.pop() {
            out.extend(t.files_of(x).filter(|&i| t.live(i)));
            // одна з тек може лежати всередині другої, саму себе вона не повторює
            stack.extend(s.kids[x as usize].iter().rev().filter(|&&k| k != skip));
        }
        out
    };
    let (fa, fb) = (all(a, b), all(b, a));
    let mut there: HashMap<u64, u32> = HashMap::new();
    for &i in &fb {
        *there.entry(key(t, i)).or_default() += 1;
    }
    let mut p = Pair { a, b, files: 0, size: 0, only: [vec![], vec![]], unsure: [0, 0], gap: [!s.whole[a as usize], !s.whole[b as usize]] };
    let mut met: HashMap<u64, u32> = HashMap::new();
    let lone = |side: usize, i: u32, p: &mut Pair| {
        let it = &t.items[i as usize];
        if it.bad.load(Relaxed) || (it.same.load(Relaxed) == NONE && it.size > 0 && it.size < min) { p.unsure[side] += 1 } else { p.only[side].push(i) }
    };
    for &i in &fa {
        let k = key(t, i);
        match there.get_mut(&k) {
            // друга копія того самого фото в одній теці - не зайвий файл
            _ if met.contains_key(&k) => {}
            Some(_) => {
                met.insert(k, 0);
                p.files += 1;
                p.size += t.items[i as usize].size;
            }
            None => lone(0, i, &mut p),
        }
    }
    for &i in &fb {
        if !met.contains_key(&key(t, i)) {
            lone(1, i, &mut p);
        }
    }
    p
}

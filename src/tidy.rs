//! «Лишити одну, решту в Кошик»: яку копію лишити й що прибрати гуртом.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::folders::Twins;
use crate::remove::{is_program, Target};
use crate::scan::{in_programs, Group, Tree, NONE};
use crate::sys;

/// Слова, з яких видно, що тека запасна або тимчасова.
const SPARE: &[&str] = &[
    "копія", "копия", "copy", "old", "стар", "backup", "резерв", "temp", "tmp", "download", "завантаж", "загрузк", "нова папка", "новая папка", "new folder", "trash", "кошик",
];

/// Шлях у вигляді, де великі й малі літери не різняться: для Windows це одна й та сама тека.
fn plain(p: &Path) -> PathBuf {
    PathBuf::from(p.to_string_lossy().to_lowercase())
}
pub fn within(p: &Path, dir: &Path) -> bool {
    plain(p).starts_with(plain(dir))
}

/// Котру з копій радимо лишити: з головної теки, не із запасної, з коротшим шляхом.
pub fn best(paths: &[PathBuf], main: Option<&Path>) -> usize {
    let score = |p: &PathBuf| {
        let spare = p.components().filter(|c| { let c = c.as_os_str().to_string_lossy().to_lowercase(); SPARE.iter().any(|s| c.contains(s)) }).count();
        (main.is_some_and(|m| !within(p, m)), spare, p.components().count(), p.as_os_str().len())
    };
    (0..paths.len()).min_by_key(|&i| (score(&paths[i]), i)).unwrap_or(0)
}

pub struct Job {
    pub what: Target,
    pub keep: Vec<u32>,
    pub size: u64,
}

#[derive(Default)]
pub struct Plan {
    pub jobs: Vec<Job>,
    pub size: u64,
    /// Файли програм гуртом не чіпаємо.
    pub programs: usize,
    /// Лежать там, де немає Кошика.
    pub no_bin: usize,
}

impl Plan {
    fn add(&mut self, what: Target, keep: Vec<u32>, size: u64, path: &Path) {
        if !sys::has_bin(path) {
            self.no_bin += 1;
            return;
        }
        self.size += size;
        self.jobs.push(Job { what, keep, size });
    }
}

/// Копії з головної теки лишаються, такі самі файли поза нею йдуть у Кошик.
pub fn files<'a>(t: &Tree, groups: impl Iterator<Item = &'a Group>, main: &Path) -> Plan {
    let mut p = Plan::default();
    for g in groups {
        let live: Vec<(u32, PathBuf)> = g.items.iter().filter(|&&i| t.live(i)).map(|&i| (i, t.path(i))).collect();
        let keep: Vec<u32> = live.iter().filter(|(_, x)| within(x, main)).map(|x| x.0).collect();
        if keep.is_empty() {
            continue;
        }
        for (i, path) in live.iter().filter(|(i, _)| !keep.contains(i)) {
            if is_program(&t.items[*i as usize].name.to_string_lossy()) || in_programs(path) {
                p.programs += 1;
                continue;
            }
            p.add(Target::File(*i), keep.clone(), g.size, path);
        }
    }
    p
}

fn has_program(t: &Tree, kids: &[Vec<u32>], d: u32) -> bool {
    let mut stack = vec![d];
    while let Some(x) = stack.pop() {
        if t.files_of(x).any(|i| is_program(&t.items[i as usize].name.to_string_lossy())) {
            return true;
        }
        stack.extend(&kids[x as usize]);
    }
    false
}

/// Те саме для повністю однакових тек.
pub fn dirs<'a>(t: &Tree, kids: &[Vec<u32>], twins: impl Iterator<Item = &'a Twins>, main: &Path) -> Plan {
    let mut p = Plan::default();
    let mut list: Vec<(u32, PathBuf, Vec<u32>, u64)> = vec![];
    for g in twins {
        let all: Vec<(u32, PathBuf)> = g.dirs.iter().map(|&d| (d, t.dir_path(d))).collect();
        let keep: Vec<u32> = all.iter().filter(|(_, x)| within(x, main)).map(|x| x.0).collect();
        if !keep.is_empty() {
            // теку, в якій лежить сама головна, не чіпаємо
            list.extend(all.into_iter().filter(|(d, x)| !keep.contains(d) && !within(main, x)).map(|(d, x)| (d, x, keep.clone(), g.size)));
        }
    }
    list.sort_by_key(|x| x.1.components().count());
    let mut taken = HashSet::new();
    for (d, path, keep, size) in list {
        // підтека вже піде в Кошик разом із більшою текою
        let mut up = d;
        while up != NONE && !taken.contains(&up) {
            up = t.dirs[up as usize].parent;
        }
        if up != NONE {
            continue;
        }
        if has_program(t, kids, d) || in_programs(&path) {
            p.programs += 1;
            continue;
        }
        taken.insert(d);
        p.add(Target::Dir(d), keep, size, &path);
    }
    p
}

/// Теки, які варто запропонувати як головну: скільки місця звільниться, якщо лишити копії саме там.
pub fn mains(t: &Tree, sets: impl Iterator<Item = (Vec<u32>, u64)>) -> Vec<(PathBuf, u64)> {
    let mut gain: HashMap<u32, u64> = HashMap::new();
    for (dirs, size) in sets {
        let mut inside: HashMap<u32, u64> = HashMap::new();
        for &d in &dirs {
            let mut x = d;
            while x != NONE {
                *inside.entry(x).or_default() += 1;
                x = t.dirs[x as usize].parent;
            }
        }
        for (d, n) in inside {
            *gain.entry(d).or_default() += size * (dirs.len() as u64 - n);
        }
    }
    let mut all: Vec<(u32, u64, PathBuf)> = gain.into_iter().filter(|x| x.1 > 0).map(|(d, g)| (d, g, t.dir_path(d))).collect();
    all.sort_by_key(|x| (std::cmp::Reverse(x.1), best_key(&x.2)));
    let mut out: Vec<(PathBuf, u64)> = vec![];
    for (_, g, p) in all {
        if !out.iter().any(|(o, _)| p.starts_with(o)) {
            out.push((p, g));
        }
        if out.len() == 5 {
            break;
        }
    }
    out
}

fn best_key(p: &Path) -> (usize, usize) {
    let spare = p.components().filter(|c| { let c = c.as_os_str().to_string_lossy().to_lowercase(); SPARE.iter().any(|s| c.contains(s)) }).count();
    (spare, p.components().count())
}

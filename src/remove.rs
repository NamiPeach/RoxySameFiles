//! Видалення в Кошик. Перед ним ще раз дивимося на диск: чи справді лишиться така сама копія.
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::Path;
use std::sync::atomic::Ordering::Relaxed;
use std::time::UNIX_EPOCH;

use crate::folders::key;
use crate::scan::{Tree, NONE};
use crate::sys;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Target {
    File(u32),
    Dir(u32),
}

/// Розширення, без яких програма може перестати запускатися.
const PARTS: &[&str] = &["exe", "dll", "sys", "ocx", "drv", "msi", "bat", "cmd", "ps1", "jar", "node", "pyd", "so", "cpl", "scr", "com"];

pub fn is_program(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, e)| PARTS.contains(&e.to_lowercase().as_str()))
}

fn stamp(p: &Path) -> Option<(u64, i64)> {
    let m = std::fs::symlink_metadata(sys::long(p)).ok()?;
    let time = m.modified().ok()?.duration_since(UNIX_EPOCH).map_or(0, |t| t.as_secs() as i64);
    (m.is_file() && !sys::is_link(&m)).then_some((m.len(), time))
}

/// Файл на диску такий самий, яким був під час пошуку.
fn intact(t: &Tree, i: u32) -> bool {
    let it = &t.items[i as usize];
    !it.gone.load(Relaxed) && stamp(&t.path(i)) == Some((it.size, it.time))
}

pub fn check_file(t: &Tree, file: u32, group: &[u32]) -> Result<(), String> {
    if !intact(t, file) {
        return Err("Цей файл змінився або зник після пошуку. Пошукай ще раз.".into());
    }
    let n = t.items[file as usize].same.load(Relaxed);
    if n != NONE && group.iter().any(|&i| i != file && t.items[i as usize].same.load(Relaxed) == n && intact(t, i)) {
        return Ok(());
    }
    Err("Іншої такої копії на диску вже немає, тому цей файл лишаю.".into())
}

/// Чи все з теки `dir` лежить хоча б в одній із тек `keep`.
pub fn check_dir(t: &Tree, dir: u32, keep: &[u32]) -> Result<(), String> {
    let root = t.dir_path(dir);
    if root.parent().is_none() {
        return Err("Це цілий диск, його не видаляю.".into());
    }
    let again = |what: &str| Err(format!("{what} Пошукай ще раз."));
    // що пошук бачив у цій теці
    let mut known: HashMap<u32, HashMap<OsString, u32>> = HashMap::new();
    let mut under: HashMap<u32, HashMap<OsString, u32>> = HashMap::new();
    for (i, d) in t.dirs.iter().enumerate() {
        if d.parent != NONE {
            under.entry(d.parent).or_default().insert(d.name.clone(), i as u32);
        }
    }
    let mut need = HashSet::new();
    let mut stack = vec![dir];
    while let Some(d) = stack.pop() {
        if keep.contains(&d) {
            return Err("Друга тека лежить усередині цієї, тож зникли б обидві.".into());
        }
        if t.dirs[d as usize].partial {
            return Err("Частину цієї теки програма не переглядала, тому видаляти її небезпечно.".into());
        }
        let names = known.entry(d).or_insert_with(|| t.files_of(d).map(|i| (t.items[i as usize].name.clone(), i)).collect());
        let Ok(list) = std::fs::read_dir(sys::long(&t.dir_path(d))) else { return again("Теку не вдалося прочитати.") };
        for e in list {
            let Ok((e, m)) = e.and_then(|e| e.metadata().map(|m| (e, m))) else { return again("Теку не вдалося прочитати повністю.") };
            let name = e.file_name();
            if m.is_dir() && !sys::is_link(&m) {
                match under.get(&d).and_then(|u| u.get(&name)) {
                    Some(&k) => stack.push(k),
                    None => return again("Усередині з'явилася нова тека."),
                }
                continue;
            }
            match names.get(&name) {
                Some(&i) if t.items[i as usize].litter => {}
                Some(&i) if intact(t, i) => {
                    if t.items[i as usize].size > 0 {
                        need.insert(i);
                    }
                }
                _ => return again("Файли всередині змінилися після пошуку."),
            }
        }
    }
    let mut why = "Іншої такої теки на диску вже немає, тому цю лишаю.".to_owned();
    for &k in keep {
        let mut have: HashMap<u64, Vec<u32>> = HashMap::new();
        let mut stack = vec![k];
        while let Some(d) = stack.pop() {
            if d == dir {
                continue;
            }
            for i in t.files_of(d) {
                have.entry(key(t, i)).or_default().push(i);
            }
            stack.extend(under.get(&d).into_iter().flat_map(|u| u.values()));
        }
        match need.iter().find(|&&i| t.items[i as usize].same.load(Relaxed) == NONE || !have.get(&key(t, i)).is_some_and(|l| l.iter().any(|&j| intact(t, j)))) {
            None => return Ok(()),
            Some(&i) => why = format!("Файла «{}» немає в другій теці, тому цю лишаю.", t.items[i as usize].name.to_string_lossy()),
        }
    }
    Err(why)
}

/// Перевіряє, переносить у Кошик і позначає як видалене.
pub fn remove(t: &Tree, what: Target, keep: &[u32]) -> Result<(), String> {
    let path = match what {
        Target::File(i) => {
            check_file(t, i, keep)?;
            t.path(i)
        }
        Target::Dir(d) => {
            check_dir(t, d, keep)?;
            t.dir_path(d)
        }
    };
    sys::trash(&path)?;
    match what {
        Target::File(i) => t.items[i as usize].gone.store(true, Relaxed),
        Target::Dir(d) => {
            let mut inside = vec![false; t.dirs.len()];
            for x in d as usize..t.dirs.len() {
                let p = t.dirs[x].parent;
                inside[x] = x == d as usize || (p != NONE && inside[p as usize]);
            }
            for it in t.items.iter().filter(|i| inside[i.dir as usize]) {
                it.gone.store(true, Relaxed);
            }
        }
    }
    Ok(())
}

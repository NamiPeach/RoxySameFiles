use same::{folders::{self, Folders}, remove::{self, Target}, scan::*, tidy};
use std::{fs, path::{Path, PathBuf}, sync::{Arc, Mutex}};

struct Box_(PathBuf);
impl Drop for Box_ { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }
impl Box_ {
    fn new(n: &str) -> Self { let p = std::env::temp_dir().join(format!("same-{}-{n}", std::process::id())); let _ = fs::remove_dir_all(&p); fs::create_dir_all(&p).unwrap(); Box_(p) }
    fn put(&self, f: &str, seed: u8, len: usize) { let p = self.0.join(f); fs::create_dir_all(p.parent().unwrap()).unwrap(); fs::write(p, (0..len).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed) ^ (i >> 8) as u8).collect::<Vec<_>>()).unwrap(); }
    fn photos(&self, d: &str) { for i in 0..3 { self.put(&format!("{d}/img{i}.jpg"), i, 300_000); } for i in 0..2 { self.put(&format!("{d}/Море/sea{i}.jpg"), 10 + i, 5_000); } }
    fn scan(&self, min: u64) -> (Arc<Tree>, Vec<Group>, Folders) {
        let got = Mutex::new((None, vec![], None));
        run(&Options { roots: vec![self.0.clone()], min, programs: false, folders: false }, &Progress::default(), &|m| { let mut g = got.lock().unwrap(); match m { Msg::Tree(t) => g.0 = Some(t), Msg::Group(x) => g.1.push(x), Msg::Folders(f) => g.2 = Some(f), Msg::Done => {} } });
        let g = got.into_inner().unwrap(); (g.0.unwrap(), g.1, g.2.unwrap())
    }
    fn twins(&self, min: u64) -> Vec<Vec<String>> { let (t, _, f) = self.scan(min); f.twins.iter().map(|g| g.dirs.iter().map(|&d| self.rel(&t.dir_path(d))).collect()).collect() }
    fn pairs(&self) -> Vec<(String, String, u32)> { let (t, _, f) = self.scan(0); f.pairs.iter().map(|p| { let (a, b) = (self.rel(&t.dir_path(p.a)), self.rel(&t.dir_path(p.b))); (a.clone().min(b.clone()), a.max(b), p.files) }).collect() }
    fn extra(&self) -> Vec<String> { let (t, _, f) = self.scan(0); let mut v: Vec<String> = f.pairs.iter().flat_map(|p| p.only.iter().flatten()).map(|&i| self.rel(&t.path(i))).collect(); v.sort(); v }
    fn rel(&self, p: &Path) -> String { p.strip_prefix(&self.0).unwrap().display().to_string() }
}

#[test]
fn three_copies_are_one_group_even_under_another_name() {
    let b = Box_::new("three"); for d in ["Фото 2024", "Копія/Фото 2024", "Стара диск/фото"] { b.photos(d); }
    let (_, files, f) = b.scan(0);
    assert_eq!(b.twins(0), [vec!["Копія/Фото 2024", "Стара диск/фото", "Фото 2024"]], "підтека «Море» окремо не показується");
    assert_eq!((f.twins[0].files, f.twins[0].size, f.twins[0].extra, f.twins[0].same_names), (5, 910_000, 1_820_000, true));
    assert!(b.pairs().is_empty()); assert_eq!(files.len(), 5);
}
#[test]
fn one_extra_or_changed_file_makes_them_only_partly_same() {
    let b = Box_::new("extra"); b.photos("A"); b.photos("B"); b.put("B/more.txt", 9, 10);
    assert_eq!(b.twins(0), [vec!["A/Море", "B/Море"]]); assert_eq!(b.pairs(), [("A".into(), "B".into(), 5)], "спільна підтека теж рахується"); assert_eq!(b.extra(), [("B/more.txt".to_string())]);
    let c = Box_::new("changed"); c.photos("A"); c.photos("B"); c.put("B/img0.jpg", 77, 300_000);
    assert_eq!(c.twins(0), [vec!["A/Море", "B/Море"]], "розміри ті самі, вміст інший");
}
#[test]
fn file_names_do_not_matter_but_are_told() {
    let b = Box_::new("names"); b.put("A/x.pdf", 1, 900); b.put("A/y.pdf", 2, 900); b.put("B/1.pdf", 1, 900); b.put("B/2.pdf", 2, 900);
    let (_, _, f) = b.scan(0); assert_eq!(f.twins.len(), 1); assert!(!f.twins[0].same_names);
}
#[test]
fn small_files_count_for_folders_when_the_size_filter_is_on() {
    let b = Box_::new("small"); for d in ["A", "B", "C"] { b.put(&format!("{d}/big.bin"), 1, 200_000); b.put(&format!("{d}/note.txt"), 3, 40); } b.put("C/note.txt", 4, 40);
    assert_eq!(b.twins(100_000), [vec!["A", "B"]]); let (_, files, _) = b.scan(100_000); assert_eq!(files.len(), 1);
}
#[test]
fn litter_and_empty_folders_do_not_spoil_it() {
    let b = Box_::new("litter"); b.photos("A"); b.photos("B"); b.put("A/desktop.ini", 5, 100); b.put("B/Thumbs.db", 6, 900); fs::create_dir_all(b.0.join("A/порожня")).unwrap();
    assert_eq!(b.twins(0), [vec!["A", "B"]]);
}
#[test]
fn skipped_or_linked_things_are_never_called_identical() {
    let b = Box_::new("skip"); b.photos("A"); b.photos("B"); b.put("A/node_modules/a.js", 1, 50);
    assert_eq!(b.twins(0), [vec!["A/Море", "B/Море"]]);
    #[cfg(unix)] { let c = Box_::new("link"); c.photos("A"); c.photos("B"); std::os::unix::fs::symlink("/etc/hosts", c.0.join("B/link")).unwrap(); assert_eq!(c.twins(0), [vec!["A/Море", "B/Море"]]); }
}
#[test]
fn twins_inside_one_folder_and_a_copy_elsewhere_are_shown() {
    let b = Box_::new("inside"); for d in ["A", "B"] { b.put(&format!("{d}/one/f.bin"), 1, 700); b.put(&format!("{d}/two/f.bin"), 1, 700); }
    assert_eq!(b.twins(0).len(), 2, "A = B, а ще one = two всередині кожної");
    let c = Box_::new("else"); c.photos("A"); c.photos("B"); for i in 0..2 { c.put(&format!("Море копія/sea{i}.jpg"), 10 + i, 5_000); }
    let mut t = c.twins(0); t.sort(); assert_eq!(t, [vec!["A", "B"], vec!["A/Море", "B/Море", "Море копія"]]);
}
#[test]
fn hard_links_take_no_space() {
    let b = Box_::new("hard"); b.put("A/f.bin", 1, 400_000); fs::create_dir_all(b.0.join("B")).unwrap(); fs::hard_link(b.0.join("A/f.bin"), b.0.join("B/f.bin")).unwrap();
    let (_, files, f) = b.scan(0); assert_eq!((files[0].extra, f.twins[0].extra), (0, 0));
}
#[test]
fn middle_of_a_big_file_is_read_too() {
    let b = Box_::new("middle"); b.put("A/f.bin", 1, 900_000); b.put("B/f.bin", 1, 900_000);
    let p = b.0.join("B/f.bin"); let mut d = fs::read(&p).unwrap(); d[450_000] ^= 1; fs::write(p, d).unwrap();
    let (_, files, f) = b.scan(0); assert!(files.is_empty() && f.twins.is_empty() && f.pairs.is_empty());
}
#[test]
fn different_structure_is_not_identical() {
    let b = Box_::new("structure"); b.put("A/x.bin", 1, 800); b.put("A/y.bin", 2, 800); b.put("B/x.bin", 1, 800); b.put("B/sub/y.bin", 2, 800);
    assert!(b.twins(0).is_empty());
}
#[test]
fn stopping_gives_no_folder_claims() {
    let b = Box_::new("stop"); b.photos("A"); b.photos("B"); let p = Progress::default(); p.stop.store(true, std::sync::atomic::Ordering::Relaxed); let n = Mutex::new(0);
    run(&Options { roots: vec![b.0.clone()], min: 0, programs: false, folders: false }, &p, &|m| if let Msg::Folders(_) = m { *n.lock().unwrap() += 1 }); assert_eq!(*n.lock().unwrap(), 0);
}

/// Повільна, але очевидна перевірка: ті самі файли й ті самі підтеки.
fn plain_same(a: &Path, b: &Path) -> bool {
    fn list(p: &Path) -> (Vec<Vec<u8>>, Vec<PathBuf>) {
        let (mut f, mut d) = (vec![], vec![]);
        for e in fs::read_dir(p).unwrap() { let p = e.unwrap().path(); if p.is_dir() { if any_file(&p) { d.push(p) } } else { f.push(fs::read(p).unwrap()) } }
        f.sort(); (f, d)
    }
    let ((fa, da), (fb, mut db)) = (list(a), list(b));
    fa == fb && da.len() == db.len() && da.iter().all(|x| db.iter().position(|y| plain_same(x, y)).map(|i| db.remove(i)).is_some())
}
fn any_file(p: &Path) -> bool { fs::read_dir(p).unwrap().any(|e| { let p = e.unwrap().path(); if p.is_dir() { any_file(&p) } else { true } }) }

#[test]
fn random_folders_agree_with_the_plain_check() {
    let mut s = 12345u32; let mut r = move |n: u32| { s ^= s << 13; s ^= s >> 17; s ^= s << 5; s % n };
    let mut groups = 0;
    for round in 0..60 {
        let b = Box_::new(&format!("random{round}"));
        for _ in 0..4 + r(14) { let mut p = String::new(); for _ in 0..1 + r(3) { p += ["a/", "b/", "c/", "d/"][r(4) as usize]; } b.put(&format!("{p}{}.bin", r(3)), r(3) as u8, [60, 60, 90][r(3) as usize]); }
        let (t, _, f) = b.scan(0); groups += f.twins.len();
        let path = |d: u32| t.dir_path(d);
        for g in &f.twins { for &d in &g.dirs[1..] { assert!(plain_same(&path(g.dirs[0]), &path(d)), "сказано однакові, а вони різні"); } }
        let shown = |a: u32, b: u32| f.twins.iter().any(|g| g.dirs.contains(&a) && g.dirs.contains(&b));
        let n = t.dirs.len() as u32;
        for a in 0..n { for c in a + 1..n {
            if f.count[a as usize] == 0 || f.count[c as usize] == 0 || path(a).starts_with(path(c)) || path(c).starts_with(path(a)) || !plain_same(&path(a), &path(c)) { continue; }
            // або пара показана, або це обгортка, або показано теки, в яких вони лежать
            let wrap = f.kids[a as usize].len() == 1 && t.files_of(a).is_empty();
            let (mut x, mut y, mut ok) = (a, c, wrap || shown(a, c));
            while !ok && t.dirs[x as usize].parent != NONE && t.dirs[y as usize].parent != NONE { x = t.dirs[x as usize].parent; y = t.dirs[y as usize].parent; ok = shown(x, y); }
            assert!(ok, "пропущено {:?} = {:?}", path(a), path(c));
        } }
    }
    assert!(groups > 30, "тест має щось перевіряти: {groups}");
}

#[test]
fn a_few_more_photos_are_named_one_by_one() {
    let b = Box_::new("more"); b.photos("A"); b.photos("B"); b.put("B/new1.jpg", 90, 7_000); b.put("B/Море/new2.jpg", 91, 7_000);
    assert_eq!(b.pairs(), [("A".into(), "B".into(), 5)]); assert_eq!(b.extra(), ["B/new1.jpg", "B/Море/new2.jpg"]);
}
#[test]
fn an_extra_album_makes_the_big_folders_partly_same() {
    let c = Box_::new("album"); for d in ["A", "B"] { for (y, s) in [("2023", 1), ("2024", 40)] { for i in 0..4 { c.put(&format!("{d}/{y}/{i}.jpg"), s + i, 900); } } } c.put("B/2025/one.jpg", 92, 9_000);
    assert_eq!(c.pairs(), [("A".into(), "B".into(), 8)]); assert_eq!(c.extra(), ["B/2025/one.jpg"]);
}
#[test]
fn both_sides_can_have_their_own_files() {
    let b = Box_::new("sides"); b.photos("Фото"); b.photos("Флешка/фото з моря"); b.put("Фото/a.jpg", 90, 700); b.put("Флешка/фото з моря/b.jpg", 91, 700);
    assert_eq!(b.extra(), ["Флешка/фото з моря/b.jpg", "Фото/a.jpg"]); assert_eq!(b.pairs()[0].2, 5);
}
#[test]
fn a_copy_inside_the_folder_itself_is_not_counted_twice() {
    let b = Box_::new("self"); b.photos("A"); b.photos("A/копія"); b.put("A/new.jpg", 90, 700);
    let p = b.pairs(); assert_eq!(p, [("A".into(), "A/копія".into(), 5)]); assert_eq!(b.extra(), ["A/new.jpg"]);
}
#[test]
fn one_common_subfolder_does_not_join_unrelated_folders() {
    let b = Box_::new("unrelated"); for d in ["A", "B"] { b.put(&format!("{d}/спільне/x.bin"), 1, 900); b.put(&format!("{d}/спільне/y.bin"), 2, 900); } for i in 0..9 { b.put(&format!("A/a{i}.bin"), 60 + i, 700 + i as usize); b.put(&format!("B/b{i}.bin"), 90 + i, 800 + i as usize); }
    assert_eq!(b.twins(0), [vec!["A/спільне", "B/спільне"]]); assert!(b.pairs().is_empty());
}
#[test]
fn files_below_the_size_are_said_not_compared() {
    let b = Box_::new("unsure"); for d in ["A", "B"] { b.put(&format!("{d}/x.bin"), 1, 200_000); b.put(&format!("{d}/y.bin"), 2, 200_000); } b.put("B/z.txt", 3, 50);
    let (_, _, f) = b.scan(100_000); assert_eq!((f.pairs.len(), f.pairs[0].files, f.pairs[0].unsure[0] + f.pairs[0].unsure[1]), (1, 2, 1)); assert!(f.pairs[0].only.iter().all(|o| o.is_empty()));
}
#[test]
fn three_copies_give_one_partial_pair() {
    let b = Box_::new("oncepair"); for d in ["A", "B", "C"] { b.photos(d); } b.photos("D"); b.put("D/new.jpg", 90, 700);
    assert_eq!(b.pairs().len(), 1); assert_eq!(b.extra(), ["D/new.jpg"]);
}

fn dir(t: &Tree, b: &Box_, p: &str) -> u32 { (0..t.dirs.len() as u32).find(|&d| t.dir_path(d) == b.0.join(p)).unwrap() }
fn item(t: &Tree, b: &Box_, p: &str) -> u32 { (0..t.items.len() as u32).find(|&i| t.path(i) == b.0.join(p)).unwrap() }

#[test]
fn a_copy_goes_to_the_bin_but_never_the_last_one() {
    let b = Box_::new("del"); for d in ["A", "B", "C"] { b.put(&format!("{d}/f.bin"), 1, 900); }
    let (t, g, _) = b.scan(0); let l = g[0].items.clone();
    for (n, &i) in l.iter().enumerate() { let r = remove::remove(&t, Target::File(i), &l); assert_eq!(r.is_ok(), n < 2, "{r:?}"); assert_eq!(t.path(i).exists(), n == 2); }
}
#[test]
fn a_file_stays_when_the_other_copy_changed_or_vanished() {
    let b = Box_::new("delchanged"); b.put("A/f.bin", 1, 900); b.put("B/f.bin", 1, 900);
    let (t, g, _) = b.scan(0); b.put("B/f.bin", 9, 901);
    assert!(remove::check_file(&t, item(&t, &b, "A/f.bin"), &g[0].items).is_err()); assert!(remove::check_file(&t, item(&t, &b, "B/f.bin"), &g[0].items).is_err());
    fs::remove_file(b.0.join("B/f.bin")).unwrap(); assert!(remove::check_file(&t, item(&t, &b, "A/f.bin"), &g[0].items).is_err());
}
#[test]
fn a_twin_folder_is_removed_and_the_rest_is_counted_again() {
    let b = Box_::new("deldir"); for d in ["A", "B", "C"] { b.photos(d); }
    let (t, _, f) = b.scan(0); let all = f.twins[0].dirs.clone();
    remove::remove(&t, Target::Dir(all[0]), &all[1..]).unwrap(); let f = folders::find(&t, 0); assert_eq!(f.twins[0].dirs, all[1..]);
    remove::remove(&t, Target::Dir(all[1]), &all[2..]).unwrap(); let f = folders::find(&t, 0); assert!(f.twins.is_empty() && f.pairs.is_empty());
    assert!(remove::remove(&t, Target::Dir(all[2]), &all[..2]).is_err()); assert!(t.dir_path(all[2]).join("Море/sea1.jpg").exists());
}
#[test]
fn a_folder_with_its_own_files_is_never_removed() {
    let b = Box_::new("delown"); b.photos("A"); b.photos("B"); b.put("B/new.jpg", 90, 700);
    let (t, _, _) = b.scan(0); let (x, y) = (dir(&t, &b, "A"), dir(&t, &b, "B"));
    assert!(remove::check_dir(&t, y, &[x]).unwrap_err().contains("new.jpg")); assert!(remove::check_dir(&t, x, &[y]).is_ok());
    b.put("A/later.txt", 3, 20); assert!(remove::check_dir(&t, x, &[y]).is_err(), "новий файл після пошуку");
}
#[test]
fn a_folder_that_holds_the_other_one_is_not_removed() {
    let b = Box_::new("delinside"); b.photos("A"); b.photos("A/копія");
    let (t, _, _) = b.scan(0); let (x, y) = (dir(&t, &b, "A"), dir(&t, &b, "A/копія"));
    assert!(remove::check_dir(&t, x, &[y]).is_err()); assert!(remove::check_dir(&t, y, &[x]).is_ok());
}
#[test]
fn new_links_skipped_parts_and_files_not_compared_stop_the_removal() {
    let b = Box_::new("delskip"); b.photos("A"); b.photos("B"); b.put("A/node_modules/a.js", 1, 50);
    let (t, _, _) = b.scan(0); assert!(remove::check_dir(&t, dir(&t, &b, "A"), &[dir(&t, &b, "B")]).is_err());
    let c = Box_::new("delsmall"); for d in ["A", "B"] { c.put(&format!("{d}/x.bin"), 1, 200_000); } c.put("A/z.txt", 3, 50);
    let (t, _, _) = c.scan(100_000); assert!(remove::check_dir(&t, dir(&t, &c, "A"), &[dir(&t, &c, "B")]).is_err());
}
#[test]
fn folders_alone_give_the_same_folders() {
    let b = Box_::new("only"); for d in ["A", "B"] { b.photos(d); } b.photos("C"); b.put("C/new.jpg", 90, 700); b.put("D/1.bin", 50, 800); b.put("D/2.bin", 50, 800);
    let (_, _, a) = b.scan(0); let got = Mutex::new((0, None));
    run(&Options { roots: vec![b.0.clone()], min: 0, programs: false, folders: true }, &Progress::default(), &|m| match m { Msg::Group(_) => got.lock().unwrap().0 += 1, Msg::Folders(f) => got.lock().unwrap().1 = Some(f), _ => {} });
    let (n, f) = got.into_inner().unwrap(); let f = f.unwrap(); assert_eq!(n, 0); assert_eq!((f.twins.len(), f.pairs.len(), f.pairs[0].files), (a.twins.len(), a.pairs.len(), a.pairs[0].files));
}

#[test]
fn the_kept_copy_is_the_one_in_the_main_or_plain_folder() {
    let p: Vec<PathBuf> = ["/d/архів/old/диск/диск/море/a.mov", "/d/архів/фото/море/a.mov", "/d/архів/old/диск/море/a.mov"].map(PathBuf::from).to_vec();
    assert_eq!(tidy::best(&p, None), 1); assert_eq!(tidy::best(&p, Some(Path::new("/d/архів/old/диск/море"))), 2);
    assert!(tidy::within(Path::new("/D/Фото/a"), Path::new("/d/фото"))); assert!(!tidy::within(Path::new("/d/фото 2/a"), Path::new("/d/фото")));
}
#[test]
fn all_repeats_outside_the_main_folder_go_and_nothing_else() {
    let b = Box_::new("tidy"); b.photos("Фото"); b.photos("Копія"); b.photos("Флешка/ще"); b.put("Копія/own.jpg", 90, 700); b.put("X/1.bin", 70, 800); b.put("Y/2.bin", 70, 800); b.put("Фото/setup.exe", 80, 900); b.put("Копія/setup.exe", 80, 900);
    let (t, g, _) = b.scan(0); let p = tidy::files(&t, g.iter(), &b.0.join("Фото"));
    assert_eq!((p.jobs.len(), p.programs, p.no_bin, p.size), (10, 1, 0, 2 * 910_000));
    for j in &p.jobs { remove::remove(&t, j.what, &j.keep).unwrap(); }
    for f in ["Фото/img0.jpg", "Фото/Море/sea1.jpg", "Копія/own.jpg", "X/1.bin", "Y/2.bin", "Копія/setup.exe", "Фото/setup.exe"] { assert!(b.0.join(f).exists(), "{f}"); }
    for f in ["Копія/img0.jpg", "Флешка/ще/Море/sea0.jpg"] { assert!(!b.0.join(f).exists(), "{f}"); }
}
#[test]
fn copies_inside_the_main_folder_all_stay() {
    let b = Box_::new("tidymain"); b.put("M/a.bin", 1, 900); b.put("M/sub/a.bin", 1, 900); b.put("N/a.bin", 1, 900);
    let (t, g, _) = b.scan(0); let p = tidy::files(&t, g.iter(), &b.0.join("M")); assert_eq!(p.jobs.len(), 1); assert_eq!(p.jobs[0].what, Target::File(item(&t, &b, "N/a.bin")));
}
#[test]
fn whole_folders_are_tidied_once_even_when_nested() {
    let b = Box_::new("tidydirs"); b.photos("Фото"); b.photos("Копія"); for i in 0..2 { b.put(&format!("Море окремо/sea{i}.jpg"), 10 + i, 5_000); } b.put("Програма/run.exe", 5, 900); b.put("Фото2/run.exe", 5, 900);
    let (t, _, f) = b.scan(0); let p = tidy::dirs(&t, &f.kids, f.twins.iter(), &b.0.join("Фото")); assert_eq!(p.jobs.len(), 2);
    for j in &p.jobs { remove::remove(&t, j.what, &j.keep).unwrap(); }
    assert!(!b.0.join("Копія").exists() && !b.0.join("Море окремо").exists()); assert!(b.0.join("Фото/Море/sea1.jpg").exists() && b.0.join("Програма/run.exe").exists());
    let p = tidy::dirs(&t, &f.kids, f.twins.iter(), &b.0.join("Фото2")); assert_eq!((p.jobs.len(), p.programs), (0, 1));
}
#[test]
fn a_folder_holding_the_main_one_is_left() {
    let b = Box_::new("tidyup"); b.photos("A/головна"); b.photos("B/головна"); b.put("A/z.bin", 9, 700); b.put("B/z.bin", 9, 700);
    let (t, _, f) = b.scan(0); assert_eq!(f.twins.len(), 1); let p = tidy::dirs(&t, &f.kids, f.twins.iter(), &b.0.join("A/головна")); assert!(p.jobs.is_empty());
}
#[test]
fn suggested_main_folders_free_the_most() {
    let b = Box_::new("mains"); b.photos("Фото/2024"); b.photos("Копія/2024"); b.photos("Копія/ще 2024");
    let (t, g, _) = b.scan(0); let m = tidy::mains(&t, g.iter().map(|g| (g.items.iter().map(|&i| t.items[i as usize].dir).collect(), g.size)));
    assert_eq!(b.rel(&m[0].0), "Фото"); assert_eq!(m[0].1, 2 * 910_000); assert!(m.iter().all(|x| x.0 != b.0));
}

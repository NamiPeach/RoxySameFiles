//! Пошук без вікна: cargo run --release --example scan -- <теки>
use same::scan::*;
use std::sync::atomic::Ordering::Relaxed;
fn main() {
    let opt = Options { roots: std::env::args_os().skip(1).map(Into::into).collect(), min: 0, programs: true, folders: false };
    let (t, p) = (std::time::Instant::now(), Progress::default());
    run(&opt, &p, &|m| match m {
        Msg::Tree(x) => println!("{:?} переглянуто: {} тек, {} файлів", t.elapsed(), x.dirs.len(), x.items.len()),
        Msg::Folders(f) => println!("{:?} теки: {} груп, {} пар", t.elapsed(), f.twins.len(), f.pairs.len()),
        Msg::Done => println!("{:?} готово, прочитано {} МБ, не вдалося {}", t.elapsed(), p.done.load(Relaxed) >> 20, p.unread.load(Relaxed)),
        _ => {}
    });
}

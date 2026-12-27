//! Пошук однакових файлів і тек. Під час пошуку файли лише читаються, видалення живе окремо в `remove`.
pub mod folders;
pub mod remove;
pub mod scan;
pub mod sys;
pub mod tidy;

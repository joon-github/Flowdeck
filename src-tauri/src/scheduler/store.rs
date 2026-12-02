use super::model::Book;
use crate::orchestration::{atomic_write, private_dir};
use std::{fs, io::ErrorKind, path::Path};

const FILE: &str = "schedules.json";

pub fn open(dir: &Path) -> Result<Book, String> {
    private_dir(dir)?;
    match fs::read(dir.join(FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| error.to_string()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Book::default()),
        Err(error) => Err(error.to_string()),
    }
}

pub fn save(dir: &Path, book: &Book) -> Result<(), String> {
    let contents = serde_json::to_vec(book).map_err(|error| error.to_string())?;
    atomic_write(&dir.join(FILE), &contents)
}

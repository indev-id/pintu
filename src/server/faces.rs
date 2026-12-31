//! The faces that people have instead of a photo. The drawings and their names are in web/faces.js, in the same order.

use super::error::ApiResult;
use rusqlite::Connection;
use std::collections::HashMap;

pub const FACES: [&str; 50] = [
    "shiba", "grump", "shades", "goose", "raccoon", "fine", "duck", "capybara", "frog", "sloth",
    "rainbow", "llama", "penguin", "seal", "otter", "monkey", "chick", "owl", "hamster", "unicorn",
    "dino", "bear", "pug", "husky", "longcat", "loaf", "potato", "avocado", "taco", "pizza",
    "banana", "pickle", "egg", "cactus", "ghost", "robot", "alien", "skeleton", "wizard", "ninja",
    "parrot", "floppy", "bug", "cloud", "coffee", "troll", "moon", "cone", "blob", "octopus",
];

/// What someone chose, or the one that goes with their address. That one never changes by itself.
pub fn face(chosen: &str, email: &str) -> &'static str {
    // FNV-1a. It only has to spread people over the faces.
    let hash = email.bytes().fold(0x811c_9dc5_u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
    FACES.iter().find(|f| **f == chosen).copied().unwrap_or(FACES[hash as usize % FACES.len()])
}

/// By number of the person, also of those who left, because they still show up in the history.
pub fn all(c: &Connection) -> ApiResult<HashMap<i64, &'static str>> {
    let mut q = c.prepare_cached("SELECT id,face,email FROM users")?;
    let v = q.query_map([], |r| Ok((r.get(0)?, face(r.get_ref(1)?.as_str()?, r.get_ref(2)?.as_str()?))))?.collect::<Result<_, _>>()?;
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everyone_has_one_and_it_stays() {
        assert_eq!(face("goose", "a@x.id"), "goose");
        assert_eq!(face("", "a@x.id"), face("not a face", "a@x.id"));
        let used: std::collections::HashSet<_> = (0..1000).map(|i| face("", &format!("person{i}@example.com"))).collect();
        assert_eq!(used.len(), FACES.len());
    }

    #[test]
    fn each_is_drawn() {
        let js = include_str!("../../web/faces.js");
        let drawn: Vec<&str> = js.lines().filter_map(|l| l.strip_prefix("  ").and_then(|l| l.split_once(": ['")).map(|(k, _)| k)).collect();
        assert_eq!(drawn, FACES);
    }
}

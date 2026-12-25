//! Finds the word that was meant.

/// A word with more mistakes than this is another one.
const FURTHEST: usize = 2;

/// Whether a word is another one with a mistake or two, or with other capitals.
pub fn is_near(word: &str, other: &str) -> bool {
    if word.len().abs_diff(other.len()) > 4 * FURTHEST {
        return false;
    }
    distance(&word.to_ascii_lowercase(), &other.to_ascii_lowercase()) <= FURTHEST
}

/// The letters to add, leave out or replace to get from one word to another.
fn distance(one: &str, other: &str) -> usize {
    let mut row: Vec<usize> = (0..=other.chars().count()).collect();
    for (above, wanted) in one.chars().enumerate() {
        let mut corner = row[0];
        row[0] = above + 1;
        for (column, letter) in other.chars().enumerate() {
            let replaced = corner + usize::from(letter != wanted);
            corner = row[column + 1];
            row[column + 1] = replaced.min(corner + 1).min(row[column] + 1);
        }
    }
    row.last().copied().unwrap_or_default()
}

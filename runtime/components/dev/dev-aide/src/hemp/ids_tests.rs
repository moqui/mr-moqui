use std::collections::HashSet;

use super::*;

/// [`new_id`] for each of `count` items, as an operation adding several makes them.
fn new_ids(prefix: char, count: usize, taken: &mut HashSet<String>) -> Result<Vec<String>, LibError> {
    let mut made = Vec::with_capacity(count);
    for _ in 0..count {
        let id = new_id(prefix, taken)?;
        taken.insert(id.clone());
        made.push(id);
    }
    Ok(made)
}

#[test]
fn ids_are_the_kinds_letter_and_four_random_characters_unique_in_the_file() {
    let mut taken: HashSet<String> = ["a0000".to_string()].into_iter().collect();
    let made = new_ids('a', 300, &mut taken).unwrap();
    assert_eq!(made.len(), 300);
    assert!(
        made.iter().all(|id| moqui_devkit::hemp::is_item_id(id, 'a')),
        "{made:?}"
    );
    let distinct: HashSet<&String> = made.iter().collect();
    assert_eq!(distinct.len(), 300, "no id twice");
    assert!(!made.contains(&"a0000".to_string()));
    assert_eq!(taken.len(), 301);
    // random, not counted: two runs from the same file do not make the same ids
    let mut again: HashSet<String> = ["a0000".to_string()].into_iter().collect();
    let other = new_ids('a', 300, &mut again).unwrap();
    assert_ne!(made, other);
    // every character of the alphabet comes up, digits included
    let chars: HashSet<char> = made.iter().flat_map(|id| id.chars().skip(1)).collect();
    assert!(chars.iter().any(char::is_ascii_digit) && chars.len() > 30, "{chars:?}");
    assert!(moqui_devkit::hemp::is_item_id(
        &new_id('o', &HashSet::new()).unwrap(),
        'o'
    ));
}

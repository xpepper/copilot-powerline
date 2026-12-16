//! Grouping items by Session in the order each Session first appears, shared
//! by the per-Session sections of the Cache Cost Report.

use std::collections::HashMap;

/// One item per Session, in the order each Session first appears, which
/// sections keep for Sessions that sort as equal.
pub struct SessionGroups<'a, T> {
    items: Vec<T>,
    indexes: HashMap<&'a str, usize>,
}

impl<'a, T> SessionGroups<'a, T> {
    /// Creates an empty collection of Session groups.
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            indexes: HashMap::new(),
        }
    }

    /// The item of the Session `session_id`, made with `new` the first time
    /// the Session appears.
    pub fn entry(&mut self, session_id: &'a str, new: impl FnOnce() -> T) -> &mut T {
        let index = *self.indexes.entry(session_id).or_insert_with(|| {
            self.items.push(new());
            self.items.len() - 1
        });
        &mut self.items[index]
    }

    /// The items, in the order their Sessions first appeared.
    pub fn into_vec(self) -> Vec<T> {
        self.items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_groups_sessions_in_the_order_they_first_appear() {
        let mut groups = SessionGroups::new();
        for (session_id, value) in [("s2", 10), ("s1", 1), ("s2", 20), ("s3", 5), ("s1", 2)] {
            let total = groups.entry(session_id, || (session_id, 0));
            total.1 += value;
        }

        assert_eq!(groups.into_vec(), [("s2", 30), ("s1", 3), ("s3", 5)]);
    }
}

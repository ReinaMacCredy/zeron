use std::collections::HashMap;
use std::sync::Arc;

/// What was read out of each item of a list, kept while that very item stays
/// in it: a chat of hundreds of messages is read again only where it changed.
pub struct Memo<K, V> {
    items: Vec<(Arc<K>, V)>,
}

impl<K, V> Default for Memo<K, V> {
    fn default() -> Self {
        Self { items: Vec::new() }
    }
}

impl<K, V> Memo<K, V> {
    /// The list as it is now, in its order. `read` also gets what stood in
    /// a new item's place before.
    pub fn follow<'a>(
        &mut self,
        list: impl IntoIterator<Item = &'a Arc<K>>,
        mut read: impl FnMut(&K, Option<&(Arc<K>, V)>) -> V,
    ) -> &mut [(Arc<K>, V)]
    where
        K: 'a,
    {
        let mut list = list.into_iter().peekable();
        let mut same = 0;
        while list
            .next_if(|item| {
                self.items
                    .get(same)
                    .is_some_and(|(kept, _)| Arc::ptr_eq(kept, item))
            })
            .is_some()
        {
            same += 1;
        }
        let mut old: Vec<Option<(Arc<K>, V)>> = self.items.drain(same..).map(Some).collect();
        let places: HashMap<*const K, usize> = old
            .iter()
            .flatten()
            .enumerate()
            .map(|(at, kept)| (Arc::as_ptr(&kept.0), at))
            .collect();
        for (at, item) in list.enumerate() {
            let kept = places
                .get(&Arc::as_ptr(item))
                .and_then(|&was| old[was].take());
            self.items.push(kept.unwrap_or_else(|| {
                let before = old.get(at).and_then(Option::as_ref);
                (item.clone(), read(item, before))
            }));
        }
        &mut self.items
    }
}

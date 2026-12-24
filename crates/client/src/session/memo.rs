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
    /// The list as it is now, in its order.
    pub fn follow<'a>(
        &mut self,
        list: impl IntoIterator<Item = &'a Arc<K>>,
        mut read: impl FnMut(&K) -> V,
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
        let mut moved: HashMap<*const K, (Arc<K>, V)> = self
            .items
            .drain(same..)
            .map(|kept| (Arc::as_ptr(&kept.0), kept))
            .collect();
        for item in list {
            let kept = moved.remove(&Arc::as_ptr(item));
            self.items
                .push(kept.unwrap_or_else(|| (item.clone(), read(item))));
        }
        &mut self.items
    }
}

//! A byte-budgeted LRU cache with explicit wiping.
//!
//! Used for internal pages and policy artefacts. The network cache belongs to
//! the platform webview, which has its own on-disk store that Alice clears on
//! exit. This cache exists so nothing has to be reintroduced from disk.
//!
//! Keys are shared through an arena of `Arc<str>`, so promoting an entry to
//! most-recently-used never allocates.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

struct Slot {
    data: Vec<u8>,
    seq: u64,
    id: u32,
}

/// Snapshot of cache health.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub entries: usize,
    pub bytes: usize,
    pub budget: usize,
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
}

/// LRU cache bounded by total payload bytes.
pub struct LruCache {
    map: HashMap<Arc<str>, Slot>,
    /// Slot per key id. Evicted ids are cleared and recycled, so the arena
    /// never grows beyond the number of live entries plus concurrent churn.
    keys: Vec<Option<Arc<str>>>,
    free: Vec<u32>,
    order: VecDeque<(u32, u64)>,
    seq: u64,
    budget: usize,
    bytes: usize,
    hits: u64,
    misses: u64,
    evictions: u64,
}

impl LruCache {
    /// Create a cache with a hard byte budget.
    pub fn new(budget: usize) -> Self {
        LruCache {
            map: HashMap::new(),
            keys: Vec::new(),
            free: Vec::new(),
            order: VecDeque::new(),
            seq: 0,
            budget,
            bytes: 0,
            hits: 0,
            misses: 0,
            evictions: 0,
        }
    }

    /// Look up a key, promoting it to most-recently-used.
    #[inline]
    pub fn get(&mut self, key: &str) -> Option<&[u8]> {
        self.seq += 1;
        let seq = self.seq;
        let hit = self.map.get_mut(key).map(|slot| {
            slot.seq = seq;
            slot.id
        });
        match hit {
            Some(id) => {
                self.hits += 1;
                self.order.push_back((id, seq));
                self.map.get(key).map(|slot| slot.data.as_slice())
            }
            None => {
                self.misses += 1;
                None
            }
        }
    }

    /// Insert or replace. Returns `false` when the value is larger than the
    /// whole budget, in which case nothing is stored.
    pub fn insert(&mut self, key: &str, data: Vec<u8>) -> bool {
        if data.len() > self.budget {
            return false;
        }

        let replaced = self.map.remove_entry(key);
        if let Some((_, old)) = &replaced {
            self.bytes -= old.data.len();
        }
        while self.bytes + data.len() > self.budget {
            if !self.evict_one() {
                break;
            }
        }

        self.seq += 1;
        let seq = self.seq;
        let (key, id) = match replaced {
            Some((key, slot)) => (key, slot.id),
            None => {
                let key: Arc<str> = Arc::from(key);
                let id = match self.free.pop() {
                    Some(id) => {
                        self.keys[id as usize] = Some(Arc::clone(&key));
                        id
                    }
                    None => {
                        let id = self.keys.len() as u32;
                        self.keys.push(Some(Arc::clone(&key)));
                        id
                    }
                };
                (key, id)
            }
        };

        self.bytes += data.len();
        self.map.insert(
            key,
            Slot {
                data,
                seq,
                id,
            },
        );
        self.order.push_back((id, seq));
        true
    }

    fn evict_one(&mut self) -> bool {
        while let Some((id, seq)) = self.order.pop_front() {
            let Some(key) = self.keys.get(id as usize).and_then(|slot| slot.clone()) else {
                continue;
            };
            if let Some(slot) = self.map.get(key.as_ref()) {
                if slot.seq == seq {
                    let len = slot.data.len();
                    self.map.remove(key.as_ref());
                    self.bytes -= len;
                    self.keys[id as usize] = None;
                    self.free.push(id);
                    self.evictions += 1;
                    return true;
                }
            }
        }
        false
    }

    /// Overwrite every byte, then drop all structure.
    pub fn wipe(&mut self) {
        for (_, mut slot) in self.map.drain() {
            for byte in slot.data.iter_mut() {
                *byte = 0;
            }
        }
        self.order.clear();
        self.keys.clear();
        self.free.clear();
        self.bytes = 0;
        self.hits = 0;
        self.misses = 0;
    }

    /// Current counters.
    pub fn stats(&self) -> CacheStats {
        CacheStats {
            entries: self.map.len(),
            bytes: self.bytes,
            budget: self.budget,
            hits: self.hits,
            misses: self.misses,
            evictions: self.evictions,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_least_recently_used() {
        let mut cache = LruCache::new(10);
        assert!(cache.insert("a", vec![1; 4]));
        assert!(cache.insert("b", vec![2; 4]));
        // Touch a so b becomes the eviction candidate.
        assert!(cache.get("a").is_some());
        assert!(cache.insert("c", vec![3; 4]));

        assert!(cache.get("b").is_none());
        assert!(cache.get("a").is_some());
        assert!(cache.get("c").is_some());
        assert_eq!(cache.stats().evictions, 1);
        assert_eq!(cache.stats().bytes, 8);
    }

    #[test]
    fn refuses_oversized_values() {
        let mut cache = LruCache::new(8);
        assert!(!cache.insert("big", vec![0; 9]));
        assert_eq!(cache.stats().entries, 0);
        assert_eq!(cache.stats().bytes, 0);
    }

    #[test]
    fn counts_hits_and_misses() {
        let mut cache = LruCache::new(16);
        cache.insert("k", vec![1, 2, 3]);
        assert!(cache.get("k").is_some());
        assert!(cache.get("missing").is_none());
        let s = cache.stats();
        assert_eq!((s.hits, s.misses), (1, 1));
    }

    #[test]
    fn replacing_keeps_accounting_and_arena_small() {
        let mut cache = LruCache::new(16);
        for _ in 0..100 {
            cache.insert("k", vec![9; 4]);
        }
        assert_eq!(cache.stats().entries, 1);
        assert_eq!(cache.stats().bytes, 4);
        assert_eq!(cache.keys.len(), 1);
    }

    #[test]
    fn eviction_recycles_arena_slots() {
        let mut cache = LruCache::new(8);
        for i in 0..200 {
            cache.insert(&format!("key{i}"), vec![0u8; 4]);
        }

        let live = cache.keys.iter().filter(|slot| slot.is_some()).count();
        assert_eq!(live, cache.stats().entries);
        assert!(
            cache.keys.len() <= 4,
            "arena grew to {} slots",
            cache.keys.len()
        );
        assert_eq!(cache.free.len(), cache.keys.len() - live);
        assert!(cache.get("key0").is_none());
    }

    #[test]
    fn wipe_clears_everything() {
        let mut cache = LruCache::new(16);
        cache.insert("k", vec![9; 8]);
        cache.wipe();
        let s = cache.stats();
        assert_eq!(s.entries, 0);
        assert_eq!(s.bytes, 0);
        assert_eq!(s.hits, 0);
    }
}

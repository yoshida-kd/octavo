// Ported from unicode-collation 0.1.3.7 (Text.Collate.Trie),
// Copyright (c) 2021 John MacFarlane, BSD-2-Clause. See LICENSE in this directory.

use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Trie<T> {
    value: Option<T>,
    children: Option<BTreeMap<u32, Trie<T>>>,
}

impl<T> Default for Trie<T> {
    fn default() -> Self {
        Self::empty()
    }
}

impl<T> Trie<T> {
    pub fn empty() -> Self {
        Self {
            value: None,
            children: None,
        }
    }

    pub fn insert(&mut self, key: &[u32], val: T) {
        let mut node = self;
        for &c in key {
            node = node
                .children
                .get_or_insert_with(BTreeMap::new)
                .entry(c)
                .or_default();
        }
        node.value = Some(val);
    }

    pub fn alter<F>(&mut self, key: &[u32], f: F)
    where
        F: FnOnce(Option<T>) -> Option<T>,
    {
        let mut node = self;
        for &c in key {
            node = node
                .children
                .get_or_insert_with(BTreeMap::new)
                .entry(c)
                .or_default();
        }
        node.value = f(node.value.take());
    }

    pub fn unfold_trie(&self) -> Vec<(Vec<u32>, &T)> {
        let mut out = Vec::new();
        let mut prefix = Vec::new();
        self.unfold_rec(&mut prefix, &mut out);
        out
    }

    fn unfold_rec<'a>(&'a self, prefix: &mut Vec<u32>, out: &mut Vec<(Vec<u32>, &'a T)>) {
        if let Some(ref v) = self.value {
            out.push((prefix.clone(), v));
        }
        if let Some(ref map) = self.children {
            for (&k, child) in map {
                prefix.push(k);
                child.unfold_rec(prefix, out);
                prefix.pop();
            }
        }
    }

    /// Find the longest matching prefix of `codepoints` in this trie.
    /// Returns `(value, consumed_count, subtrie)`.
    pub fn match_longest_prefix(&self, codepoints: &[u32]) -> Option<(&T, usize, &Trie<T>)> {
        let mut best: Option<(&T, usize, &Trie<T>)> = None;
        let mut cur = self;
        for (i, &c) in codepoints.iter().enumerate() {
            let Some(ref map) = cur.children else {
                break;
            };
            let Some(subtrie) = map.get(&c) else {
                break;
            };
            let consumed = i + 1;
            if let Some(ref v) = subtrie.value {
                best = Some((v, consumed, subtrie));
            }
            cur = subtrie;
        }
        best
    }

    /// Return the sub-trie at the given branch if it exists and has a value.
    pub fn lookup_non_empty_child(&self, idx: u32) -> Option<(&T, &Trie<T>)> {
        let map = self.children.as_ref()?;
        let child = map.get(&idx)?;
        let val = child.value.as_ref()?;
        Some((val, child))
    }

    /// Merge `other` into `self` (entries in `other` overwrite entries in `self`),
    /// matching Haskell `trie1 <> trie2`.
    pub fn merge_from(&mut self, other: &Trie<T>)
    where
        T: Clone,
    {
        for (k, v) in other.unfold_trie() {
            self.insert(&k, v.clone());
        }
    }
}

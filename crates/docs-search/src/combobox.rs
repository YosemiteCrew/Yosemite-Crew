//! Local search results remain usable while an optional second ordering is pending.
use crate::{SearchMode, navigation::is_docs_href, rank, ranking::Index};
use serde::Deserialize;
use std::cmp::Ordering;
use yc_shared::ecma_whitespace;

const LIMIT: usize = 8;
pub const DEBOUNCE_MS: i32 = 120;

#[derive(Default, Debug, PartialEq, Eq, Clone, Copy)]
pub enum State {
    #[default]
    Idle,
    Loading,
    Unavailable,
    Ready,
}

#[derive(Default)]
pub struct SearchBox {
    state: State,
    index: Index,
    open: bool,
    query: String,
    generation: u64,
    results: Vec<usize>,
    active: Option<usize>,
}

pub struct Suggestion<'a> {
    pub href: &'a str,
    pub title: &'a str,
    pub section: &'a str,
}

#[derive(Debug, PartialEq)]
pub enum Key {
    Ignore,
    Update,
    Select,
    Follow(usize),
}

impl SearchBox {
    pub fn state(&self) -> State {
        self.state
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn expanded(&self) -> bool {
        self.open && !self.query.trim_matches(ecma_whitespace).is_empty()
    }

    /// The caller starts one index read on first focus or after a failed read.
    pub fn focus(&mut self) -> bool {
        self.open = true;
        if matches!(self.state, State::Idle | State::Unavailable) {
            self.state = State::Loading;
            return true;
        }
        false
    }

    pub fn load(&mut self, data: &[u8], compare: impl Fn(&str, &str) -> Ordering) {
        if self.state != State::Loading {
            return;
        }
        let Ok(index) = Index::parse(data) else {
            self.state = State::Unavailable;
            return;
        };
        if !index.links.iter().all(|l| is_docs_href(&l.href)) {
            self.state = State::Unavailable;
            return;
        }
        self.index = index;
        self.state = State::Ready;
        self.refresh(compare);
    }

    pub fn close(&mut self) {
        self.open = false;
        self.generation += 1;
    }

    pub fn input(&mut self, query: String, compare: impl Fn(&str, &str) -> Ordering) {
        self.open = true;
        self.query = query;
        self.refresh(compare);
    }

    fn refresh(&mut self, compare: impl Fn(&str, &str) -> Ordering) {
        self.active = None;
        self.generation += 1;
        self.results = rank(&self.index.docs, &self.query, SearchMode::Strict, compare)
            .into_iter()
            .take(LIMIT)
            .map(|hit| hit.index)
            .collect();
    }

    /// An earlier reply must not apply after the same query is entered again.
    pub fn request(&self) -> Option<(u64, &str)> {
        (self.state == State::Ready && self.expanded()).then_some((self.generation, &self.query))
    }

    pub fn order(
        &mut self,
        generation: u64,
        reply: &[u8],
        compare: impl Fn(&str, &str) -> Ordering,
    ) -> bool {
        #[derive(Deserialize)]
        struct Answer {
            order: Vec<String>,
        }
        if self.request().map(|(g, _)| g) != Some(generation) {
            return false;
        }
        let Ok(answer) = serde_json::from_slice::<Answer>(reply) else {
            return false;
        };
        let candidates = rank(
            &self.index.docs,
            &self.query,
            SearchMode::Candidates,
            compare,
        );
        let mut next = Vec::new();
        for href in answer.order {
            if let Some(hit) = candidates
                .iter()
                .rev()
                .find(|h| self.index.links[h.index].href == href)
                && !next.contains(&hit.index)
            {
                next.push(hit.index);
                if next.len() == LIMIT {
                    break;
                }
            }
        }
        if next.is_empty() {
            return false;
        }
        self.active = self.active.and_then(|selected| {
            let href = &self.index.links[self.results[selected]].href;
            next.iter().position(|&i| self.index.links[i].href == *href)
        });
        self.results = next;
        true
    }

    pub fn suggestions(&self) -> impl ExactSizeIterator<Item = Suggestion<'_>> {
        self.results.iter().map(|&i| Suggestion {
            title: &self.index.docs[i].title,
            section: &self.index.links[i].section,
            href: &self.index.links[i].href,
        })
    }

    pub fn active(&self) -> Option<usize> {
        self.active
    }

    pub fn key(&mut self, name: &str) -> Key {
        if name == "Escape" {
            self.close();
            self.active = None;
            return Key::Update;
        }
        if !self.expanded() || self.results.is_empty() {
            return Key::Ignore;
        }
        let last = self.results.len() - 1;
        self.active = Some(match name {
            "ArrowDown" => self.active.map_or(0, |i| (i + 1).min(last)),
            "ArrowUp" => self.active.unwrap_or_default().saturating_sub(1),
            "Home" => 0,
            "End" => last,
            "Enter" => return self.active.map_or(Key::Ignore, Key::Follow),
            _ => return Key::Ignore,
        });
        Key::Select
    }
}

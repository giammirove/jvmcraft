//! logSelection.cpp and logSelectionList.cpp: what -Xlog asks for.

use super::tags::{TagSet, TAGS};
use super::Level;

const MAX_TAGS: usize = 5;
const MAX_SELECTIONS: usize = 256;

#[derive(Clone, PartialEq)]
pub(super) struct Selection {
    tags: Vec<&'static str>,
    /// Also the sets with more tags than these.
    wildcard: bool,
    pub(super) level: Level,
}

impl Selection {
    pub(super) fn new(set: TagSet, wildcard: bool, level: Level) -> Selection { Selection { tags: set.tags().collect(), wildcard, level } }

    /// LogSelection::parse
    fn parse(text: &str, errors: &mut Vec<String>) -> Option<Selection> {
        let (tags, level) = match text.split_once('=') {
            None => (text, Level::Info),
            Some((tags, name)) => match Level::from_name(name) {
                Some(level) => (tags, level),
                None => {
                    let guess = closest(name, Level::NAMES[1..].iter().copied(), 0.4);
                    errors.push(format!("Invalid level '{name}' in log selection.{}", did_you_mean(guess)));
                    return None;
                }
            },
        };
        if tags == "all" { return Some(Selection { tags: vec![], wildcard: true, level }); }
        let (names, wildcard) = tags.strip_suffix('*').map_or((tags, false), |names| (names, true));
        let mut tags = vec![];
        for name in names.split('+') {
            let Some(tag) = TAGS.iter().copied().find(|tag| tag.eq_ignore_ascii_case(name)) else {
                errors.push(format!("Invalid tag '{name}' in log selection.{}", did_you_mean(closest(name, TAGS.iter().copied(), 0.5))));
                return None;
            };
            if tags.len() == MAX_TAGS {
                errors.push(format!("Too many tags in log selection '{names}' (can only have up to {MAX_TAGS} tags)."));
                return None;
            }
            tags.push(tag);
        }
        if let Some(tag) = tags.iter().enumerate().find_map(|(i, tag)| tags[..i].contains(tag).then_some(tag)) {
            errors.push(format!("Log selection contains duplicates of tag {tag}."));
            return None;
        }
        Some(Selection { tags, wildcard, level })
    }

    pub(super) fn selects(&self, set: TagSet) -> bool {
        (self.wildcard || self.tags.len() == set.tags().count()) && self.tags.iter().all(|tag| set.tags().any(|t| t == *tag))
    }

    fn sets_selected(&self) -> usize { TagSet::all().filter(|&set| self.selects(set)).count() }

    fn describe_tags(&self) -> String { format!("{}{}", self.tags.join("+"), if self.wildcard { "*" } else { "" }) }

    fn similarity(&self, other: &Selection) -> f64 {
        let common = self.tags.iter().filter(|tag| other.tags.contains(tag)).count();
        2.0 * common as f64 / (self.tags.len() + other.tags.len()) as f64
    }

    /// LogSelection::suggest_similar_matching
    fn similar(&self) -> Vec<Selection> {
        const CAP: usize = 5;
        const REQUIRED: f64 = 0.3;
        let mut found = vec![];
        if !self.wildcard {
            let wider = Selection { wildcard: true, ..self.clone() };
            if wider.sets_selected() > 0 { found.push(wider); }
        }
        for set in TagSet::all() {
            let mut selection = Selection::new(set, true, self.level);
            if selection.sets_selected() == 1 { selection.wildcard = false; }
            let score = self.similarity(&selection);
            if score < REQUIRED { continue; }
            if found.len() < CAP { found.push(selection); continue; }
            let (at, least) = found.iter().map(|s| self.similarity(s)).enumerate()
                .fold((0, 1.0), |least, (i, score)| if score < least.1 { (i, score) } else { least });
            if score > least { found[at] = selection; }
        }
        found.sort_by(|a, b| self.similarity(b).total_cmp(&self.similarity(a))
            .then(a.tags.len().cmp(&b.tags.len()))
            .then(b.sets_selected().cmp(&a.sets_selected())));
        found
    }
}

#[derive(Clone)]
pub(super) struct SelectionList(pub(super) Vec<Selection>);

impl SelectionList {
    pub(super) fn parse(text: &str, errors: &mut Vec<String>) -> Option<SelectionList> {
        let text = if text.is_empty() { "all" } else { text };
        let mut selections = vec![];
        for selection in text.split(',') {
            if selections.len() == MAX_SELECTIONS {
                errors.push(format!("Can not have more than {MAX_SELECTIONS} log selections in a single configuration."));
                return None;
            }
            selections.push(Selection::parse(selection, errors)?);
        }
        Some(SelectionList(selections))
    }

    /// The last one that selects the set counts.
    pub(super) fn level_for(&self, set: TagSet) -> Option<Level> { self.0.iter().rev().find(|s| s.selects(set)).map(|s| s.level) }

    /// LogDecorators::has_disabled_default_decorators: jit+inlining has none.
    pub(super) fn is_undecorated(&self) -> bool {
        self.0.iter().all(|s| ["jit", "inlining"].iter().all(|tag| s.tags.contains(tag)))
    }

    /// verify_selections
    pub(super) fn report_unmatched(&self, errors: &mut Vec<String>) {
        for selection in self.0.iter().filter(|s| s.sets_selected() == 0) {
            let similar: Vec<_> = selection.similar().iter().map(Selection::describe_tags).collect();
            let hint = if similar.is_empty() { String::new() } else { format!("Did you mean any of the following? {}", similar.join(" ")) };
            errors.push(format!("No tag set matches selection: {}. {hint}", selection.describe_tags()));
        }
    }
}

fn did_you_mean(guess: Option<&str>) -> String { guess.map_or_else(String::new, |guess| format!(" Did you mean '{guess}'?")) }

/// LogTag::fuzzy_match and LogLevel::fuzzy_match
fn closest(text: &str, names: impl Iterator<Item = &'static str>, required: f64) -> Option<&'static str> {
    let mut best = (required, None);
    for name in names {
        let score = similarity(name, text);
        if score >= best.0 { best = (score, Some(name)); }
    }
    best.1
}

/// StringUtils::similarity: pairs of letters that both have.
fn similarity(a: &str, b: &str) -> f64 {
    if a.is_empty() || b.is_empty() { return 0.0; }
    let hits = a.as_bytes().windows(2).filter(|pair| b.as_bytes().windows(2).any(|p| p == *pair)).count();
    2.0 * hits as f64 / (a.len() + b.len()) as f64
}

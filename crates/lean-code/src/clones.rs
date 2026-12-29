//! Named function bodies, normalized by syntax, and review candidates across files.

use super::{Lang, Unread, late, parse_source, shallow, too_many_indents};
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};
use std::time::Instant;
use tree_sitter::{
    Node, Parser, QueryCursor, QueryCursorOptions, QueryCursorState, StreamingIterator,
};

const MIN_TOKENS: usize = 40;
const MAX_TOKENS: usize = 4_000_000;
const MIN_SIMILARITY: usize = 80;

/// One occurrence. Only identifiers and locations survive the scan.
pub struct Member {
    pub path: String,
    pub name: String,
    pub line: usize,
    pub end_line: usize,
}

pub struct Group {
    pub gid: usize,
    pub tokens: usize,
    /// None for a Type 2 group, otherwise the similarity of a Type 3 pair.
    pub similarity: Option<f64>,
    pub members: Vec<usize>,
}

#[derive(Default)]
pub struct Report {
    pub members: Vec<Member>,
    pub groups: Vec<Group>,
    pub total_loc: usize,
    pub dup_loc: usize,
    pub clusters: usize,
    pub type3_capped: bool,
    pub type3_candidates: usize,
    pub type3_compared: usize,
}

#[derive(Default)]
pub struct Detector {
    vocabulary: HashMap<String, u16>,
    first_use: Vec<usize>,
    bodies: Vec<Vec<u16>>,
    token_count: usize,
    report: Report,
}

// Keep control-flow and declaration words distinct even as property names.
fn word(text: &str) -> &str {
    match text {
        "return" | "if" | "else" | "for" | "while" | "do" | "switch" | "case" | "break"
        | "continue" | "throw" | "catch" | "try" | "finally" | "new" | "function" | "let"
        | "const" | "var" | "class" | "this" | "self" | "type" | "enum" | "interface" | "async"
        | "await" | "in" | "from" | "as" | "static" | "default" | "void" | "true" | "false"
        | "null" | "delete" | "match" => text,
        _ => "id",
    }
}

fn body(mut node: Node<'_>) -> Option<Node<'_>> {
    // Assigned functions have a declaration or assignment as their definition.
    if let Some(value) = node
        .child_by_field_name("value")
        .or_else(|| node.child_by_field_name("right"))
    {
        node = value;
        while matches!(
            node.kind(),
            "as_expression" | "satisfies_expression" | "parenthesized_expression"
        ) {
            node = node.named_child(0)?;
        }
    }
    node.child_by_field_name("body")
}

impl Detector {
    /// Add one UTF-8 source file. A failed scan must be discarded.
    pub fn add(
        &mut self,
        path: &str,
        lang: Lang,
        src: &str,
        until: Instant,
    ) -> Result<(), &'static str> {
        if lang == Lang::Python && too_many_indents(src) {
            return Err("python-indent-limit");
        }
        let (language, query) = lang.compiled(false);
        let mut parser = Parser::new();
        parser.set_language(language).expect("a supported grammar");
        let tree = parse_source(lang, &mut parser, src, until).ok_or("truncated")?;
        shallow(&tree, until).map_err(|e| match e {
            Unread::Nesting => "nesting-limit",
            _ => "truncated",
        })?;
        let mut cursor = QueryCursor::new();
        let mut check = |_: &QueryCursorState| late(until);
        let mut matches = cursor.matches_with_options(
            query,
            tree.root_node(),
            src.as_bytes(),
            QueryCursorOptions::new().progress_callback(&mut check),
        );
        let mut functions = Vec::new();
        while let Some(m) = matches.next() {
            let (mut name, mut def) = (None, None);
            for c in m.captures() {
                match query.capture_names()[c.index as usize] {
                    "name" => name = Some(c.node),
                    "fn" | "method" => def = Some(c.node),
                    _ => {}
                }
            }
            if let (Some(name), Some(def)) = (name, def)
                && !name.is_missing()
                && let Some(block) = body(def)
            {
                functions.push((name, def, block));
            }
        }
        drop(matches);
        if cursor.did_exceed_match_limit() || late(until).is_break() {
            return Err("truncated");
        }
        // A single body can match multiple patterns. Prefer the binding in
        // `const outer = function inner() { ... }` by visiting names in source order.
        functions.sort_unstable_by_key(|(name, ..)| name.start_byte());
        let mut seen = HashSet::new();
        for (name, def, block) in functions {
            if !seen.insert(block.id()) {
                continue;
            }
            let line = def.start_position().row + 1;
            let end_line = def.end_position().row + 1;
            self.report.total_loc += end_line - line + 1;
            let mut tokens = self.normalize(block, src, until)?;
            // JS/TS assigned functions include their declaration terminator.
            if def.kind() == "variable_declarator" {
                let next = std::iter::successors(def.next_sibling(), Node::next_sibling)
                    .find(|n| !n.is_extra());
                if next.is_some_and(|n| n.kind() == ";" && !n.is_missing()) {
                    self.token(";", &mut tokens)?;
                }
            }
            if tokens.len() >= MIN_TOKENS {
                self.bodies.push(tokens);
                self.report.members.push(Member {
                    path: path.to_owned(),
                    name: src[name.byte_range()].into(),
                    line,
                    end_line,
                });
            }
        }
        Ok(())
    }

    /// Merge one file in path order, including the vocabulary of short bodies.
    pub fn merge(&mut self, mut file: Self) -> Result<(), &'static str> {
        let mut words: Vec<_> = file.vocabulary.into_iter().collect();
        words.sort_unstable_by_key(|&(_, id)| id);
        let mut ids = Vec::with_capacity(words.len());
        for (word, local) in words {
            let at = self.token_count + file.first_use[local as usize];
            ids.push(self.intern(&word, at)?);
        }
        self.token_count += file.token_count;
        if self.token_count > MAX_TOKENS {
            return Err("token-limit");
        }
        for token in file.bodies.iter_mut().flatten() {
            *token = ids[*token as usize];
        }
        self.bodies.extend(file.bodies);
        self.report.members.extend(file.report.members);
        self.report.total_loc += file.report.total_loc;
        Ok(())
    }

    fn token(&mut self, word: &str, tokens: &mut Vec<u16>) -> Result<(), &'static str> {
        self.token_count += 1;
        tokens.push(self.intern(word, self.token_count)?);
        Ok(())
    }

    fn intern(&mut self, word: &str, at: usize) -> Result<u16, &'static str> {
        // Preserve which limit is hit first, even when a file crosses both.
        if at > MAX_TOKENS {
            return Err("token-limit");
        }
        let id = match self.vocabulary.get(word) {
            Some(&id) => id,
            None => {
                let id = u16::try_from(self.vocabulary.len()).map_err(|_| "vocabulary-limit")?;
                self.first_use.push(at);
                self.vocabulary.insert(word.to_owned(), id);
                id
            }
        };
        Ok(id)
    }

    // JS test harnesses often contain a program in a template literal. Keep
    // its structure and walk interpolations normally, without storing its text.
    fn fragment(&mut self, mut text: &str, tokens: &mut Vec<u16>) -> Result<(), &'static str> {
        while let Some(first) = text.chars().next() {
            let mut end = first.len_utf8();
            if first.is_alphanumeric() || first == '_' {
                end = text
                    .find(|c: char| !c.is_alphanumeric() && c != '_')
                    .unwrap_or(text.len());
                self.token(
                    if first.is_ascii_digit() {
                        "num"
                    } else {
                        word(&text[..end])
                    },
                    tokens,
                )?;
            } else if first == '"' {
                end = text[1..].find('"').map_or(text.len(), |i| i + 2);
                self.token("\"", tokens)?;
            } else if !first.is_whitespace() {
                self.token(&text[..end], tokens)?;
            }
            text = &text[end..];
        }
        Ok(())
    }

    // Walk the syntax tree without recursion. Comments have no tokens.
    fn normalize(
        &mut self,
        node: Node,
        src: &str,
        until: Instant,
    ) -> Result<Vec<u16>, &'static str> {
        let mut cursor = node.walk();
        let mut tokens = Vec::new();
        loop {
            if late(until).is_break() {
                return Err("truncated");
            }
            let n = cursor.node();
            match n.kind() {
                _ if n.is_extra() || n.is_missing() => {}
                k if n.child_count() == 0
                    && (k.ends_with("identifier")
                        || k == "shorthand_property_identifier_pattern") =>
                {
                    self.token(word(&src[n.byte_range()]), &mut tokens)?;
                }
                "predefined_type" if &src[n.byte_range()] != "void" => {
                    self.token("id", &mut tokens)?
                }
                "number" | "integer" | "float" | "integer_literal" | "float_literal"
                | "int_literal" | "imaginary_literal" => self.token("num", &mut tokens)?,
                "string_fragment" => self.fragment(&src[n.byte_range()], &mut tokens)?,
                "string"
                | "string_literal"
                | "raw_string_literal"
                | "interpreted_string_literal"
                | "char_literal"
                | "rune_literal"
                | "regex" => {
                    let quote = match src.as_bytes()[n.start_byte()] {
                        b'\'' => "'",
                        b'`' => "`",
                        _ => "\"",
                    };
                    self.token(quote, &mut tokens)?;
                }
                _ if cursor.goto_first_child() => continue,
                _ => {
                    let text = &src[n.byte_range()];
                    if text.len() > 1 && text.bytes().all(|b| b.is_ascii_punctuation()) {
                        for i in 0..text.len() {
                            self.token(&text[i..i + 1], &mut tokens)?;
                        }
                    } else if !text.trim().is_empty() {
                        self.token(text, &mut tokens)?;
                    }
                }
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    return Ok(tokens);
                }
            }
        }
    }
}

impl Detector {
    pub fn finish(self, until: Instant) -> Result<Report, &'static str> {
        self.finish_with_budget(until, 2_000_000_000)
    }

    fn finish_with_budget(
        mut self,
        until: Instant,
        postings: usize,
    ) -> Result<Report, &'static str> {
        let out = &mut self.report;
        let mut components: Vec<_> = (0..self.bodies.len()).collect();
        let mut exact = HashMap::new();
        let mut representatives = Vec::new();
        let mut buckets = Vec::new();
        for (i, tokens) in self.bodies.iter().enumerate() {
            let slot = *exact.entry(tokens).or_insert_with(|| {
                representatives.push(i);
                buckets.push(Vec::new());
                buckets.len() - 1
            });
            components[i] = representatives[slot];
            buckets[slot].push(i);
        }
        for members in buckets.into_iter().filter(|b| b.len() > 1) {
            let gid = members[0];
            out.groups.push(Group {
                gid,
                tokens: self.bodies[gid].len(),
                similarity: None,
                members,
            });
        }
        out.groups.sort_by_key(|g| std::cmp::Reverse(g.tokens));
        let exact_count = out.groups.len();
        // Keep scan order for ties. Exact groups retain their original representatives.
        representatives.sort_by_key(|&i| std::cmp::Reverse(self.bodies[i].len()));
        out.type3_candidates = representatives.len();
        out.type3_compared = near_pairs(
            &self.bodies,
            &representatives,
            &mut out.groups,
            until,
            postings,
        );
        out.type3_capped = out.type3_compared < out.type3_candidates;
        out.groups[exact_count..].sort_unstable_by_key(|g| (g.members[0], g.members[1]));
        // Type 3 pairs can form a chain. Deduct one longest occurrence per
        // component, rather than counting a member again for each neighbour.
        for pair in out.groups.iter().filter(|g| g.similarity.is_some()) {
            let a = root(&mut components, pair.members[0]);
            let b = root(&mut components, pair.members[1]);
            components[b] = a;
        }
        let mut clusters = HashMap::new();
        let mut longest = Vec::new();
        for g in &mut out.groups {
            let id = root(&mut components, g.gid);
            g.gid = *clusters.entry(id).or_insert_with(|| {
                longest.push(0);
                longest.len() - 1
            });
        }
        out.clusters = clusters.len();
        for (i, member) in out.members.iter().enumerate() {
            if let Some(&id) = clusters.get(&root(&mut components, i)) {
                let lines = member.end_line - member.line + 1;
                out.dup_loc += lines;
                longest[id] = longest[id].max(lines);
            }
        }
        out.dup_loc -= longest.iter().sum::<usize>();
        if late(until).is_break() {
            return Err("truncated");
        }
        Ok(self.report)
    }
}

fn root(parents: &mut [usize], mut i: usize) -> usize {
    while parents[i] != i {
        parents[i] = parents[parents[i]];
        i = parents[i];
    }
    i
}

// Only used for the packed u128 keys below. Mix all five tokens into the
// high half of the product. The map checks equality on the full key.
#[derive(Default)]
struct RunHasher(u64);

impl Hasher for RunHasher {
    fn write(&mut self, bytes: &[u8]) {
        let key = u128::from_ne_bytes(bytes.try_into().expect("a packed five-token run"));
        self.0 = (key.wrapping_mul(0x9e3779b97f4a7c15_f39cc0605cedc835) >> 64) as u64;
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

// Following the reference detector's operating point, compare sets of
// five-token runs first. Count intersections directly via the inverted
// index, once per distinct run per body, without materializing all pairs.
fn near_pairs(
    bodies: &[Vec<u16>],
    reps: &[usize],
    groups: &mut Vec<Group>,
    until: Instant,
    mut postings: usize,
) -> usize {
    let mut runs = HashMap::<u128, usize, BuildHasherDefault<RunHasher>>::default();
    // Positions fit in u32: at most MAX_TOKENS / MIN_TOKENS bodies.
    let mut index: Vec<Vec<u32>> = Vec::new();
    let mut sizes = vec![0usize; reps.len()];
    let mut hits = vec![0usize; reps.len()];
    let mut candidates = Vec::new();
    let mut words = 128_000_000;
    let mut pairs = 0;
    let mut low = 0;
    for (pos, &j) in reps.iter().enumerate() {
        let b = &bodies[j];
        // Earlier bodies are at least as long. Once too long, they stay so.
        while 7 * bodies[reps[low]].len() > 10 * b.len() {
            low += 1;
        }
        for (offset, seed) in b.windows(5).enumerate() {
            if offset % 1024 == 0 && late(until).is_break() {
                return pos;
            }
            let key = seed.iter().fold(0u128, |k, &t| (k << 16) | u128::from(t));
            let id = *runs.entry(key).or_insert_with(|| {
                index.push(Vec::new());
                index.len() - 1
            });
            let ids = &mut index[id];
            if ids.last() == Some(&(pos as u32)) {
                continue;
            }
            let eligible = &ids[ids.partition_point(|&p| (p as usize) < low)..];
            if eligible.len() > postings {
                return pos;
            }
            postings -= eligible.len();
            for &p in eligible {
                let i = p as usize;
                if hits[i] == 0 {
                    candidates.push(i);
                }
                hits[i] += 1;
            }
            ids.push(pos as u32);
            sizes[pos] += 1;
        }
        let mut masks = None;
        for prev in candidates.drain(..) {
            let intersection = std::mem::take(&mut hits[prev]);
            let union = sizes[prev] + sizes[pos] - intersection;
            if 5 * intersection < 2 * union {
                continue;
            }
            let i = reps[prev];
            let a = &bodies[i];
            let work = b.len().div_ceil(64) * a.len();
            if work > words || pairs == 10_000 || late(until).is_break() {
                return pos;
            }
            words -= work;
            let common = masks.get_or_insert_with(|| Masks::new(b)).lcs(a);
            let sum = a.len() + b.len();
            if 200 * common >= MIN_SIMILARITY * sum {
                pairs += 1;
                groups.push(Group {
                    gid: i.min(j),
                    tokens: a.len(),
                    similarity: Some((200.0 * common as f64 / sum as f64).round() / 100.0),
                    members: vec![i.min(j), i.max(j)],
                });
            }
        }
    }
    reps.len()
}

// Reuse the bit masks of one body across all its candidate pairs.
struct Masks {
    width: usize,
    bits: Vec<Vec<u64>>,
}

impl Masks {
    fn new(tokens: &[u16]) -> Self {
        let width = tokens.len().div_ceil(64);
        let size = usize::from(*tokens.iter().max().unwrap_or(&0)) + 1;
        let mut bits = vec![Vec::new(); size];
        for (i, &token) in tokens.iter().enumerate() {
            let mask = &mut bits[usize::from(token)];
            if mask.is_empty() {
                mask.resize(width, 0);
            }
            mask[i / 64] |= 1 << (i % 64);
        }
        Self { width, bits }
    }

    // Bit-parallel longest common subsequence. Set bits record where a row of
    // the LCS table increases. Subtracting the shifted row selects the earliest
    // matching position in each interval, carrying the borrow across words.
    fn lcs(&self, tokens: &[u16]) -> usize {
        let mut row = vec![0u64; self.width];
        for &token in tokens {
            let Some(mask) = self.bits.get(usize::from(token)) else {
                continue;
            };
            let (mut shift, mut borrow) = (1, false);
            for (word, m) in row.iter_mut().zip(mask) {
                let x = *word | m;
                let y = (*word << 1) | shift;
                shift = *word >> 63;
                let (diff, first) = x.overflowing_sub(y);
                let (diff, second) = diff.overflowing_sub(u64::from(borrow));
                borrow = first || second;
                *word = x & !diff;
            }
        }
        row.iter().map(|n| n.count_ones() as usize).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn masks_agree_with_dynamic_programming_across_words() {
        let a: Vec<u16> = (0..194).map(|n| (n * 5 + n / 11) % 13).collect();
        let b: Vec<u16> = (0..211).map(|n| (n * 7 + n / 9) % 17).collect();
        for len in [0, 1, 63, 64, 65, 128, 194] {
            let mut row = vec![0; b.len() + 1];
            for &x in &a[..len] {
                let mut prev = 0;
                for (j, &y) in b.iter().enumerate() {
                    let old = row[j + 1];
                    row[j + 1] = if x == y { prev + 1 } else { row[j].max(old) };
                    prev = old;
                }
            }
            assert_eq!(Masks::new(&a[..len]).lcs(&b), row[b.len()]);
        }
    }

    #[test]
    fn only_fully_compared_distinct_bodies_count() {
        for (budget, compared, capped) in [(0, 1, true), (1, 2, false)] {
            let mut other = vec![1; 40];
            other[0] = 2;
            let d = Detector {
                bodies: vec![vec![1; 40], vec![1; 40], other],
                ..Detector::default()
            };
            let r = d
                .finish_with_budget(Instant::now() + Duration::from_secs(5), budget)
                .unwrap();
            assert_eq!(r.type3_candidates, 2);
            assert_eq!(r.type3_compared, compared);
            assert_eq!(r.type3_capped, capped);
        }
    }

    #[test]
    fn longest_first_with_stable_ties_and_scan_order_pairs() {
        let scan = |budget| {
            let mut tied = vec![1; 99];
            tied[0] = 2;
            let d = Detector {
                bodies: vec![vec![1; 40], vec![1; 99], vec![1; 40], vec![1; 100], tied],
                ..Detector::default()
            };
            d.finish_with_budget(Instant::now() + Duration::from_secs(5), budget)
                .unwrap()
        };
        let cut = scan(1);
        assert!(cut.type3_capped);
        assert_eq!((cut.type3_compared, cut.type3_candidates), (2, 4));
        assert_eq!(cut.groups.len(), 2);
        assert_eq!(cut.groups[0].members, [0, 2]);
        assert_eq!(cut.groups[1].members, [1, 3]);

        // No visits for the 40-token body, even though it shares a run.
        let full = scan(3);
        assert!(!full.type3_capped);
        let pairs: Vec<_> = full.groups[1..]
            .iter()
            .map(|g| g.members.as_slice())
            .collect();
        assert_eq!(pairs, [[1, 3], [1, 4], [3, 4]]);
    }

    #[test]
    fn type_three_limit_preserves_exact_groups() {
        let mut d = Detector::default();
        let mut body = vec![1; 100_000];
        let mut heads = vec![body.clone(), body.clone()];
        body[0] = 2;
        heads.push(body);
        for (i, tokens) in heads.into_iter().enumerate() {
            d.bodies.push(tokens);
            d.report.members.push(Member {
                path: "x.py".into(),
                name: format!("f{i}"),
                line: i + 1,
                end_line: i + 1,
            });
            d.report.total_loc += 1;
        }
        let r = d.finish(Instant::now() + Duration::from_secs(5)).unwrap();
        assert!(r.type3_capped);
        assert_eq!((r.type3_compared, r.type3_candidates), (1, 2));
        assert_eq!(r.groups.len(), 1);
        assert_eq!(r.groups[0].members, [0, 1]);
        assert_eq!(r.dup_loc, 1);
    }

    #[test]
    fn merging_preserves_first_use_and_counts_short_bodies() {
        let mut d = Detector::default();
        d.token("a", &mut Vec::new()).unwrap();
        let mut part = Detector::default();
        let mut tokens = Vec::new();
        for word in ["b", "a", "b"] {
            part.token(word, &mut tokens).unwrap();
        }
        part.bodies.push(tokens);
        d.merge(part).unwrap();
        assert_eq!(d.bodies, [vec![1, 0, 1]]);
        assert_eq!(d.token_count, 4);

        d.token_count = MAX_TOKENS - 1;
        let mut short = Detector::default();
        for _ in 0..2 {
            short.token("a", &mut Vec::new()).unwrap();
        }
        assert_eq!(d.merge(short), Err("token-limit"));
    }

    #[test]
    fn exhausted_scan_never_reports_a_clean_result() {
        let mut d = Detector {
            token_count: MAX_TOKENS,
            ..Detector::default()
        };
        assert_eq!(d.token("id", &mut Vec::new()), Err("token-limit"));
        assert!(matches!(d.finish(Instant::now()), Err("truncated")));
    }
}

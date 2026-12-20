//! Finding a file by name: the letters typed, in order, anywhere in its
//! path, the best matches first.

/// How many matches are kept, best first.
const KEEP: usize = 200;

/// A path that matches, and where: the indices of its matched characters.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    /// Index into the list searched.
    pub item: usize,
    pub score: i64,
    pub positions: Vec<usize>,
}

/// The finder's window: what is typed and what it matches.
#[derive(Debug, Default)]
pub struct Finder {
    /// What is typed, and the place in the list of `hits`.
    pub prompt: crate::prompt::Prompt,
    pub hits: Vec<Hit>,
    /// How many paths match in all, `hits` holds the best of them.
    pub total: usize,
    /// The typed letters read as the keys of a Latin layout, when only they
    /// found something (`сфке` typed for `cart`).
    pub as_latin: Option<String>,
}

fn is_boundary(c: char) -> bool {
    matches!(c, '/' | '_' | '-' | '.' | ' ')
}

/// How well `query` matches `path`, and where; `None` if its letters are not
/// all in it, in order. Lower-case letters match either case; with an
/// upper-case one in the query the case counts (smart case).
pub fn score(query: &str, path: &str) -> Option<(i64, Vec<usize>)> {
    if query.is_empty() {
        return Some((0, Vec::new()));
    }
    let exact = query.chars().any(char::is_uppercase);
    let fold = |c: char| {
        if exact {
            c
        } else {
            c.to_lowercase().next().unwrap_or(c)
        }
    };
    let q: Vec<char> = query.chars().map(fold).collect();
    let p: Vec<char> = path.chars().collect();
    let pf: Vec<char> = p.iter().map(|&c| fold(c)).collect();
    let name_start = p.iter().rposition(|&c| c == '/').map_or(0, |i| i + 1);
    // In the file's name if the letters are all there, else anywhere.
    [name_start, 0]
        .into_iter()
        .filter_map(|from| align(&q, &pf, from))
        .map(|pos| (rate(&p, &pos, name_start), pos))
        .max_by_key(|(s, _)| *s)
}

/// Where the letters of `q` are in `p` from `from` on: the first place
/// they all are, in order, then the shortest stretch before it that holds
/// them.
fn align(q: &[char], p: &[char], from: usize) -> Option<Vec<usize>> {
    let mut qi = 0;
    let mut end = None;
    for (i, &c) in p.iter().enumerate().skip(from) {
        if c == q[qi] {
            qi += 1;
            if qi == q.len() {
                end = Some(i);
                break;
            }
        }
    }
    let end = end?;
    let mut positions = vec![0; q.len()];
    let mut qi = q.len();
    for i in (from..=end).rev() {
        if p[i] == q[qi - 1] {
            qi -= 1;
            positions[qi] = i;
            if qi == 0 {
                break;
            }
        }
    }
    Some(positions)
}

/// The score of a match at `positions`: letters at the start of a word or
/// next to each other count more, gaps less, a match in the name more than
/// in the folders, a long path a little less.
fn rate(p: &[char], positions: &[usize], name_start: usize) -> i64 {
    let mut s: i64 = 0;
    for (k, &i) in positions.iter().enumerate() {
        s += 16;
        match i.checked_sub(1).map(|j| p[j]) {
            None | Some('/') => s += 16,
            Some(c) if is_boundary(c) => s += 14,
            Some(c) if c.is_lowercase() && p[i].is_uppercase() => s += 12,
            _ => {}
        }
        if k > 0 {
            let gap = i - positions[k - 1] - 1;
            if gap == 0 {
                s += 8;
            } else {
                s -= 3 + gap.min(20) as i64;
            }
        }
    }
    if positions[0] >= name_start {
        s += 20;
    }
    s - (p.len() / 8) as i64
}

impl Finder {
    /// Matches the query against `paths`. An empty query lists `first` (the
    /// changed files), then the others in order.
    pub fn update(&mut self, paths: &[String], first: &[usize]) {
        self.prompt.rewind();
        self.as_latin = None;
        let query = self.prompt.query.clone();
        if query.is_empty() {
            let mut seen = vec![false; paths.len()];
            let mut hits = Vec::new();
            for &i in first.iter().filter(|&&i| i < paths.len()) {
                if !seen[i] {
                    seen[i] = true;
                    hits.push(i);
                }
            }
            hits.extend((0..paths.len()).filter(|&i| !seen[i]));
            self.total = paths.len();
            self.hits = hits
                .into_iter()
                .take(KEEP)
                .map(|item| Hit {
                    item,
                    score: 0,
                    positions: Vec::new(),
                })
                .collect();
            return;
        }
        self.search(paths, first, &query);
        if self.total == 0 {
            let latin = crate::keys::latin_str(&query);
            if latin != query {
                self.search(paths, first, &latin);
                if self.total > 0 {
                    self.as_latin = Some(latin);
                }
            }
        }
    }

    /// Matches `query`; at an equal score, the files of `first` (the
    /// changed ones) come first, then by path.
    fn search(&mut self, paths: &[String], first: &[usize], query: &str) {
        let mut changed = vec![false; paths.len()];
        for &i in first {
            if let Some(c) = changed.get_mut(i) {
                *c = true;
            }
        }
        let mut hits: Vec<Hit> = paths
            .iter()
            .enumerate()
            .filter_map(|(item, p)| {
                score(query, p).map(|(score, positions)| Hit {
                    item,
                    score,
                    positions,
                })
            })
            .collect();
        self.total = hits.len();
        hits.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| changed[b.item].cmp(&changed[a.item]))
                .then_with(|| paths[a.item].cmp(&paths[b.item]))
        });
        hits.truncate(KEEP);
        self.hits = hits;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn best(query: &str, paths: &[&str]) -> Vec<String> {
        let paths: Vec<String> = paths.iter().map(|s| s.to_string()).collect();
        let mut f = Finder {
            prompt: crate::prompt::Prompt {
                query: query.into(),
                ..Default::default()
            },
            ..Finder::default()
        };
        f.update(&paths, &[]);
        f.hits.iter().map(|h| paths[h.item].clone()).collect()
    }

    #[test]
    fn letters_in_order() {
        assert!(score("crt", "src/cart.ts").is_some());
        assert!(score("tcr", "src/cart.ts").is_none());
        assert_eq!(score("cart", "src/cart.ts").unwrap().1, vec![4, 5, 6, 7]);
    }

    #[test]
    fn the_name_counts_most() {
        let paths = [
            "docs/cart/notes.md",
            "src/cart.ts",
            "src/catalog/article.ts",
            "tests/cart_test.ts",
        ];
        assert_eq!(
            best("cart", &paths),
            [
                "src/cart.ts",
                "tests/cart_test.ts",
                "docs/cart/notes.md",
                "src/catalog/article.ts"
            ]
        );
    }

    #[test]
    fn word_starts_count() {
        assert_eq!(
            best("ui", &["src/build.rs", "src/ui.rs", "src/user_input.rs"])[0],
            "src/ui.rs"
        );
        assert_eq!(
            best("ui", &["src/build.rs", "src/user_input.rs"])[0],
            "src/user_input.rs"
        );
    }

    #[test]
    fn smart_case() {
        assert!(score("readme", "README.md").is_some());
        assert!(score("README", "readme.md").is_none());
        assert!(score("Cart", "src/Cart.ts").is_some());
    }

    #[test]
    fn equal_scores_go_by_path() {
        assert_eq!(best("a", &["b/a", "a/a"]), ["a/a", "b/a"]);
    }

    #[test]
    fn changed_files_first_at_an_equal_score() {
        let paths: Vec<String> = ["a/cart.ts", "b/cart.ts", "c/cart.ts"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let mut f = Finder::default();
        f.prompt.query = "cart".into();
        f.update(&paths, &[2]);
        let items: Vec<usize> = f.hits.iter().map(|h| h.item).collect();
        assert_eq!(items, [2, 0, 1]);
    }

    #[test]
    fn empty_query_lists_the_changes_first() {
        let paths: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        let mut f = Finder::default();
        f.update(&paths, &[2, 0]);
        let items: Vec<usize> = f.hits.iter().map(|h| h.item).collect();
        assert_eq!(items, [2, 0, 1]);
        assert_eq!(f.total, 3);
    }

    #[test]
    fn typed_in_the_wrong_layout() {
        let paths = vec!["src/cart.ts".to_string()];
        let mut f = Finder {
            prompt: crate::prompt::Prompt {
                query: "сфке".into(),
                ..Default::default()
            },
            ..Finder::default()
        };
        f.update(&paths, &[]);
        assert_eq!(f.total, 1);
        assert_eq!(f.as_latin.as_deref(), Some("cart"));
    }
}

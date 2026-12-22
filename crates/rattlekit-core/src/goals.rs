//! Finds where on its line a goal comes from.
//!
//! The compiler prints a goal's line but not its column, so this reads the goal's name, which the
//! compiler builds from what made it (see `rattle/compiler/proving/derivation/README.md`, Goals):
//!
//! | Goal | Comes from | Range |
//! |---|---|---|
//! | `loop-i-init`, `loop-i-preserved`, `loop-i-smaller`, .. | the loop | `while ..`, `loop`, `for ..` up to its `{` |
//! | `returns-..` | a return | `return ..` up to its `;`, or the line |
//! | `in_bounds-a` | an index | `a[..]` |
//! | `overflow_add-sum`, `nonzero_div-q`, `cast-small`, `not_nan_mul-x` | an operator whose value goes to that variable | what is assigned to it |
//! | `CALLEE-requires..`, `CALLEE-..` | a call | `callee(..)` |
//! | `invariant_of-x` | a value whose type has an invariant | `x` |
//! | `prove` | `prove! { .. }` | the macro |
//!
//! Anything else gets the line's text without its indentation.

/// What a goal asks, in words, from its name; `None` if the name is of no known form.
pub fn summary(goal: &str) -> Option<String> {
    if let Some(rest) = goal.strip_prefix("loop-") {
        let mut parts = rest.rsplitn(2, '-');
        let what = parts.next()?;
        let var = parts.next().unwrap_or("?");
        return Some(match what {
            "init" => format!("loop `{var}`'s invariant is not proved on entry"),
            "preserved" => format!("loop `{var}`'s invariant is not proved to be kept by each turn"),
            "smaller" => format!("loop `{var}`'s measure is not proved to decrease"),
            "finite" => format!("loop `{var}`'s iterator is not proved finite"),
            "bounded" => format!("loop `{var}`'s measure is not proved to start within its bound"),
            "settled" => format!("loop `{var}`'s measure may depend on a borrow's last value"),
            other => format!("loop `{var}`: `{other}` is not proved"),
        });
    }
    if let Some(rest) = goal.strip_prefix("returns") {
        return Some(match rest.split_once("clause-") {
            Some((_, clause)) => format!("`ensures {clause}` is not proved at this return"),
            None => "the `ensures` is not proved at this return".to_string(),
        });
    }
    if goal == "prove" || goal.starts_with("prove-") {
        return Some("this `prove!` is not proved".into());
    }
    let (kind, var) = goal.split_once('-')?;
    if kind.starts_with("in_bounds") {
        return Some(format!("the index into `{var}` may be out of bounds"));
    }
    // The compiler names a value that no variable takes `result`.
    let goes_to = |what: &str| if var == "result" { String::new() } else { format!(" ({what} goes to `{var}`)") };
    if let Some(op) = kind.strip_prefix("overflow_") {
        let op = match op {
            "add" => "addition",
            "sub" => "subtraction",
            "mul" => "multiplication",
            "neg" => "negation",
            "div" => "division",
            other => return Some(format!("this `{other}` may overflow{}", goes_to("its value"))),
        };
        return Some(format!("this {op} may overflow{}", goes_to("its value")));
    }
    if kind.starts_with("nonzero") {
        return Some(format!("the divisor may be zero{}", goes_to("the result")));
    }
    if kind.starts_with("not_nan") {
        return Some(format!("this float operation may give NaN{}", goes_to("its value")));
    }
    if kind == "cast" {
        return Some(format!("the value may not fit the cast to `{var}`'s type"));
    }
    if kind == "invariant_of" {
        return Some(format!("`{var}`'s type invariant is not proved here"));
    }
    if let Some(clause) = var.strip_prefix("requires") {
        return Some(match clause.strip_prefix("-clause-") {
            Some(name) => format!("`{kind}`'s `requires {name}` is not proved at this call"),
            None => format!("`{kind}`'s `requires` is not proved at this call"),
        });
    }
    if var.ends_with("ends") {
        return Some(format!("the call to `{kind}` is not proved to end"));
    }
    None
}

/// A range in characters within one line: `[start, end)`.
pub type Columns = (usize, usize);

pub fn columns(line: &str, goal: &str) -> Columns {
    let chars: Vec<char> = line.chars().collect();
    try_columns(&chars, goal).unwrap_or_else(|| whole_line(&chars))
}

fn whole_line(chars: &[char]) -> Columns {
    let start = chars.iter().position(|c| !c.is_whitespace()).unwrap_or(0);
    let mut end = chars.len();
    while end > start && chars[end - 1].is_whitespace() {
        end -= 1;
    }
    // A trailing `{` opens a block; it is no part of the statement.
    if end > start + 1 && chars[end - 1] == '{' {
        end -= 1;
        while end > start && chars[end - 1].is_whitespace() {
            end -= 1;
        }
    }
    if end <= start {
        (0, chars.len().max(1))
    } else {
        (start, end)
    }
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Finds `word` as a whole identifier, from `from`.
fn find_word(chars: &[char], word: &str, from: usize) -> Option<usize> {
    let w: Vec<char> = word.chars().collect();
    if w.is_empty() || w.len() > chars.len() {
        return None;
    }
    (from..=chars.len() - w.len()).find(|&i| {
        chars[i..i + w.len()] == w[..]
            && (i == 0 || !is_ident(chars[i - 1]))
            && chars.get(i + w.len()).map_or(true, |&c| !is_ident(c))
    })
}

/// The index just past the bracket that closes the one at `open`.
fn close_of(chars: &[char], open: usize) -> usize {
    let (o, c) = match chars[open] {
        '(' => ('(', ')'),
        '[' => ('[', ']'),
        '{' => ('{', '}'),
        _ => return open + 1,
    };
    let mut depth = 0;
    for (i, &ch) in chars.iter().enumerate().skip(open) {
        if ch == o {
            depth += 1;
        } else if ch == c {
            depth -= 1;
            if depth == 0 {
                return i + 1;
            }
        }
    }
    chars.len()
}

/// From `start` to before the statement's `;` (or the end of the line, or a `{` that opens a block).
fn to_statement_end(chars: &[char], start: usize) -> usize {
    let mut depth = 0i32;
    let mut end = chars.len();
    for (i, &c) in chars.iter().enumerate().skip(start) {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            ';' if depth <= 0 => {
                end = i;
                break;
            }
            '/' if chars.get(i + 1) == Some(&'/') => {
                end = i;
                break;
            }
            _ => {}
        }
    }
    while end > start && chars[end - 1].is_whitespace() {
        end -= 1;
    }
    end
}

fn try_columns(chars: &[char], goal: &str) -> Option<Columns> {
    // loop-VAR-...: the loop's head.
    if let Some(rest) = goal.strip_prefix("loop-") {
        let label = rest.split('-').next().unwrap_or("");
        let label_at = {
            let pat: Vec<char> = format!("'{label}:").chars().collect();
            (0..chars.len()).find(|&i| chars[i..].starts_with(&pat))
        };
        let keyword = ["while", "loop", "for"].iter().filter_map(|k| find_word(chars, k, 0)).min()?;
        let start = label_at.filter(|&l| l < keyword).unwrap_or(keyword);
        let open = (keyword..chars.len()).rev().find(|&i| chars[i] == '{');
        let mut end = match open {
            Some(o) if o > keyword => o,
            _ => chars.len(),
        };
        while end > start && chars[end - 1].is_whitespace() {
            end -= 1;
        }
        return Some((start, end.max(start + 1)));
    }
    // returns-...: a return statement.
    if goal.starts_with("returns") {
        if let Some(r) = find_word(chars, "return", 0) {
            return Some((r, to_statement_end(chars, r)));
        }
        return None;
    }
    // prove: prove! { .. }
    if goal == "prove" || goal.starts_with("prove-") {
        let p = find_word(chars, "prove", 0)?;
        let end = to_statement_end(chars, p);
        return Some((p, end));
    }
    let (kind, var) = goal.split_once('-').unwrap_or((goal, ""));
    // in_bounds-a: a[..]
    if kind == "in_bounds" || kind.starts_with("in_bounds") {
        let mut from = 0;
        while let Some(i) = find_word(chars, var, from) {
            let after = i + var.chars().count();
            if chars.get(after) == Some(&'[') {
                return Some((i, close_of(chars, after)));
            }
            from = i + 1;
        }
        // An index into an expression: the first `[`.
        if let Some(open) = chars.iter().position(|&c| c == '[') {
            let start = (0..open).rev().take_while(|&i| is_ident(chars[i]) || chars[i] == '.').last().unwrap_or(open);
            return Some((start, close_of(chars, open)));
        }
        return None;
    }
    // overflow_add-x, nonzero_div-x, cast-x, not_nan_mul-x, shift..-x: what is assigned to `x`.
    let is_operator = kind.starts_with("overflow")
        || kind.starts_with("nonzero")
        || kind.starts_with("not_nan")
        || kind == "cast"
        || kind.starts_with("shift")
        || kind.starts_with("negative");
    if is_operator && !var.is_empty() {
        let var = var.split('-').next().unwrap_or(var);
        if let Some(i) = find_word(chars, var, 0) {
            // `let x = rhs;`, `x = rhs;`, `x += rhs;`
            let mut j = i + var.chars().count();
            while j < chars.len() && chars[j] != '=' && chars[j] != ';' {
                j += 1;
            }
            if j < chars.len() && chars[j] == '=' && chars.get(j + 1) != Some(&'=') {
                let compound = j > 0 && "+-*/%<>&|^".contains(chars[j - 1]);
                let mut s = j + 1;
                while s < chars.len() && chars[s].is_whitespace() {
                    s += 1;
                }
                if compound {
                    return Some((i, to_statement_end(chars, i)));
                }
                return Some((s, to_statement_end(chars, s)));
            }
            return Some((i, i + var.chars().count()));
        }
        return None;
    }
    // invariant_of-x: x
    if kind == "invariant_of" {
        let i = find_word(chars, var, 0)?;
        return Some((i, i + var.chars().count()));
    }
    // CALLEE-...: a call of that function or method.
    if !var.is_empty() {
        let mut from = 0;
        while let Some(i) = find_word(chars, kind, from) {
            let mut after = i + kind.chars().count();
            // callee::<T>(..)
            if chars.get(after) == Some(&':') && chars.get(after + 1) == Some(&':') && chars.get(after + 2) == Some(&'<') {
                let mut depth = 0;
                for (k, &c) in chars.iter().enumerate().skip(after + 2) {
                    if c == '<' {
                        depth += 1;
                    } else if c == '>' {
                        depth -= 1;
                        if depth == 0 {
                            after = k + 1;
                            break;
                        }
                    }
                }
            }
            if chars.get(after) == Some(&'!') {
                after += 1;
            }
            if matches!(chars.get(after), Some('(') | Some('[') | Some('{')) {
                // Include a receiver: `self.items.push(..)`.
                let mut start = i;
                if start > 0 && chars[start - 1] == '.' {
                    let mut k = start - 1;
                    while k > 0 && (is_ident(chars[k - 1]) || chars[k - 1] == '.' || chars[k - 1] == ')' ) {
                        k -= 1;
                    }
                    start = k;
                } else if start > 1 && chars[start - 1] == ':' && chars[start - 2] == ':' {
                    let mut k = start - 2;
                    while k > 0 && (is_ident(chars[k - 1]) || chars[k - 1] == ':') {
                        k -= 1;
                    }
                    start = k;
                }
                return Some((start, close_of(chars, after)));
            }
            from = i + 1;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pick(line: &str, goal: &str) -> String {
        let (s, e) = columns(line, goal);
        line.chars().skip(s).take(e - s).collect()
    }

    #[test]
    fn loops() {
        assert_eq!(pick("    while low < high {", "loop-low-preserved"), "while low < high");
        assert_eq!(pick("    'scan: while i < n {", "loop-scan-smaller"), "'scan: while i < n");
        assert_eq!(pick("    for &x in items {", "loop-x-init"), "for &x in items");
    }

    #[test]
    fn returns_and_indices() {
        assert_eq!(pick("            return Some(mid);", "returns-then-x-key-clause-hit"), "return Some(mid)");
        assert_eq!(pick("        let x = items[mid];", "in_bounds-items"), "items[mid]");
        assert_eq!(pick("    a[i + 1] = b[j];", "in_bounds-b"), "b[j]");
    }

    #[test]
    fn operators() {
        assert_eq!(pick("        let mid = low + (high - low) / 2;", "overflow_add-mid"), "low + (high - low) / 2");
        assert_eq!(pick("            low = mid + 1;", "overflow_add-low"), "mid + 1");
        assert_eq!(pick("    count += 1;", "overflow_add-count"), "count += 1");
        assert_eq!(pick("    let small = n as u8;", "cast-small"), "n as u8");
    }

    #[test]
    fn calls() {
        assert_eq!(pick("        match search(&primes, key) {", "search-requires-clause-sorted"), "search(&primes, key)");
        assert_eq!(pick("    self.items.push(x);", "push-requires"), "self.items.push(x)");
        assert_eq!(pick("    let v = mem::take(&mut a);", "take-requires"), "mem::take(&mut a)");
    }

    #[test]
    fn fallback_is_the_line() {
        assert_eq!(pick("    x + y", "something-else"), "x + y");
        assert_eq!(pick("    None", "returns-clause-miss"), "None");
    }

    #[test]
    fn summaries() {
        assert_eq!(summary("returns-then-x-key-clause-hit").unwrap(), "`ensures hit` is not proved at this return");
        assert_eq!(summary("in_bounds-items").unwrap(), "the index into `items` may be out of bounds");
        assert_eq!(summary("loop-low-preserved").unwrap(), "loop `low`'s invariant is not proved to be kept by each turn");
        assert_eq!(summary("search-requires-clause-sorted").unwrap(), "`search`'s `requires sorted` is not proved at this call");
        assert_eq!(summary("overflow_add-mid").unwrap(), "this addition may overflow (its value goes to `mid`)");
        assert_eq!(summary("overflow_sub-result").unwrap(), "this subtraction may overflow");
        assert_eq!(summary("nonzero_div-q").unwrap(), "the divisor may be zero (the result goes to `q`)");
        assert_eq!(summary("weird"), None);
    }

    #[test]
    fn unicode_columns_are_chars() {
        let line = "    let s = \"é\"; let i = v[k];";
        assert_eq!(pick(line, "in_bounds-v"), "v[k]");
    }
}

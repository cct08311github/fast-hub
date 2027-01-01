//! Guesses whether a copied text is a password or a key. It misses some and is wrong about others, so the only
//! consequence is that the entry is covered and leaves the list early.

/// Longer words are data, not something a person or a program uses as a password.
const LONGEST_WORD: usize = 512;

const KEY_FILES: [&str; 3] = ["PRIVATE KEY-----", "PRIVATE KEY BLOCK-----", "PuTTY-User-Key-File"];

/// How keys of well-known services begin.
const KEY_STARTS: [&str; 12] =
    ["ghp_", "gho_", "ghs_", "github_pat_", "glpat-", "xoxb-", "xoxp-", "sk-", "sk_live_", "AKIA", "AIza", "npm_"];

/// Names of fields whose value is a secret.
const FIELDS: [&str; 14] = [
    "password",
    "passwd",
    "passphrase",
    "pwd",
    "secret",
    "token",
    "api_key",
    "api-key",
    "apikey",
    "access_key",
    "accountkey",
    "密碼",
    "密码",
    "口令",
];

const KEY_FIELDS: [&str; 2] = ["secret_key", "private_key"];

pub fn looks_secret(text: &str) -> bool {
    let word = text.trim();
    KEY_FILES.iter().any(|mark| text.contains(mark))
        || text.split(|c: char| !(c.is_ascii_alphanumeric() || "-_.".contains(c))).any(is_known_key)
        || FIELDS.iter().chain(&KEY_FIELDS).any(|field| has_value(text, field))
        || text.split("://").skip(1).any(signs_in)
        || (word.len() <= LONGEST_WORD && word.bytes().all(|b| b.is_ascii_graphic()) && is_password(word))
}

fn is_known_key(word: &str) -> bool {
    let is_web_token = word.starts_with("eyJ") && word.matches('.').count() == 2;
    word.len() >= 20 && (is_web_token || KEY_STARTS.iter().any(|start| word.starts_with(start)))
}

/// Whether `field`, in upper or lower case, is followed by a value: `Password = "…"`, `密碼：…`.
fn has_value(text: &str, field: &str) -> bool {
    let initial = field.as_bytes()[0];
    text.as_bytes().iter().enumerate().any(|(at, byte)| {
        if !byte.eq_ignore_ascii_case(&initial) {
            return false;
        }
        let end = at + field.len();
        text.get(at..end).is_some_and(|found| found.eq_ignore_ascii_case(field)) && is_value(first(&text[end..], 200))
    })
}

/// At most the first `count` characters. Keeps the time short for texts made to be slow.
fn first(text: &str, count: usize) -> &str {
    text.char_indices().nth(count).map_or(text, |(end, _)| &text[..end])
}

fn is_value(rest: &str) -> bool {
    let blank = |c: char| matches!(c, ' ' | '\t' | '\u{3000}');
    let rest = rest.strip_prefix("\\\"").unwrap_or(rest).trim_start_matches(['"', '\'']).trim_start_matches(blank);
    let Some(rest) = rest
        .strip_prefix(":=")
        .or_else(|| rest.strip_prefix("=>"))
        .or_else(|| rest.strip_prefix("=="))
        .or_else(|| rest.strip_prefix([':', '=', '：', '＝']))
    else {
        return false;
    };
    let rest = rest.trim_start_matches(blank).split(['\r', '\n']).next().unwrap_or("");
    // An empty or masked quoted field must not absorb the next field. A quoted call is literal text.
    let escaped = rest.starts_with("\\\"");
    let rest = if escaped { &rest[1..] } else { rest };
    let value = if let Some(quote @ ('"' | '\'')) = rest.chars().next() {
        let after = &rest[1..];
        after
            .match_indices(quote)
            .find_map(|(at, _)| {
                let slashes = after[..at].bytes().rev().take_while(|&b| b == b'\\').count();
                // A JSON string inside a second string has one slash before its delimiter and three before a quote.
                if escaped {
                    (slashes % 4 == 1).then(|| &after[..at - 1])
                } else {
                    (slashes % 2 == 0).then_some(&after[..at])
                }
            })
            .unwrap_or(after)
    } else {
        let word = rest.split(char::is_whitespace).next().unwrap_or("");
        let value = word.trim_end_matches([',', ';']);
        // Preserve punctuation within real values. A complete run of stars before another field is a mask.
        let following = value.trim_start_matches('*');
        if value.starts_with('*') && following.starts_with(['&', ',', ';']) && following.contains('=') {
            return false;
        }
        if is_call(value) {
            return false;
        }
        value
    };
    let placeholder =
        (value.starts_with("${") && value.ends_with('}')) || (value.starts_with('<') && value.ends_with('>'));
    value.chars().count() >= 6 && !value.bytes().all(|b| b == b'*') && !placeholder
}

fn is_call(value: &str) -> bool {
    let Some((name, args)) = value.strip_suffix(')').and_then(|s| s.split_once('(')) else { return false };
    let identifier = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphabetic() || b == b'_');
    name.split('.').all(identifier)
        && (args.is_empty()
            || (name == "input"
                && args.len() >= 2
                && args.starts_with(['"', '\''])
                && args.as_bytes().first() == args.as_bytes().last()))
}

/// Whether an address goes on with a name and a password: `name:password@server`.
fn signs_in(address: &str) -> bool {
    let server = address.split(|c: char| c == '/' || c.is_whitespace()).next().unwrap_or("");
    server.rsplit_once('@').is_some_and(|(who, _)| who.contains(':'))
}

/// Whether a single word is mixed the way passwords and random keys are.
fn is_password(word: &str) -> bool {
    if word.len() < 8 || is_ordinary(word) {
        return false;
    }
    if word.bytes().all(|b| b.is_ascii_hexdigit()) {
        // 40 digits are the number of a change in Git, which people copy all day.
        return word.len() >= 32 && word.len() != 40 && has_letter(word) && has_digit(word);
    }
    let has_sign = word.contains(|c| "!@#$%^&*?~+|".contains(c));
    has_letter(word) && has_digit(word) && (has_sign || is_random(word))
}

fn has_letter(word: &str) -> bool {
    word.bytes().any(|b| b.is_ascii_alphabetic())
}

fn has_digit(word: &str) -> bool {
    word.bytes().any(|b| b.is_ascii_digit())
}

/// Words that mix letters, digits and signs without being secret.
fn is_ordinary(word: &str) -> bool {
    let is_address = word.contains("://") || word.starts_with("www.") || word.starts_with("mailto:");
    let is_formula = word.starts_with('=');
    let is_path =
        word.starts_with(['/', '.']) || (word.contains('\\') && !word.contains(['<', '>', '"', '|', '?', '*']));
    is_address || is_formula || is_path || is_mail(word) || is_amount(word) || is_guid(word) || is_file_name(word)
}

fn is_mail(word: &str) -> bool {
    let Some((name, server)) = word.split_once('@') else { return false };
    !name.is_empty()
        && server
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        && server
            .rsplit_once('.')
            .is_some_and(|(_, end)| end.len() >= 2 && end.bytes().all(|b| b.is_ascii_alphabetic()))
}

/// `NT$1,234,567`, `US$12.50`.
fn is_amount(word: &str) -> bool {
    word.split_once('$').is_some_and(|(currency, number)| {
        currency.len() <= 3
            && currency.bytes().all(|b| b.is_ascii_alphabetic() || b == b'-')
            && number.bytes().all(|b| b.is_ascii_digit() || b",.-".contains(&b))
    })
}

fn is_guid(word: &str) -> bool {
    let word = word.trim_matches(['{', '}']);
    word.len() == 36 && word.split('-').map(str::len).eq([8, 4, 4, 4, 12])
}

/// `Report2026Q3v2.xlsx`, `src/Main2x4.rs`. A sign makes it a password after all.
fn is_file_name(word: &str) -> bool {
    !word.contains(|c| "!@#$%^&*?~+|".contains(c))
        && word.rsplit_once('.').is_some_and(|(name, end)| {
            !name.is_empty()
                && (1..=5).contains(&end.len())
                && end.starts_with(|c: char| c.is_ascii_alphabetic())
                && end.bytes().all(|b| b.is_ascii_alphanumeric())
        })
}

/// Whether upper case, lower case and digits change as often as in a random key. `getUserById2` does not.
fn is_random(word: &str) -> bool {
    let kinds: Vec<u8> = word
        .bytes()
        .filter_map(|b| match b {
            b'0'..=b'9' => Some(0),
            b'A'..=b'Z' => Some(1),
            b'a'..=b'z' => Some(2),
            _ => None,
        })
        .collect();
    if ![0, 1, 2].iter().all(|kind| kinds.contains(kind)) {
        return false;
    }
    let runs_of_digits = kinds.chunk_by(|a, b| a == b).filter(|run| run[0] == 0).count();
    // An upper case letter before lower case ones is how ordinary words begin.
    let changes = kinds.windows(2).filter(|pair| pair[0] != pair[1] && *pair != [1, 2]).count();
    runs_of_digits >= 2 && changes * 100 >= kinds.len() * 35
}

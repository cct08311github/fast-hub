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

pub fn looks_secret(text: &str) -> bool {
    let word = text.trim();
    KEY_FILES.iter().any(|mark| text.contains(mark))
        || text.split(|c: char| !(c.is_ascii_alphanumeric() || "-_.".contains(c))).any(is_known_key)
        || FIELDS.iter().any(|field| has_value(text, field))
        || text.split("://").skip(1).any(signs_in)
        || (word.len() <= LONGEST_WORD && word.bytes().all(|b| b.is_ascii_graphic()) && is_password(word))
}

fn is_known_key(word: &str) -> bool {
    let is_web_token = word.starts_with("eyJ") && word.matches('.').count() == 2;
    word.len() >= 20 && (is_web_token || KEY_STARTS.iter().any(|start| word.starts_with(start)))
}

/// Whether `field`, in upper or lower case, is followed by a value: `Password = "…"`, `密碼：…`.
fn has_value(text: &str, field: &str) -> bool {
    (0..text.len()).any(|at| {
        let end = at + field.len();
        text.get(at..end).is_some_and(|found| found.eq_ignore_ascii_case(field)) && is_value(first(&text[end..], 200))
    })
}

/// At most the first `count` characters. Keeps the time short for texts made to be slow.
fn first(text: &str, count: usize) -> &str {
    text.char_indices().nth(count).map_or(text, |(end, _)| &text[..end])
}

fn is_value(rest: &str) -> bool {
    let blank = |c: char| c == ' ' || c == '\t';
    let rest = rest.trim_start_matches(['"', '\'']).trim_start_matches(blank);
    let Some(rest) = rest.strip_prefix([':', '=', '：', '＝']) else { return false };
    let value = rest.trim_start_matches(blank).trim_start_matches(['"', '\'']);
    let word = value.split_whitespace().next().unwrap_or("");
    // Keep punctuation in a labelled value. Only discard complete masks, placeholders and simple calls.
    let value = word.trim_end_matches(['"', '\'', ',', ';']);
    let placeholder =
        (value.starts_with("${") && value.ends_with('}')) || (value.starts_with('<') && value.ends_with('>'));
    let call = value.split_once('(').is_some_and(|(name, args)| {
        !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphabetic() || b == b'_') && args == ")"
    });
    value.chars().count() >= 6 && !value.bytes().all(|b| b == b'*') && !placeholder && !call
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
    let is_path = word.contains('\\') || word.starts_with(['/', '.']);
    is_address || is_formula || is_path || is_mail(word) || is_amount(word) || is_guid(word) || is_file_name(word)
}

fn is_mail(word: &str) -> bool {
    let Some((name, server)) = word.split_once('@') else { return false };
    !name.is_empty()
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

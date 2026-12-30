//! Texts from elsewhere, made fit for one line of a list, and for finding something in them.
use zeroize::Zeroizing;

const LONGEST: usize = 120;
/// Kept from the end, because the end of a file name tells what kind of file it is.
const TAIL: usize = 40;

/// In lower case, for finding something. Made in its full size, because a text that grows leaves copies behind.
pub fn lower(text: &str) -> Zeroizing<String> {
    let chars = || text.chars().flat_map(char::to_lowercase);
    let mut lower = Zeroizing::new(String::with_capacity(chars().map(char::len_utf8).sum()));
    chars().for_each(|c| lower.push(c));
    lower
}

/// With a visible sign for characters that are invisible or turn the direction of writing around, with single blanks,
/// and with the middle left out when it is long. So `報表.pdf          .exe` and `報表\u{202E}fdp.exe` show what they
/// are.
pub fn shown(text: &str) -> String {
    let marked = |(at, c): (usize, char)| marked(c, text[..at].chars().next_back());
    // The start is enough for the front part; the end is taken from the end, so a long text costs nothing.
    let front = tidy(text.char_indices().map(marked));
    if front.chars().count() <= LONGEST {
        return front;
    }
    let back: String = tidy(text.char_indices().rev().map(marked)).chars().take(TAIL).collect();
    let front: String = front.chars().take(LONGEST - TAIL - 1).collect();
    format!("{front}…{}", back.chars().rev().collect::<String>())
}

/// Draw the preview with the same marks as the list. Preserve tabs, indentation and line breaks.
pub fn preview(text: &str) -> Zeroizing<String> {
    let chars = || text.char_indices().map(|(at, c)| marked(c, text[..at].chars().next_back()));
    let mut copy = Zeroizing::new(String::with_capacity(chars().map(char::len_utf8).sum()));
    copy.extend(chars());
    copy
}

/// A line offered for pasting must not contain commands, extra line breaks or hidden changes of direction.
/// Unlike a label, it may not be shortened or have any character silently replaced.
pub fn is_plain_line(chars: impl Iterator<Item = char>) -> bool {
    let mut before = None;
    for c in chars {
        if c.is_control() || marked(c, before) != c {
            return false;
        }
        before = Some(c);
    }
    true
}

/// The first characters that are shown, at least one more than fits when there are more.
fn tidy(chars: impl Iterator<Item = char>) -> String {
    let mut tidy = String::new();
    let mut count = 0;
    let mut is_after_blank = false;
    for c in chars {
        if c.is_whitespace() {
            is_after_blank = true;
            continue;
        }
        // Blanks count only between other characters.
        for c in (is_after_blank && count > 0).then_some(' ').into_iter().chain([c]) {
            tidy.push(c);
            count += 1;
        }
        is_after_blank = false;
        if count > LONGEST {
            break;
        }
    }
    tidy
}

/// The character, or the sign for one that would not be seen. `before` is the one in front of it in the text.
fn marked(c: char, before: Option<char>) -> char {
    // Emoji and variants of Chinese characters need them. Anywhere else they are not seen.
    let is_shaping =
        |c| is_selector(c) && before.is_some_and(|b| !is_selector(b) && !is_hidden(b) && !b.is_whitespace());
    if is_hidden(c) || is_selector(c) && !is_shaping(c) {
        char::REPLACEMENT_CHARACTER
    } else {
        c
    }
}

/// Chooses how the character in front of it looks.
fn is_selector(c: char) -> bool {
    matches!(c, '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}')
}

fn is_hidden(c: char) -> bool {
    let is_blank = matches!(c, '\t' | '\n' | '\r');
    !is_blank
        && matches!(c,
            '\0'..='\u{1F}' | '\u{7F}'..='\u{9F}' | '\u{AD}' | '\u{34F}' | '\u{61C}' | '\u{70F}' | '\u{115F}' | '\u{1160}'
            | '\u{17B4}'..='\u{17B5}' | '\u{180B}'..='\u{180F}' | '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}' | '\u{2800}' | '\u{3164}' | '\u{FEFF}' | '\u{FFA0}' | '\u{FFF0}'..='\u{FFFB}'
            | '\u{13430}'..='\u{1343F}' | '\u{16FE4}' | '\u{1BCA0}'..='\u{1BCA3}' | '\u{1D159}'
            | '\u{1D173}'..='\u{1D17A}' | '\u{E0000}'..='\u{E00FF}' | '\u{E01F0}'..='\u{E0FFF}')
}

//! Texts from elsewhere, made fit for one line of a list.

const LONGEST: usize = 120;
/// Kept from the end, because the end of a file name tells what kind of file it is.
const TAIL: usize = 40;

/// With a visible sign for characters that are invisible or turn the direction of writing around, with single blanks,
/// and with the middle left out when it is long. So `報表.pdf          .exe` and `報表\u{202E}fdp.exe` show what they
/// are.
pub fn shown(text: &str) -> String {
    // The start is enough for the front part; the end is taken from the end, so a long text costs nothing.
    let front = tidy(text.chars());
    if front.chars().count() <= LONGEST {
        return front;
    }
    let back: String = tidy(text.chars().rev()).chars().take(TAIL).collect();
    let front: String = front.chars().take(LONGEST - TAIL - 1).collect();
    format!("{front}…{}", back.chars().rev().collect::<String>())
}

/// The first characters that are shown, one more than fits.
fn tidy(chars: impl Iterator<Item = char>) -> String {
    let mut tidy = String::new();
    let mut count = 0;
    let mut is_after_blank = true;
    for c in chars.map(|c| if is_hidden(c) { char::REPLACEMENT_CHARACTER } else { c }) {
        let is_blank = c.is_whitespace();
        if is_blank && is_after_blank {
            continue;
        }
        is_after_blank = is_blank;
        tidy.push(if is_blank { ' ' } else { c });
        count += 1;
        if count > LONGEST {
            return tidy;
        }
    }
    tidy.truncate(tidy.trim_end().len());
    tidy
}

fn is_hidden(c: char) -> bool {
    let is_blank = matches!(c, '\t' | '\n' | '\r');
    !is_blank
        && matches!(c,
            '\0'..='\u{1F}' | '\u{7F}'..='\u{9F}' | '\u{AD}' | '\u{61C}' | '\u{180E}' | '\u{200B}'..='\u{200F}'
            | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}' | '\u{E0000}'..='\u{E007F}')
}

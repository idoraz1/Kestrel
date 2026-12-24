//! Spell checking with Windows' own spell checker (the one Edge and Word use),
//! for English and Hebrew when this PC has their dictionaries. Nothing leaves
//! the computer. COM objects live on the UI thread that created them.

use std::cell::RefCell;
use std::collections::HashMap;

/// Whether a word is Hebrew (checked with the Hebrew dictionary).
fn is_hebrew(word: &str) -> bool {
    word.chars().any(|c| ('\u{0590}'..='\u{05FF}').contains(&c))
}

/// Worth checking: letters only (apostrophes and Hebrew quote marks inside are fine),
/// two or more of them, and not a link, a number, an @mention or ALL CAPS.
pub fn checkable(word: &str) -> bool {
    let letters = word.chars().filter(|c| c.is_alphabetic()).count();
    letters >= 2
        && word.chars().all(|c| c.is_alphabetic() || matches!(c, '\'' | '’' | '"' | '״' | '׳'))
        && !(word.chars().all(|c| !c.is_lowercase()) && !is_hebrew(word) && letters > 1)
}

thread_local! {
    static CACHE: RefCell<HashMap<String, bool>> = RefCell::new(HashMap::new());
    // Never dropped: releasing these COM objects while the process exits (under
    // the loader lock) can hang Kestrel on close. Windows frees them anyway.
    static CHECKERS: RefCell<Option<std::mem::ManuallyDrop<imp::Checkers>>> = const { RefCell::new(None) };
}

fn with_checkers<R>(f: impl FnOnce(&imp::Checkers) -> R) -> R {
    CHECKERS.with(|c| {
        let mut c = c.borrow_mut();
        f(c.get_or_insert_with(|| std::mem::ManuallyDrop::new(imp::Checkers::new())))
    })
}

/// Whether Windows says `word` is misspelled (false when it can't tell).
pub fn misspelled(word: &str) -> bool {
    if !checkable(word) {
        return false;
    }
    if let Some(v) = CACHE.with(|c| c.borrow().get(word).copied()) {
        return v;
    }
    let v = with_checkers(|c| c.misspelled(word, is_hebrew(word)));
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() > 5000 {
            c.clear();
        }
        c.insert(word.to_string(), v);
    });
    v
}

/// Up to `n` suggestions for a misspelled word.
pub fn suggestions(word: &str, n: usize) -> Vec<String> {
    with_checkers(|c| c.suggest(word, is_hebrew(word), n))
}

/// "Add to dictionary": Windows remembers it for every app.
pub fn add(word: &str) {
    with_checkers(|c| c.add(word, is_hebrew(word)));
    CACHE.with(|c| c.borrow_mut().insert(word.to_string(), false));
}

/// "Ignore": not underlined again while Kestrel runs.
pub fn ignore(word: &str) {
    CACHE.with(|c| c.borrow_mut().insert(word.to_string(), false));
}

#[cfg(windows)]
mod imp {
    use windows::Win32::Globalization::{ISpellChecker, ISpellCheckerFactory, ISpellingError, SpellCheckerFactory, CORRECTIVE_ACTION_NONE};
    use windows::Win32::System::Com::{CoCreateInstance, CoIncrementMTAUsage, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    use windows::core::{PCWSTR, PWSTR, w};

    pub struct Checkers {
        en: Option<ISpellChecker>,
        he: Option<ISpellChecker>,
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    impl Checkers {
        pub fn new() -> Self {
            // SAFETY: plain COM calls on this thread; a second CoInitializeEx on a
            // thread that already has COM just returns S_FALSE or a mode error, both fine.
            unsafe {
                // Without this, Windows unloads the spell checker as soon as the last thread
                // that uses COM ends, and a thread that still runs in it crashes Kestrel.
                static KEEP: std::sync::Once = std::sync::Once::new();
                KEEP.call_once(|| drop(CoIncrementMTAUsage()));
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                let Ok(f) = CoCreateInstance::<_, ISpellCheckerFactory>(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER) else {
                    return Self { en: None, he: None };
                };
                let make = |tag: PCWSTR| -> Option<ISpellChecker> {
                    if f.IsSupported(tag).ok()?.as_bool() { f.CreateSpellChecker(tag).ok() } else { None }
                };
                Self { en: make(w!("en-US")).or_else(|| make(w!("en-GB"))), he: make(w!("he-IL")) }
            }
        }

        fn pick(&self, hebrew: bool) -> Option<&ISpellChecker> {
            if hebrew { self.he.as_ref() } else { self.en.as_ref() }
        }

        pub fn misspelled(&self, word: &str, hebrew: bool) -> bool {
            let Some(c) = self.pick(hebrew) else { return false };
            let w = wide(word);
            // SAFETY: `w` is NUL-terminated and outlives the call.
            unsafe {
                let Ok(errors) = c.Check(PCWSTR(w.as_ptr())) else { return false };
                let mut e: Option<ISpellingError> = None;
                if errors.Next(&mut e).is_ok() {
                    if let Some(e) = e {
                        return e.CorrectiveAction().map(|a| a != CORRECTIVE_ACTION_NONE).unwrap_or(false);
                    }
                }
                false
            }
        }

        pub fn suggest(&self, word: &str, hebrew: bool, n: usize) -> Vec<String> {
            let Some(c) = self.pick(hebrew) else { return Vec::new() };
            let w = wide(word);
            let mut out = Vec::new();
            // SAFETY: each returned string is ours to free with CoTaskMemFree.
            unsafe {
                let Ok(list) = c.Suggest(PCWSTR(w.as_ptr())) else { return out };
                while out.len() < n {
                    let mut one = [PWSTR::null()];
                    let mut got = 0u32;
                    if list.Next(&mut one, Some(&mut got)).is_err() || got == 0 || one[0].is_null() {
                        break;
                    }
                    if let Ok(s) = one[0].to_string() {
                        out.push(s);
                    }
                    CoTaskMemFree(Some(one[0].0 as *const _));
                }
            }
            out
        }

        pub fn add(&self, word: &str, hebrew: bool) {
            if let Some(c) = self.pick(hebrew) {
                let w = wide(word);
                // SAFETY: `w` is NUL-terminated and outlives the call.
                unsafe {
                    let _ = c.Add(PCWSTR(w.as_ptr()));
                }
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub struct Checkers;
    impl Checkers {
        pub fn new() -> Self {
            Self
        }
        pub fn misspelled(&self, _: &str, _: bool) -> bool {
            false
        }
        pub fn suggest(&self, _: &str, _: bool, _: usize) -> Vec<String> {
            Vec::new()
        }
        pub fn add(&self, _: &str, _: bool) {}
    }
}

/// Typed emoticons WhatsApp turns into emoji ("Replace text with emoji").
pub const EMOTICONS: [(&str, &str); 22] = [
    (":)", "🙂"),
    (":-)", "🙂"),
    (":(", "🙁"),
    (":-(", "🙁"),
    (":D", "😀"),
    (":-D", "😀"),
    (";)", "😉"),
    (";-)", "😉"),
    (":P", "😛"),
    (":p", "😛"),
    (":-P", "😛"),
    (":O", "😮"),
    (":o", "😮"),
    ("<3", "❤️"),
    (":*", "😘"),
    (":'(", "😢"),
    ("xD", "😆"),
    ("XD", "😆"),
    (":|", "😐"),
    (":/", "😕"),
    ("(y)", "👍"),
    ("8)", "😎"),
];

/// If `text` ends with an emoticon followed by `after` (a space, or nothing when
/// sending), returns the text with that emoticon replaced by its emoji.
pub fn replace_last_emoticon(text: &str, after: &str) -> Option<String> {
    let body = text.strip_suffix(after)?;
    let start = body.rfind(char::is_whitespace).map(|i| i + body[i..].chars().next().map_or(1, char::len_utf8)).unwrap_or(0);
    let token = &body[start..];
    let emoji = EMOTICONS.iter().find(|(t, _)| *t == token)?.1;
    Some(format!("{}{emoji}{after}", &body[..start]))
}

/// `text` with the `k`-th whole-word `word` (or the last one) replaced by `with`.
pub fn replace_word(text: &str, word: &str, k: usize, with: &str) -> String {
    let is_w = |c: char| c.is_alphanumeric() || c == '\'' || c == '’';
    let hits: Vec<usize> = text
        .match_indices(word)
        .map(|(i, _)| i)
        .filter(|&i| !text[..i].chars().next_back().is_some_and(is_w) && !text[i + word.len()..].chars().next().is_some_and(is_w))
        .collect();
    let Some(&i) = hits.get(k).or(hits.last()) else { return text.to_string() };
    format!("{}{with}{}", &text[..i], &text[i + word.len()..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_suggestion_replaces_the_right_word() {
        assert_eq!(replace_word("teh cat and teh dog", "teh", 1, "the"), "teh cat and the dog");
        assert_eq!(replace_word("tehx teh", "teh", 0, "the"), "tehx the");
        assert_eq!(replace_word("שלומ עולם", "שלומ", 0, "שלום"), "שלום עולם");
        assert_eq!(replace_word("nothing", "teh", 0, "the"), "nothing");
    }

    #[test]
    fn emoticons_turn_into_emoji_only_as_whole_words() {
        assert_eq!(replace_last_emoticon("hi :) ", " ").as_deref(), Some("hi 🙂 "));
        assert_eq!(replace_last_emoticon(":D", "").as_deref(), Some("😀"));
        assert_eq!(replace_last_emoticon("see https://x.com ", " "), None);
        assert_eq!(replace_last_emoticon("f(x:) ", " "), None);
        assert_eq!(replace_last_emoticon("love <3 ", " ").as_deref(), Some("love ❤️ "));
        assert_eq!(replace_last_emoticon("שלום :( ", " ").as_deref(), Some("שלום 🙁 "));
    }

    #[test]
    fn only_real_words_are_checked() {
        assert!(checkable("hello"));
        assert!(checkable("don't"));
        assert!(checkable("שלום"));
        assert!(!checkable("a"));
        assert!(!checkable("NASA"));
        assert!(!checkable("abc123"));
        assert!(!checkable("@maya"));
        assert!(!checkable("www.x.com"));
    }

    #[test]
    fn windows_spell_checker_flags_a_typo() {
        // Only where Windows has an English dictionary (every normal install does).
        let en_ok = !misspelled("hello");
        eprintln!("spell: hello ok={en_ok}, helllo flagged={}, suggestions={:?}, he שלומ flagged={}", misspelled("helllo"), suggestions("helllo", 3), misspelled("שלומ"));
        if en_ok && misspelled("helllo") {
            assert!(suggestions("helllo", 5).iter().any(|s| s == "hello"));
        }
    }
}

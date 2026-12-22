//! The grey lines in a chat that nobody wrote: "Dana added Noa", "Noa left", "Missed voice call".
//!
//! They're stored in English with every person as a marked id (`mark`), not a name. Names change,
//! and WhatsApp often tells us later who a hidden id is, so who it was, "you" and the language are
//! all decided when the line is shown (`said`).

use crate::core::Core;
use crate::store::{Chat, Message};
use whatsapp_rust::wacore::stanza::groups::{GroupNotificationAction, GroupParticipantInfo};

const OPEN: char = '\u{2068}';
const CLOSE: char = '\u{2069}';

#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Text(String),
    /// Someone's id.
    Person(String),
}

/// A person in a stored line.
pub fn mark(jid: &str) -> String {
    format!("{OPEN}{}{CLOSE}", jid.strip_suffix("@s.whatsapp.net").unwrap_or(jid))
}

fn marks(jids: &[String]) -> String {
    jids.iter().map(|j| mark(j)).collect::<Vec<_>>().join(", ")
}

/// Whether `text` has a person marked in it.
pub fn has_people(text: &str) -> bool {
    split(text).iter().any(|p| matches!(p, Part::Person(_)))
}

/// Whether a chat's last line, stored without its kind, is one of these.
pub fn is_line(text: &str) -> bool {
    has_people(text) || PIECES[..3].iter().any(|(en, _)| *en == text)
}

fn split(text: &str) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::new();
    let mut plain = String::new();
    let mut rest = text;
    while let Some(i) = rest.find(OPEN) {
        let after = &rest[i + OPEN.len_utf8()..];
        let id = after.split(CLOSE).next().filter(|id| id.len() < after.len());
        let who = id.filter(|id| {
            let n = id.strip_suffix("@lid").unwrap_or(id);
            (5..=20).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit())
        });
        let Some(id) = who else {
            plain.push_str(&rest[..i + OPEN.len_utf8()]);
            rest = after;
            continue;
        };
        plain.push_str(&rest[..i]);
        if !plain.is_empty() {
            out.push(Part::Text(std::mem::take(&mut plain)));
        }
        out.push(Part::Person(if id.ends_with("@lid") { id.to_string() } else { format!("{id}@s.whatsapp.net") }));
        rest = &after[id.len() + CLOSE.len_utf8()..];
    }
    plain.push_str(rest);
    if !plain.is_empty() {
        out.push(Part::Text(plain));
    }
    out
}

/// What somebody did, as it's stored; the same in Hebrew; in Hebrew when it was you (the whole
/// start of the line); and in Hebrew when it was done to you.
struct Verb {
    en: &'static str,
    he: &'static str,
    he_me: &'static str,
    he_to_me: &'static str,
}

const fn verb(en: &'static str, he: &'static str, he_me: &'static str) -> Verb {
    Verb { en, he, he_me, he_to_me: "" }
}

const VERBS: &[Verb] = &[
    Verb { en: " added ", he: " הוסיף/ה את ", he_me: "הוספת את ", he_to_me: " הוסיף/ה אותך" },
    Verb { en: " removed ", he: " הסיר/ה את ", he_me: "הסרת את ", he_to_me: " הסיר/ה אותך" },
    verb(" joined using this group's invite link", " הצטרף/ה דרך קישור ההזמנה של הקבוצה", "הצטרפת דרך קישור ההזמנה של הקבוצה"),
    verb(" joined", " הצטרף/ה", "הצטרפת"),
    verb(" left", " יצא/ה", "יצאת"),
    verb(" is now an admin", " מונה/תה למנהל/ת", "מונית למנהל/ת"),
    verb(" are now admins", " מונו למנהלים", "מונית למנהל/ת"),
    verb(" is no longer an admin", " כבר לא מנהל/ת", "אינך מנהל/ת יותר"),
    verb(" are no longer admins", " כבר לא מנהלים", "אינך מנהל/ת יותר"),
    verb(" changed the group name to ", " שינה/תה את שם הקבוצה ל-", "שינית את שם הקבוצה ל-"),
    verb(" changed the group description", " שינה/תה את תיאור הקבוצה", "שינית את תיאור הקבוצה"),
    verb(" changed settings so only admins can edit group info", " שינה/תה את ההגדרות: רק מנהלים יכולים לערוך את פרטי הקבוצה", "שינית את ההגדרות: רק מנהלים יכולים לערוך את פרטי הקבוצה"),
    verb(" changed settings so all members can edit group info", " שינה/תה את ההגדרות: כל החברים יכולים לערוך את פרטי הקבוצה", "שינית את ההגדרות: כל החברים יכולים לערוך את פרטי הקבוצה"),
    verb(" changed settings so only admins can send messages", " שינה/תה את ההגדרות: רק מנהלים יכולים לשלוח הודעות", "שינית את ההגדרות: רק מנהלים יכולים לשלוח הודעות"),
    verb(" changed settings so all members can send messages", " שינה/תה את ההגדרות: כל החברים יכולים לשלוח הודעות", "שינית את ההגדרות: כל החברים יכולים לשלוח הודעות"),
    verb(" changed the disappearing messages setting", " שינה/תה את הגדרת ההודעות הנעלמות", "שינית את הגדרת ההודעות הנעלמות"),
    verb(" reset the group invite link", " איפס/ה את קישור ההזמנה לקבוצה", "איפסת את קישור ההזמנה לקבוצה"),
];

/// Whole pieces of lines with no verb of the above.
const PIECES: &[(&str, &str)] = &[
    ("📹 Missed video call", "📹 שיחת וידאו שלא נענתה"),
    ("📞 Missed voice call", "📞 שיחה קולית שלא נענתה"),
    ("You created this group", "יצרת את הקבוצה"),
    ("🔒 Your security code with ", "🔒 קוד האבטחה שלך עם "),
    (" changed.", " השתנה."),
    ("Someone", "מישהו"),
];

fn find_verb(text: &str) -> Option<(usize, &'static Verb)> {
    // the first one in the line; of two that start together, the longer
    VERBS.iter().filter_map(|v| text.find(v.en).map(|i| (i, v))).min_by_key(|(i, v)| (*i, std::cmp::Reverse(v.en.len())))
}

/// A stored line as it's said to the reader: in their language, with "you" where it's them.
pub fn said(text: &str, he: bool, me: &dyn Fn(&str) -> bool) -> Vec<Part> {
    let mut parts = split(text);
    let found = parts.iter().enumerate().find_map(|(i, p)| match p {
        Part::Text(t) => find_verb(t).map(|(at, v)| (i, at, v)),
        _ => None,
    });
    let mut out: Vec<Part> = Vec::new();
    let mut say = |p: Part| match (p, out.last_mut()) {
        (Part::Text(t), _) if t.is_empty() => {}
        (Part::Text(t), Some(Part::Text(last))) => last.push_str(&t),
        (p, _) => out.push(p),
    };
    let piece = |t: &str| PIECES.iter().find(|(en, _)| he && *en == t).map_or(t, |(_, h)| h).to_string();
    let is_me = |p: &[Part]| matches!(p, [Part::Person(j)] if me(j));
    let Some((i, at, v)) = found else {
        for p in parts {
            say(match p {
                Part::Text(t) => Part::Text(piece(&t)),
                p => p,
            });
        }
        return out;
    };
    let mut object = parts.split_off(i);
    let mut subject = parts;
    if let Part::Text(t) = object.remove(0) {
        if at > 0 {
            subject.push(Part::Text(t[..at].to_string()));
        }
        if at + v.en.len() < t.len() {
            object.insert(0, Part::Text(t[at + v.en.len()..].to_string()));
        }
    }
    let others = |p: Part, start: bool| match p {
        Part::Person(j) if me(&j) => Part::Text(if he { "את/ה" } else if start { "You" } else { "you" }.to_string()),
        Part::Text(t) => Part::Text(piece(&t)),
        p => p,
    };
    if is_me(&subject) {
        say(Part::Text(match (he, v.en) {
            (true, _) => v.he_me.to_string(),
            (_, " is now an admin") => "You're now an admin".into(),
            (_, " is no longer an admin") => "You're no longer an admin".into(),
            _ => format!("You{}", v.en),
        }));
    } else {
        for (n, p) in subject.into_iter().enumerate() {
            say(others(p, n == 0));
        }
        let to_me = he && !v.he_to_me.is_empty() && is_me(&object);
        say(Part::Text(if to_me { v.he_to_me } else if he { v.he } else { v.en }.to_string()));
        if to_me {
            return out;
        }
    }
    for p in object {
        say(others(p, false));
    }
    out
}

/// The line in plain words, for agents and exports: "Dana added ~Noa (+972501234567)".
pub fn plain(core: &Core, text: &str) -> String {
    let mine = core.wa.my_ids();
    said(text, false, &|j| mine.iter().any(|m| *m == j || *m == core.canon(j)))
        .into_iter()
        .map(|p| match p {
            Part::Text(t) => t,
            Part::Person(j) => core.person(&core.canon(&j)).plain(),
        })
        .collect()
}

/// Messages as agents should read them: these lines with names in them.
pub fn readable(core: &Core, mut v: Vec<Message>) -> Vec<Message> {
    for m in v.iter_mut().filter(|m| m.kind == "system") {
        m.text = plain(core, &m.text);
    }
    v
}

/// The same for the last lines in a chat list.
pub fn readable_chats(core: &Core, mut v: Vec<Chat>) -> Vec<Chat> {
    for c in v.iter_mut().filter(|c| has_people(&c.last_preview)) {
        c.last_preview = plain(core, &c.last_preview);
    }
    v
}

/// The line for a group change; `None` for changes not shown in the chat.
pub fn of_group(core: &Core, actor: Option<&str>, action: &GroupNotificationAction) -> Option<String> {
    use GroupNotificationAction as A;
    let ids = |ps: &[GroupParticipantInfo]| ps.iter().map(|p| core.canon(&p.phone_number.as_ref().unwrap_or(&p.jid).to_non_ad_string())).collect::<Vec<_>>();
    let who = actor.map_or("Someone".to_string(), mark);
    // nobody else did it: they came or went themselves
    let alone = |ids: &[String]| ids.len() == 1 && actor.is_none_or(|a| a == ids[0]);
    Some(match action {
        A::Add { participants, reason, .. } => {
            let n = ids(participants);
            if reason.as_deref() == Some("invite") {
                format!("{} joined using this group's invite link", marks(&n))
            } else if alone(&n) {
                format!("{} joined", marks(&n))
            } else {
                format!("{who} added {}", marks(&n))
            }
        }
        A::Remove { participants, .. } => {
            let n = ids(participants);
            if alone(&n) { format!("{} left", marks(&n)) } else { format!("{who} removed {}", marks(&n)) }
        }
        A::Promote { participants, .. } => format!("{} {}", marks(&ids(participants)), if participants.len() == 1 { "is now an admin" } else { "are now admins" }),
        A::Demote { participants, .. } => format!("{} {}", marks(&ids(participants)), if participants.len() == 1 { "is no longer an admin" } else { "are no longer admins" }),
        A::Subject { subject, .. } => format!("{who} changed the group name to \"{subject}\""),
        A::Description { .. } => format!("{who} changed the group description"),
        A::Locked { .. } => format!("{who} changed settings so only admins can edit group info"),
        A::Unlocked { .. } => format!("{who} changed settings so all members can edit group info"),
        A::Announce { .. } => format!("{who} changed settings so only admins can send messages"),
        A::NotAnnounce { .. } => format!("{who} changed settings so all members can send messages"),
        A::Ephemeral { .. } => format!("{who} changed the disappearing messages setting"),
        A::RevokeInvite { .. } => format!("{who} reset the group invite link"),
        _ => return None,
    })
}

/// Who took part in a group change, for learning which hidden id is whose: (id, number, label).
pub fn people_in(action: &GroupNotificationAction) -> &[GroupParticipantInfo] {
    use GroupNotificationAction as A;
    match action {
        A::Add { participants, .. } | A::Remove { participants, .. } | A::Promote { participants, .. } | A::Demote { participants, .. } => participants,
        _ => &[],
    }
}

/// A line stored by an earlier version, which wrote names and bare numbers into it: with the people
/// marked, as far as `who` knows them. `None` when there's nothing to change.
pub fn upgraded(old: &str, who: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    if old.contains(OPEN) && has_people(old) {
        return None;
    }
    let (at, v) = find_verb(old)?;
    let find = |list: &str| -> (String, Vec<Option<String>>) {
        let found: Vec<(String, Option<String>)> = list
            .split(", ")
            .map(|n| {
                let jid = who(n.trim_matches([OPEN, CLOSE, '\u{2066}']));
                (jid.as_deref().map_or(n.to_string(), mark), jid)
            })
            .collect();
        (found.iter().map(|f| f.0.as_str()).collect::<Vec<_>>().join(", "), found.into_iter().map(|f| f.1).collect())
    };
    let (subject, a) = find(&old[..at]);
    let rest = &old[at + v.en.len()..];
    let new = if matches!(v.en, " added " | " removed ") {
        let (object, b) = find(rest);
        if a == b && a.len() == 1 && a[0].is_some() {
            // one person under their two ids
            format!("{subject}{}", if v.en == " added " { " joined" } else { " left" })
        } else {
            format!("{subject}{}{object}", v.en)
        }
    } else {
        format!("{subject}{}{rest}", v.en)
    };
    (new != old).then_some(new)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DANA: &str = "972501111111@s.whatsapp.net";
    const NOA: &str = "972502222222@s.whatsapp.net";
    const HIDDEN: &str = "123456789012345@lid";

    /// The line with people as [last digit of their number].
    fn read(text: &str, he: bool, me: &str) -> String {
        said(text, he, &|j| j == me)
            .into_iter()
            .map(|p| match p {
                Part::Text(t) => t,
                Part::Person(j) => format!("[{}]", &j[j.find('@').unwrap() - 1..j.find('@').unwrap()]),
            })
            .collect()
    }

    #[test]
    fn both_people_are_in_the_line() {
        let t = format!("{} added {}, {}", mark(DANA), mark(NOA), mark(HIDDEN));
        assert_eq!(split(&t).iter().filter(|p| matches!(p, Part::Person(_))).count(), 3);
        assert_eq!(read(&t, false, ""), "[1] added [2], [5]");
        assert_eq!(read(&t, true, ""), "[1] הוסיף/ה את [2], [5]");
        assert_eq!(read(&t, false, DANA), "You added [2], [5]");
        assert_eq!(read(&t, true, DANA), "הוספת את [2], [5]");
        assert_eq!(read(&t, false, NOA), "[1] added you, [5]");
        let t = format!("{} removed {}", mark(DANA), mark(NOA));
        assert_eq!(read(&t, false, NOA), "[1] removed you");
        assert_eq!(read(&t, true, NOA), "[1] הסיר/ה אותך");
    }

    #[test]
    fn lines_are_said_in_both_languages() {
        let line = |s: &str| format!("{}{s}", mark(DANA));
        assert_eq!(read(&line(" left"), true, ""), "[1] יצא/ה");
        assert_eq!(read(&line(" left"), true, DANA), "יצאת");
        assert_eq!(read(&line(" joined using this group's invite link"), false, DANA), "You joined using this group's invite link");
        assert_eq!(read(&line(" is now an admin"), false, DANA), "You're now an admin");
        // the group's name isn't read for verbs or translated
        assert_eq!(read(&line(" changed the group name to \"who left\""), true, ""), "[1] שינה/תה את שם הקבוצה ל-\"who left\"");
        assert_eq!(read(&format!("🔒 Your security code with {} changed.", mark(DANA)), true, ""), "🔒 קוד האבטחה שלך עם [1] השתנה.");
        assert_eq!(read("📞 Missed voice call", true, ""), "📞 שיחה קולית שלא נענתה");
        assert_eq!(read("Someone left", true, ""), "מישהו יצא/ה");
        // every verb is found again in the line it makes
        for v in VERBS {
            assert_eq!(find_verb(&line(v.en)).unwrap().1.en, v.en);
            assert!(read(&line(v.en), true, "").contains(v.he));
        }
    }

    #[test]
    fn old_lines_get_their_people_back() {
        let who = |n: &str| match n {
            "972501111111" | "+972501111111" | "Dana" | "999999999999999" => Some(DANA.to_string()),
            "123456789012345" => Some(HIDDEN.to_string()),
            _ => None,
        };
        let up = |t: &str| upgraded(t, &who);
        assert_eq!(up("972501111111 left"), Some(format!("{} left", mark(DANA))));
        assert_eq!(up("Dana added 123456789012345, Somebody Else"), Some(format!("{} added {}, Somebody Else", mark(DANA), mark(HIDDEN))));
        assert_eq!(up("999999999999999 added 972501111111"), Some(format!("{} joined", mark(DANA))));
        assert_eq!(up("Somebody Else left"), None);
        assert_eq!(up(&format!("{} left", mark(DANA))), None);
        assert_eq!(up("📞 Missed voice call"), None);
        assert_eq!(up("Dana changed the group name to \"972501111111 left\""), Some(format!("{} changed the group name to \"972501111111 left\"", mark(DANA))));
    }

    #[test]
    fn a_marked_text_is_not_a_person() {
        for t in ["\u{2068}hello\u{2069} left", "\u{2068}123", "\u{2068}", "plain"] {
            assert!(!has_people(t));
            assert_eq!(split(t), vec![Part::Text(t.to_string())]);
        }
    }
}

//! Emoji by name: ":heart" in the message box, and the picker's search and categories. Names
//! come from the `emojis` crate (Unicode and GitHub); the Hebrew words are ours.
//!
//! Only emoji of one character are offered: the text engine draws those from Windows' own emoji
//! font, but it can't join several into one (families, flags, professions).

use std::sync::OnceLock;

use emojis::{Emoji, Group};

/// Hebrew words for the emoji people look for most.
const HEBREW: &[(&str, &str)] = &[
    ("😀", "חיוך שמח"), ("😂", "צחוק צוחק דמעות חחח"), ("🤣", "צחוק מתגלגל חחח"), ("😊", "חיוך מסמיק שמח"), ("😉", "קריצה"),
    ("😍", "מאוהב אהבה עיניים"), ("🥰", "אהבה מאוהב לבבות"), ("😘", "נשיקה"), ("😋", "טעים"), ("😎", "מגניב משקפי שמש"),
    ("🤓", "חנון"), ("🥳", "מסיבה חגיגה יום הולדת"), ("😏", "חיוך ממזרי"), ("😞", "מאוכזב עצוב"), ("😢", "עצוב בוכה דמעה"),
    ("😭", "בוכה בכי"), ("😡", "כועס עצבני"), ("😠", "כועס"), ("🤬", "מקלל כועס"), ("🤯", "ראש מתפוצץ הלם"),
    ("😳", "נבוך מופתע"), ("😱", "פחד צעקה הלם"), ("😨", "מפוחד"), ("😰", "לחוץ מזיע"), ("🤗", "חיבוק"),
    ("🤔", "חושב מחשבה"), ("🤫", "שקט ששש"), ("🤐", "פה סגור"), ("😴", "ישן עייף לילה"), ("🥱", "מפהק עייף"),
    ("🤒", "חולה חום"), ("🤢", "בחילה מגעיל"), ("🤮", "מקיא"), ("🤧", "מתעטש חולה"), ("😷", "מסכה חולה"),
    ("🥺", "בבקשה מתחנן"), ("😅", "הקלה מזיע צחוק"), ("🙄", "גלגול עיניים"), ("😬", "אוי מבוכה"), ("🤡", "ליצן"),
    ("👻", "רוח"), ("💀", "גולגולת מת"), ("👽", "חייזר"), ("🤖", "רובוט"), ("💩", "קקי"),
    ("👍", "לייק אגודל בסדר אוקיי"), ("👎", "דיסלייק לא"), ("👌", "אוקיי מעולה"), ("✌", "שלום ניצחון"), ("🤞", "אצבעות משולבות בהצלחה"),
    ("🤙", "דבר איתי"), ("👋", "שלום להתראות ביי היי"), ("👏", "מחיאות כפיים כל הכבוד"), ("🙌", "ידיים למעלה הידד"), ("🙏", "תודה בבקשה תפילה"),
    ("🤝", "לחיצת יד עסקה הסכם"), ("💪", "שריר חזק כוח"), ("👉", "אצבע ימינה"), ("👈", "אצבע שמאלה"), ("👆", "אצבע למעלה"),
    ("👇", "אצבע למטה"), ("👀", "עיניים מסתכל"), ("🫶", "לב ידיים"), ("❤", "לב אהבה אדום"), ("🧡", "לב כתום"),
    ("💛", "לב צהוב"), ("💚", "לב ירוק"), ("💙", "לב כחול"), ("💜", "לב סגול"), ("🖤", "לב שחור"),
    ("🤍", "לב לבן"), ("💔", "לב שבור"), ("💕", "לבבות"), ("💯", "מאה אחוז מושלם"), ("🔥", "אש חם לוהט"),
    ("✨", "נצנצים ניצוצות"), ("⭐", "כוכב"), ("🌟", "כוכב זוהר"), ("⚡", "ברק חשמל"), ("💥", "פיצוץ בום"),
    ("🎉", "חגיגה מסיבה מזל טוב"), ("🎊", "קונפטי חגיגה"), ("🎂", "עוגה יום הולדת"), ("🎁", "מתנה"), ("🎈", "בלון"),
    ("🏆", "גביע ניצחון"), ("🥇", "מדליה ראשון"), ("⚽", "כדורגל"), ("🏀", "כדורסל"), ("🎮", "משחק גיימינג"),
    ("🎵", "מוזיקה תו"), ("🎶", "מוזיקה שיר"), ("🎧", "אוזניות"), ("🎸", "גיטרה"), ("🎬", "סרט"),
    ("☀", "שמש"), ("🌞", "שמש"), ("🌙", "ירח לילה"), ("🌈", "קשת"), ("🌧", "גשם"),
    ("☔", "גשם מטריה"), ("❄", "שלג קר"), ("🌊", "ים גל"), ("🏖", "חוף ים"), ("🌹", "ורד פרח"),
    ("🌸", "פרח"), ("🌻", "חמנייה פרח"), ("🌳", "עץ"), ("🍀", "תלתן מזל"), ("🐶", "כלב"),
    ("🐱", "חתול"), ("🐭", "עכבר"), ("🦁", "אריה"), ("🐵", "קוף"), ("🐷", "חזיר"),
    ("🐻", "דוב"), ("🐼", "פנדה"), ("🦄", "חד קרן"), ("🐟", "דג"), ("🦋", "פרפר"),
    ("🐝", "דבורה"), ("🍕", "פיצה"), ("🍔", "המבורגר"), ("🍟", "צ'יפס"), ("🌮", "טאקו"),
    ("🍣", "סושי"), ("🥗", "סלט"), ("🧆", "פלאפל"), ("🥙", "פיתה שווארמה"), ("🍎", "תפוח"),
    ("🍌", "בננה"), ("🍉", "אבטיח"), ("🍓", "תות"), ("🍇", "ענבים"), ("🍫", "שוקולד"),
    ("🍩", "דונאט סופגנייה"), ("🍪", "עוגיה"), ("🍦", "גלידה"), ("🍰", "עוגה"), ("☕", "קפה"),
    ("🍵", "תה"), ("🍺", "בירה"), ("🍻", "לחיים בירה"), ("🥂", "לחיים שמפניה"), ("🍷", "יין"),
    ("💧", "מים טיפה"), ("🚗", "אוטו מכונית רכב"), ("🚕", "מונית"), ("🚌", "אוטובוס"), ("🚆", "רכבת"),
    ("✈", "מטוס טיסה"), ("🚀", "רקטה חללית"), ("🚲", "אופניים"), ("🏠", "בית"), ("🏢", "משרד בניין"),
    ("🏥", "בית חולים"), ("🏫", "בית ספר"), ("📍", "מיקום סיכה"), ("⏰", "שעון מעורר"), ("⏳", "שעון חול זמן"),
    ("📅", "תאריך לוח שנה"), ("📞", "טלפון שיחה"), ("📱", "טלפון נייד"), ("💻", "מחשב"), ("📧", "מייל"),
    ("📷", "מצלמה תמונה"), ("📎", "אטב קובץ"), ("📌", "נעץ"), ("📝", "פתק רשימה"), ("📚", "ספרים לימודים"),
    ("💡", "רעיון נורה"), ("🔑", "מפתח"), ("🔒", "מנעול נעול"), ("🔔", "פעמון התראה"), ("💰", "כסף"),
    ("💸", "כסף עף"), ("💳", "אשראי כרטיס"), ("🛒", "קניות עגלה"), ("📦", "חבילה משלוח"), ("🛠", "כלים תיקון"),
    ("✅", "וי אישור בוצע"), ("❌", "איקס לא ביטול"), ("❓", "שאלה סימן שאלה"), ("❗", "קריאה חשוב"), ("⚠", "אזהרה"),
    ("🆗", "אוקיי"), ("🆕", "חדש"), ("🕎", "חנוכה מנורה"), ("✡", "מגן דוד"), ("🕍", "בית כנסת"),
    ("🍾", "שמפניה חגיגה"), ("👶", "תינוק"), ("👑", "כתר מלך מלכה"), ("💍", "טבעת חתונה"), ("👰", "כלה חתונה"),
    ("🤰", "הריון"), ("🙈", "קוף לא רואה מבוכה"), ("🤷", "לא יודע מושך כתפיים"), ("🤦", "יד על הפנים"), ("🏃", "רץ ריצה"),
    ("💃", "רוקדת ריקוד"), ("🕺", "רוקד ריקוד"), ("🧘", "מדיטציה יוגה"), ("🛌", "מיטה שינה"), ("🚿", "מקלחת"),
];

/// One character (plus the invisible "as emoji" mark).
fn single(e: &Emoji) -> bool {
    e.as_str().chars().filter(|c| *c != '\u{fe0f}').count() == 1 && e.group() != Group::Flags
}

/// The emoji we offer: of one character, and in this Windows' emoji font. The newest ones often
/// aren't yet, and would show as an empty box.
fn all() -> &'static [&'static Emoji] {
    static ALL: OnceLock<Vec<&'static Emoji>> = OnceLock::new();
    ALL.get_or_init(|| {
        use ab_glyph::Font;
        let font = std::fs::read(r"C:\Windows\Fonts\seguiemj.ttf").ok().and_then(|b| ab_glyph::FontVec::try_from_vec(b).ok());
        let drawn = |e: &Emoji| match (&font, e.as_str().chars().next()) {
            (Some(f), Some(c)) => f.glyph_id(c).0 != 0,
            _ => true,
        };
        emojis::iter().filter(|e| single(e) && drawn(e)).collect()
    })
}

fn hebrew(e: &Emoji) -> Option<&'static str> {
    let bare = e.as_str().trim_end_matches('\u{fe0f}');
    HEBREW.iter().find(|(x, _)| x.trim_end_matches('\u{fe0f}') == bare).map(|(_, w)| *w)
}

/// The best matches for a word, best first: names that start with it, then names that contain it.
pub fn search(word: &str, n: usize) -> Vec<&'static Emoji> {
    let q = word.trim().to_lowercase().replace('_', " ");
    if q.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<(u8, usize, &'static Emoji)> = Vec::new();
    for (i, e) in all().iter().copied().enumerate() {
        let mut best = 9;
        let mut see = |s: &str, exact: u8| {
            let s = s.to_lowercase();
            if s == q {
                best = best.min(exact);
            } else if s.starts_with(&q) {
                best = best.min(exact + 1);
            } else if s.split([' ', '-']).any(|w| w.starts_with(&q)) {
                best = best.min(exact + 2);
            }
        };
        for s in e.shortcodes() {
            see(&s.replace('_', " "), 0);
        }
        see(e.name(), 1);
        for w in hebrew(e).unwrap_or("").split(' ').filter(|w| !w.is_empty()) {
            see(w, 0);
        }
        if best < 9 {
            hits.push((best, i, e));
        }
    }
    hits.sort_by_key(|h| (h.0, h.1));
    hits.into_iter().take(n).map(|h| h.2).collect()
}

/// The picker's sections: a title, a tab icon and the emoji.
pub fn groups() -> Vec<(&'static str, &'static str, Vec<&'static Emoji>)> {
    const G: [(Group, &str, &str); 8] = [
        (Group::SmileysAndEmotion, "Smileys", "😀"),
        (Group::PeopleAndBody, "People", "👋"),
        (Group::AnimalsAndNature, "Animals & nature", "🐶"),
        (Group::FoodAndDrink, "Food & drink", "🍔"),
        (Group::Activities, "Activities", "⚽"),
        (Group::TravelAndPlaces, "Travel & places", "🚗"),
        (Group::Objects, "Objects", "💡"),
        (Group::Symbols, "Symbols", "❤"),
    ];
    G.iter().map(|(g, name, icon)| (*name, *icon, all().iter().copied().filter(|e| e.group() == *g).collect())).collect()
}

pub fn get(s: &str) -> Option<&'static Emoji> {
    emojis::get(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emoji_by_name_in_both_languages() {
        let top = |q: &str| search(q, 5).iter().map(|e| e.as_str().trim_end_matches('\u{fe0f}')).collect::<Vec<_>>();
        assert!(top("heart").contains(&"❤"), "{:?}", top("heart"));
        assert!(top("thumbs").contains(&"👍"), "{:?}", top("thumbs"));
        assert_eq!(top("tada")[0], "🎉");
        assert!(top("צחוק").contains(&"😂"), "{:?}", top("צחוק"));
        assert!(top("תודה").contains(&"🙏"));
        assert!(search("zzzz", 5).is_empty() && search(" ", 5).is_empty());
    }

    #[test]
    fn hebrew_words_name_real_single_emoji() {
        for (e, words) in HEBREW {
            let hit = emojis::iter().find(|x| x.as_str().trim_end_matches('\u{fe0f}') == e.trim_end_matches('\u{fe0f}'));
            assert!(hit.is_some_and(single), "{e} ({words})");
        }
    }
}

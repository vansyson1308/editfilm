//! Directions in plain words, English or Vietnamese, read into changes a brief can hold.
//!
//! "Keep the original laugh, remove the dramatic music and make the ending quieter" is three
//! clauses. Each is read by what it names (the laugh, the music, the ending), what is asked of it
//! (keep, remove, quieter) and whether that is negated ("đừng bỏ nhạc" keeps the music). What
//! comes out can be inspected: every change carries the words it was read from.
//!
//! - **Rules** are lasting and checked against every plan. Only a clause that means the whole of
//!   something makes a hard one: "bỏ nhạc" is `music: none`. "Remove the *dramatic* music" turns
//!   down one kind of music, so it is `about` music/remove with the rule `music: restrained`: a
//!   later plan may still use a quiet piece, and the agent has to judge which piece was meant.
//!   What is said of one place ("no music at the end") makes no rule at all.
//! - **About** is what the direction asks of a part of the cut. Relative words ("shorter",
//!   "slower") are only here: what they mean depends on the cut they were said about.
//! - **Unread** is every clause that was not understood. Nothing is guessed: the agent interprets
//!   those itself. A clause that asks, compares or sets a condition is unread too.
//!
//! "Warmer" with nothing named is `about` *tone*: whether the colour or the feeling is meant is
//! for the agent to decide. A direction that asks for a whole manner ("less cheesy") sets several
//! rules, and those never loosen one the same text states outright ("no music, less cheesy").

use std::collections::HashMap;
use std::sync::OnceLock;

use serde_json::{Value, json};

use super::short;
use crate::assets::manifest::fold;

/// Most characters read; a direction is a few sentences.
const MAX_CHARS: usize = 4000;
/// Longest stretch of the person's words quoted with a change.
const QUOTE: usize = 200;
/// Longest film length a direction may ask for (100 hours).
const MAX_LENGTH: f64 = 360_000.0;

/// A direction as read.
#[derive(Debug, Default)]
pub(super) struct Reading {
    /// Rule key, its new value and the words it comes from. Each key at most once.
    pub rules: Vec<(String, Value, String)>,
    /// What is asked of which part: topic, `keep|remove|quieter|louder|slower|faster|shorter|longer|less|more|warmer`, words.
    pub about: Vec<(String, &'static str, String)>,
    /// Clauses nothing matched, in the person's words; also one that gave a length and says more
    /// than that ("a warm two-minute film of our trip").
    pub unread: Vec<String>,
}

/// Read `text`. Never fails: what is not understood is in [`Reading::unread`].
pub(super) fn read(text: &str) -> Reading {
    let cut = text.char_indices().nth(MAX_CHARS).map(|(i, _)| i);
    let text = cut.and_then(|i| text.get(..i)).unwrap_or(text);
    let mut r = Reader { text, out: Reading::default(), firm: Vec::new(), recent: Vec::new(), last: None };
    for c in clauses(tokens(text)) {
        r.clause(&c);
    }
    if cut.is_some() {
        r.out.unread.push(format!("(everything after the first {MAX_CHARS} characters)"));
    }
    r.out
}

// ---------- words ----------

/// What stands before a word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Gap {
    Space,
    Comma,
    Stop,
}

/// A word of a text: lower case, apostrophes dropped, marks composed.
#[derive(Debug)]
pub(super) struct Token {
    word: String,
    /// `word` without accents.
    bare: String,
    from: usize,
    to: usize,
    gap: Gap,
}

/// The vowels a tone mark goes on, each with its grave, acute, hook, tilde and dot-below forms.
const TONES: [&str; 12] = ["aàáảãạ", "ăằắẳẵặ", "âầấẩẫậ", "eèéẻẽẹ", "êềếểễệ", "iìíỉĩị", "oòóỏõọ", "ôồốổỗộ", "ơờớởỡợ", "uùúủũụ", "ưừứửữự", "yỳýỷỹỵ"];

/// Put a combining mark on the last letter of `word`, so that text typed in decomposed form reads
/// like the composed one. A mark that fits nothing is dropped.
fn compose(word: &mut String, mark: char) {
    let Some(last) = word.pop() else { return };
    let Some((row, tone)) = TONES.iter().enumerate().find_map(|(r, set)| set.chars().position(|c| c == last).map(|t| (r, t))) else {
        word.push(last);
        return;
    };
    // rows: a ă â, e ê, i, o ô ơ, u ư, y
    let (row, tone) = match mark {
        '\u{0300}' => (row, 1),
        '\u{0301}' => (row, 2),
        '\u{0309}' => (row, 3),
        '\u{0303}' => (row, 4),
        '\u{0323}' => (row, 5),
        '\u{0306}' if row == 0 => (1, tone),
        '\u{0302}' if matches!(row, 0 | 3 | 6) => (if row == 0 { 2 } else { row + 1 }, tone),
        '\u{031B}' if matches!(row, 6 | 9) => (if row == 6 { 8 } else { 10 }, tone),
        _ => (row, tone),
    };
    word.push(TONES.get(row).and_then(|set| set.chars().nth(tone)).unwrap_or(last));
}

/// The words of `text` in order, with the punctuation between them.
pub(super) fn tokens(text: &str) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::new();
    let mut word = String::new();
    let (mut from, mut gap) = (0, Gap::Stop);
    let mut before = ' ';
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let next = chars.peek().map_or(' ', |n| n.1);
        let digits = before.is_ascii_digit() && next.is_ascii_digit();
        let inside = c.is_alphanumeric()
            || (!word.is_empty() && matches!(c, '\u{0300}'..='\u{036F}' | '\'' | '’' | 'ʼ') && c != before)
            || (digits && matches!(c, '.' | ',' | ':' | '-' | '–'))
            || (word.is_empty() && c == '-' && next.is_ascii_digit());
        if inside {
            if word.is_empty() {
                from = i;
            }
            push_letter(&mut word, c);
        } else {
            if !word.is_empty() {
                let w = std::mem::take(&mut word);
                out.push(Token { bare: fold(&w), word: w, from, to: i, gap });
                gap = Gap::Space;
            }
            gap = gap.max(gap_of(c, before));
        }
        before = c;
    }
    if !word.is_empty() {
        out.push(Token { bare: fold(&word), word, from, to: text.len(), gap });
    }
    out
}

fn push_letter(word: &mut String, c: char) {
    match c {
        '\'' | '’' | 'ʼ' => {}
        '–' => word.push('-'),
        _ => {
            for l in c.to_lowercase() {
                if ('\u{0300}'..='\u{036F}').contains(&l) { compose(word, l) } else { word.push(l) }
            }
        }
    }
}

fn gap_of(c: char, before: char) -> Gap {
    match c {
        '.' | '!' | '?' | ';' | '\n' | '\r' | '…' => Gap::Stop,
        ',' | ':' | '(' | ')' | '[' | ']' | '&' | '+' | '—' => Gap::Comma,
        // a dash set apart by spaces, not the one in "slow-mo"
        '-' | '–' if before.is_whitespace() => Gap::Comma,
        _ => Gap::Space,
    }
}

/// How a phrase may be typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Typing {
    /// With or without its accents.
    Loose,
    /// Without its accents (or, for a word that has none, at all) only where the words around it
    /// are Vietnamese: `them` is *thêm* in "them nhac", not in "make them shorter".
    Vietnamese,
    /// Only as written: `cuoi` may be *cười*, *cuối* or *cưới*.
    Exact,
}

/// A phrase to look for: `đám cưới` is found as written and as `dam cuoi`; `!cười` only as
/// written; `?thêm` without accents only among Vietnamese words.
#[derive(Debug)]
pub(super) struct Phrase {
    typing: Typing,
    /// Each word as written and without accents.
    words: Vec<(String, String)>,
}

impl Phrase {
    pub(super) fn new(written: &str) -> Self {
        let (typing, rest) = match (written.strip_prefix('!'), written.strip_prefix('?')) {
            (Some(r), _) => (Typing::Exact, r),
            (_, Some(r)) => (Typing::Vietnamese, r),
            _ => (Typing::Loose, written),
        };
        Self { typing, words: tokens(rest).into_iter().map(|t| (t.word, t.bare)).collect() }
    }

    pub(super) fn len(&self) -> usize {
        self.words.len()
    }

    /// Whether the phrase stands at word `i` of `text`.
    pub(super) fn at(&self, text: &[Token], i: usize, tongue: Tongue) -> bool {
        let Some(here) = text.get(i..i.saturating_add(self.words.len())) else { return false };
        !self.words.is_empty() && here.iter().zip(&self.words).all(|(t, (w, bare))| t.bare == *bare && self.typed(&t.word, w, tongue))
    }

    fn typed(&self, word: &str, as_written: &str, tongue: Tongue) -> bool {
        let plain = word.is_ascii();
        if word == as_written {
            return !plain || self.typing != Typing::Vietnamese || tongue.vietnamese;
        }
        // each letter as written or without its accent; never with another accent
        let fits = || word.chars().zip(as_written.chars()).zip(fold(as_written).chars()).all(|((t, p), b)| t == p || t == b);
        match self.typing {
            Typing::Exact => false,
            Typing::Vietnamese => plain && tongue.vietnamese && !tongue.accented,
            Typing::Loose => fits(),
        }
    }
}

/// What the words around a phrase are.
#[derive(Clone, Copy, Debug)]
pub(super) struct Tongue {
    vietnamese: bool,
    accented: bool,
}

/// Common Vietnamese words that, without accents, are not English ones.
const VIETNAMESE: &[&str] = &[
    "khong", "nhac", "giu", "tieng", "hon", "doan", "phim", "hieu", "qua", "nhe", "nha", "cho", "lam", "cai", "nay", "nhung", "phu", "bot", "ngan", "cham",
    "nhanh", "dung", "giay", "phut", "duoi", "khoang", "thoi", "chut", "xiu", "roi", "kieu", "giong", "nhien", "thuong", "giam", "ket", "quay", "nhip", "chu",
];

pub(super) fn tongue(text: &[Token]) -> Tongue {
    let accented = text.iter().any(|t| !t.word.is_ascii());
    Tongue { vietnamese: accented || text.iter().any(|t| VIETNAMESE.contains(&t.word.as_str())), accented }
}

/// Whether what stands at word `i` is only named to be turned down: "not a commercial", "don't
/// make it look like a TikTok", "đừng giống quảng cáo".
pub(super) fn unlike(text: &[Token], i: usize) -> bool {
    const NOT: &[&str] = &["dont", "not", "no", "never", "without", "isnt", "shouldnt", "khong", "đừng", "dung"];
    const LIKE: &[&str] = &["like", "into", "giong", "kieu", "nhu", "thanh"];
    const SMALL: &[&str] = &["a", "an", "the", "any", "another", "typical", "generic", "phai", "la", "mot", "video", "clip"];
    let (mut liked, mut near) = (false, true);
    for j in (0..i).rev() {
        let (Some(t), Some(after)) = (text.get(j), text.get(j + 1)) else { return false };
        if after.gap != Gap::Space {
            return false;
        }
        if NOT.contains(&t.word.as_str()) || t.bare == "khong" {
            return liked || near;
        }
        liked |= LIKE.contains(&t.bare.as_str());
        near &= SMALL.contains(&t.bare.as_str());
    }
    false
}

// ---------- vocabulary ----------

/// What a phrase is doing in a clause.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// A part of the cut; `true` when it is only one sort of it (a zoom, of all effects).
    Topic(&'static str, bool),
    Keep,
    Remove,
    Add,
    /// want, need, cần
    Want,
    /// have, with, có
    Have,
    Less,
    More,
    /// *hơn* after a word: more of that.
    Rather,
    Much,
    Overdo,
    Feature,
    Mix,
    Change,
    Only,
    /// don't, đừng: turns around what follows.
    Not,
    /// no, without, không: the same, and enough by itself before a part ("no music").
    None,
    Too,
    /// rushed, vội: a complaint however it is put.
    Hurried,
    /// shorter, ngắn hơn
    Compare(&'static str),
    /// short, ngắn: which way it goes depends on "too" and "not"
    Quality(&'static str),
    Mood(Mood),
    /// like, into, giống, kiểu
    Look,
    /// turn … down, bring … up
    Turn,
    Down,
    Up,
    /// Words that name a place or a sort after a noun: from, at, trong, lúc.
    Place,
    /// The same, unless it opens the clause and so asks: where, when, ai.
    Ask,
    Is,
    /// The film itself: it, video, phim.
    Whole,
    /// Carries nothing to act on.
    Fill,
    /// The same, and marks a request: make, please, cho, thôi, nhé.
    Urge,
    /// A question, comparison or condition: not a direction that can be read here.
    Block,
    /// Takes back part of what was just said: except, unless, ngoại trừ.
    Except,
    /// Without accents either *đừng* (don't) or *dùng* (use): see [`settle`].
    Dung,
    /// *no* in English, *nó* (it) in Vietnamese typed without accents.
    No,
    Plain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mood {
    Cheesy,
    /// *làm màu*: to show off, unless the clause is about colour.
    ShowOff,
    Flashy,
    Simple,
    TikTok,
    Everyday,
    Energetic,
    Calm,
}

/// The vocabulary; phrases are separated by `|` (see [`Phrase`] for `!` and `?`). Of two phrases
/// at one place the longer is read, then the one listed first.
const WORDS: &[(Kind, &str)] = &[
    // --- parts of the cut
    (Kind::Topic("music", false), "music|background music|soundtrack|song|songs|bgm|nhạc|nhạc nền|âm nhạc|bài hát|bài nhạc"),
    (Kind::Topic("laugh", false), "laugh|laughs|laughter|laughing|giggle|giggles|giggling|tiếng cười|!cười"),
    (Kind::Topic("voice", false), "voice|voices|dialogue|dialog|speech|talking|tiếng nói|giọng nói|!giọng|lời nói|lời thoại|!thoại"),
    (Kind::Topic("voice-over", false), "voiceover|voice over|narration|narrator|lời bình|thuyết minh"),
    (
        Kind::Topic("sound", false),
        "sound|sounds|audio|original sound|original sounds|original audio|natural sound|natural sounds|nat sound|real sound|live sound|ambient sound|ambience|\
         ambient|âm thanh|âm thanh gốc|tiếng gốc|âm gốc|âm thanh thật|tiếng thật|tiếng động|tiếng hiện trường|âm thanh hiện trường|âm thanh tự nhiên",
    ),
    (Kind::Topic("sound", true), "tiếng sóng|tiếng gió|tiếng mưa|tiếng chim|tiếng biển"),
    (Kind::Topic("silence", false), "silence|silences|pause|pauses|khoảng lặng|im lặng|sự im lặng|khoảng nghỉ|quãng nghỉ"),
    (Kind::Topic("noise", false), "noise|noises|background noise|wind noise|hiss|tiếng ồn|tạp âm|tiếng rè|tiếng ù"),
    (Kind::Topic("sound effects", false), "sound effect|sound effects|sfx|hiệu ứng âm thanh"),
    (
        Kind::Topic("ending", false),
        "ending|the end|finale|closing|đoạn kết|phần kết|cái kết|kết phim|!kết|đoạn cuối|phần cuối|khúc cuối|cuối phim|cuối video|!cuối",
    ),
    (Kind::Topic("opening", false), "opening|intro|beginning|the start|mở đầu|mở màn|đoạn đầu|phần đầu|khúc đầu|đầu phim|đầu video"),
    (Kind::Topic("pace", false), "pace|pacing|rhythm|tempo|cutting|?nhịp|nhịp độ|nhịp điệu|nhịp phim|nhịp dựng|tiết tấu|tốc độ"),
    (Kind::Topic("pace", true), "cuts|cú cắt"),
    (Kind::Topic("titles", false), "title|titles|text|texts|on screen text|tiêu đề|!chữ|dòng chữ|chữ trên màn hình|chữ chạy"),
    (Kind::Topic("titles", true), "lower third|lower thirds"),
    (Kind::Topic("captions", false), "caption|captions|subtitle|subtitles|subs|phụ đề|vietsub"),
    (Kind::Topic("effects", false), "effect|effects|visual effects|special effects|vfx|hiệu ứng|kỹ xảo|kĩ xảo"),
    (Kind::Topic("effects", true), "transition|transitions|filter|filters|zoom|zooms|glitch|glitches|chuyển cảnh|hiệu ứng chuyển cảnh|bộ lọc"),
    (Kind::Topic("memes", false), "meme|memes|sticker|stickers|emoji|emojis|gif|gifs|ảnh chế|nhãn dán"),
    (Kind::Topic("slow motion", false), "slow motion|slowmotion|slowmo|slow mo|slomo|quay chậm|tua chậm|chuyển động chậm"),
    (Kind::Topic("colour", false), "colour|colours|color|colors|grade|grading|colour grade|color grade|!màu|màu sắc|tông màu"),
    (Kind::Topic("length", false), "length|duration|running time|runtime|độ dài|thời lượng"),
    (
        Kind::Topic("order", false),
        "in order|chronological|chronologically|chronological order|in chronological order|theo thứ tự|đúng thứ tự|theo thứ tự thời gian|\
         đúng thứ tự thời gian|thứ tự thời gian|theo trình tự|đúng trình tự|theo trình tự thời gian|trình tự thời gian",
    ),
    // --- not what they look like
    (Kind::Plain, "nụ cười|mỉm cười|buồn cười|gây cười|short film|short films|phim ngắn|bộ phim ngắn|hôm qua|vừa qua|out of order|máy quay|lớn lên|ở nhà"),
    // --- what is asked
    (Kind::Keep, "keep|keeping|preserve|retain|protect|hold on to|giữ|giữ lại|giữ nguyên|giữ y nguyên|để nguyên|để lại|bảo vệ"),
    (
        Kind::Remove,
        "remove|removed|removing|delete|lose|losing|cut|cut out|take out|take away|get rid of|strip|strip out|mute|kill|drop|turn off|avoid|ditch|no more|\
         ?bỏ|bỏ đi|bỏ hết|bỏ luôn|xóa|xoá|xóa bỏ|xoá bỏ|?cắt|cắt bỏ|loại bỏ|lược bỏ|?tắt|?gỡ|gỡ bỏ|?mất|?thiếu|?tránh|?dẹp",
    ),
    (Kind::Add, "add|adding|put|put in|include|use|using|insert|?thêm|thêm vào|cho thêm|?chèn|!dùng|sử dụng"),
    (Kind::Want, "want|wanted|need|needs|needed|necessary|?cần|cần thiết|muốn"),
    (Kind::Have, "have|has|with|?có"),
    (
        Kind::Less,
        "less|fewer|reduce|tone down|dial down|dial back|cut down on|cut back on|ease up on|?bớt|bớt đi|?giảm|giảm bớt|bỏ bớt|cắt bớt|?ít|ít hơn|hạn chế|tiết chế",
    ),
    (Kind::More, "more|extra|increase|nhiều hơn|?tăng|tăng thêm"),
    (Kind::Rather, "?hơn"),
    (Kind::Much, "much|many|lots|lots of|a lot of|tons of|?nhiều"),
    (Kind::Overdo, "overdo|overdo it|overuse|overdid|overdone|lạm dụng|làm quá|làm quá đà|quá đà|quá tay"),
    (Kind::Feature, "feature|featured|chủ đạo|làm chủ đạo"),
    (Kind::Mix, "mix|blend|?trộn|hòa trộn|hoà trộn"),
    (Kind::Change, "change|changing|replace|swap|touch|alter|adjust|fix|mess with|?đổi|?thay|thay đổi|thay thế|?chỉnh|?sửa|động vào|đụng vào|!đụng"),
    (Kind::Only, "only|?chỉ"),
    (Kind::Not, "dont|do not|not|never|cannot|cant|wont|doesnt|shouldnt|didnt|!đừng|?chớ"),
    (Kind::None, "without|stop|nothing|không|ko|!hông|?khỏi|chẳng"),
    (Kind::Dung, "!dung"),
    (Kind::No, "!no"),
    (Kind::Too, "too|overly|?quá|?hơi"),
    // --- which way
    (
        Kind::Compare("shorter"),
        "shorter|shorten|trim|tighten|tighten up|cut it shorter|cut it down|trim it down|ngắn hơn|ngắn lại|ngắn bớt|rút ngắn|rút gọn|thu gọn|gọn hơn|gọn lại|cắt ngắn|cắt ngắn hơn|cắt ngắn lại|cắt ngắn bớt",
    ),
    (Kind::Compare("longer"), "longer|lengthen|extend|dài hơn|dài ra|dài thêm|kéo dài"),
    (Kind::Compare("slower"), "slower|slow down|slow it down|slow this down|chậm hơn|chậm lại|chậm bớt"),
    (Kind::Compare("faster"), "faster|quicker|snappier|speed up|speed it up|nhanh hơn|nhanh lên"),
    (
        Kind::Compare("quieter"),
        "quieter|softer|lower|turn down|nhỏ hơn|nhỏ lại|nhỏ bớt|nhỏ xuống|vặn nhỏ|bé lại|êm hơn|yên tĩnh hơn|yên ắng hơn|lặng hơn|tĩnh lặng hơn|im ắng hơn|dịu hơn|dịu lại",
    ),
    (Kind::Compare("louder"), "louder|turn up|to hơn|to lên|lớn hơn|vặn to"),
    (Kind::Compare("warmer"), "warmer|ấm hơn|ấm áp hơn|ấm lên"),
    (Kind::Quality("shorter"), "short|brief|ngắn|ngắn gọn"),
    (Kind::Quality("longer"), "long|lengthy|dài"),
    (Kind::Quality("slower"), "slow|chậm"),
    (Kind::Quality("faster"), "fast|quick|nhanh"),
    (Kind::Hurried, "rushed|hurried|rush|vội|vội vàng"),
    (Kind::Quality("quieter"), "quiet|soft|low|?nhỏ|yên tĩnh|?lặng|?êm"),
    (Kind::Quality("louder"), "loud|noisy|?to|?ồn|ồn ào|?lớn"),
    (Kind::Quality("warmer"), "warm|?ấm|ấm áp"),
    // --- manners
    (
        Kind::Mood(Mood::Cheesy),
        "cheesy|cheesiness|corny|cringe|cringey|cringy|sappy|tacky|kitschy|melodramatic|over the top|overedited|over edited|overproduced|\
         ?sến|sến súa|sến sẩm|!lố|lố lăng|làm lố|màu mè|sướt mướt|ủy mị|uỷ mị",
    ),
    (Kind::Mood(Mood::ShowOff), "làm màu|show off|showing off"),
    (Kind::Mood(Mood::Flashy), "flashy|fancy|cầu kỳ|cầu kì|hoa lá cành|rườm rà|phô trương"),
    (Kind::Mood(Mood::Simple), "simple|simpler|minimal|understated|đơn giản|tối giản|giản đơn"),
    (Kind::Mood(Mood::TikTok), "tiktok|tiktoks|tik tok|influencer|influencers|youtuber|youtubers"),
    (
        Kind::Mood(Mood::Everyday),
        "natural|authentic|real|everyday|real life|homemade|down to earth|đời thường|tự nhiên|chân thật|chân thực|mộc mạc|giản dị|bình dị|gần gũi",
    ),
    (Kind::Mood(Mood::Energetic), "energetic|energy|lively|livelier|upbeat|punchy|punchier|dynamic|sôi động|năng động|năng lượng|sôi nổi"),
    (Kind::Mood(Mood::Calm), "calm|calmer|gentle|gentler|relaxed|peaceful|nhẹ nhàng|êm đềm|bình yên|yên bình|thư thái|chậm rãi|thong thả"),
    // --- small words
    (Kind::Look, "like|look like|looks like|style|into|?giống|trông giống|?kiểu|?như|?thành|phong cách"),
    (Kind::Turn, "turn|bring|?vặn"),
    (Kind::Down, "down|?xuống"),
    (Kind::Up, "up|?lên"),
    (
        Kind::Place,
        "in|on|at|during|from|for|under|over|while|by|of|after|before|between|?trong|?ở|?tại|?lúc|?khi|?của|?từ|?dưới|?vào|?giữa|?sau|?trước|?đoạn|?phần|?khúc|?cảnh",
    ),
    (Kind::Ask, "where|which|who|when|what|how|!sao|?ai|bao giờ"),
    (Kind::Is, "is|are|was|were|feels|sounds|seems|!là|?bị"),
    (
        Kind::Whole,
        "it|its|video|videos|film|movie|clip|edit|the cut|this cut|everything|whole thing|vlog|?nó|phim|bộ phim|bản dựng|bản này|cả phim|toàn bộ phim|đoạn phim",
    ),
    (
        Kind::Block,
        "why|instead of|rather than|if|other than|is there|are there|there is|theres|there are|as much as|than|?so với|cut to|cut on|cuts to|cuts on|cut with|do we|do i|does it|should we|should i|shall we|\
         tại sao|vì sao|sao lại|không phải|có phải|thay vì|thay cho|nếu|cắt theo|cắt đúng",
    ),
    (Kind::Except, "except|unless|apart from|ngoại trừ|trừ khi|?trừ"),
    (Kind::Urge, "make|making|let|should|please|pls|làm|cho|hãy|đi|thôi|nha|nhé|nhe|giúp|dùm|giùm|hộ|lại"),
    (
        Kind::Fill,
        "a|an|the|my|our|your|this|that|these|those|them|some|any|all|just|really|very|so|bit|a bit|a little|little|slightly|kind of|sort of|or|nor|hoặc|\
         would|could|can|will|you|i|id|im|we|me|us|be|do|to|as|and|also|now|still|stay|feel|feeling|sound more|whole|entire|original|background|track|tracks|again|\
         thanks|thank you|ok|okay|yes|how about|what about|not just|not only|gonna|going|version|overall|completely|totally|\
         nghe|ạ|với|mình|em|anh|chị|tôi|tui|bạn|ơi|!và|một chút|chút|chút xíu|xíu|một tí|tí|tí xíu|một ít|cái|này|gì|gì cả|nào|everywhere|throughout|altogether|entirely|suốt|\
         đó|kia|ấy|luôn|hết|toàn bộ|tất cả|cả|gốc|nguyên|ban đầu|cuối cùng|vẫn|cứ|nên|thật|rất|hoàn toàn|cảm giác|không khí|thì|những|các|mấy|xin|vui lòng|\
         được không|được ko|được chứ|được|không chỉ|nữa|nền|trông|cảm ơn|vâng|dạ|sao cho",
    ),
];

struct Entry {
    phrase: Phrase,
    kind: Kind,
    /// Vietnamese puts what describes a noun after it.
    vietnamese: bool,
}

/// [`WORDS`] by the first word of each phrase without accents, longest phrase first.
fn vocabulary() -> &'static HashMap<String, Vec<Entry>> {
    static V: OnceLock<HashMap<String, Vec<Entry>>> = OnceLock::new();
    V.get_or_init(|| {
        let mut map: HashMap<String, Vec<Entry>> = HashMap::new();
        for (kind, list) in WORDS {
            for written in list.split('|') {
                let phrase = Phrase::new(written.trim());
                let Some(first) = phrase.words.first().map(|w| w.1.clone()) else { continue };
                map.entry(first).or_default().push(Entry { phrase, kind: *kind, vietnamese: !written.is_ascii() });
            }
        }
        for v in map.values_mut() {
            v.sort_by_key(|e| (std::cmp::Reverse(e.phrase.len()), e.phrase.typing == Typing::Loose));
        }
        map
    })
}

/// A phrase found in a clause.
#[derive(Clone, Copy, Debug)]
struct Item {
    kind: Kind,
    vietnamese: bool,
    /// Its words in the clause.
    from: usize,
    to: usize,
}

impl Item {
    fn is(&self, k: Kind) -> bool {
        self.kind == k
    }
    /// Carries nothing to act on.
    fn idle(&self) -> bool {
        matches!(self.kind, Kind::Fill | Kind::Urge)
    }
    fn negates(&self) -> bool {
        matches!(self.kind, Kind::Not | Kind::None)
    }
    /// A part of the cut that is not merely a place in it.
    fn part(&self) -> bool {
        matches!(self.kind, Kind::Topic(t, _) if !place(t))
    }
}

// ---------- clauses ----------

/// Words that belong together, and whether they carry on the sentence before them.
struct Clause {
    words: Vec<Token>,
    joined: bool,
}

const JOINS: &[&str] = &["and", "but", "then", "plus", "và", "va", "nhưng", "nhung", "mà", "ma", "rồi", "roi"];

fn clauses(words: Vec<Token>) -> Vec<Clause> {
    let mut out: Vec<Clause> = Vec::new();
    let mut open = Clause { words: Vec::new(), joined: false };
    let mut words = words.into_iter().peekable();
    let mut before = String::new();
    while let Some(t) = words.next() {
        let next = words.peek().map_or("", |n| n.bare.as_str());
        // "a minute and a half", "2 minutes and 30 seconds" are one length; "đám ma" is a funeral
        let counted = matches!(next, "half" | "a") && unit(&before).is_some() && next != "a"
            || number(next).is_some() && (unit(&before).is_some() || number(&before).is_some());
        let half = t.word == "and" && next == "a" && (unit(&before).is_some() || number(&before).is_some());
        let join = JOINS.contains(&t.word.as_str()) && !counted && !half && !(t.word == "ma" && before == "dam");
        // "a short film with no music": what follows "with" is a request of its own
        let with = matches!(t.word.as_str(), "with" | "without")
            && !open.words.is_empty()
            && !matches!(before.as_str(), "mix" | "blend" | "mess" | "cut" | "dont" | "not");
        if join || with || t.gap != Gap::Space {
            let joined = join || with || t.gap == Gap::Comma;
            let done = std::mem::replace(&mut open, Clause { words: Vec::new(), joined });
            if done.words.is_empty() {
                // ", and": still what the comma or stop before it made of it
                open.joined = joined && (done.joined || out.is_empty() || t.gap == Gap::Comma || join);
            } else {
                out.push(done);
            }
        }
        before.clone_from(&t.bare);
        if !join {
            open.words.push(t);
        }
    }
    if !open.words.is_empty() {
        out.push(open);
    }
    out
}

/// The phrases of a clause.
fn items(words: &[Token]) -> Vec<Item> {
    let tongue = tongue(words);
    let mut out: Vec<Item> = Vec::new();
    let mut i = 0;
    while let Some(t) = words.get(i) {
        let found = vocabulary().get(&t.bare).and_then(|v| v.iter().find(|e| e.phrase.at(words, i, tongue)));
        let (kind, vietnamese, n) = found.map_or((Kind::Plain, false, 1), |e| (e.kind, e.vietnamese, e.phrase.len()));
        out.push(Item { kind, vietnamese, from: i, to: i + n });
        i += n;
    }
    settle(&mut out, tongue);
    out
}

/// Decide the words that only their neighbours tell apart.
fn settle(items: &mut [Item], tongue: Tongue) {
    let colour = items.iter().any(|i| matches!(i.kind, Kind::Compare("warmer") | Kind::Quality("warmer")));
    for i in 0..items.len() {
        let next = items.get(i + 1..).and_then(|r| r.iter().find(|n| !n.idle())).map(|n| n.kind);
        let of = items.iter().take(i).any(|n| matches!(n.kind, Kind::Mood(_) | Kind::Much | Kind::Less));
        let names = matches!(next, Some(Kind::Topic(..)));
        let Some(it) = items.get_mut(i) else { return };
        it.kind = match it.kind {
            // "dung nhac" may be "đừng nhạc" or "dùng nhạc": left unread
            Kind::Dung if names || matches!(next, None | Some(Kind::Plain)) => Kind::Plain,
            Kind::Dung => Kind::Not,
            Kind::Rather if of => Kind::More,
            Kind::Rather => Kind::Plain,
            Kind::No if tongue.vietnamese && !names => Kind::Whole,
            Kind::No => Kind::None,
            Kind::Mood(Mood::ShowOff) if colour => Kind::Topic("colour", false),
            Kind::Mood(Mood::ShowOff) => Kind::Mood(Mood::Cheesy),
            Kind::Topic("colour", _) if !colour && it.to == it.from => Kind::Plain,
            k => k,
        };
    }
}

/// Something asked of a part of the cut.
fn asks(k: Kind) -> bool {
    matches!(k, Kind::Keep | Kind::Remove | Kind::Add | Kind::Less | Kind::More | Kind::Overdo | Kind::Change)
}

/// Where a clause without punctuation goes on to a second request: "keep the laugh remove the music".
fn split(items: &[Item]) -> Vec<&[Item]> {
    let mut out = Vec::new();
    let mut start = 0;
    let (mut asked, mut removing, mut named, mut placed) = (false, false, false, false);
    for (i, it) in items.iter().enumerate() {
        let more =
            items.get(i + 1..).is_some_and(|r| r.iter().any(|n| matches!(n.kind, Kind::Topic(..) | Kind::Mood(_) | Kind::Compare(_) | Kind::Quality(_))));
        let again = (asks(it.kind) || it.negates()) && more || matches!(it.kind, Kind::Compare(_)) && removing;
        if asked && named && !placed && again {
            out.push(items.get(start..i).unwrap_or_default());
            (start, asked, removing, named) = (i, false, false, false);
        }
        match it.kind {
            Kind::Topic(..) => named = true,
            Kind::Place | Kind::Ask => placed = named,
            k if asks(k) || it.negates() => {
                asked = true;
                removing |= k == Kind::Remove;
            }
            _ => {}
        }
    }
    out.push(items.get(start..).unwrap_or_default());
    out
}

// ---------- reading ----------

/// One request of a clause, and what can be told of it at a glance.
struct Request<'a> {
    items: &'a [Item],
    /// The person's words.
    words: String,
    joined: bool,
    not: bool,
}

impl Request<'_> {
    fn has(&self, k: Kind) -> bool {
        self.items.iter().any(|i| i.is(k))
    }
    fn mood(&self) -> Option<Mood> {
        self.items.iter().find_map(|i| if let Kind::Mood(m) = i.kind { Some(m) } else { None })
    }
    fn topics(&self) -> Vec<(&'static str, bool)> {
        let mut v: Vec<(&'static str, bool)> = Vec::new();
        for i in self.items {
            if let Kind::Topic(t, piece) = i.kind
                && !v.iter().any(|x| x.0 == t)
            {
                v.push((t, piece));
            }
        }
        v
    }
    /// Whether it is about the film as a whole, as far as its words go.
    fn overall(&self) -> bool {
        self.has(Kind::Whole) || !self.has(Kind::Plain)
    }
    /// Whether "short", "quiet" are what is wanted, not what is: "a quiet ending", "nhạc nhỏ
    /// thôi", but not "the film is slow" or "phim chậm".
    fn wished(&self) -> bool {
        let vietnamese = self.items.iter().any(|i| i.vietnamese);
        let alone = !self.items.iter().any(|i| matches!(i.kind, Kind::Topic(..) | Kind::Whole));
        !self.has(Kind::Is) && (!vietnamese || alone || self.has(Kind::Urge) || self.has(Kind::Keep) || self.has(Kind::Want))
    }
    /// Asked to be less of something, however that is put.
    fn toned_down(&self) -> bool {
        self.not || self.has(Kind::Less) || self.has(Kind::Too) || self.has(Kind::Overdo)
    }
    /// "Shorter", or that it should stay as it is.
    fn way(&self) -> Option<&'static str> {
        if self.has(Kind::Hurried) {
            return Some("slower");
        }
        let way = self.items.iter().find_map(|i| if let Kind::Compare(d) = i.kind { Some(d) } else { None });
        // "it is slower now" tells, it does not ask
        way.filter(|_| !self.has(Kind::Is)).map(|w| if self.not { "keep" } else { w })
    }
    fn quality(&self) -> Option<(usize, &'static str)> {
        self.items.iter().enumerate().find_map(|(n, i)| if let Kind::Quality(d) = i.kind { Some((n, d)) } else { None })
    }

    /// Where the first part of the cut that is not merely a place in it is named.
    fn subject(&self) -> Option<usize> {
        self.items.iter().position(Item::part)
    }

    /// Whether only some of what is named is meant: "the *dramatic* music", "nhạc *buồn*".
    fn some_of_it(&self) -> bool {
        let Some(at) = self.subject() else { return false };
        let tells = |i: &Item| matches!(i.kind, Kind::Plain | Kind::Mood(_) | Kind::Quality(_) | Kind::Compare(_));
        let from = self.items.iter().take(at).rposition(|i| asks(i.kind) || i.negates()).map_or(0, |n| n + 1);
        let before = self.items.get(from..at).is_some_and(|r| r.iter().any(tells));
        let after = self.items.get(at + 1..).unwrap_or_default();
        let vietnamese = self.items.get(at).is_some_and(|i| i.vietnamese);
        before || after.iter().any(|i| i.is(Kind::Plain)) || vietnamese && after.first().is_some_and(tells)
    }

    /// Whether the parts it names are only listed ("titles or memes"). "Don't let the music drown
    /// the voices" says something of one *to* the other, which is not read here.
    fn listed(&self) -> bool {
        let first = self.items.iter().position(Item::part);
        let last = self.items.iter().rposition(Item::part);
        let between = first.zip(last).and_then(|(a, b)| self.items.get(a..=b)).unwrap_or_default();
        between.iter().all(|i| i.part() || i.idle())
    }

    /// Whether it is about one place in the film: "at the end", "from the beach part".
    fn somewhere(&self) -> bool {
        let Some(at) = self.subject() else { return false };
        let named = self.items.iter().any(|i| matches!(i.kind, Kind::Topic(t, _) if place(t)));
        let after = self.items.get(at + 1..).unwrap_or_default();
        named
            || after
                .iter()
                .position(|i| matches!(i.kind, Kind::Place | Kind::Ask))
                .and_then(|n| after.get(n..))
                .is_some_and(|r| r.iter().any(|i| i.is(Kind::Plain)))
    }
}

fn place(topic: &str) -> bool {
    matches!(topic, "ending" | "opening")
}

/// Heard rather than seen, or a stretch that has sound.
fn heard(topic: &str) -> bool {
    place(topic) || matches!(topic, "music" | "laugh" | "voice" | "voice-over" | "sound" | "noise" | "sound effects")
}

fn opposite(way: &str) -> Option<&'static str> {
    Some(match way {
        "shorter" => "longer",
        "longer" => "shorter",
        "slower" => "faster",
        "faster" => "slower",
        "quieter" => "louder",
        "louder" => "quieter",
        _ => return None,
    })
}

struct Reader<'a> {
    text: &'a str,
    out: Reading,
    /// Rule keys the text stated outright; what a manner implies does not change those.
    firm: Vec<String>,
    /// The keys the clause before set.
    recent: Vec<String>,
    /// What was last asked, and of what.
    last: Option<(&'static str, &'static str)>,
}

impl Reader<'_> {
    fn clause(&mut self, c: &Clause) {
        let quote = |from: usize, to: usize| {
            let (a, b) = (c.words.get(from).map_or(0, |t| t.from), c.words.get(to.saturating_sub(1)).map_or(0, |t| t.to));
            short(self.text.get(a..b).unwrap_or_default().trim(), QUOTE)
        };
        let all = items(&c.words);
        let whole = quote(0, c.words.len());
        if !c.joined {
            self.last = None;
        } else if all.iter().any(|i| i.is(Kind::Except)) {
            // "remove the music, except at the end": what is asked stands, but not as a rule
            let taken_back = std::mem::take(&mut self.recent);
            self.out.rules.retain(|r| !taken_back.contains(&r.0));
            self.firm.retain(|k| !taken_back.contains(k));
        }
        self.recent.clear();
        if let Some(span) = length(&c.words) {
            for (key, seconds) in span {
                self.rule(key, json!(seconds), &whole, true);
            }
            self.last = None;
            if says_more(&c.words, &all) {
                self.out.unread.push(whole);
            }
            return;
        }
        let parts: Vec<(Vec<Item>, String)> =
            split(&all).into_iter().map(|p| (p.to_vec(), quote(p.first().map_or(0, |i| i.from), p.last().map_or(0, |i| i.to)))).collect();
        for (n, (items, words)) in parts.iter().enumerate() {
            if !self.request(items, words, c.joined || n > 0) && !items.iter().all(|i| i.idle() || i.is(Kind::Whole)) {
                self.out.unread.push(words.clone());
            }
        }
    }

    /// Read one request; false when it was not understood.
    fn request(&mut self, items: &[Item], words: &str, joined: bool) -> bool {
        let told: Vec<&Item> = items.iter().filter(|i| !i.idle()).collect();
        let question = told.first().is_some_and(|i| i.is(Kind::Ask));
        // "có nhạc không?" asks; it does not say no
        let trailing = told.last().is_some_and(|i| i.negates());
        if question || trailing || items.iter().any(|i| matches!(i.kind, Kind::Block | Kind::Except)) {
            return false;
        }
        // "no no no" is one no; "never without" is two
        let nots = items.iter().enumerate().filter(|(n, i)| i.negates() && !(*n > 0 && items.get(n - 1).is_some_and(Item::negates))).count();
        let q = Request { items, words: words.to_string(), joined, not: nots % 2 == 1 };
        let topics = q.topics();
        let subjects: Vec<(&'static str, bool)> = topics.iter().copied().filter(|t| !place(t.0)).collect();
        if let (Some(m), true) = (q.mood(), subjects.iter().all(|t| t.0 == "pace")) {
            return self.manner(&q, m, &topics);
        }
        if topics.is_empty() {
            return self.overall(&q);
        }
        // "music only at the end" is two wishes in one
        if !q.listed() || q.has(Kind::Only) && q.somewhere() {
            return false;
        }
        let Some(way) = self.stance(&q, if subjects.is_empty() { &topics } else { &subjects }) else { return false };
        let named = if subjects.is_empty() { topics } else { subjects };
        if !named.iter().any(|t| fits(*t, way)) {
            return false;
        }
        for t in named {
            self.ask(&q, t, way);
        }
        true
    }

    /// What is asked of the parts `topics` that a request names.
    fn stance(&self, q: &Request, topics: &[(&'static str, bool)]) -> Option<&'static str> {
        let topic = topics.first()?.0;
        let turned = match (q.has(Kind::Turn), q.has(Kind::Down), q.has(Kind::Up)) {
            (true, true, _) => Some("quieter"),
            (true, _, true) => Some("louder"),
            _ => None,
        };
        let turned = if q.not { turned.map(|_| "keep") } else { turned };
        if q.has(Kind::Overdo) {
            return Some("less");
        }
        if q.has(Kind::Change) {
            return q.not.then_some("keep");
        }
        // "the louder music": which music, not what to do with it
        let describes = q.has(Kind::Remove) || topic == "slow motion";
        if let Some(way) = q.way().or(turned).filter(|_| !describes) {
            return Some(way);
        }
        if let Some((n, way)) = q.quality().filter(|_| !describes) {
            if q.toned_down() {
                return opposite(way);
            }
            let next_plain = q.items.get(n + 1).is_some_and(|i| i.is(Kind::Plain));
            let wanted = !q.has(Kind::Add) && q.wished() && !next_plain;
            if wanted {
                return Some(way);
            }
        }
        amount(q, topic).or_else(|| self.carried(q))
    }

    /// "Remove the music *and the titles*": the second half has no verb of its own.
    fn carried(&self, q: &Request) -> Option<&'static str> {
        let plain = q.items.iter().filter(|i| i.is(Kind::Plain)).count();
        let bare = q.joined && plain <= 1 && !q.has(Kind::Is) && !q.has(Kind::Too);
        self.last.map(|l| l.1).filter(|w| bare && matches!(*w, "keep" | "remove" | "less" | "more"))
    }

    /// Record what is asked of one part, and the lasting rule in it if there is one.
    fn ask(&mut self, q: &Request, (topic, piece): (&'static str, bool), way: &'static str) {
        if !fits((topic, piece), way) {
            self.out.unread.push(q.words.clone());
            return;
        }
        let way = match (topic, piece, way) {
            ("pace", true, "less") => "slower",
            ("pace", true, "more") => "faster",
            _ => way,
        };
        self.last = Some((topic, way));
        if topic == "order" {
            self.rule("order", json!(if way == "remove" { "free" } else { "chronological" }), &q.words, true);
            return;
        }
        self.about(topic, way, &q.words);
        if q.somewhere() {
            return;
        }
        let some = piece || q.some_of_it();
        let loud = q.has(Kind::Feature) || q.has(Kind::Much) && way == "more";
        if topic == "sound" && q.has(Kind::Only) && way == "keep" && !some {
            self.rule("music", json!("none"), &q.words, true);
        }
        if topic == "sound" && q.has(Kind::Mix) {
            self.rule("originalSound", json!("mix"), &q.words, true);
        } else if let Some((key, value)) = lasting(topic, way, some, loud) {
            self.rule(key, json!(value), &q.words, !(some && way == "remove"));
        }
        if topic == "pace" && q.not && q.has(Kind::Too) {
            self.rule("pace", json!("natural"), &q.words, true);
        }
    }

    /// A request that names no part: "shorter", "đừng làm quá", "too loud".
    fn overall(&mut self, q: &Request) -> bool {
        if q.has(Kind::Overdo) && !q.has(Kind::Plain) {
            return self.cheesy(q);
        }
        if q.has(Kind::Remove) || q.has(Kind::Change) || q.has(Kind::Feature) || !q.overall() {
            return false;
        }
        let quality = q.quality().map(|x| x.1);
        let compared = q.items.iter().find_map(|i| if let Kind::Compare(d) = i.kind { Some(d) } else { None });
        let Some(way) = q.way().or_else(|| if q.toned_down() { quality.and_then(opposite) } else { quality.filter(|_| q.wished()) }) else {
            return false;
        };
        let of = if q.has(Kind::Hurried) { way } else { compared.or(quality).unwrap_or(way) };
        // "make the ending quieter and shorter": still the ending
        let before = self.last.map(|l| l.0).filter(|t| q.joined && (place(t) && !q.has(Kind::Whole) || heard(t) && matches!(of, "quieter" | "louder")));
        let vietnamese = q.items.iter().any(|i| i.vietnamese && matches!(i.kind, Kind::Compare(_) | Kind::Quality(_)));
        let topic = match of {
            _ if before.is_some() => before.unwrap_or_default(),
            "shorter" | "longer" => "length",
            "slower" | "faster" => "pace",
            // "nhỏ hơn" is quieter only when something heard is spoken of; it also means smaller
            "quieter" | "louder" if vietnamese => return false,
            "quieter" | "louder" => "sound",
            _ => "tone",
        };
        self.last = Some((topic, way));
        self.about(topic, way, &q.words);
        if topic == "pace" && q.not && q.has(Kind::Too) {
            self.rule("pace", json!("natural"), &q.words, true);
        }
        true
    }

    /// A manner for the whole film, or for the place named.
    fn manner(&mut self, q: &Request, m: Mood, topics: &[(&'static str, bool)]) -> bool {
        let down = q.toned_down();
        if let Some((t, _)) = topics.iter().find(|t| place(t.0)) {
            // one stretch of the film: nothing lasting follows for the rest
            let less = down && matches!(m, Mood::Cheesy | Mood::Flashy | Mood::Energetic);
            if less {
                self.about(t, "less", &q.words);
            }
            return less;
        }
        let pace_only = topics.iter().any(|t| t.0 == "pace");
        let asked = q.overall() || q.has(Kind::Keep) || q.has(Kind::More) || q.has(Kind::Add) || q.has(Kind::Want);
        match m {
            Mood::Cheesy | Mood::ShowOff if down => self.cheesy(q),
            Mood::Flashy if down => self.plainly(q),
            Mood::Simple if !down && asked => self.plainly(q),
            Mood::TikTok if down && likened(q) => {
                self.about("tiktok style", "less", &q.words);
                self.implied(&[("memes", "no"), ("effects", "restrained"), ("pace", "natural")], &q.words)
            }
            Mood::Everyday if !down && asked => {
                self.about(if pace_only { "pace" } else { "everyday feel" }, if q.has(Kind::Keep) { "keep" } else { "more" }, &q.words);
                self.implied(if pace_only { &[("pace", "natural")] } else { &[("pace", "natural"), ("effects", "restrained")] }, &q.words)
            }
            Mood::Energetic if down => {
                self.about("energy", "less", &q.words);
                self.implied(&[("pace", "natural")], &q.words)
            }
            Mood::Energetic if asked => {
                self.about("energy", if q.has(Kind::Keep) { "keep" } else { "more" }, &q.words);
                self.implied(&[("pace", "energetic")], &q.words)
            }
            Mood::Calm if !down && asked => {
                self.about("energy", "less", &q.words);
                self.implied(&[("pace", "calm")], &q.words)
            }
            _ => false,
        }
    }

    fn cheesy(&mut self, q: &Request) -> bool {
        self.about("cheesiness", "less", &q.words);
        self.implied(&[("effects", "restrained"), ("titles", "restrained"), ("music", "restrained"), ("memes", "no")], &q.words)
    }

    fn plainly(&mut self, q: &Request) -> bool {
        self.about("effects", "less", &q.words);
        self.implied(&[("effects", "restrained"), ("titles", "restrained")], &q.words)
    }

    fn implied(&mut self, rules: &[(&str, &str)], words: &str) -> bool {
        for (k, v) in rules {
            self.rule(k, json!(v), words, false);
        }
        true
    }

    fn about(&mut self, topic: &str, way: &'static str, words: &str) {
        self.out.about.push((topic.to_string(), way, words.to_string()));
    }

    /// The last thing said about a key holds, but a manner never loosens what was stated outright.
    fn rule(&mut self, key: &str, value: Value, words: &str, firm: bool) {
        let stated = self.firm.iter().any(|k| k == key);
        if stated && !firm {
            return;
        }
        if firm && !stated {
            self.firm.push(key.to_string());
        }
        self.recent.push(key.to_string());
        self.out.rules.retain(|r| r.0 != key);
        self.out.rules.push((key.to_string(), value, words.to_string()));
    }
}

/// Whether "TikTok" is a manner to stay away from, not the place it will be posted.
fn likened(q: &Request) -> bool {
    let at = q.items.iter().position(|i| i.is(Kind::Mood(Mood::TikTok))).unwrap_or(0);
    let before = q.items.get(..at).and_then(|r| r.iter().rfind(|i| !i.idle()));
    q.has(Kind::Look) || before.is_some_and(|i| matches!(i.kind, Kind::Not | Kind::None | Kind::Less | Kind::Too))
}

/// How much of `topic` is asked for.
fn amount(q: &Request, topic: &str) -> Option<&'static str> {
    let has = |k| q.has(k);
    let either = |no: &'static str, yes: &'static str| Some(if q.not { no } else { yes });
    let manner = q.mood();
    if manner == Some(Mood::Simple) && !q.toned_down() || manner == Some(Mood::Cheesy) && has(Kind::Too) {
        return Some("less");
    }
    if has(Kind::Much) && (q.not || has(Kind::Too)) {
        return Some("less");
    }
    if has(Kind::Less) {
        return either("keep", "less");
    }
    if has(Kind::Remove) {
        return either("keep", "remove");
    }
    if has(Kind::Keep) {
        return either("remove", "keep");
    }
    if has(Kind::Mix) {
        return either("remove", "keep");
    }
    if has(Kind::More) {
        // "more dramatic music": more of it, or more dramatic?
        let more = q.items.iter().position(|i| i.is(Kind::More)).unwrap_or(0);
        let unclear = q.subject().and_then(|n| q.items.get(more..n)).is_some_and(|r| r.iter().any(|i| matches!(i.kind, Kind::Plain | Kind::Mood(_))));
        if unclear {
            return None;
        }
        return either("keep", "more");
    }
    if has(Kind::Feature) {
        return either("less", "more");
    }
    if topic == "order" && q.not {
        return Some("remove");
    }
    // what was recorded is not added; wanting it is keeping it
    let recorded = matches!(topic, "laugh" | "voice" | "sound" | "silence" | "ending" | "opening" | "colour" | "order");
    let wanted = if recorded { "keep" } else { "more" };
    let first = q.items.iter().find(|i| !i.idle()).is_some_and(|i| i.is(Kind::Have));
    if has(Kind::Add) || has(Kind::Want) || first || has(Kind::Have) && q.not || has(Kind::Only) && !has(Kind::Is) {
        return either("remove", wanted);
    }
    if has(Kind::Much) {
        return Some("more");
    }
    // "no sad music"; but "không để nhạc át…" says something else about the music
    let led = q.items.iter().take(q.subject().unwrap_or(0)).any(|i| i.is(Kind::Plain));
    let vietnamese = q.subject().and_then(|n| q.items.get(n)).is_some_and(|i| i.vietnamese);
    if q.not && has(Kind::None) && !has(Kind::Is) && !has(Kind::Too) && !(led && vietnamese) {
        return Some("remove");
    }
    (topic == "order" && !has(Kind::Is)).then_some("keep")
}

/// Whether `way` can be asked of a part.
fn fits((topic, piece): (&'static str, bool), way: &str) -> bool {
    match way {
        "quieter" | "louder" => heard(topic),
        "warmer" => topic == "colour" || place(topic) || topic == "music",
        "remove" | "less" | "more" if topic == "pace" => piece && way != "remove",
        "remove" => topic != "length",
        _ => topic != "order" || way == "keep",
    }
}

/// The rule that follows from asking `way` of `topic`; `some` when only some of it is meant.
fn lasting(topic: &str, way: &str, some: bool, loud: bool) -> Option<(&'static str, &'static str)> {
    Some(match (topic, way) {
        ("music", "remove") => ("music", if some { "restrained" } else { "none" }),
        ("music", "less") => ("music", "restrained"),
        ("music", "more") if loud => ("music", "featured"),
        ("music", "more" | "keep") => ("music", "allowed"),
        ("sound", "keep") if !some => ("originalSound", "keep"),
        ("sound", "remove") if !some => ("originalSound", "free"),
        ("effects", "remove") if !some => ("effects", "none"),
        ("effects", "remove" | "less") => ("effects", "restrained"),
        ("effects", "more") if !some => ("effects", "free"),
        ("titles", "remove") if !some => ("titles", "no"),
        ("titles", "remove" | "less") => ("titles", "restrained"),
        ("titles", "more" | "keep") => ("titles", "allowed"),
        ("captions", "remove") if !some => ("captions", "no"),
        ("captions", "more" | "keep") => ("captions", "allowed"),
        ("memes", "remove" | "less") => ("memes", "no"),
        ("memes", "more" | "keep") => ("memes", "allowed"),
        ("slow motion", "remove") if !some => ("slowMotion", "no"),
        ("slow motion", "more" | "keep") => ("slowMotion", "allowed"),
        _ => return None,
    })
}

// ---------- lengths ----------

/// Seconds in a unit of time, by its word without accents.
fn unit(bare: &str) -> Option<f64> {
    Some(match bare {
        "s" | "sec" | "secs" | "second" | "seconds" | "giay" => 1.0,
        "m" | "min" | "mins" | "minute" | "minutes" | "phut" | "p" | "ph" => 60.0,
        "h" | "hour" | "hours" | "gio" => 3600.0,
        _ => return None,
    })
}

const NUMBERS: &[(&str, f64)] = &[
    ("half", 0.5),
    ("one", 1.0),
    ("two", 2.0),
    ("three", 3.0),
    ("four", 4.0),
    ("five", 5.0),
    ("six", 6.0),
    ("seven", 7.0),
    ("eight", 8.0),
    ("nine", 9.0),
    ("ten", 10.0),
    ("fifteen", 15.0),
    ("twenty", 20.0),
    ("thirty", 30.0),
    ("forty", 40.0),
    ("fifty", 50.0),
    ("sixty", 60.0),
    ("ninety", 90.0),
    ("nua", 0.5),
    ("mot", 1.0),
    ("hai", 2.0),
    ("ba", 3.0),
    ("bon", 4.0),
    ("nam", 5.0),
    ("lam", 5.0),
    ("sau", 6.0),
    ("bay", 7.0),
    ("tam", 8.0),
    ("chin", 9.0),
    ("muoi", 10.0),
];

/// A number written in digits (a comma is a decimal point) or as a word.
fn number(bare: &str) -> Option<f64> {
    if !bare.starts_with(|c: char| c.is_ascii_digit()) {
        return NUMBERS.iter().find(|n| n.0 == bare).map(|n| n.1);
    }
    let t = bare.replace(',', ".");
    // "1.000" may be a thousand or one: not read
    let thousands = t.split_once('.').is_some_and(|(_, d)| d.len() == 3);
    if thousands || !t.chars().all(|c| c.is_ascii_digit() || c == '.') { None } else { t.parse().ok() }
}

/// A number at word `i`, and the word after it: `2.5`, `hai mươi lăm`, `one and a half`.
fn count(words: &[Token], i: usize) -> Option<(f64, usize)> {
    let at = |n: usize| words.get(n).map_or("", |t| t.bare.as_str());
    let mut v = number(at(i)).or_else(|| matches!(at(i), "a" | "an").then_some(1.0))?;
    let mut next = i + 1;
    let tens = at(next) == "muoi" && (2.0..10.0).contains(&v);
    if tens {
        v *= 10.0;
        next += 1;
    }
    let digit = number(at(next)).filter(|d| (1.0..10.0).contains(d) && !at(next).starts_with(|c: char| c.is_ascii_digit()));
    if let Some(d) = digit.filter(|_| tens || at(i) == "muoi" || (20.0..100.0).contains(&v)) {
        v += d;
        next += 1;
    }
    if at(next) == "and" && at(next + 1) == "a" && at(next + 2) == "half" {
        v += 0.5;
        next += 3;
    }
    if at(i) == "half" && matches!(at(next), "a" | "an") {
        next += 1;
    }
    Some((v, next))
}

/// A stretch of time at word `i`: its least and greatest seconds, and the word after it.
fn stretch(words: &[Token], i: usize) -> Option<(f64, f64, usize)> {
    let at = |n: usize| words.get(n).map_or("", |t| t.bare.as_str());
    let word = at(i);
    if let Some((m, s)) = word.split_once(':') {
        // "9:16" is a frame, "1:30" a time
        if s.len() != 2 || word == "9:16" {
            return None;
        }
        let whole = |t: &str| t.parse::<u32>().ok().filter(|_| t.len() <= 3 && t.chars().all(|c| c.is_ascii_digit())).map(f64::from);
        let v = whole(m)? * 60.0 + whole(s).filter(|s| *s < 60.0)?;
        return Some((v, v, i + 1));
    }
    // "60s", "2phut"
    let digits = word.find(|c: char| c.is_alphabetic()).filter(|n| *n > 0).and_then(|n| Some((number(word.get(..n)?)?, unit(word.get(n..)?)?)));
    if let Some((v, u)) = digits {
        return Some((v * u, v * u, i + 1));
    }
    let (lo, hi, next) = if let Some((a, b)) = word.split_once('-') {
        (number(a)?, number(b)?, i + 1)
    } else {
        let (a, next) = count(words, i)?;
        let to = matches!(at(next), "to" | "den" | "toi" | "or" | "hoac" | "and");
        match to.then(|| count(words, next + 1)).flatten() {
            Some((b, after)) if unit(at(after)).is_some() => (a, b, after),
            _ => (a, a, next),
        }
    };
    let u = unit(at(next))?;
    let (more, next) = rest(words, next + 1, u);
    (hi >= lo).then_some((lo * u + more, hi * u + more, next))
}

/// What follows a unit: "2 minutes *30 seconds*", "một phút *rưỡi*", "a minute *and a half*".
fn rest(words: &[Token], i: usize, u: f64) -> (f64, usize) {
    let at = |n: usize| words.get(n).map_or("", |t| t.bare.as_str());
    if at(i) == "ruoi" {
        return (u / 2.0, i + 1);
    }
    if at(i) == "and" && at(i + 1) == "a" && at(i + 2) == "half" {
        return (u / 2.0, i + 3);
    }
    let from = if at(i) == "and" { i + 1 } else { i };
    match count(words, from) {
        Some((v, n)) if u > 1.0 && unit(at(n)).is_some_and(|s| s < u) => (v * unit(at(n)).unwrap_or(0.0), n + 1),
        // "1 phút 30"
        Some((v, n)) if u == 60.0 && n == words.len() && (1.0..60.0).contains(&v) && at(from).starts_with(|c: char| c.is_ascii_digit()) => (v, n),
        _ => (0.0, i),
    }
}

/// Whether any of `phrases` stands in `text`, a text of words with a space at each end.
fn holds(text: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|p| {
        text.match_indices(p).any(|(i, _)| text.get(..i).is_some_and(|b| b.ends_with(' ')) && text.get(i + p.len()..).is_some_and(|a| a.starts_with(' ')))
    })
}

/// Whether a clause that gave a length says something else as well.
fn says_more(words: &[Token], items: &[Item]) -> bool {
    const LENGTH: &[&str] = &[
        "about",
        "around",
        "roughly",
        "approximately",
        "max",
        "maximum",
        "tops",
        "most",
        "within",
        "up",
        "below",
        "exceed",
        "target",
        "khoang",
        "tam",
        "co",
        "con",
        "toi",
        "da",
        "den",
        "vong",
        "tro",
        "ban",
        "la",
        "cung",
        "vuot",
        "rut",
        "ruoi",
        "mins",
        "xuong",
    ];
    let spoken = |t: &Token| {
        LENGTH.contains(&t.bare.as_str()) || unit(&t.bare).is_some() || number(&t.bare).is_some() || t.bare.starts_with(|c: char| c.is_ascii_digit())
    };
    items.iter().any(|i| {
        let telling =
            matches!(i.kind, Kind::Plain | Kind::Mood(_) | Kind::Topic(..) | Kind::Quality("slower" | "faster" | "quieter" | "louder" | "warmer") | Kind::Look);
        telling && !words.get(i.from..i.to).unwrap_or_default().iter().all(spoken)
    })
}

/// The length asked for the whole film, as rules: `maxSeconds` for a limit, `targetSeconds` for an
/// aim, both for a range (its middle and its end). None when a time in the clause is something
/// else: a place ("at 1:30"), a piece ("the first 10 seconds"), a change ("10 seconds shorter").
fn length(words: &[Token]) -> Option<Vec<(&'static str, f64)>> {
    let (i, (lo, hi, next)) = (0..words.len()).find_map(|i| stretch(words, i).map(|s| (i, s)))?;
    let line = |w: &[Token]| w.iter().fold(String::from(" "), |s, t| s + &t.bare + " ");
    let (before, after) = (line(words.get(..i)?), line(words.get(next..)?));
    let all = format!("{before}{}", after.trim_start());
    let near = words.get(i.wrapping_sub(1)).map_or("", |t| t.bare.as_str());
    let range = hi > lo;
    const PART: &[&str] = &[
        "first",
        "last",
        "every",
        "each",
        "per",
        "after",
        "earlier",
        "later",
        "thu",
        "moi",
        "sau",
        "truoc",
        "dau",
        "cuoi",
        "shorter by",
        "longer by",
        "ending",
        "opening",
        "intro",
        "music",
        "nhac",
        "title",
        "titles",
        "tieu de",
        "chu",
        "shot",
        "shots",
        "canh",
        "pause",
        "silence",
        "tieng cuoi",
        "laugh",
        "fade",
    ];
    if holds(&all, PART) || matches!(near, "at" | "luc" | "tai" | "o" | "by") || matches!(near, "from" | "tu" | "between") && !range {
        return None;
    }
    if holds(&after, &["shorter", "longer", "less", "more", "ngan hon", "dai hon", "nua", "faster", "slower"]) && !holds(&after, &["or less"]) {
        return None;
    }
    const NEVER_MORE: &[&str] =
        &["no more than", "no longer than", "not longer than", "not more than", "khong qua", "khong vuot qua", "khong hon", "toi da", "at most"];
    const LESS: &[&str] = &[
        "under",
        "below",
        "within",
        "max",
        "maximum",
        "up to",
        "less than",
        "shorter than",
        "duoi",
        "trong vong",
        "ngan hon",
        "it hon",
        "chua toi",
        "chua den",
    ];
    const MORE: &[&str] = &["over", "more than", "longer than", "at least", "exceed", "minimum", "tren", "hon", "it nhat", "toi thieu", "qua", "vuot"];
    let not = holds(&before, &["dont", "do not", "not", "never", "no", "cannot", "cant", "dung", "khong", "ko", "shouldnt"]);
    let capped = holds(&before, NEVER_MORE) || holds(&after, &["max", "maximum", "tops", "or less", "or under", "tro xuong", "do lai", "la cung"]);
    let sane = |v: f64| (1.0..=MAX_LENGTH).contains(&v).then(|| super::round3(v));
    if !capped && holds(&before, MORE) || holds(&after, &["or more", "minimum", "tro len"]) {
        // a least length is no rule here; "không dài hơn 2 phút" is a limit
        return if not { Some(vec![("maxSeconds", sane(hi)?)]) } else { None };
    }
    if capped || holds(&before, LESS) {
        return if not && !capped { None } else { Some(vec![("maxSeconds", sane(hi)?)]) };
    }
    let cutting = holds(&before, &["cut", "remove", "trim", "delete", "add", "hold", "bo", "cat", "xoa", "them", "wait"]);
    let down_to = matches!(near, "to" | "con" | "xuong" | "thanh" | "la");
    const LENGTH: &[&str] = &[
        "about",
        "around",
        "roughly",
        "approximately",
        "long",
        "length",
        "video",
        "film",
        "movie",
        "clip",
        "edit",
        "version",
        "duration",
        "khoang",
        "tam",
        "co",
        "dai",
        "phim",
        "ban",
        "thoi luong",
        "do dai",
    ];
    let small = |t: &Token| {
        [
            "a", "the", "make", "it", "keep", "please", "just", "be", "should", "lam", "cho", "minh", "thoi", "nhe", "nha", "di", "no", "i", "want", "need",
            "muon", "can", "from", "between", "tu",
        ]
        .contains(&t.bare.as_str())
    };
    let alone = words.iter().enumerate().all(|(n, t)| (i..next).contains(&n) || small(t));
    if not || cutting && !down_to || !(down_to || alone || holds(&all, LENGTH)) {
        return None;
    }
    let mut out = vec![("targetSeconds", sane((lo + hi) / 2.0)?)];
    if range {
        out.push(("maxSeconds", sane(hi)?));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(r: &Reading) -> Vec<String> {
        let mut v: Vec<String> = r.rules.iter().map(|(k, v, _)| format!("{k}={}", v.as_str().map_or_else(|| v.to_string(), str::to_string))).collect();
        v.sort();
        v
    }

    fn about(r: &Reading) -> Vec<String> {
        r.about.iter().map(|(t, w, _)| format!("{t}/{w}")).collect()
    }

    /// `text` gives exactly these rules (in any order) and changes, with nothing left unread.
    fn check(text: &str, want_rules: &[&str], want_about: &[&str]) {
        let r = read(text);
        let mut want: Vec<&str> = want_rules.to_vec();
        want.sort_unstable();
        assert_eq!(rules(&r), want, "rules of {text:?}: {r:?}");
        assert_eq!(about(&r), want_about, "about of {text:?}: {r:?}");
        assert!(r.unread.is_empty(), "unread of {text:?}: {r:?}");
        assert!(r.rules.iter().all(|x| !x.2.is_empty()) && r.about.iter().all(|x| !x.2.is_empty()), "words of {text:?}");
    }

    fn unread(text: &str) {
        let r = read(text);
        assert!(r.rules.is_empty() && r.about.is_empty() && !r.unread.is_empty(), "{text:?} should be left to the agent: {r:?}");
    }

    const CHEESY: &[&str] = &["effects=restrained", "memes=no", "music=restrained", "titles=restrained"];
    const TIKTOK: &[&str] = &["effects=restrained", "memes=no", "pace=natural"];

    #[test]
    fn manners_in_both_languages() {
        for t in [
            "Less cheesy.",
            "not so cheesy please",
            "it's too cheesy",
            "bớt sến đi",
            "bot sen di",
            "sến quá",
            "đừng sến quá",
            "Đừng làm quá",
            "don't overdo it",
        ] {
            check(t, CHEESY, &["cheesiness/less"]);
        }
        for t in ["Don't make my family video look like a TikTok.", "đừng làm giống tiktok", "Không muốn kiểu Tik Tok", "dung lam giong tiktok", "less TikTok"]
        {
            check(t, TIKTOK, &["tiktok style/less"]);
        }
        check(
            "Đừng làm màu quá, giữ cảm giác đời thường.",
            &["effects=restrained", "memes=no", "music=restrained", "titles=restrained", "pace=natural"],
            &["cheesiness/less", "everyday feel/keep"],
        );
        check(
            "dung lam mau qua, giu cam giac doi thuong",
            &["effects=restrained", "memes=no", "music=restrained", "titles=restrained", "pace=natural"],
            &["cheesiness/less", "everyday feel/keep"],
        );
        check("Make it more energetic", &["pace=energetic"], &["energy/more"]);
        check("sôi động hơn", &["pace=energetic"], &["energy/more"]);
        check("đừng sôi động quá", &["pace=natural"], &["energy/less"]);
        check("nhẹ nhàng thôi", &["pace=calm"], &["energy/less"]);
        check("keep it simple", &["effects=restrained", "titles=restrained"], &["effects/less"]);
        check("make the ending less cheesy", &[], &["ending/less"]);
        // làm màu is showing off; làm màu ấm hơn is about the colour
        check("làm màu ấm hơn", &[], &["colour/warmer"]);
        for t in ["make it cheesy", "more cheesy", "make a TikTok", "don't post it on TikTok", "my dad is calm", "không tự nhiên"] {
            unread(t);
        }
    }

    #[test]
    fn keeping_and_removing() {
        check("Keep the original sound.", &["originalSound=keep"], &["sound/keep"]);
        check("giữ nguyên tiếng gốc", &["originalSound=keep"], &["sound/keep"]);
        check("Giữ tiếng cười gốc, bỏ nhạc", &["music=none"], &["laugh/keep", "music/remove"]);
        check("giu tieng cuoi goc ma bo nhac", &["music=none"], &["laugh/keep", "music/remove"]);
        check("keep the laugh remove the music", &["music=none"], &["laugh/keep", "music/remove"]);
        check(
            "Keep the original laugh, remove the dramatic music and make the ending quieter.",
            &["music=restrained"],
            &["laugh/keep", "music/remove", "ending/quieter"],
        );
        check("bỏ nhạc kịch tính đi", &["music=restrained"], &["music/remove"]);
        check("bỏ hết nhạc giúp mình nhé", &["music=none"], &["music/remove"]);
        check("bỏ bớt nhạc", &["music=restrained"], &["music/less"]);
        check("không cần phụ đề", &["captions=no"], &["captions/remove"]);
        check("khong can phu de", &["captions=no"], &["captions/remove"]);
        check("no effects, titles or memes", &["effects=none", "memes=no", "titles=no"], &["effects/remove", "titles/remove", "memes/remove"]);
        check("remove the zoom", &["effects=restrained"], &["effects/remove"]);
        check("không dùng quay chậm", &["slowMotion=no"], &["slow motion/remove"]);
        check("thêm phụ đề", &["captions=allowed"], &["captions/more"]);
        check("lots of music", &["music=featured"], &["music/more"]);
        check("theo thứ tự thời gian", &["order=chronological"], &[]);
        check("không cần theo thứ tự", &["order=free"], &[]);
        check("chỉ giữ tiếng gốc", &["music=none", "originalSound=keep"], &["sound/keep"]);
        check("mix the original sound with the music", &["music=allowed", "originalSound=mix"], &["sound/keep", "music/more"]);
        check("remove the music and the titles", &["music=none", "titles=no"], &["music/remove", "titles/remove"]);
        check("remove the wind noise", &[], &["noise/remove"]);
        check("a video with no music", &["music=none"], &["music/remove"]);
        check("don't cut the silence", &[], &["silence/keep"]);
        check("giữ khoảng lặng ở cuối", &[], &["silence/keep"]);
        check("không nhạc không chữ", &["music=none", "titles=no"], &["music/remove", "titles/remove"]);
    }

    #[test]
    fn negation_turns_a_request_around() {
        for t in [
            "don't remove the music",
            "Don’t cut the music",
            "đừng bỏ nhạc",
            "dung bo nhac",
            "không cần bỏ nhạc",
            "please do not lose the music",
            "đừng có bỏ nhạc",
            "keep the music",
        ] {
            check(t, &["music=allowed"], &["music/keep"]);
        }
        for t in [
            "no music",
            "không cần nhạc",
            "không nhạc",
            "khong can nhac",
            "don't add music",
            "đừng thêm nhạc",
            "without music",
            "nhạc không cần",
            "don't keep the music",
            "không có nhạc",
        ] {
            check(t, &["music=none"], &["music/remove"]);
        }
        check("don't remove the music or the laugh, make it shorter", &["music=allowed"], &["music/keep", "laugh/keep", "length/shorter"]);
        check("don't lose the laugh", &[], &["laugh/keep"]);
        check("đừng để mất tiếng cười", &[], &["laugh/keep"]);
        check("don't touch the colours", &[], &["colour/keep"]);
        check("not too much music", &["music=restrained"], &["music/less"]);
        check("đừng lạm dụng hiệu ứng", &["effects=restrained"], &["effects/less"]);
        check("don't make it slower", &[], &["pace/keep"]);
        check("đừng nhanh quá", &["pace=natural"], &["pace/slower"]);
        check("đừng vội quá", &["pace=natural"], &["pace/slower"]);
        check("not in chronological order", &["order=free"], &[]);
        check("don't add more music", &["music=allowed"], &["music/keep"]);
    }

    #[test]
    fn relative_words_make_no_rule() {
        for (t, a) in [
            ("Make it shorter", "length/shorter"),
            ("ngắn hơn chút", "length/shorter"),
            ("ngan hon chut", "length/shorter"),
            ("dài quá", "length/shorter"),
            ("make my family video shorter", "length/shorter"),
            ("slower", "pace/slower"),
            ("chậm lại một chút", "pace/slower"),
            ("too slow", "pace/faster"),
            ("fewer cuts", "pace/slower"),
            ("warmer", "tone/warmer"),
            ("ấm áp hơn", "tone/warmer"),
            ("make the colours warmer", "colour/warmer"),
            ("the music is too loud", "music/quieter"),
            ("nhạc to quá", "music/quieter"),
            ("nhạc nhỏ lại", "music/quieter"),
            ("turn the music down", "music/quieter"),
            ("nho nhac lai", "music/quieter"),
            ("a quiet ending", "ending/quieter"),
            ("keep the music low", "music/quieter"),
            ("the video feels rushed", "pace/slower"),
            ("đoạn cuối chậm hơn", "ending/slower"),
        ] {
            check(t, &[], &[a]);
        }
        check("giữ nhạc nhưng nhỏ hơn", &["music=allowed"], &["music/keep", "music/quieter"]);
        check("make the ending quieter and shorter", &[], &["ending/quieter", "ending/shorter"]);
        check("make the ending quieter and make it shorter", &[], &["ending/quieter", "length/shorter"]);
    }

    #[test]
    fn lengths() {
        for (t, r) in [
            ("under 60 seconds", "maxSeconds=60.0"),
            ("keep it under a minute", "maxSeconds=60.0"),
            ("dưới 1,5 phút", "maxSeconds=90.0"),
            ("không quá 45 giây", "maxSeconds=45.0"),
            ("đừng dài quá 2 phút", "maxSeconds=120.0"),
            ("don't make it longer than two minutes", "maxSeconds=120.0"),
            ("60s max", "maxSeconds=60.0"),
            ("dài khoảng 2 phút", "targetSeconds=120.0"),
            ("dai khoang 2 phut", "targetSeconds=120.0"),
            ("một phút", "targetSeconds=60.0"),
            ("mot phut ruoi", "targetSeconds=90.0"),
            ("a minute and a half", "targetSeconds=90.0"),
            ("about 2 minutes and 30 seconds long", "targetSeconds=150.0"),
            ("khoảng hai mươi lăm giây", "targetSeconds=25.0"),
            ("cut it down to 1:30", "targetSeconds=90.0"),
            ("cắt còn 1 phút 30", "targetSeconds=90.0"),
            ("a 30-second video", "targetSeconds=30.0"),
        ] {
            check(t, &[r], &[]);
        }
        check("2-3 minutes", &["maxSeconds=180.0", "targetSeconds=150.0"], &[]);
        check("từ 1 đến 2 phút", &["maxSeconds=120.0", "targetSeconds=90.0"], &[]);
        let more = read("Make a warm 2 minute film of our trip");
        assert_eq!((rules(&more).join(" "), more.unread.len()), ("targetSeconds=120.0".to_string(), 1), "{more:?}");
        check("make it 10 seconds shorter", &[], &["length/shorter"]);
        for t in [
            "remove the first 10 seconds",
            "at 1:30",
            "hold the last shot for 3 seconds",
            "at least 2 minutes",
            "hơn 2 phút",
            "under -5 seconds",
            "under 0 seconds",
            "99999999999999999999 minutes",
            "9:16",
            "ngắn hơn 30 giây",
            "1.000 giây",
        ] {
            unread(t);
        }
    }

    #[test]
    fn a_place_makes_no_lasting_rule() {
        check("no music at the end", &[], &["music/remove"]);
        check("remove the music from the beach part", &[], &["music/remove"]);
        check("bỏ nhạc đoạn mẹ nói", &[], &["music/remove"]);
        check("bỏ nhạc ở đoạn cuối", &[], &["music/remove"]);
    }

    #[test]
    fn an_exception_takes_the_rule_back() {
        for t in ["Remove the music, except at the end", "bỏ nhạc, trừ đoạn cuối"] {
            let r = read(t);
            assert_eq!((rules(&r).len(), about(&r), r.unread.len()), (0, vec!["music/remove".to_string()], 1), "{r:?}");
        }
        check("trim the pauses", &[], &["silence/shorter"]);
    }

    #[test]
    fn a_manner_never_loosens_what_was_stated() {
        check("No music. Less cheesy.", &["effects=restrained", "memes=no", "music=none", "titles=restrained"], &["music/remove", "cheesiness/less"]);
        check("Less cheesy, no music", &["effects=restrained", "memes=no", "music=none", "titles=restrained"], &["cheesiness/less", "music/remove"]);
        check("no music. actually add music", &["music=allowed"], &["music/remove", "music/more"]);
    }

    #[test]
    fn what_is_not_understood_is_left_unread() {
        for t in [
            "why is there no music?",
            "có nhạc không?",
            "Start with grandma at the window",
            "replace the music",
            "cut to the music",
            "use the original sound instead of music",
            "đám cưới của chị",
            "cắt cảnh biển",
            "the music is lovely",
            "không phải nhạc này",
            "dung nhac",
            "make titles smaller",
            "nụ cười của bà",
            "no",
            "Đừng để nhạc át tiếng nói",
            "don't let the music drown the dialogue",
            "don't let the music swell at the reveal",
            "the music is louder than her voice",
            "nhạc to hơn tiếng nói",
            "the film is slow",
            "phim chậm",
            "sao không có nhạc?",
            "music only at the end",
            "should we remove the music?",
            "more dramatic music",
            "kết phim nhẹ hơn",
            "don't cut grandma",
            "Please don't remove the music when there is no speech",
        ] {
            unread(t);
        }
        let r = read("Make it shorter. Tell it from my sister's side, please.");
        assert_eq!(about(&r), ["length/shorter"]);
        assert_eq!(r.unread, ["Tell it from my sister's side"]);
        assert!(read("").unread.is_empty() && read(" … ,,, !!").unread.is_empty() && read("please, thanks").unread.is_empty());
    }

    #[test]
    fn decomposed_text_reads_like_composed() {
        // "Giữ tiếng cười, bỏ nhạc" with every mark apart
        let apart = "Giu\u{31B}\u{303} tie\u{302}\u{301}ng cu\u{31B}o\u{31B}\u{300}i, bo\u{309} nha\u{323}c";
        check(apart, &["music=none"], &["laugh/keep", "music/remove"]);
    }

    #[test]
    fn hostile_text_is_bounded() {
        let mb = "keep the music ".repeat(70_000);
        let r = read(&mb);
        assert_eq!(rules(&r), ["music=allowed"]);
        assert!(r.unread.last().is_some_and(|u| u.contains("4000")), "{:?}", r.unread.last());
        assert!(r.about.iter().all(|a| a.2.chars().count() <= QUOTE + 1));
        for t in [
            "x".repeat(1_000_000),
            "không ".repeat(200_000),
            "1:".repeat(3000),
            "1 and ".repeat(1500),
            "\u{301}\u{31B}\u{323}".to_string(),
            "\u{0}\u{7}\u{1b}[31mno music\u{0}".to_string(),
            "'''' -- -1 - 1-2-3 9:99 İstanbul ﷺ 👩‍👩‍👧 1.2.3 phút".to_string(),
            "a\u{301}\u{301}\u{301}\u{306}\u{302}\u{31B}".repeat(300),
            "đ".repeat(4001),
        ] {
            let r = read(&t);
            assert!(r.about.len() + r.unread.len() <= MAX_CHARS + 1);
        }
    }

    #[test]
    fn the_vocabulary_is_well_formed() {
        let mut seen = std::collections::HashSet::new();
        for (_, list) in WORDS {
            for w in list.split('|') {
                assert!(!w.trim().is_empty() && Phrase::new(w.trim()).len() <= 6, "{w:?}");
                seen.insert(w.trim());
            }
        }
        assert!(seen.len() > 400, "{}", seen.len());
    }
}

//! Which of two ways of working makes the better film, as people see it: `editorial.blindTest`.
//!
//! `make` copies two versions of each film under neutral names, X and Y, with the sides drawn anew
//! for each film, and writes a blank rating sheet, instructions (English and Vietnamese) and a key.
//! `read` takes the filled sheet, looks up the key and counts. Filmagic rates nothing itself: a
//! blank cell is "not rated", a cell that cannot be read is reported with its line, and too few
//! answers are called too few.
//!
//! No reply of `make` says which side is which; only `key.json` does.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io::{Read, Write as _};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{only, round3, short, spec, text_p};
use crate::commands::{CommandSpec, bad};
use crate::recipes::whole;
use crate::{EngineError, Result, Session};

const CMD: &str = "editorial.blindTest";
const RATINGS: &str = "ratings.csv";
const INSTRUCTIONS: &str = "instructions.md";
const KEY: &str = "key.json";
const KEY_FORMAT: &str = "filmagic-blind-test-key";

const MAX_FILMS: usize = 50;
const MAX_RATERS: u64 = 50;
/// Largest rating sheet or key read.
const MAX_BYTES: u64 = 4 << 20;
const MAX_ROWS: usize = 20_000;
const MAX_CELLS: usize = 256;
/// Most problems and comments one reply lists.
const MAX_LISTED: usize = 200;
/// Fewest preferences (ties aside) that can reach p ≤ 0.05 at all: 2 / 2⁶ = 0.03.
const LEAST: usize = 6;
/// Below this many, even a clear count is a hint.
const FEW: usize = 20;

/// What is rated from 1 to 7: its column, and what the raters are told, in English and Vietnamese.
const CRITERIA: &[(&str, &str, &str)] = &[
    ("emotional_engagement", "How much did it move you or hold you?", "Phim khiến bạn xúc động hoặc cuốn hút đến mức nào?"),
    ("story_clarity", "How easy was it to follow what happens?", "Bạn dễ theo dõi câu chuyện đến mức nào?"),
    ("naturalness", "How natural did the cuts and changes seem?", "Các chỗ cắt và chuyển cảnh tự nhiên đến mức nào?"),
    ("pacing", "How right was the speed: neither rushed nor slow?", "Nhịp phim vừa vặn đến mức nào: không vội, không lê thê?"),
    ("sound_quality", "How good were the voices, sounds and music to listen to?", "Lời nói, âm thanh và nhạc nghe tốt đến mức nào?"),
    ("authenticity", "How true to the people and events did it seem?", "Phim chân thật với con người và sự việc đến mức nào?"),
    ("memorability", "How well will you remember it tomorrow?", "Ngày mai bạn sẽ còn nhớ phim đến mức nào?"),
    ("visual_coherence", "How well did the pictures belong together?", "Các hình ảnh ăn khớp với nhau đến mức nào?"),
    ("appropriateness", "How well did it suit its purpose and audience?", "Phim phù hợp với mục đích và người xem đến mức nào?"),
];

/// Files a player opens, which may be copied.
const FILM_ENDINGS: &[&str] = &["mp4", "mov", "m4v", "webm", "mkv", "avi", "mxf", "mpg", "mpeg", "ts"];

pub(super) fn commands() -> Vec<CommandSpec> {
    vec![spec(
        CMD,
        "Blind Test of Two Versions",
        r#"{"make":{"films":[{"name":str,"a":path (made the old way),"b":path (made the new way)}],"folder":path,"raters":1..50=5 (rows per film),"seed":n?,"question":str?}} copies them as film-1-X / film-1-Y with the sides drawn by lot and writes ratings.csv, instructions.md and key.json (never overwrites) | {"read":{"folder":path}} -> {criteria:{name:{n,meanDifference,medianDifference,…}} (B minus A),preference:{a,b,ties,p},comments,problems,conclusion} (people fill in the ratings; Filmagic and agents never do)"#,
        blind_test,
        false,
    )]
}

fn blind_test(s: &mut Session, p: &Value) -> Result<Value> {
    only(p, &["make", "read"], CMD)?;
    let part = |k: &str| p.get(k).filter(|v| !v.is_null());
    match (part("make"), part("read")) {
        (Some(m @ Value::Object(_)), None) => make(s, m),
        (None, Some(r @ Value::Object(_))) => read(s, r),
        _ => Err(bad(CMD, "give {\"make\":{…}} to set a test up, or {\"read\":{\"folder\":…}} to read the ratings")),
    }
}

fn path_p(p: &Value, key: &str, what: &str) -> Result<PathBuf> {
    let t = text_p(p, key, 4000, CMD)?.filter(|t| !t.is_empty() && !t.contains(['\n', '\t'])).ok_or_else(|| bad(CMD, format!("need `{key}`: {what}")))?;
    Ok(PathBuf::from(crate::export_tools::expand_home(&t)))
}

// ---------- setting it up ----------

struct Film {
    name: String,
    a: PathBuf,
    b: PathBuf,
    ending: String,
}

/// Which side is version A, film by film: true when X is. The same seed draws the same sides.
fn draw(seed: u64, films: usize) -> Vec<bool> {
    let mut state = seed;
    (0..films)
        .map(|_| {
            // splitmix64
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            (z ^ (z >> 31)) >> 63 == 1
        })
        .collect()
}

fn film_p(v: &Value, i: usize) -> Result<Film> {
    let at = |m: String| bad(CMD, format!("films[{i}]: {m}"));
    if !v.is_object() {
        return Err(at("must be {\"name\",\"a\",\"b\"}".into()));
    }
    only(v, &["name", "a", "b"], CMD)?;
    let name = text_p(v, "name", 80, CMD)?.filter(|n| !n.is_empty()).ok_or_else(|| at("need `name`: what raters may know the film as".into()))?;
    // a name opened in a spreadsheet must not become a formula, nor end its line
    if name.starts_with(['=', '+', '-', '@']) || name.contains(['\n', '\t']) {
        return Err(at("`name` must be plain words on one line".into()));
    }
    let (a, b) = (path_p(v, "a", "the film made the old way")?, path_p(v, "b", "the film made the new way")?);
    let ending = |p: &Path| p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    for (key, path) in [("a", &a), ("b", &b)] {
        if !FILM_ENDINGS.contains(&ending(path).as_str()) {
            return Err(at(format!("`{key}` is not a film file: it must end in {}", FILM_ENDINGS.join(", "))));
        }
        match std::fs::metadata(path) {
            Ok(m) if m.is_file() && m.len() > 0 => {}
            Ok(_) => return Err(at(format!("`{key}` is empty or not a file"))),
            Err(e) => return Err(at(format!("`{key}` cannot be opened: {}", e.kind()))),
        }
    }
    if ending(&a) != ending(&b) {
        return Err(at("`a` and `b` are different kinds of file, which would tell them apart: export both in one format".into()));
    }
    if alike(&a, &b).map_err(|e| at(format!("the films could not be compared: {}", e.kind())))? {
        return Err(at("`a` and `b` are the same film".into()));
    }
    Ok(Film { name, ending: ending(&a), a, b })
}

/// Whether two files are one, or hold the same bytes.
fn alike(a: &Path, b: &Path) -> std::io::Result<bool> {
    if std::fs::canonicalize(a)? == std::fs::canonicalize(b)? {
        return Ok(true);
    }
    if std::fs::metadata(a)?.len() != std::fs::metadata(b)?.len() {
        return Ok(false);
    }
    let (mut a, mut b) = (std::fs::File::open(a)?, std::fs::File::open(b)?);
    let (mut x, mut y) = (Vec::new(), Vec::new());
    loop {
        x.clear();
        y.clear();
        (&mut a).take(1 << 20).read_to_end(&mut x)?;
        (&mut b).take(1 << 20).read_to_end(&mut y)?;
        if x != y {
            return Ok(false);
        }
        if x.is_empty() {
            return Ok(true);
        }
    }
}

/// The files of a test made so far: taken away again when a later one fails.
#[derive(Default)]
struct Made(Vec<PathBuf>);

impl Made {
    fn create(&mut self, path: &Path, fill: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>) -> Result<()> {
        // `create_new`: a file that turned up meanwhile is not overwritten either
        let r = std::fs::File::create_new(path).and_then(|mut f| {
            self.0.push(path.to_path_buf());
            fill(&mut f)?;
            f.sync_all()
        });
        r.map_err(|e| {
            self.0.drain(..).for_each(|p| drop(std::fs::remove_file(p)));
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            EngineError::Other(format!("{CMD}: {name} could not be written, so no test was made: {}", e.kind()))
        })
    }
}

fn seed_p(p: &Value) -> Result<u64> {
    match p.get("seed") {
        None | Some(Value::Null) => {
            let now = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
            Ok((now as u64) ^ u64::from(std::process::id()).rotate_left(40))
        }
        Some(v) => v.as_u64().ok_or_else(|| bad(CMD, "`seed` must be a whole number, 0 or more")),
    }
}

fn copy_name(film: usize, side: char, ending: &str) -> String {
    format!("film-{film}-{side}.{ending}")
}

/// The folder to make the test in: not VieNeu's, and not one that holds the originals.
fn check_folder(s: &Session, folder: &Path, films: &[Film]) -> Result<()> {
    crate::narration::refuse_inside_engine(crate::narration::vieneu_engine(s).as_deref(), folder).map_err(|e| bad(CMD, e))?;
    let Ok(real) = std::fs::canonicalize(folder) else { return Ok(()) };
    if !real.is_dir() {
        return Err(bad(CMD, "`folder` is a file"));
    }
    let inside = |p: &PathBuf| std::fs::canonicalize(p).is_ok_and(|p| p.parent() == Some(real.as_path()));
    if films.iter().any(|f| inside(&f.a) || inside(&f.b)) {
        return Err(bad(CMD, "`folder` holds the films themselves, whose names would give the test away: name another, new folder"));
    }
    Ok(())
}

fn make(s: &Session, p: &Value) -> Result<Value> {
    only(p, &["films", "folder", "raters", "seed", "question"], CMD)?;
    let list = p.get("films").and_then(Value::as_array).filter(|f| (1..=MAX_FILMS).contains(&f.len()));
    let list = list.ok_or_else(|| bad(CMD, format!("need `films`: 1 to {MAX_FILMS} of {{\"name\",\"a\",\"b\"}}")))?;
    let folder = path_p(p, "folder", "a new folder for the test")?;
    let raters = whole(p, "raters", 1, MAX_RATERS, 5, CMD)? as usize;
    let question = text_p(p, "question", 400, CMD)?.filter(|q| !q.is_empty());
    let seed = seed_p(p)?;
    let films = list.iter().enumerate().map(|(i, v)| film_p(v, i)).collect::<Result<Vec<_>>>()?;
    let names: Vec<&str> = films.iter().map(|f| f.name.as_str()).collect();
    if names.iter().collect::<BTreeSet<_>>().len() != names.len() {
        return Err(bad(CMD, "two films have the same `name`"));
    }
    check_folder(s, &folder, &films)?;
    let sides = draw(seed, films.len());
    let copies: Vec<[String; 2]> = films.iter().enumerate().map(|(i, f)| ['X', 'Y'].map(|side| copy_name(i + 1, side, &f.ending))).collect();
    let there = copies.iter().flatten().map(String::as_str).chain([RATINGS, INSTRUCTIONS, KEY]).find(|n| folder.join(n).symlink_metadata().is_ok());
    if let Some(name) = there {
        return Err(bad(CMD, format!("{name} is in `folder` already, and nothing is overwritten: name a new folder")));
    }
    std::fs::create_dir_all(&folder).map_err(|e| EngineError::Other(format!("{CMD}: the folder could not be made: {}", e.kind())))?;
    let mut made = Made::default();
    for ((film, names), x_is_a) in films.iter().zip(&copies).zip(&sides) {
        let sources = if *x_is_a { [&film.a, &film.b] } else { [&film.b, &film.a] };
        // X is always written first, so the files' dates say nothing about which it is
        for (source, name) in sources.into_iter().zip(names) {
            made.create(&folder.join(name), |to| std::io::copy(&mut std::fs::File::open(source)?, to).map(|_| ()))?;
        }
    }
    let texts = [(RATINGS, sheet(&names, raters)), (INSTRUCTIONS, instructions(&names, &copies, question.as_deref())), (KEY, key_text(&names, &sides, seed)?)];
    for (name, text) in texts {
        made.create(&folder.join(name), |to| to.write_all(text.as_bytes()))?;
    }
    Ok(json!({
        "folder": folder.to_string_lossy(),
        "films": names.iter().zip(&copies).enumerate().map(|(i, (n, c))| json!({"film": i + 1, "name": n, "files": c})).collect::<Vec<_>>(),
        "ratings": RATINGS, "instructions": INSTRUCTIONS, "key": KEY, "raters": raters,
        "next": [
            "Send the raters the film files, instructions.md and ratings.csv. Keep key.json to yourself, unopened, until every rating is in.",
            "When the sheet is filled in: editorial.blindTest {\"read\":{\"folder\":…}}",
        ],
        "notes": [
            "Only key.json says which version is which. Whoever made the films should not rate them, and no agent should fill in a rating.",
            "The films are copied as they are: a title inside the picture, a tag inside the file or a clearly different picture size would still tell them apart.",
        ],
    }))
}

/// One CSV cell.
fn cell(t: &str) -> String {
    if t.contains([',', ';', '"', '\n', '\r', '\t']) || t.starts_with(' ') || t.ends_with(' ') {
        format!("\"{}\"", t.replace('"', "\"\""))
    } else {
        t.to_string()
    }
}

fn columns() -> Vec<String> {
    let rated = CRITERIA.iter().flat_map(|c| [format!("X_{}", c.0), format!("Y_{}", c.0)]);
    ["film", "name", "rater"].map(String::from).into_iter().chain(rated).chain(["overall_preference", "comment"].map(String::from)).collect()
}

/// The blank sheet: a row for every film and rater. The byte order mark makes spreadsheets read it
/// as UTF-8.
fn sheet(names: &[&str], raters: usize) -> String {
    let columns = columns();
    let mut out = format!("\u{feff}{}\r\n", columns.join(","));
    let blank = ",".repeat(columns.len().saturating_sub(3));
    for r in 1..=raters {
        for (i, n) in names.iter().enumerate() {
            let _ = write!(out, "{},{},rater {r}{blank}\r\n", i + 1, cell(n));
        }
    }
    out
}

fn key_text(names: &[&str], sides: &[bool], seed: u64) -> Result<String> {
    let films: Vec<Value> = names
        .iter()
        .zip(sides)
        .enumerate()
        .map(|(i, (n, x_is_a))| json!({"film": i + 1, "name": n, "X": if *x_is_a { "A" } else { "B" }, "Y": if *x_is_a { "B" } else { "A" }}))
        .collect();
    let key = json!({
        "format": KEY_FORMAT, "version": 1,
        "warning": "Do not open before every rating is in: this says which version is which. / Đừng mở trước khi có đủ phiếu chấm: tệp này cho biết bản nào là bản nào.",
        "films": films, "seed": seed,
    });
    serde_json::to_string_pretty(&key).map_err(|e| EngineError::Other(format!("{CMD}: {e}")))
}

/// What raters read. It knows nothing of the key but that it exists.
fn instructions(names: &[&str], copies: &[[String; 2]], question: Option<&str>) -> String {
    let mut out = String::from("# How to rate these films / Cách chấm các phim này\n\n## English\n\n");
    if let Some(q) = question {
        let _ = write!(out, "What we want to find out: {q}\n\n");
    }
    out.push_str(
        "Each film comes in two versions, X and Y. They were put in this order by lot, so X means nothing in particular, and it can be a different kind of version in each film. There are no right answers: we want to know how it was for you.\n\n\
         1. Watch on your own, with sound, in a quiet place. Use the same screen and the same volume for both versions.\n\
         2. If your rater number is odd, watch X first; if it is even, watch Y first. Watch each version once from start to end before you write anything.\n\
         3. Open `ratings.csv`, find the rows with your rater number, and give each version a whole number from 1 (not at all) to 7 (very much). Columns that start with `X_` are for version X, those with `Y_` for version Y.\n\
         4. In `overall_preference` write `X`, `Y` or `tie`: which version would you rather watch again or show someone?\n\
         5. In `comment` write anything that struck you, and when it happened.\n\
         6. Leave a cell empty if you cannot say. An empty cell is counted as \"not rated\". Do not guess and do not talk about the films with other raters before everyone is done.\n\
         7. Save the file as CSV under the same name. If you find a file called `key.json`, do not open it until all ratings are in.\n\n### What the columns ask\n\n",
    );
    for (column, en, _) in CRITERIA {
        let _ = writeln!(out, "- `{column}`: {en}");
    }
    out.push_str("\n## Tiếng Việt\n\n");
    if let Some(q) = question {
        let _ = write!(out, "Điều chúng tôi muốn tìm hiểu: {q}\n\n");
    }
    out.push_str(
        "Mỗi phim có hai bản, X và Y. Thứ tự được bốc thăm, nên X không mang ý nghĩa gì, và ở mỗi phim X có thể là một kiểu bản khác nhau. Không có câu trả lời đúng hay sai: chúng tôi muốn biết cảm nhận của bạn.\n\n\
         1. Xem một mình, có bật tiếng, ở nơi yên tĩnh. Dùng cùng một màn hình và cùng mức âm lượng cho cả hai bản.\n\
         2. Nếu số người chấm (rater) của bạn là số lẻ, hãy xem X trước; nếu là số chẵn, hãy xem Y trước. Xem trọn mỗi bản một lần rồi mới ghi.\n\
         3. Mở `ratings.csv`, tìm các dòng có số người chấm của bạn, và cho mỗi bản một số nguyên từ 1 (hoàn toàn không) đến 7 (rất nhiều). Cột bắt đầu bằng `X_` dành cho bản X, cột bắt đầu bằng `Y_` dành cho bản Y.\n\
         4. Ở cột `overall_preference`, ghi `X`, `Y` hoặc `tie` (ngang nhau): bạn muốn xem lại hoặc cho người khác xem bản nào hơn?\n\
         5. Ở cột `comment`, ghi bất cứ điều gì bạn thấy đáng chú ý, và nó xảy ra lúc nào.\n\
         6. Nếu không trả lời được, hãy để trống. Ô trống được tính là \"chưa chấm\". Đừng đoán, và đừng bàn về phim với người chấm khác trước khi mọi người chấm xong.\n\
         7. Lưu tệp dạng CSV với tên cũ. Nếu thấy tệp `key.json`, đừng mở nó trước khi có đủ phiếu chấm.\n\n### Ý nghĩa các cột\n\n",
    );
    for (column, _, vi) in CRITERIA {
        let _ = writeln!(out, "- `{column}`: {vi}");
    }
    out.push_str("\n## Films / Các phim\n\n");
    for (i, (n, [x, y])) in names.iter().zip(copies).enumerate() {
        let _ = writeln!(out, "- {}. {n}: `{x}`, `{y}`", i + 1);
    }
    out
}

// ---------- the sheet ----------

struct Record {
    /// The line it starts on, from 1.
    line: usize,
    cells: Vec<String>,
}

/// The records of a CSV text: quoted cells may hold separators, doubled quotes and line breaks;
/// lines end in LF, CRLF or CR. Also the line of a quote that never closes, and whether rows past
/// [`MAX_ROWS`] were left out.
fn csv(text: &str, separator: char) -> (Vec<Record>, Option<usize>, bool) {
    let mut out: Vec<Record> = Vec::new();
    let (mut line, mut start) = (1, 1);
    let mut cells: Vec<String> = Vec::new();
    let mut now = String::new();
    let mut quoted: Option<usize> = None;
    let mut chars = text.chars().peekable();
    let mut end_row = |cells: &mut Vec<String>, now: &mut String, start: usize| {
        cells.push(std::mem::take(now));
        let cells = std::mem::take(cells);
        if cells.iter().any(|c| !c.trim().is_empty()) {
            out.push(Record { line: start, cells });
        }
        out.len() > MAX_ROWS
    };
    while let Some(c) = chars.next() {
        let broke = c == '\n' || (c == '\r' && chars.peek() != Some(&'\n'));
        line += usize::from(broke);
        if quoted.is_some() {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    now.push('"');
                }
                '"' => quoted = None,
                c => now.push(c),
            }
        } else if c == '"' && now.trim().is_empty() {
            now.clear();
            quoted = Some(line);
        } else if c == separator {
            // cells past the last one any sheet has are dropped
            let done = std::mem::take(&mut now);
            if cells.len() < MAX_CELLS {
                cells.push(done);
            }
        } else if broke {
            if end_row(&mut cells, &mut now, start) {
                return (out, None, true);
            }
            start = line;
        } else if c != '\r' {
            now.push(c);
        }
    }
    end_row(&mut cells, &mut now, start);
    (out, quoted, false)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    X,
    Y,
    Tie,
}

/// One filled row, still blind.
#[derive(Debug)]
struct Row {
    /// From 1.
    film: usize,
    rater: String,
    /// X's and Y's rating for each of [`CRITERIA`].
    scores: Vec<[Option<u8>; 2]>,
    choice: Option<Choice>,
    comment: String,
}

#[derive(Default)]
struct Sheet {
    rows: Vec<Row>,
    /// Rows without any answer.
    blank: usize,
    /// (line, what could not be used).
    problems: Vec<(usize, String)>,
}

/// The separator a spreadsheet wrote: `;` where the comma is the decimal sign.
fn separator(text: &str) -> char {
    let head = text.lines().find(|l| !l.trim().is_empty()).unwrap_or_default();
    [',', ';', '\t'].into_iter().rev().max_by_key(|s| head.matches(*s).count()).unwrap_or(',')
}

fn parse_ratings(text: &str, films: usize) -> std::result::Result<Sheet, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let (records, open, cut) = csv(text, separator(text));
    let mut records = records.into_iter();
    let head = records.next().ok_or("the sheet is empty")?;
    let names: Vec<String> = head.cells.iter().map(|c| c.trim().to_lowercase()).collect();
    let find = |name: &str| names.iter().position(|n| *n == name.to_lowercase());
    let film = find("film").ok_or("the first line does not name the columns: `film` is missing")?;
    let mut out = Sheet::default();
    for c in columns().iter().skip(2).filter(|c| find(c).is_none()) {
        out.problems.push((head.line, format!("there is no column `{c}`: counted as not rated")));
    }
    let at = Columns {
        film,
        rater: find("rater"),
        scores: CRITERIA.iter().map(|c| ["x", "y"].map(|side| find(&format!("{side}_{}", c.0)))).collect(),
        choice: find("overall_preference"),
        comment: find("comment"),
    };
    let mut seen = BTreeSet::new();
    for r in records {
        match at.row(&r, films, &mut out.problems) {
            Some(row) if row.choice.is_none() && row.comment.is_empty() && row.scores.iter().flatten().all(Option::is_none) => out.blank += 1,
            Some(row) if !row.rater.is_empty() && !seen.insert((row.film, row.rater.to_lowercase())) => {
                out.problems.push((r.line, "a second row for the same film and rater: not counted".into()));
            }
            Some(row) => out.rows.push(row),
            None => {}
        }
    }
    if let Some(line) = open {
        out.problems.push((line, "a quote opens here and never closes: what follows was read as one cell".into()));
    }
    if cut {
        out.problems.push((0, format!("only the first {MAX_ROWS} rows were read")));
    }
    Ok(out)
}

/// Where each answer stands in a row.
struct Columns {
    film: usize,
    rater: Option<usize>,
    scores: Vec<[Option<usize>; 2]>,
    choice: Option<usize>,
    comment: Option<usize>,
}

impl Columns {
    fn row(&self, r: &Record, films: usize, problems: &mut Vec<(usize, String)>) -> Option<Row> {
        let get = |i: Option<usize>| i.and_then(|i| r.cells.get(i)).map_or("", |c| c.trim());
        let film = whole_number(get(Some(self.film))).filter(|n| (1..=films).contains(n));
        let Some(film) = film else {
            problems.push((r.line, format!("`film` must be a number from 1 to {films}: the row is not counted")));
            return None;
        };
        let mut score = |i: Option<usize>, what: String| -> Option<u8> {
            let t = get(i);
            let n = whole_number(t).filter(|n| (1..=7).contains(n)).and_then(|n| u8::try_from(n).ok());
            if n.is_none() && !t.is_empty() {
                problems.push((r.line, format!("`{what}` is \"{}\", not a whole number from 1 to 7: counted as not rated", short(t, 20))));
            }
            n
        };
        let scores = self.scores.iter().zip(CRITERIA).map(|([x, y], c)| [score(*x, format!("X_{}", c.0)), score(*y, format!("Y_{}", c.0))]).collect();
        let said = get(self.choice);
        let choice = match said.to_lowercase().as_str() {
            "x" => Some(Choice::X),
            "y" => Some(Choice::Y),
            "tie" => Some(Choice::Tie),
            "" => None,
            _ => {
                problems.push((r.line, format!("`overall_preference` is \"{}\", not X, Y or tie: counted as not given", short(said, 20))));
                None
            }
        };
        Some(Row { film, rater: short(get(self.rater), 80), scores, choice, comment: short(get(self.comment), 1000) })
    }
}

/// `5`, `5.0` or `5,0` as 5; anything else is no whole number.
fn whole_number(t: &str) -> Option<usize> {
    if t.is_empty() || t.len() > 12 || !t.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',') {
        return None;
    }
    let x: f64 = t.replace(',', ".").parse().ok()?;
    (x.is_finite() && x.fract() == 0.0 && (0.0..1e9).contains(&x)).then_some(x as usize)
}

// ---------- the key and the count ----------

/// For each film, its name and whether X is version A.
fn parse_key(bytes: &[u8]) -> std::result::Result<Vec<(String, bool)>, String> {
    let v: Value = serde_json::from_slice(bytes).map_err(|_| "it is not JSON")?;
    if v.get("format").and_then(Value::as_str) != Some(KEY_FORMAT) || v.get("version").and_then(Value::as_u64) != Some(1) {
        return Err("it is not a key this Filmagic writes".into());
    }
    let films = v.get("films").and_then(Value::as_array).filter(|f| (1..=MAX_FILMS).contains(&f.len())).ok_or("it lists no films")?;
    let side = |f: &Value, k: &str| f.get(k).and_then(Value::as_str).map(str::to_string);
    films
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let numbered = f.get("film").and_then(Value::as_u64) == Some(i as u64 + 1);
            let x_is_a = match (side(f, "X").as_deref(), side(f, "Y").as_deref()) {
                (Some("A"), Some("B")) => true,
                (Some("B"), Some("A")) => false,
                _ => return Err(format!("film {} has no clear sides", i + 1)),
            };
            if !numbered {
                return Err(format!("film {} is out of order", i + 1));
            }
            Ok((short(&side(f, "name").unwrap_or_default(), 80), x_is_a))
        })
        .collect()
}

/// The two-sided sign test: how likely a split at least as uneven as `a` to `b` is when each
/// answer is a coin toss. `None` without answers. The terms are summed from the largest down, as
/// ratios to it, so neither the coefficients nor 2ⁿ are ever written out.
fn sign_test(a: usize, b: usize) -> Option<f64> {
    let (n, k) = (a.checked_add(b).filter(|n| *n > 0)?, a.min(b));
    if a == b {
        return Some(1.0);
    }
    let ln_largest = (0..k).map(|i| ((n - i) as f64 / (i + 1) as f64).ln()).sum::<f64>() - n as f64 * std::f64::consts::LN_2;
    let (mut term, mut sum) = (1.0, 1.0);
    for i in (1..=k).rev() {
        term *= i as f64 / (n - i + 1) as f64;
        sum += term;
        if term < sum * 1e-18 {
            break;
        }
    }
    Some((2.0 * ln_largest.exp() * sum).min(1.0))
}

fn median(v: &mut [f64]) -> Option<f64> {
    v.sort_by(f64::total_cmp);
    let n = v.len();
    let hi = *v.get(n / 2)?;
    Some(if n % 2 == 1 { hi } else { (v.get(n / 2 - 1).copied().unwrap_or(hi) + hi) / 2.0 })
}

/// B minus A on criterion `k`, over the rows that rate both sides.
fn criterion(rows: &[(Row, bool)], k: usize) -> Value {
    let mut d: Vec<f64> = Vec::new();
    let mut one_sided = 0;
    for (row, x_is_a) in rows {
        match row.scores.get(k) {
            Some([Some(x), Some(y)]) => d.push(if *x_is_a { f64::from(*y) - f64::from(*x) } else { f64::from(*x) - f64::from(*y) }),
            Some([None, None]) | None => {}
            Some(_) => one_sided += 1,
        }
    }
    let n = d.len();
    let mean = (n > 0).then(|| round3(d.iter().sum::<f64>() / n as f64));
    json!({
        "n": n, "meanDifference": mean, "medianDifference": median(&mut d),
        "bHigher": d.iter().filter(|x| **x > 0.0).count(), "aHigher": d.iter().filter(|x| **x < 0.0).count(), "ties": d.iter().filter(|x| **x == 0.0).count(),
        "onlyOneSideRated": one_sided,
    })
}

/// (A, B, ties) preferred.
fn preferred<'a>(rows: impl Iterator<Item = &'a (Row, bool)>) -> (usize, usize, usize) {
    rows.fold((0, 0, 0), |(a, b, t), (row, x_is_a)| match (row.choice, x_is_a) {
        (Some(Choice::Tie), _) => (a, b, t + 1),
        (Some(Choice::X), true) | (Some(Choice::Y), false) => (a + 1, b, t),
        (Some(_), _) => (a, b + 1, t),
        (None, _) => (a, b, t),
    })
}

/// What the preferences allow to be said.
fn conclusion(a: usize, b: usize, p: Option<f64>) -> String {
    let n = a + b;
    let Some(p) = p else { return "Nobody has said which version they prefer, so there is nothing to conclude.".into() };
    if n < LEAST {
        return format!(
            "Too few answers to conclude anything: {n} preference(s) besides ties, and fewer than {LEAST} could come out this way by chance however they fell. Ask more people."
        );
    }
    let more = if b > a { "B (the new way)" } else { "A (the old way)" };
    if p > 0.05 {
        return format!(
            "No clear preference: a split of {a} for A and {b} for B is one that chance alone gives easily. That does not show the two are equally good."
        );
    }
    let hint = if n < FEW { format!(" With only {n} answers it is a hint, not proof: repeat it with more people and films.") } else { String::new() };
    format!("{more} was preferred more often than chance would give, by these raters, for these films.{hint}")
}

fn load(s: &Session, folder: &Path, name: &str) -> Result<Vec<u8>> {
    let path = folder.join(name).to_string_lossy().to_string();
    let fail = |e: std::io::Error| bad(CMD, format!("{name} cannot be read from `folder`: {}", e.kind()));
    if s.services.file_size(&path).map_err(fail)? > MAX_BYTES {
        return Err(bad(CMD, format!("{name} is larger than any rating sheet")));
    }
    s.services.read_file(&path).map_err(fail)
}

fn read(s: &Session, p: &Value) -> Result<Value> {
    only(p, &["folder"], CMD)?;
    let folder = path_p(p, "folder", "the folder the test was made in")?;
    let key = parse_key(&load(s, &folder, KEY)?).map_err(|e| bad(CMD, format!("{KEY} cannot be used: {e}. Without it the ratings cannot be read")))?;
    let bytes = load(s, &folder, RATINGS)?;
    let text = String::from_utf8_lossy(&bytes);
    let sheet = parse_ratings(&text, key.len()).map_err(|e| bad(CMD, format!("{RATINGS}: {e}")))?;
    let mut out = count(sheet, &key);
    if matches!(text, std::borrow::Cow::Owned(_))
        && let Some(notes) = out["notes"].as_array_mut()
    {
        notes.push(json!("the sheet is not UTF-8: letters with accents in names and comments may be lost. Save it as \"CSV UTF-8\""));
    }
    Ok(out)
}

fn count(sheet: Sheet, key: &[(String, bool)]) -> Value {
    let Sheet { rows, blank, problems } = sheet;
    let rows: Vec<(Row, bool)> = rows.into_iter().filter_map(|r| key.get(r.film.checked_sub(1)?).map(|k| (r, k.1))).collect();
    let listed: Vec<Value> = problems.iter().take(MAX_LISTED).map(|(line, what)| json!({"line": (*line > 0).then_some(line), "problem": what})).collect();
    let base = json!({
        "rated": rows.len(), "notRated": blank, "problems": listed, "problemCount": problems.len(),
        "notes": ["every figure is counted from the sheet as people filled it in; Filmagic adds, guesses and fills in nothing"],
    });
    let mut out = base;
    if rows.is_empty() {
        out["conclusion"] = json!("Nothing has been rated yet, so there is nothing to conclude. The key stays closed.");
        return out;
    }
    let (a, b, ties) = preferred(rows.iter());
    let p = sign_test(a, b);
    let criteria: serde_json::Map<String, Value> = CRITERIA.iter().enumerate().map(|(k, c)| (c.0.to_string(), criterion(&rows, k))).collect();
    let mut by_film: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    rows.iter().enumerate().for_each(|(i, r)| by_film.entry(r.0.film).or_default().push(i));
    let films = by_film.iter().map(|(film, mine)| {
        let (a, b, ties) = preferred(mine.iter().filter_map(|i| rows.get(*i)));
        json!({"film": film, "name": key.get(film.saturating_sub(1)).map(|k| &k.0), "rows": mine.len(), "a": a, "b": b, "ties": ties})
    });
    let letters = |x_is_a: bool| if x_is_a { ("A", "B") } else { ("B", "A") };
    let comments: Vec<Value> = rows
        .iter()
        .filter(|(r, _)| !r.comment.is_empty())
        .map(|(r, x)| json!({"film": r.film, "rater": r.rater, "comment": r.comment, "X": letters(*x).0, "Y": letters(*x).1}))
        .collect();
    out["versions"] = json!({"A": "the old way", "B": "the new way", "differences": "B minus A, on the scale of 1 to 7: above 0 speaks for B"});
    out["criteria"] = Value::Object(criteria);
    // rounding would turn a very small one into 0, which it never is
    out["preference"] = json!({"a": a, "b": b, "ties": ties, "notGiven": rows.len() - a - b - ties, "p": p.map(|p| if p < 1e-6 { p } else { (p * 1e6).round() / 1e6 }), "test": "exact two-sided sign test, ties left out"});
    out["films"] = films.collect();
    out["comments"] = json!(comments.iter().take(MAX_LISTED).collect::<Vec<_>>());
    out["commentCount"] = json!(comments.len());
    out["conclusion"] = json!(conclusion(a, b, p));
    if let Some(notes) = out["notes"].as_array_mut() {
        notes.push(json!(
            "the test counts every row as an independent answer; several films rated by the same few people are less than that, so read p as the friendlier end"
        ));
        if blank > 0 {
            notes.push(json!(format!("{blank} row(s) are not rated. The sides are known now: ratings added after this are no longer blind")));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::media_test_util::tmp_dir;

    /// `n` pairs of "films" under `dir`, whose names give their side away.
    fn films(dir: &Path, n: usize) -> Vec<Value> {
        (1..=n)
            .map(|i| {
                let [a, b] = ["oldway", "newway"].map(|k| dir.join(format!("{k}{i}.mp4")));
                std::fs::write(&a, format!("old {i}")).unwrap();
                std::fs::write(&b, format!("new {i}")).unwrap();
                json!({"name": format!("Film {i}, \"đám cưới\""), "a": a, "b": b})
            })
            .collect()
    }

    fn run(p: Value) -> Result<Value> {
        Session::default().execute(CMD, p)
    }

    #[test]
    fn a_test_is_blind_and_the_same_seed_draws_the_same_sides() {
        let dir = tmp_dir("blind-make");
        let list = films(&dir, 8);
        let make =
            |to: &str| run(json!({"make": {"films": list, "folder": dir.join(to), "seed": 987_654_321_u64, "raters": 2, "question": "Ấm áp hơn?"}})).unwrap();
        let (r, _) = (make("one"), make("two"));
        let text = |to: &str, name: &str| std::fs::read_to_string(dir.join(to).join(name)).unwrap();
        assert_eq!(text("one", KEY), text("two", KEY));
        let key = parse_key(text("one", KEY).as_bytes()).unwrap();
        assert!(key.iter().any(|k| k.1) && key.iter().any(|k| !k.1), "both ways occur");
        assert_ne!(draw(1, 40), draw(2, 40));
        for (i, (_, x_is_a)) in key.iter().enumerate() {
            let want = if *x_is_a { ["old", "new"] } else { ["new", "old"] };
            for (side, w) in ["X", "Y"].iter().zip(want) {
                assert_eq!(text("one", &format!("film-{}-{side}.mp4", i + 1)), format!("{w} {}", i + 1));
            }
        }
        // nothing a rater or the caller is shown gives a side away: no source name, no seed, no letter of a version
        for shown in [r.to_string(), text("one", INSTRUCTIONS), text("one", RATINGS)] {
            for leak in ["oldway", "newway", "987654321", "\"A\"", "\"B\"", "version A", "version B"] {
                assert!(!shown.contains(leak), "{leak} in {shown}");
            }
        }
        // the key's own order must not be told by the instructions either: another draw, same words
        run(json!({"make": {"films": list, "folder": dir.join("three"), "seed": 5, "raters": 2, "question": "Ấm áp hơn?"}})).unwrap();
        assert_ne!(text("three", KEY), text("one", KEY));
        assert_eq!((text("three", INSTRUCTIONS), text("three", RATINGS)), (text("one", INSTRUCTIONS), text("one", RATINGS)));
        assert!(text("one", INSTRUCTIONS).contains("Tiếng Việt"));
        // the blank sheet reads as nothing at all
        let r = run(json!({"read": {"folder": dir.join("one")}})).unwrap();
        assert_eq!((&r["rated"], &r["notRated"], &r["problemCount"]), (&json!(0), &json!(16), &json!(0)), "{r}");
        assert!(r.get("criteria").is_none() && !r.to_string().contains("\"X\""), "the key stays closed: {r}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn making_a_test_overwrites_nothing_and_refuses_what_cannot_be_blind() {
        let dir = tmp_dir("blind-refuse");
        let list = films(&dir, 1);
        let at = |n: &str| dir.join(n).to_string_lossy().to_string();
        std::fs::create_dir_all(dir.join("busy")).unwrap();
        std::fs::write(dir.join("busy").join(RATINGS), "mine").unwrap();
        std::fs::copy(dir.join("oldway1.mp4"), dir.join("same.mp4")).unwrap();
        std::fs::write(dir.join("other.mov"), "x").unwrap();
        std::fs::write(dir.join("empty.mp4"), "").unwrap();
        std::fs::write(dir.join("notes.txt"), "x").unwrap();
        let pair = |a: &str, b: &str| json!([{"name": "f", "a": at(a), "b": at(b)}]);
        let cases = [
            json!({}),
            json!({"make": {}, "read": {}}),
            json!({"make": []}),
            json!({"made": {}}),
            json!({"read": {}}),
            json!({"read": {"folder": 3}}),
            json!({"read": {"folder": at("nowhere")}}),
            json!({"make": {"films": list, "folder": at("busy")}}),
            json!({"make": {"films": list, "folder": dir}}),
            json!({"make": {"films": list, "folder": at("oldway1.mp4")}}),
            json!({"make": {"films": list}}),
            json!({"make": {"films": [], "folder": at("n")}}),
            json!({"make": {"films": vec![list[0].clone(); 51], "folder": at("n")}}),
            json!({"make": {"films": [list[0], list[0]], "folder": at("n")}}),
            json!({"make": {"films": [7], "folder": at("n")}}),
            json!({"make": {"films": list, "folder": at("n"), "seed": -1}}),
            json!({"make": {"films": list, "folder": at("n"), "seed": 1.5}}),
            json!({"make": {"films": list, "folder": at("n"), "raters": 0}}),
            json!({"make": {"films": list, "folder": at("n"), "raters": 1e9}}),
            json!({"make": {"films": list, "folder": at("n\u{0}")}}),
            json!({"make": {"films": pair("oldway1.mp4", "oldway1.mp4"), "folder": at("n")}}),
            json!({"make": {"films": pair("oldway1.mp4", "same.mp4"), "folder": at("n")}}),
            json!({"make": {"films": pair("oldway1.mp4", "other.mov"), "folder": at("n")}}),
            json!({"make": {"films": pair("oldway1.mp4", "empty.mp4"), "folder": at("n")}}),
            json!({"make": {"films": pair("oldway1.mp4", "gone.mp4"), "folder": at("n")}}),
            json!({"make": {"films": pair("notes.txt", "oldway1.mp4"), "folder": at("n")}}),
            json!({"make": {"films": [{"name": "=1+1", "a": at("oldway1.mp4"), "b": at("newway1.mp4")}], "folder": at("n")}}),
            json!({"make": {"films": [{"name": "a\nb", "a": at("oldway1.mp4"), "b": at("newway1.mp4")}], "folder": at("n")}}),
        ];
        for p in cases {
            let r = std::panic::catch_unwind(|| run(p.clone()));
            assert!(r.expect("no panic").is_err(), "accepted {p}");
        }
        assert!(!dir.join("n").exists(), "a refused test leaves nothing");
        assert_eq!(std::fs::read_to_string(dir.join("busy").join(RATINGS)).unwrap(), "mine");
        assert_eq!(std::fs::read_dir(dir.join("busy")).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A sheet of these rows: (film, rater, X's rating, Y's rating, preference, comment).
    fn filled(rows: &[(usize, &str, &str, &str, &str, &str)], sep: &str, end: &str) -> String {
        let mut out = columns().join(sep) + end;
        for (film, rater, x, y, choice, comment) in rows {
            let mut c = vec![film.to_string(), "n".into(), rater.to_string()];
            CRITERIA.iter().for_each(|_| c.extend([x.to_string(), y.to_string()]));
            c.extend([choice.to_string(), cell(comment)]);
            out += &(c.join(sep) + end);
        }
        out
    }

    #[test]
    fn ratings_are_unblinded_film_by_film() {
        let dir = tmp_dir("blind-read");
        // film 1: X is A; film 2: X is B
        std::fs::write(dir.join(KEY), key_text(&["one", "two"], &[true, false], 1).unwrap()).unwrap();
        let rows = [
            (1, "an", "3", "5", "Y", "hay, \"thật\"\nvà ấm"),
            (2, "an", "6", "5", "x", ""),
            (1, "binh", "4", "4", "tie", ""),
            (2, "binh", "", "7", "", ""),
            (1, "chi", "", "", "", ""),
        ];
        std::fs::write(dir.join(RATINGS), format!("\u{feff}{}", filled(&rows, ",", "\r\n"))).unwrap();
        let r = run(json!({"read": {"folder": dir}})).unwrap();
        let c = &r["criteria"]["pacing"];
        // B − A: 5 − 3, 6 − 5, 4 − 4
        assert_eq!(
            (&c["n"], &c["meanDifference"], &c["medianDifference"], &c["ties"], &c["onlyOneSideRated"]),
            (&json!(3), &json!(1.0), &json!(1.0), &json!(1), &json!(1)),
            "{r}"
        );
        assert_eq!(
            (&r["preference"]["a"], &r["preference"]["b"], &r["preference"]["ties"], &r["preference"]["notGiven"]),
            (&json!(0), &json!(2), &json!(1), &json!(1))
        );
        assert_eq!((&r["preference"]["p"], &r["rated"], &r["notRated"]), (&json!(0.5), &json!(4), &json!(1)));
        assert_eq!(r["comments"][0]["comment"], "hay, \"thật\"\nvà ấm");
        assert_eq!((&r["comments"][0]["X"], &r["comments"][0]["Y"]), (&json!("A"), &json!("B")));
        assert!(r["conclusion"].as_str().unwrap().contains("Too few"), "{r}");
        // a key that was tampered with is not used
        std::fs::write(dir.join(KEY), r#"{"format":"filmagic-blind-test-key","version":1,"films":[{"film":1,"X":"A","Y":"A"}]}"#).unwrap();
        assert!(run(json!({"read": {"folder": dir}})).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn spreadsheets_and_slips_are_read_with_care() {
        // semicolons, decimal commas, old Mac line ends
        for (sep, end) in [(",", "\n"), (";", "\r\n"), ("\t", "\r")] {
            let s = parse_ratings(&filled(&[(1, "a", "5.0", "2", "Y", "ok")], sep, end), 1).unwrap();
            assert_eq!((s.rows.len(), s.problems.len()), (1, 0), "{sep:?}: {:?}", s.problems);
            assert_eq!((s.rows[0].scores[0], s.rows[0].choice), ([Some(5), Some(2)], Some(Choice::Y)));
        }
        assert_eq!(parse_ratings(&filled(&[(1, "a", "5,0", "2", "", "")], ";", "\n"), 1).unwrap().rows[0].scores[0], [Some(5), Some(2)]);
        // each bad answer is named by its line and never replaced
        let text = "film,rater,X_pacing,Y_pacing,overall_preference\n1,a,8,3,Z\n9,b,1,1,X\n\n1,a,2,2,X\n1,c,4.5,-1\nfour,d,1,1,X\n1,e";
        let s = parse_ratings(text, 1).unwrap();
        let on = |line: usize| s.problems.iter().filter(|p| p.0 == line).count();
        assert_eq!((on(2), on(3), on(5), on(6), on(7)), (2, 1, 1, 2, 1), "{:?}", s.problems);
        assert_eq!((s.rows.len(), s.blank), (1, 2));
        let pacing = CRITERIA.iter().position(|c| c.0 == "pacing").unwrap();
        assert_eq!(s.rows[0].scores[pacing], [None, Some(3)]);
        assert_eq!(on(1), CRITERIA.len() * 2 - 2 + 1, "missing columns are said: {:?}", s.problems);
        // a quote that never closes, no header, nothing
        let s = parse_ratings("film,comment\n1,\"open, 1\n1,x", 1).unwrap();
        assert!(s.problems.iter().any(|p| p.0 == 2 && p.1.contains("never closes")), "{:?}", s.problems);
        assert!(parse_ratings("", 1).is_err() && parse_ratings("1,2,3", 1).is_err());
        let (rows, _, cut) = csv(&"1\n".repeat(MAX_ROWS + 9), ',');
        assert!(cut && rows.len() == MAX_ROWS + 1);
        assert_eq!(csv(&",".repeat(5000), ',').0.len(), 0);
        assert!(csv(&"a,".repeat(5000), ',').0[0].cells.len() <= MAX_CELLS + 1);
    }

    #[test]
    fn the_sign_test_is_exact_and_never_overflows() {
        let p = |a, b| sign_test(a, b).unwrap();
        let near = |x: f64, y: f64| assert!((x - y).abs() <= y * 1e-10, "{x} {y}");
        assert_eq!(sign_test(0, 0), None);
        near(p(0, 1), 1.0);
        near(p(0, 5), 0.0625);
        near(p(0, 6), 0.03125);
        near(p(1, 9), 22.0 / 1024.0);
        near(p(9, 1), 22.0 / 1024.0);
        near(p(3, 7), 352.0 / 1024.0);
        assert_eq!(p(7, 7), 1.0);
        // against whole-number sums, for every split of up to 60
        for n in 1usize..=60 {
            let (mut choose, mut tail) = (1u128, 0u128);
            for k in 0..=n / 2 {
                tail += choose;
                near(p(k, n - k), (2.0 * tail as f64 / (1u128 << n) as f64).min(1.0));
                choose = choose * (n - k) as u128 / (k + 1) as u128;
            }
        }
        assert!(p(0, 100_000) >= 0.0 && (0.9..=1.0).contains(&p(50_000, 50_001)));
        assert_eq!(sign_test(usize::MAX, 1), None);
        assert!(conclusion(0, 5, sign_test(0, 5)).contains("Too few"));
        assert!(conclusion(0, 6, sign_test(0, 6)).contains("hint"));
        assert!(conclusion(4, 6, sign_test(4, 6)).contains("does not show"));
        assert!(conclusion(10, 40, sign_test(10, 40)).starts_with("B "));
        assert!(conclusion(0, 0, None).contains("nothing to conclude"));
    }

    #[test]
    fn a_damaged_sheet_or_key_never_panics() {
        let good = format!("\u{feff}{}", filled(&[(1, "a", "3", "5", "Y", "q\"u,o\nte"), (2, "ê", "7", "1", "tie", "")], ",", "\r\n")).into_bytes();
        let key = key_text(&["một", "two"], &[true, false], 3).unwrap().into_bytes();
        let mut x = 0x2545_f491_4f6c_dd1d_u64;
        for round in 0..4000 {
            let (mut g, mut k) = (good.clone(), key.clone());
            for _ in 0..1 + round % 6 {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                let hostile = b"\",;\r\n\t\0\xff9";
                let byte = hostile[(x >> 8) as usize % hostile.len()];
                let (i, j) = (x as usize % g.len(), (x >> 20) as usize % k.len());
                match x >> 60 {
                    0..=3 => g.truncate(i.max(1)),
                    4..=7 => g.insert(i, byte),
                    _ => g[i] = byte,
                }
                k[j] ^= 1 << (x % 8);
            }
            let r = std::panic::catch_unwind(|| {
                let films = parse_key(&k).unwrap_or_else(|_| vec![("n".into(), true); 2]);
                parse_ratings(&String::from_utf8_lossy(&g), films.len()).map(|s| count(s, &films).to_string().len()).unwrap_or(0)
            });
            assert!(r.is_ok(), "round {round}: {:?}", String::from_utf8_lossy(&g));
        }
    }
}

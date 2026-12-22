//! What each kind of film is for, and how editors who make it work.
//!
//! These are starting points to think with, not templates: a strategy says what viewers of the
//! genre come for, which shapes tend to carry it, which moments to look for in the footage, and
//! which habits spoil it. Nothing here is a rule a plan is checked against (those are in the
//! brief), and no number is given as a law. A film that is two things at once takes two
//! strategies, and one of them leads.

use super::direction::{Phrase, tokens, tongue, unlike};

/// The strategy of one genre.
pub(super) struct Genre {
    pub id: &'static str,
    pub title: &'static str,
    /// Words a request for it may use, English and Vietnamese (see [`Phrase`] for `!` and `?`).
    pub words: &'static [&'static str],
    /// What viewers come for.
    pub expects: &'static str,
    /// Shapes that carry it: (name, how it goes).
    pub structures: &'static [(&'static str, &'static str)],
    /// Moments to look for in the footage.
    pub moments: &'static [&'static str],
    /// What the pace is for.
    pub pacing: &'static str,
    /// What matters in the sound, first things first.
    pub sound: &'static str,
    pub mistakes: &'static [&'static str],
    /// How far to go with picture treatment.
    pub visual: &'static str,
    /// Questions for the review.
    pub questions: &'static [&'static str],
}

/// The genre `id` names.
pub(super) fn genre(id: &str) -> Option<&'static Genre> {
    GENRES.iter().find(|g| g.id.eq_ignore_ascii_case(id.trim()))
}

/// The genres the words of `text` point to, the one with most words first. Several when it is
/// ambiguous or a mixture, none when nothing says. A genre that is only named to be turned down
/// ("don't make it look like a TikTok") does not count.
pub(super) fn find(text: &str) -> Vec<&'static Genre> {
    let cut = text.char_indices().nth(4000).and_then(|(i, _)| text.get(..i)).unwrap_or(text);
    let words = tokens(cut);
    let spoken = tongue(&words);
    let mut hits: Vec<(usize, &'static Genre)> = Vec::new();
    for g in GENRES {
        let id = g.id.replace('-', " ");
        let phrases = g.words.iter().copied().chain([id.as_str(), g.title]).map(Phrase::new);
        let n = phrases.filter(|p| (0..words.len()).any(|i| p.at(&words, i, spoken) && !unlike(&words, i))).count();
        if n > 0 {
            hits.push((n, g));
        }
    }
    hits.sort_by_key(|h| std::cmp::Reverse(h.0));
    hits.into_iter().map(|h| h.1).collect()
}

pub(super) const GENRES: &[Genre] = &[
    Genre {
        id: "family",
        title: "Family film",
        words: &[
            "family",
            "families",
            "kids",
            "children",
            "toddler",
            "baby",
            "grandma",
            "grandmother",
            "grandpa",
            "grandfather",
            "grandparents",
            "mom",
            "mum",
            "dad",
            "parents",
            "home video",
            "home movie",
            "birthday",
            "gia đình",
            "?em bé",
            "!bé",
            "con gái",
            "con trai",
            "các con",
            "ông bà",
            "bà ngoại",
            "ông ngoại",
            "bà nội",
            "ông nội",
            "bố mẹ",
            "ba mẹ",
            "cha mẹ",
            "!mẹ",
            "!bố",
            "sinh nhật",
            "sum họp",
            "đoàn tụ",
        ],
        expects: "To recognise their own people. The audience knows everyone on screen, so a familiar gesture or a voice is worth more than a beautiful frame.",
        structures: &[
            ("one day", "from getting ready to the tired ride home; time passing is the only plot it needs"),
            ("one person", "everything seen through a single child, parent or grandparent, who opens and closes the film"),
            ("a running joke", "something that goes wrong or is said twice comes back a third time, and that return is the ending"),
            ("then and now", "old and new footage of the same place, meal or gesture put side by side, without explaining the link"),
        ],
        moments: &[
            "someone laughing before they know they are filmed",
            "a child concentrating on something small",
            "hands: feeding, fixing a collar, holding on",
            "the person behind the camera heard or caught in a mirror",
            "the older generation watching the younger one",
            "the seconds after the posed photo falls apart",
        ],
        pacing: "Let people finish what they are doing. A look or a sentence cut short to keep things moving costs exactly what the family will want to see again in twenty years.",
        sound: "Voices and laughter first: they date faster than faces and are missed more. Room and street sound next. Music, if any, waits in the gaps between voices.",
        mistakes: &[
            "Cutting it like a TikTok: beat cuts, stickers and zooms turn relatives into content and bury the voices",
            "Dropping a shaky or dim shot that holds the only laugh, a last visit, or a grandparent speaking",
            "Sad piano over ordinary happiness, which makes a living family look like a memorial",
            "Leaving somebody out: count who is in the film before calling it finished",
        ],
        visual: "Even out exposure and skin and stop there. No beauty filters or heavy grades: the worn sofa and the true colour of the kitchen are part of the record.",
        questions: &[
            "Who is missing, or seen only once in passing?",
            "Can the voices that matter be understood without subtitles?",
            "Which moment would the family ask to play again, and was it given its full length?",
            "Would they be comfortable with how each person comes across?",
        ],
    },
    Genre {
        id: "travel",
        title: "Travel film",
        words: &[
            "travel",
            "travelling",
            "traveling",
            "trip",
            "journey",
            "road trip",
            "vacation",
            "holiday",
            "backpacking",
            "itinerary",
            "du lịch",
            "chuyến đi",
            "phượt",
            "kỳ nghỉ",
            "kì nghỉ",
            "đi chơi",
            "hành trình",
        ],
        expects: "To feel what being there was like for these travellers, not to be shown that the place exists: any search gives them the postcard.",
        structures: &[
            ("the way there", "departure, distance, arrival; the place is earned by the road to it"),
            ("one question", "a dish to find, a peak to reach, a person to meet; detours become the story"),
            ("morning to night", "several days folded into a single day of light, when the days themselves do not matter"),
            ("what we expected", "the plan or the picture in the guidebook set against what actually happened"),
        ],
        moments: &[
            "the first sight of the place, on a face before in a view",
            "getting lost, soaked, cheated or helped",
            "a stranger who gave something: directions, food, a story",
            "waiting: stations, ferries, rain on the window",
            "a sound that only this place has",
            "the moment somebody did not want to leave",
        ],
        pacing: "Alternate moving and staying. A run of short views gives scale; one place where the film sits down and listens gives the memory.",
        sound: "Record of place: markets, engines, prayer, insects, rain. Let a new place be heard a moment before it is seen. Music carries distance, not every view.",
        mistakes: &[
            "A slideshow of drone and sunset shots in which nobody wants anything and nothing happens",
            "Whip-pans and speed ramps between every location, so all places feel the same",
            "Treating local people as scenery: faces without names, voices or consent",
            "Epic library music that would fit any country",
        ],
        visual: "Keep each place's own light: dust, haze and neon differ. Match shots within a scene, not the entire trip to one teal look. A simple map or place name beats an animated globe.",
        questions: &[
            "Take away the landmarks: is there still a film about these people?",
            "Where does the viewer get to stay long enough to look around?",
            "Does each place sound different from the last?",
            "What did the trip change, or what went differently than planned?",
        ],
    },
    Genre {
        id: "wedding",
        title: "Wedding film",
        words: &[
            "wedding",
            "bride",
            "groom",
            "engagement party",
            "vows",
            "đám cưới",
            "lễ cưới",
            "tiệc cưới",
            "!cưới",
            "cô dâu",
            "chú rể",
            "đám hỏi",
            "ăn hỏi",
            "lễ gia tiên",
            "rước dâu",
            "đón dâu",
        ],
        expects: "The couple want the day as it felt, including what they missed. Their parents want to see the rites done properly and the guests who came.",
        structures: &[
            ("the day in order", "preparations, procession, rites, table, dancing; safest where the ceremony has a set order that elders will check"),
            ("carried by the words", "vows, a letter or a parent's speech run as the thread, with the day seen underneath"),
            ("two houses", "both families prepare in parallel and the film meets where they meet; made for đón dâu and other processions"),
        ],
        moments: &[
            "a parent alone for a second before leaving the house",
            "the first look, and who was watching it",
            "the voice breaking in a vow or a speech",
            "rites in full: lễ gia tiên, tea, rings, whatever this family keeps",
            "nervous hands, a joke that rescues the ceremony",
            "late in the evening when shoes come off",
        ],
        pacing: "Ceremony at the speed of ceremony; the party can fly. The contrast is what makes both felt, so do not smooth the day to a single tempo.",
        sound: "Vows, speeches and the officiant must be clean and whole sentences. Use the band or the real entrance song where it was recorded. Score sits under, never over, a promise.",
        mistakes: &[
            "Slow motion on everything, until the one moment that deserved it has no weight",
            "Cutting a vow or a father's sentence to fit a chorus",
            "Showing the decorations at length and the grandparents once",
            "A trailer-style epic that could be anybody's wedding",
        ],
        visual: "Flattering, consistent skin and a white that holds detail in the dress; keep the reds and golds of an áo dài or altar true. Light leaks and fake film grain age badly.",
        questions: &[
            "Are both families present, by faces and not only in the group photo?",
            "Is each rite recognisable to somebody who knows what must happen?",
            "Can every spoken promise be heard to its end?",
            "Would the couple learn something from it that they did not see that day?",
        ],
    },
    Genre {
        id: "documentary",
        title: "Documentary",
        words: &["documentary", "documentaries", "docuseries", "short doc", "phim tài liệu", "phóng sự", "ký sự", "kí sự"],
        expects: "To be told the truth by someone who was there, and to be trusted to judge it. They forgive rough pictures; they do not forgive being steered.",
        structures: &[
            ("a question kept open", "raise it early, let evidence pull it both ways, answer only as far as the footage does"),
            ("following someone", "one person wants something over time; each scene leaves them nearer to it or further away"),
            ("a process", "how a thing is made, treated or fought for, step by step, with the people revealed by the work"),
            ("a mosaic", "several lives around one place or event, joined by theme; each needs its own small turn"),
        ],
        moments: &[
            "somebody contradicting what was said earlier",
            "an action that shows what an interview only claims",
            "the silence after a hard question",
            "ordinary routine, to know what is at stake",
            "a change visible on a face, a room or a season",
        ],
        pacing: "Slow enough to observe, tight enough that each scene leaves something behind that the next one needs. Hold when the viewer is still discovering, leave when they are only waiting.",
        sound: "Location sound is testimony: keep it, and say so when it was replaced. Speech must be understood. Music may accompany a feeling already there, not tell people whom to blame.",
        mistakes: &[
            "Joining sentences or reactions so that somebody appears to say or answer what they did not",
            "Covering every interview cut with unrelated pictures",
            "Ominous music under a person who has not been shown to do anything",
            "Narrating what the picture has just made clear",
        ],
        visual: "Restraint is credibility. Grade for legibility, label archive and reconstruction, and add graphics only where a fact cannot be seen or said.",
        questions: &[
            "Which claim in this cut has no footage or source behind it?",
            "Would each person agree that their words still mean what they meant?",
            "Where does the film know more than it lets the viewer see?",
            "What does the opening promise, and does the ending deal with it?",
        ],
    },
    Genre {
        id: "interview",
        title: "Interview",
        words: &["interview", "interviews", "interviewee", "testimonial", "testimonials", "oral history", "phỏng vấn", "hỏi đáp", "lời chứng"],
        expects: "To meet a person thinking. They come for what this speaker alone can tell them, and they watch the eyes to decide whether to believe it.",
        structures: &[
            ("best answer first", "open on the sentence that makes one want the rest, then go back to how they got there"),
            ("from the outside in", "facts and work first, what it cost them later, once the viewer knows the voice"),
            ("answers without questions", "the questions vanish and the replies build one story; every reply must stand by itself"),
            ("two in the room", "the interviewer stays in, because the exchange, not the information, is the point"),
        ],
        moments: &[
            "a breath or a look away before an answer",
            "a correction: no, that is not quite right",
            "a concrete memory with a place, an object or a name in it",
            "the unguarded remark after the answer seemed over",
            "a smile that disagrees with the words",
        ],
        pacing: "Follow the speaker's own breathing. Take out repetition and false starts, but leave the pause in which an idea arrives: it is the evidence that it is one.",
        sound: "The voice is the film. Clean noise lightly, keep one room tone under every join, and check that no edit clips a word's beginning or ending.",
        mistakes: &[
            "Removing every um and breath until a person sounds like a machine reading",
            "Splicing two answers so that the sense changes",
            "Hiding each jump cut with generic stock of hands and laptops",
            "Cutting away exactly when the face becomes interesting",
        ],
        visual: "A steady frame and honest skin tones. Punch in only when the talk gets closer, not as a decoration. A name and role once, long enough to be read aloud.",
        questions: &[
            "Is each quote fair to the whole answer it was taken from?",
            "Does every reply make sense to somebody who never heard the question?",
            "Which cutaway shows something, and which only hides a cut?",
            "Did the best silence survive?",
        ],
    },
    Genre {
        id: "podcast",
        title: "Video podcast",
        words: &["podcast", "podcasts", "talk show", "talkshow", "tọa đàm", "toạ đàm", "trò chuyện"],
        expects: "Company for an hour. Many only listen, so the talk must hold up with the screen off; those who watch want to see who reacts to whom.",
        structures: &[
            ("the talk as it ran", "opening, chapters, goodbye; trust the order and remove only what drags or repeats"),
            ("cold open, then in full", "one exchange that shows the chemistry, a short greeting, then the conversation"),
            ("by chapters", "regroup by subject when the talk wandered, provided nobody refers to something not yet said"),
        ],
        moments: &[
            "a disagreement that stays friendly",
            "a listener's face changing while the other speaks",
            "a story told for the first time, with the host caught out",
            "everyone laughing at once",
            "the question the audience would have asked",
        ],
        pacing: "Conversation has its own swing: keep interruptions and shared laughs. Change angle for a new thought or a reaction, not because time has passed.",
        sound: "Equal loudness between speakers matters more than any picture. Tame crosstalk, plosives and room echo; keep laughter in. Music belongs to the start, the end and chapter breaks.",
        mistakes: &[
            "Switching cameras on a timer",
            "Showing only the mouth that moves, so listening disappears",
            "Shaving pauses until two people seem to talk over each other",
            "A teaser that gives away or twists the best part of the talk",
        ],
        visual: "Match the cameras to each other and leave it. Names early and again after a long stretch; pictures of the thing discussed when words cannot do it.",
        questions: &[
            "Heard without the picture, is it always clear who is talking and about what?",
            "Does any angle change happen in the middle of a thought for no reason?",
            "Is the guest at ease with how the teaser quotes them?",
            "Where would a listener skip ahead?",
        ],
    },
    Genre {
        id: "talking-head",
        title: "Talking head or lesson",
        words: &[
            "talking head",
            "piece to camera",
            "to camera",
            "explainer",
            "tutorial",
            "lecture",
            "lesson",
            "online course",
            "bài giảng",
            "hướng dẫn",
            "nói trước ống kính",
            "chia sẻ kiến thức",
            "khóa học",
            "khoá học",
        ],
        expects: "To understand something by the end and to like being told it by this person. They leave as soon as they suspect the point is not coming.",
        structures: &[
            ("claim, reasons, use", "say the point, support it, show what to do with it"),
            ("problem first", "make the viewer feel the difficulty, then solve it in the order they would try things"),
            ("watch me do it", "the finished result, then each step at the moment it is explained"),
            ("a common belief, tested", "state what most people think, then show where it holds and where it breaks"),
        ],
        moments: &[
            "the one sentence that carries the whole lesson",
            "an example with real numbers or a real object",
            "the speaker's delight or doubt breaking through",
            "a gesture that draws the idea",
            "the mistake shown on purpose",
        ],
        pacing: "Set by how fast an idea can be taken in. Quick through what they know, slower at the difficult step, with a rest after it so that it settles.",
        sound: "A close, even voice without clicks or boxiness. If there is music, it should be possible to forget it. Silence before the key line does more than a riser.",
        mistakes: &[
            "Jump cuts so tight that the speaker never breathes and the viewer never thinks",
            "Popping a keyword on screen for each word instead of showing the thing itself",
            "A long introduction about what is going to be said",
            "Zooms and whooshes used to hide a script that has no example",
        ],
        visual: "Clear eyes, plain background, few frame sizes. Diagrams and screen captures appear when named and stay until understood. Keep text away from the face and hands.",
        questions: &[
            "Can a newcomer repeat the main point after watching once?",
            "Is there an example for each abstract claim?",
            "Does every graphic arrive with the words it belongs to?",
            "Which section explains something the audience already knows?",
        ],
    },
    Genre {
        id: "product-demo",
        title: "Product demo",
        words: &[
            "product demo",
            "demo",
            "product video",
            "walkthrough",
            "screen recording",
            "screencast",
            "unboxing",
            "app demo",
            "giới thiệu sản phẩm",
            "video sản phẩm",
            "demo sản phẩm",
            "quay màn hình",
            "đập hộp",
            "dùng thử",
        ],
        expects: "To see whether it does the job they have, on something like their own case, without tricks. Doubt is their normal state and showing is the only cure.",
        structures: &[
            ("one real task", "someone with a need does it from start to finish; features appear only when the task calls for them"),
            ("before and after", "the old way at its honest speed, then the same thing with the product"),
            ("answering doubts", "the questions buyers actually ask, each answered by doing it on camera"),
        ],
        moments: &[
            "the first instant the result is visible",
            "the product handled, for size, weight and feel",
            "an unedited stretch that proves nothing was skipped",
            "a slip or limit shown openly",
            "somebody other than the maker using it",
        ],
        pacing: "Real time where speed or ease is the claim; shorten waiting elsewhere and say that you did. Give the eye time to find what changed on a screen.",
        sound: "Voice first, then the product's own clicks, motors and pours: they make it solid. Interface sounds only if it truly has them. Neutral music, or none under instructions.",
        mistakes: &[
            "Speeding up or cutting the step whose duration a buyer cares about",
            "Listing features with icons instead of doing something with them",
            "A cursor flying about faster than it can be followed",
            "Advert gloss that makes people wonder what is being hidden",
        ],
        visual: "Accurate colour and scale, as customers will compare. Zoom to what is being used and come back out so they keep their bearings. No simulated screens passed off as real.",
        questions: &[
            "What does the viewer now believe it can do, and did they see it happen?",
            "Is any time cut out of the demonstration without saying so?",
            "Could somebody repeat the steps from this film?",
            "Which likely objection is still unanswered?",
        ],
    },
    Genre {
        id: "commercial",
        title: "Commercial",
        words: &[
            "commercial",
            "commercials",
            "advert",
            "advertisement",
            "ad",
            "ads",
            "tvc",
            "promo",
            "brand film",
            "quảng cáo",
            "khuyến mãi",
            "phim thương hiệu",
        ],
        expects: "Nobody asked for it. They will give attention in exchange for a small story, a laugh, a beautiful idea or a useful fact, and will resent being shouted at.",
        structures: &[
            ("tension and release", "a small human problem, tightened, resolved with the product taking part and not descending from heaven"),
            ("one image, one idea", "a single visual thought developed until the name explains it"),
            ("a demonstration with nerve", "the claim put to a test that could fail"),
            ("a turn at the end", "the scene seems to be about one thing until the last shot changes what it was"),
        ],
        moments: &[
            "the frame somebody would describe to a friend",
            "a natural reaction from the cast between takes",
            "the product in use, in passing, in focus",
            "a gesture or line that can carry the campaign alone",
            "a clean plate where the name can rest",
        ],
        pacing: "Every shot must pay for itself, which is not the same as every shot being short. Leave air around the idea and around the name; crowding is what makes people look away.",
        sound: "Decide early who leads: a voice, a track, or a designed sound. A distinct sound or a sudden quiet is remembered longer than loudness. Check it on a phone and without sound.",
        mistakes: &[
            "Three messages in one film, so that none is remembered",
            "Imitating last month's viral format and dissolving the brand in it",
            "A story that would work just as well for a competitor",
            "Claims in small type that the picture contradicts",
        ],
        visual: "One look, chosen for the idea and carried through type, colour and light. Effects are welcome when they are the idea, not when they make up for lacking one.",
        questions: &[
            "Tell the idea in one sentence: does the film say that and nothing else?",
            "If the name were removed, would people still know whose it is?",
            "Is everything it claims or implies true and allowed to be said?",
            "Does it work in the first seconds without sound?",
        ],
    },
    Genre {
        id: "short-form",
        title: "Short vertical video",
        words: &[
            "short form",
            "shorts",
            "reels",
            "tiktok",
            "tiktoks",
            "tik tok",
            "youtube shorts",
            "instagram reel",
            "vertical video",
            "video ngắn",
            "video dọc",
            "clip ngắn",
        ],
        expects: "A reason to stay at once, then something finished: a laugh, a trick, a sight, a feeling. They give it a thumb's width of patience and often no sound.",
        structures: &[
            ("result, then how", "show the outcome first and let curiosity about the way there hold them"),
            ("one situation, one turn", "set it up in a single image and overturn it once"),
            ("a loop", "the end leads back into the beginning, so that a second viewing shows something new"),
            ("one tip, done", "a single useful thing, demonstrated instead of announced"),
        ],
        moments: &[
            "an action already under way",
            "an expression that asks a question",
            "the instant of change: pour, drop, reveal, reply",
            "a line that is odd out of context",
            "a detail big enough to read on a phone",
        ],
        pacing: "Start in the middle and stop when it is over. Density comes from leaving out the unneeded, not from more cuts per second: one held shot with tension beats ten flashes.",
        sound: "It must make sense muted and be better with sound. A real voice or noise sets it apart from the feed; a trending song makes it one more of the same.",
        mistakes: &[
            "The house style of the feed laid over anything: bouncing word captions, emoji, zoom on every syllable, borrowed sound",
            "A hook that promises what never comes",
            "A horizontal film cropped to the middle, with half the action outside",
            "Text under the buttons and the description of the app",
        ],
        visual: "Compose for the tall frame: one subject, near, with faces in the upper part. At most one text idea at a time, clear of the edges, in the language of the people in it.",
        questions: &[
            "What does the first frame make a stranger wonder?",
            "Does it answer that, and stop?",
            "Which effect could go without anybody noticing?",
            "Is it still this person's video, or could any account have posted it?",
        ],
    },
    Genre {
        id: "sports",
        title: "Sports",
        words: &[
            "sport",
            "sports",
            "football",
            "soccer",
            "basketball",
            "tennis",
            "badminton",
            "volleyball",
            "pickleball",
            "marathon",
            "tournament",
            "championship",
            "highlight reel",
            "match highlights",
            "thể thao",
            "bóng đá",
            "bóng rổ",
            "bóng chuyền",
            "cầu lông",
            "quần vợt",
            "trận đấu",
            "giải đấu",
            "thi đấu",
            "đua xe",
        ],
        expects: "Fans want to follow the play and the score; families and clubs want to find their player. Both want to feel what was at stake before it was decided.",
        structures: &[
            ("the match in order", "the score is the plot; keep the plays that changed it or nearly did"),
            ("build to the decider", "open with what is at stake, pick rising moments, end on the point that settled it and what followed"),
            ("one athlete", "preparation, effort, failure, answer; the result matters less than the person"),
            ("skills reel", "for scouts or fans of technique: grouped by type of play, whole actions, no tricks"),
        ],
        moments: &[
            "the play from where it began, not only the finish",
            "a near miss and the faces after it",
            "the bench, the parents, the coach turning away",
            "the breath before a serve, a penalty, a start",
            "a rival helping someone up",
            "exhaustion, once the crowd has gone",
        ],
        pacing: "Play runs at its own speed and stays whole; energy comes from which plays meet, and from the held second before them. After a peak, let the reaction last.",
        sound: "Ball, shoes, breath, whistle and crowd carry it. Commentary where it exists. Bring music in between plays and let the hit, not the drum, land the point.",
        mistakes: &[
            "Cutting inside a rally or an attack so that nobody can tell how the point was won",
            "Crossing sides without a shot to turn round on: the teams appear to swap goals",
            "Slow motion and a drop on every action, so that the decisive one is just another",
            "Goals without a score or a time, so that nothing is at stake",
        ],
        visual: "Keep ball and player in frame above any style. Replays in slow motion only where speed hid something. A small, steady score; circles and trails when a viewer would lose the player.",
        questions: &[
            "Does somebody who missed the match understand how it was won?",
            "Is the direction of play clear in every sequence?",
            "Which replay shows something that full speed did not?",
            "Are defeat and effort shown with respect, too?",
        ],
    },
    Genre {
        id: "comedy",
        title: "Comedy",
        words: &[
            "comedy",
            "comedic",
            "sketch",
            "funny",
            "joke",
            "jokes",
            "prank",
            "meme",
            "memes",
            "bloopers",
            "standup comedy",
            "stand up comedy",
            "!hài",
            "hài hước",
            "hài kịch",
            "tấu hài",
            "gây cười",
            "buồn cười",
            "vui nhộn",
            "tiểu phẩm",
        ],
        expects: "To be surprised and then to see that it had to be so. They want to get there themselves; being told that something is funny ends it.",
        structures: &[
            ("set up, wait, turn", "give exactly what is needed to expect one thing, hold, deliver another"),
            ("rule of three, broken late", "a pattern established, confirmed, then betrayed"),
            ("escalation", "the same small problem, each time a size larger, played straight"),
            ("callback", "an early throwaway returns when everybody has forgotten it"),
        ],
        moments: &[
            "the face of the person who has just understood",
            "a pause that is a little too long",
            "someone entirely serious in a ridiculous situation",
            "background business nobody in the scene has noticed",
            "real laughter that broke a take",
        ],
        pacing: "Timing is frames, not speed. Try the cut a few frames either way around the turn. A wide shot that is held can be funnier than any close-up; leave room for the laugh.",
        sound: "Dead silence is the best comic effect there is. Words must be crisp up to the punchline and nothing may sound over it. A sound effect only when it is a joke of its own.",
        mistakes: &[
            "Vine booms, stickers and zooms telling people where to laugh",
            "Showing the reaction before the thing reacted to",
            "Explaining the joke in a caption, or in the wrong language for the people on screen",
            "Laughing at somebody who did not agree to be the joke",
        ],
        visual: "Keep the frame plain so that the odd thing is visible. Bodies in full where the comedy is physical. An effect gets one use: the second time it is a habit.",
        questions: &[
            "What does the viewer expect just before the turn, and did we give them that expectation?",
            "Is it still funny without sound effects or captions?",
            "Does anything after the punchline weaken it?",
            "Is the person on screen in on it?",
        ],
    },
    Genre {
        id: "gaming",
        title: "Gaming video",
        words: &[
            "gaming",
            "gameplay",
            "gamer",
            "video game",
            "lets play",
            "speedrun",
            "esports",
            "minecraft",
            "playthrough",
            "chơi game",
            "game",
            "tựa game",
            "stream game",
            "liên quân",
        ],
        expects: "Either to see great play or to spend time with a player. In both cases they must be able to read the situation: who, where, how close to losing.",
        structures: &[
            ("an attempt", "a goal, failed tries that each teach something, the run that does it"),
            ("a session with friends", "the talk is the story and the game its stage; pick by exchanges, not by kills"),
            ("a run by levels", "progress as chapters, with routine travelled quickly and surprises in full"),
            ("a breakdown", "one play or build taken apart, replayed as the reasons are given"),
        ],
        moments: &[
            "a plan announced, then ruined",
            "the last sliver of health",
            "the shout, and the silence that came before it",
            "teammates talking about something else entirely",
            "a glitch nobody expected",
            "the try after the player said they would stop",
        ],
        pacing: "Skip travel, menus and grinding; keep the seconds in which a decision is made. Tension needs the approach, so do not begin at the explosion.",
        sound: "Player's voice above the game, the game above music. Leave in cues that players know by ear. Mind the licence of in-game songs and of anything played on the stream.",
        mistakes: &[
            "A montage of kills with no situation, so that only the player knows why they were good",
            "Covering the map, health or chat that explains the moment",
            "Ear-splitting jokes and a meme after every sentence",
            "Making teammates look foolish by removing what led to their reply",
        ],
        visual: "The interface is information: keep it readable after cropping. The face camera goes where the game shows nothing. Zoom or arrows only when a viewer would miss the cause.",
        questions: &[
            "Would a person who has never played understand what was at risk?",
            "Is the build-up to the best moment there?",
            "Can the callouts be understood over the fight?",
            "Which five minutes would a regular viewer skip?",
        ],
    },
    Genre {
        id: "music-video",
        title: "Music video",
        words: &["music video", "music videos", "mv", "lyric video", "video ca nhạc", "video nhạc", "quay mv"],
        expects: "To hear the song better by seeing it. Fans want the artist's presence; everyone else wants a world or an idea that belongs to this track.",
        structures: &[
            ("performance", "the artist carries it; growth comes from space, light, distance and movement as the song grows"),
            ("performance and story", "two strands that comment on each other and touch at one point, usually the bridge"),
            ("a single idea", "one visual rule obeyed all through and broken once, where the song breaks"),
            ("portrait of a mood", "no plot, images chosen for texture, arranged by the song's sections"),
        ],
        moments: &[
            "a look into the lens that means the line",
            "breath and body before the first note",
            "movement that lands with the music by itself",
            "a take in which the artist forgot the camera",
            "an image strong enough for the last chorus",
        ],
        pacing: "Know the form (verse, lift, chorus, bridge) and give each its own density. Cut against the beat as well as on it: ride a phrase, leave a chorus wide, stop when it stops.",
        sound: "The master is fixed: never re-time or duck it. Lip-sync has to hold on every close shot. Sound from the scene may open or interrupt it if the artist agrees.",
        mistakes: &[
            "A cut on every beat, which turns a song into a metronome",
            "Spending the best images in the first verse",
            "Illustrating the lyrics word for word",
            "Effects taken from whatever is fashionable this month",
        ],
        visual: "The one genre where style may lead, provided it is a decision: a palette, a lens, a texture kept throughout. It should still be possible to say why each trick is there.",
        questions: &[
            "Does the last chorus look bigger, closer or stranger than the first?",
            "Is the singing in sync wherever a mouth can be seen?",
            "What is the visual idea, in a few words?",
            "Where does the picture leave the beat, and is that better?",
        ],
    },
    Genre {
        id: "vlog",
        title: "Vlog",
        words: &["vlog", "vlogs", "vlogger", "vlogging", "day in my life", "day in the life", "video diary", "nhật ký", "một ngày của"],
        expects: "Time with someone they like, told by that person. Honesty and small talk are the attraction; they return for the voice, not for the event.",
        structures: &[
            ("something to do today", "an errand or a worry stated in the morning and settled, or not, by night"),
            ("tell it afterwards", "sitting down to recount it, with the day itself shown as it is told"),
            ("loose notes", "several small episodes with one thought running through them, said late and lightly"),
        ],
        moments: &[
            "talking to the camera while busy with something else",
            "a change of mood within one shot",
            "an aside that was nearly deleted",
            "friends who treat the camera as another person",
            "what went wrong, as it goes wrong",
        ],
        pacing: "The speaker's temperament is the tempo. Trim hesitation where it is empty and keep it where it is thinking; a quiet minute earns the noisy ones.",
        sound: "A voice that can be followed in wind and traffic, at one level from room to street. Music as a change of scene, low and brief, then back to life as it sounds.",
        mistakes: &[
            "Sanding off every pause and tangent until the person has gone",
            "Fake suspense about something ordinary",
            "Jump cuts, pop-ups and sound effects copied from bigger channels",
            "Filming friends or passers-by who did not agree",
        ],
        visual: "Handheld and imperfect is the language. Fix exposure and horizon, not character. Plain text for time, place or a correction, in the vlogger's own words.",
        questions: &[
            "Would a regular viewer recognise this person in every section?",
            "What did they feel at the start and at the end of the day?",
            "Which stretch is only filler between two places?",
            "Is there anything in it they may regret having public?",
        ],
    },
    Genre {
        id: "real-estate",
        title: "Property film",
        words: &[
            "real estate",
            "property tour",
            "house tour",
            "home tour",
            "apartment",
            "condo",
            "villa",
            "airbnb",
            "bất động sản",
            "nhà đất",
            "căn hộ",
            "chung cư",
            "biệt thự",
            "bán nhà",
            "cho thuê nhà",
            "tham quan nhà",
            "homestay",
        ],
        expects: "To work out whether they could live there: how rooms connect, what the light does, how large it really is. They will visit, so the film has to be true.",
        structures: &[
            ("the walk", "in through the front door and round as a visitor would go, never jumping to a room without a way to it"),
            ("a day in the place", "morning in the kitchen, afternoon light, evening outside; use instead of inventory"),
            ("outside in", "street and neighbourhood, building, home; when the location is half the value"),
        ],
        moments: &[
            "a doorway through which the next room is seen",
            "daylight moving across a floor",
            "the view, from where one would actually sit",
            "something that shows scale: a person, a table laid",
            "details that wear or last: joints, taps, handles",
        ],
        pacing: "Walking pace. Each room long enough to turn one's head in; quicker through corridors. Regular cuts are fine here, because the plan and not the edit should be noticed.",
        sound: "Quiet itself can be a selling point: birds, a closing door, the street as loud as it is. Unobtrusive music, and a clear voice for what cannot be seen.",
        mistakes: &[
            "Super-wide lenses that make a small room look like a hall",
            "Fast ramps and spins, after which nobody could draw the floor plan",
            "Leaving out the bathroom or the busy road, which buyers notice at once",
            "Music fit for a nightclub in a family home",
        ],
        visual: "Straight verticals, balanced windows, one white balance per room. Never remove cracks, cables or neighbours by effect. Dimensions and names of rooms in small, calm type.",
        questions: &[
            "Could a viewer sketch the layout?",
            "Will the real rooms seem smaller or darker than in the film?",
            "What is this home's one quality, and is it given time?",
            "What would a buyer ask that was not shown?",
        ],
    },
    Genre {
        id: "food",
        title: "Food film",
        words: &[
            "food",
            "cooking",
            "recipe",
            "recipes",
            "restaurant",
            "chef",
            "baking",
            "street food",
            "nấu ăn",
            "món ăn",
            "ẩm thực",
            "công thức nấu",
            "đầu bếp",
            "nhà hàng",
            "quán ăn",
            "làm bánh",
            "vào bếp",
        ],
        expects: "To be made hungry and, for a recipe, to be able to cook it. Behind most dishes they also look for the person whose dish it is.",
        structures: &[
            ("raw to plate", "ingredients, changes, first bite; every step leaves the food visibly different"),
            ("the cook", "a person told through one dish: where it comes from and for whom it is made"),
            ("one dish, several tables", "the same thing at a street stall, at home and in a kitchen, compared by eating"),
        ],
        moments: &[
            "the change of state: butter foaming, dough giving way, broth clearing",
            "practised hands that do not hesitate",
            "tasting, then correcting",
            "steam, crackle, the knife on the board",
            "the first mouthful and the face that comes before words",
            "an empty bowl",
        ],
        pacing: "Compress chopping and waiting, dwell on transformation. For a recipe, each step stays until it can be copied; for appetite, stop just before the viewer has had enough.",
        sound: "Close natural sound is half the taste: sizzle, crust, pouring. Record or keep it above the music. A cook's muttered advice beats a voice-over written later.",
        mistakes: &[
            "Endless macro slow motion of sauce with nobody cooking or eating",
            "Leaving out amounts, heat or time in something called a recipe",
            "Oversaturated colour that makes meat look raw and herbs plastic",
            "Popping sounds and exclamations laid over a sizzle that was enough",
        ],
        visual: "Warm but true: white rice is white. Side or back light shows texture. Quantities appear beside the ingredient while it is in frame, in the cook's language.",
        questions: &[
            "Can one follow the dish from memory after a single viewing?",
            "At which shot does one get hungry, and does it come at the right place?",
            "Is there a person in it, not only hands?",
            "Do dishes and names respect where the food comes from?",
        ],
    },
    Genre {
        id: "event-recap",
        title: "Event recap",
        words: &[
            "event",
            "events",
            "event recap",
            "recap",
            "conference",
            "gala",
            "festival",
            "concert",
            "workshop",
            "aftermovie",
            "company party",
            "year end party",
            "sự kiện",
            "hội nghị",
            "hội thảo",
            "khai trương",
            "tất niên",
            "lễ hội",
            "lễ kỷ niệm",
        ],
        expects: "Those who came look for themselves and the feeling of the room; those who did not should wish they had; organisers need speakers, partners and scale on record.",
        structures: &[
            ("doors to lights out", "empty hall, arrival, height, last ones leaving; the room filling and emptying is the arc"),
            ("around one sentence", "a line from a talk or a guest says why it mattered, and the rest is evidence"),
            ("through one guest", "one newcomer's day, so that a large event has a face"),
        ],
        moments: &[
            "last screws and rehearsals before opening",
            "greetings between people who have not met for a year",
            "a hall reacting as one",
            "conversations at the edge of the programme",
            "the organisers when they think it is over",
        ],
        pacing: "Rise and fall with the evening. Crowd shots add up quickly, so alternate with single faces; one complete exchange does more than thirty glimpses of applause.",
        sound: "Real applause, a real line from the stage, the hum of the room. Take speech from the desk recording where there is one. Music may drive it, but let the room break through.",
        mistakes: &[
            "A chain of handshakes and lanyards under corporate ukulele",
            "Quoting a speaker so briefly that the meaning turns",
            "Half-empty rows or closed eyes in a shot chosen for its scale",
            "Sponsors' logos given more time than any person",
        ],
        visual: "Bring mixed stage light to a common, natural base and keep the event's own colours. Names and titles checked letter by letter, diacritics included.",
        questions: &[
            "Why was this gathering held, and does the film say so without a title card?",
            "Are the people who must be in it there, with correct names?",
            "Would somebody who was there recognise the mood?",
            "Is there one moment that could only have happened at this event?",
        ],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(text: &str) -> Vec<&'static str> {
        find(text).iter().map(|g| g.id).collect()
    }

    #[test]
    fn every_genre_is_complete_and_unlike_the_others() {
        let mut said = std::collections::HashSet::new();
        for g in GENRES {
            assert!(said.insert(g.id) && said.insert(g.title), "{} twice", g.id);
            assert!(genre(&g.id.to_uppercase()).is_some_and(|x| x.id == g.id));
            assert!(g.words.len() >= 5 && g.words.iter().any(|w| !w.is_ascii()), "{}: words in both languages", g.id);
            assert!((2..=4).contains(&g.structures.len()) && g.moments.len() >= 5 && g.mistakes.len() >= 3 && (3..=5).contains(&g.questions.len()), "{}", g.id);
            let texts = [g.expects, g.pacing, g.sound, g.visual].into_iter().chain(g.structures.iter().map(|s| s.1));
            for t in texts.chain(g.moments.iter().copied()).chain(g.mistakes.iter().copied()).chain(g.questions.iter().copied()) {
                assert!(!t.trim().is_empty() && t.chars().count() <= 220, "{}: {} characters: {t}", g.id, t.chars().count());
                assert!(said.insert(t), "said twice: {t}");
            }
            let mut own = std::collections::HashSet::new();
            assert!(g.words.iter().all(|w| own.insert(*w)), "{}: a word twice", g.id);
        }
        assert_eq!(GENRES.len(), 18);
    }

    #[test]
    fn a_request_finds_its_genre_in_both_languages() {
        for (text, want) in [
            ("Make a warm film of our wedding", vec!["wedding"]),
            ("làm video đám cưới của chị mình", vec!["wedding"]),
            ("lam video dam cuoi", vec!["wedding"]),
            ("phim tài liệu về làng chài", vec!["documentary"]),
            ("cắt podcast này", vec!["podcast"]),
            ("video hướng dẫn nấu ăn", vec!["talking-head", "food"]),
            ("clip du lich Da Lat", vec!["travel"]),
            ("recap of our conference", vec!["event-recap"]),
            ("a TVC for a coffee brand", vec!["commercial"]),
            ("trận đấu cầu lông hôm qua", vec!["sports"]),
            ("video bán nhà ở Thảo Điền", vec!["real-estate"]),
            ("real-estate", vec!["real-estate"]),
            ("quay MV mới", vec!["music-video"]),
            ("một ngày của mình ở Huế", vec!["vlog"]),
            ("a talking-head video", vec!["talking-head"]),
        ] {
            let mut got = ids(text);
            let mut want = want;
            got.sort_unstable();
            want.sort_unstable();
            assert_eq!(got, want, "{text}");
        }
    }

    #[test]
    fn a_mixture_gives_several_and_nothing_gives_none() {
        let trip = ids("our family trip to Đà Lạt");
        assert!(trip.contains(&"family") && trip.contains(&"travel"), "{trip:?}");
        let game = ids("highlights of my basketball game");
        assert!(game.contains(&"sports") && game.contains(&"gaming"), "{game:?}");
        // cuối is the end and cười to laugh: neither is a wedding, nor is hai (two) comedy
        for t in [
            "",
            "trim clip 12 by 4 frames",
            "giữ tiếng cười ở đoạn cuối",
            "dài hai phút",
            "make it shorter",
            "adapt the padding",
            "màu ấm hơn",
            "Shorten it",
            "\u{301}\u{0}",
        ] {
            assert!(ids(t).is_empty(), "{t:?}: {:?}", ids(t));
        }
    }

    #[test]
    fn a_genre_named_to_be_turned_down_does_not_count() {
        assert_eq!(ids("Don't make my family video look like a TikTok."), ["family"]);
        assert_eq!(ids("Video gia đình, đừng giống quảng cáo"), ["family"]);
        assert_eq!(ids("not a commercial, a documentary"), ["documentary"]);
        assert_eq!(ids("no memes please"), Vec::<&str>::new());
        assert_eq!(ids("don't forget the wedding speech"), ["wedding"]);
    }

    #[test]
    fn long_text_is_bounded() {
        assert!(find(&"đám cưới ".repeat(200_000)).iter().any(|g| g.id == "wedding"));
        assert!(find(&format!("{}wedding", "x ".repeat(3000))).is_empty(), "past what is read");
    }
}

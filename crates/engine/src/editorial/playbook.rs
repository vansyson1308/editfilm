//! `editorial.playbook`: how to think about a cut, for whoever is making it.
//!
//! The commands of this layer keep and check decisions; the playbook is about making them. It
//! holds the order of work, principles by topic with the questions to ask and the commands that
//! help, and the strategies of [`super::genres`]. It is static and the same for every project: it
//! gives an opinion on craft, never one about the footage at hand, which it has not seen.
//!
//! Seven questions ([`DECISIONS`]) belong to the moments when something is decided, and are asked
//! word for word wherever that decision is written about.

use serde_json::{Value, json};

use super::genres::{GENRES, Genre, find, genre};
use super::{only, short, spec, text_p, texts_p};
use crate::commands::{CommandSpec, bad};
use crate::{Result, Session};

const CMD: &str = "editorial.playbook";

pub(super) fn commands() -> Vec<CommandSpec> {
    vec![spec(
        CMD,
        "Editorial Playbook",
        r#"{"topic":str? (brief|footage|moments|story|emotion-and-pacing|picture|music|sound|colour|dialogue-and-language|comedy|titles-and-captions|review|revision|taste|limits),"genre":str|[str]? (an id such as "family" or "travel", or words for it; several: a mixture)} -> without params: the stages of the work with their commands, the topics, the genres and the questions to ask before each decision"#,
        playbook,
        false,
    )]
}

/// A stage of the work: name, what it is for, its commands.
type Stage = (&'static str, &'static str, &'static [&'static str]);

const STAGES: &[Stage] = &[
    (
        "UNDERSTAND",
        "what was asked, for whom, and what is really in the footage",
        &["editorial.begin", "editorial.brief", "editorial.inspect", "story.board", "editorial.annotate"],
    ),
    ("SELECT", "name the stretches that matter, say why, protect what must survive", &["editorial.moments"]),
    ("PLAN", "a premise, a few beats, and shots that each have a reason", &["editorial.plan", "editorial.music", "editorial.validate"]),
    ("ASSEMBLE", "build the plan into a sequence of its own, one undo step", &["editorial.apply"]),
    ("PREVIEW", "look at the cut, and hear it if you can", &["story.board", "file.exportMedia", "mix.check"]),
    ("CRITIQUE", "say what is wrong with it, with times and grounds", &["editorial.review", "story.rhythm", "story.cuts"]),
    ("REVISE", "change only what the findings are about", &["editorial.revise", "editorial.compare", "editorial.blindTest"]),
    (
        "VERIFY",
        "protected moments, sound, text and the brief, checked again on the result",
        &["editorial.validate", "editorial.review", "layout.check", "mix.check"],
    ),
    ("DELIVER", "a plain summary for the person, then the export they asked for", &["editorial.finish", "editorial.taste", "file.exportMedia"]),
];

const WHEN_NOT: &str = "Not for precise mechanical requests (\"trim clip 12 by 4 frames\", \"make the title red\", \"export as MP4\"): run the command itself; guide.find names it. \
Use this for requests that need judgement (\"make a warm film of our trip\", \"it drags\", \"less cheesy\").";

/// When something is decided, and what to ask first: (when, question, topic it belongs to).
const DECISIONS: &[(&str, &str, &str)] = &[
    ("before selecting a shot", "What does this shot give the viewer that another shot cannot?", "moments"),
    ("before cutting", "What changed that makes this the right moment to cut?", "picture"),
    ("before adding music", "What should the viewer feel here, and what is already present in the original sound?", "music"),
    ("before adding an effect", "What artistic or explanatory problem does this effect solve?", "picture"),
    ("before removing a pause", "What would be lost if this silence disappeared?", "dialogue-and-language"),
    ("before slow motion", "What detail becomes meaningful when time expands?", "emotion-and-pacing"),
    ("before finishing", "What will the viewer remember after the video ends?", "review"),
];

/// One topic: principles, questions and the commands that help.
struct Topic {
    id: &'static str,
    title: &'static str,
    principles: &'static [&'static str],
    ask: &'static [&'static str],
    /// (command, example params, what it is for here).
    commands: &'static [(&'static str, &'static str, &'static str)],
}

const TOPICS: &[Topic] = &[
    Topic {
        id: "brief",
        title: "What was asked",
        principles: &[
            "Keep the person's own words. Your reading of them goes beside the words, marked as inferred, never in their place.",
            "Purpose and audience decide more than genre: the same wedding footage makes a different film for the couple, for the grandparents and for a venue's page.",
            "Ask only what would change the film and cannot be found in the footage: who it is for, what must be in it, what must not. One round of two or three questions, then begin.",
            "When no answer comes, take the choice that is easiest to undo, write it down as an assumption and say so at the end.",
            "\"Don't\" is as binding as \"do\". A direction holds for all later versions until the person takes it back.",
        ],
        ask: &[
            "Who will watch this, where, and what do they already know?",
            "What would make the person disappointed even if the cut were well made?",
            "Which parts of my reading did they actually say?",
        ],
        commands: &[
            ("editorial.begin", r#"{"request":"…the person's words…"}"#, "keep the request and start the notebook"),
            ("editorial.brief", r#"{"direction":"…what they said since…"}"#, "add or correct what is known, and read later directions into rules"),
        ],
    },
    Topic {
        id: "footage",
        title: "Knowing the footage",
        principles: &[
            "Go through everything once before choosing anything: the best moment is often in the clip with the dullest name.",
            "Write what is there before what it means: \"she looks at the door, then sits\" is evidence, \"she is lonely\" is an interpretation.",
            "Say how you know: frames, transcript, measurement, or the person told you. A board of stills shows neither movement nor sound.",
            "Look more closely where something may happen: before and after speech, where movement stops, at the start and end of a take, when the camera should have been off.",
            "Technical faults are facts to weigh. Out of focus and irreplaceable beats sharp and empty.",
        ],
        ask: &[
            "What have I not looked at yet?",
            "Which note rests on a guess from a single frame?",
            "What do the sound and the words tell that the frames do not?",
        ],
        commands: &[
            ("editorial.inspect", "{}", "an overview of all footage"),
            ("story.board", r#"{"path":"board.png","item":3,"count":24}"#, "frames spread over one clip"),
            ("story.board", r#"{"path":"close.png","item":3,"fps":4,"fromSeconds":12,"toSeconds":18}"#, "a dense look at one stretch, to follow an action"),
            ("transcript.generate", r#"{"items":[3],"language":"auto"}"#, "what is said, with times"),
            ("audio.speechSegments", r#"{"item":3}"#, "where somebody speaks"),
            ("editorial.annotate", r#"{"observations":[]}"#, "write down what is there"),
        ],
    },
    Topic {
        id: "moments",
        title: "Choosing moments",
        principles: &[
            "Choose for meaning first, then for performance, then for picture quality.",
            "A moment has a before and an after. Mark enough of both for it to be understood: the breath in, and the look that follows.",
            "Protect what must survive, and say whether its picture, its sound or both. A laugh cut from its cause is only noise.",
            "Of several shots that say the same, keep the one that says it best and group the others as alternatives instead of using them all.",
            "Reject openly, with a reason: it saves the next round from finding the same shot again.",
        ],
        ask: &[
            "If only five moments could stay, which would they be?",
            "Who is represented by these choices, and who is not?",
            "What is the plainest moment that would be missed most?",
        ],
        commands: &[
            ("editorial.moments", r#"{"add":[]}"#, "name moments, their standing and protection"),
            ("story.highlights", r#"{"item":3,"wait":true}"#, "stretches with strong movement or sound: candidates, not a choice"),
            ("story.blinkPoints", r#"{"item":3,"fromSeconds":10,"toSeconds":40}"#, "where a phrase or a movement completes"),
        ],
    },
    Topic {
        id: "story",
        title: "Story and structure",
        principles: &[
            "State the premise in one sentence with a person and a change in it. \"Our trip\" is a subject; \"Grandpa sees the sea again\" is a premise.",
            "Join beats by \"therefore\" or \"but\". Where only \"and then\" fits, something is missing or can go.",
            "The opening promises a kind of film and raises a question; the ending answers that question, not a different one.",
            "Not every film needs a conflict. Attention, arrival, repetition with a difference or a day passing can hold a small film together.",
            "Order is a choice. Keep to chronology when people will check it (rites, matches, evidence); leave it when a later moment explains an earlier one.",
            "Claim only what the footage shows. Order and juxtaposition can lie as well as words can.",
        ],
        ask: &[
            "What is different at the end from the beginning?",
            "Which beat could be removed without anybody noticing?",
            "What does the viewer want to know at each point?",
        ],
        commands: &[
            ("editorial.plan", r#"{"set":{}}"#, "premise, beats and shots with their reasons"),
            ("editorial.validate", "{}", "check the plan against the brief and what is protected"),
            ("editorial.playbook", r#"{"genre":["family","travel"]}"#, "structures that suit the genre"),
        ],
    },
    Topic {
        id: "emotion-and-pacing",
        title: "Emotion and pacing",
        principles: &[
            "Feeling comes from context and contrast: a quiet shot is quiet because of what surrounds it.",
            "Decide how each beat should feel before deciding how long its shots are. Duration follows from what the viewer still has to discover.",
            "Fast is not the same as energetic, nor slow as moving. Energy is something at stake; tenderness is being given time to notice.",
            "After a peak leave a rest. A film that is all peak has none.",
            "Slow motion makes a promise that there is something to see. Spend it once or twice and keep protected moments at their own speed.",
            "A cut rate is a measurement of cuts. It can point to a stretch worth looking at; it cannot say what the stretch feels like.",
        ],
        ask: &[
            "Where would a first-time viewer's attention leave, and why there?",
            "Which is the strongest moment, and does the cut before it prepare or compete?",
            "What is this beat supposed to feel like, in one word?",
        ],
        commands: &[
            ("story.rhythm", r#"{"window":10}"#, "cut rate and shot lengths through the film"),
            ("clip.speedRamp", r#"{"clip":12,"from":100,"to":50,"ripple":true}"#, "ease into slow motion, once the question has an answer"),
            ("clip.speedDuration", r#"{"clips":[12],"speed":50,"ripple":true}"#, "a constant slow speed"),
        ],
    },
    Topic {
        id: "picture",
        title: "Picture and cutting",
        principles: &[
            "Cut on a change: a thought completed, a look that asks for its object, an action that begins or ends, new information. Staying is a decision, too.",
            "Weigh the feeling first, then the story, then rhythm; matching eye position, direction and continuity come after those.",
            "Show the reaction, and show it after its cause, unless withholding the cause is the point.",
            "A straight cut is the default. A dissolve says time or memory, a fade says an end; a decorative transition says nothing.",
            "An L or J cut lets a voice or a place lead the eye across and hides less than a dissolve does.",
            "A cutaway should add something. One that only covers a join is a debt: note it, and look for a better one.",
        ],
        ask: &[
            "Could this join be better two frames earlier or later?",
            "Does the viewer know where they are, and who is looking at whom?",
            "Which shot stays only because it was difficult to get?",
        ],
        commands: &[
            ("story.cuts", r#"{"fromSeconds":0,"toSeconds":60}"#, "what changes in picture and sound at each cut"),
            ("story.splitEdit", r#"{"kind":"J","frames":12,"seconds":34.5}"#, "let the sound of the next shot come first"),
            ("timeline.trim", r#"{"clip":12,"edge":"out","mode":"ripple","deltaFrames":-3}"#, "move one edge by frames"),
            ("sequence.applyVideoTransition", r#"{"clip":12,"effect":"cross_dissolve","frames":12,"edge":"in"}"#, "a dissolve where time passes"),
        ],
    },
    Topic {
        id: "music",
        title: "Music",
        principles: &[
            "Listen first to what is there. A room with laughter or rain in it may need nothing, and music would only stand in front of it.",
            "Choose music for the attitude it takes: beside the people, amused, distant. Matching \"sad\" with sad doubles what is already seen.",
            "Decide where it enters, changes and stops, each with a reason. An exit onto real sound is often the strongest thing music does.",
            "Cut some pictures with the beat and let others ride over it. Shots on every beat make the edit, not the moment, the thing one notices.",
            "Under speech, thin it out or end it; ducking is a repair. Protected sound is never put under music.",
            "Use only music whose licence allows this use, and name what is used. If there is none, say so instead of leaving a silent gap unexplained.",
        ],
        ask: &[
            "If the music were taken away, what would be missing, and what would come back?",
            "Where does the film deserve silence?",
            "Would the person choose this kind of music, or would I?",
        ],
        commands: &[
            ("editorial.music", r#"{"item":7}"#, "its pulse and sections, and where it can be entered or left"),
            ("assets.search", r#"{"kind":"music","mood":"calm"}"#, "music in the installed packs, with licences"),
            ("assets.place", r#"{"asset":"pack/item","seconds":14,"duration":{"seconds":32},"duck":true}"#, "place it, ducked under speech"),
            ("essentialSound.generateDucking", r#"{"clips":[21],"by":"speech","depthDb":12}"#, "dip music that is already there"),
        ],
    },
    Topic {
        id: "sound",
        title: "Original sound",
        principles: &[
            "Order of importance: words that must be understood, sounds that tell the story, the air of the place, music.",
            "Sound tells where we are before the picture does, and holds a scene together over several cuts. Let ambience run under them.",
            "Laughter, a chair, a sea, a door: leave them in unless they harm. They are what makes footage a memory of this day.",
            "Reduce noise only as far as understanding needs. A voice with some wind is better than one that gargles.",
            "Keep an even level from scene to scene, with room for loud things to be loud.",
            "Every join in sound needs a short fade or a shared room tone, otherwise the cut is heard before it is seen.",
        ],
        ask: &[
            "What is heard here that is not music, and should it be louder?",
            "Would I know the place with my eyes closed?",
            "Is any word lost at a join or under another sound?",
        ],
        commands: &[
            ("mix.check", "{}", "levels, and speech against music"),
            ("essentialSound.setType", r#"{"clips":[11],"type":"dialogue"}"#, "say what each clip is"),
            ("essentialSound.autoMatch", r#"{"clips":[11,12]}"#, "bring clips of one type to one loudness"),
            ("sequence.applyAudioTransition", r#"{"clip":12,"effect":"constant_power","frames":4,"edge":"in"}"#, "soften a join"),
        ],
    },
    Topic {
        id: "colour",
        title: "Colour",
        principles: &[
            "Correct before styling: exposure, white balance, then shots of one scene to each other. Many films need nothing after that.",
            "Skin decides. If faces look ill the look is wrong, whatever it does for the sky.",
            "Follow the light that was there. A blue evening and a yellow kitchen are information; one tint over all removes time and place.",
            "\"Warmer\" may mean the colour or the people. Look at which one the sentence is about, and ask when it cannot be told.",
            "A look for the whole film goes on one adjustment layer and is kept weak enough to be forgotten.",
        ],
        ask: &[
            "Do neighbouring shots of one place look like the same hour?",
            "Would the people there say it looked like that?",
            "Does the look help the story, or only date the film?",
        ],
        commands: &[
            ("lumetri.applyMatch", r#"{"clip":12,"referenceFrame":240}"#, "match a shot to a reference frame"),
            ("file.newAdjustmentLayer", r#"{"seconds":60}"#, "one place for an overall look"),
            ("edit.pasteAttributes", r#"{"clips":[13,14],"effects":true,"motion":false,"volume":false}"#, "the same correction on the shots of one scene"),
            ("lumetri.presets", "{}", "the looks there are"),
        ],
    },
    Topic {
        id: "dialogue-and-language",
        title: "Speech and language",
        principles: &[
            "Edit for what the person means. Never join words into something they did not say, and check a shortened answer against the whole one.",
            "Take out repetition, not hesitation as such: a pause may be thinking, grief, politeness or the timing of a joke.",
            "Leave breaths. Speech without them is tiring to hear, even when nobody can say why.",
            "Keep the language of the footage. Vietnamese speech gets Vietnamese captions and titles with all their diacritics; translate only when the viewers need it or the person asks.",
            "Diacritics change the word (cưới, cười, cuối). Check names, places and forms of address (anh, chị, cô, bác) with the person when they are uncertain.",
            "Regional speech is part of someone's voice: do not correct it into another accent in the captions.",
            "A transcript is a machine's guess. Verify quotations, names and numbers against the sound before they are shown or relied upon.",
        ],
        ask: &[
            "Does the sentence still mean what it meant in full?",
            "Which pause here is thinking and which is only waiting?",
            "Would the speaker recognise their own way of talking?",
        ],
        commands: &[
            ("sequence.transcribe", r#"{"language":"vi"}"#, "the speech of the cut, in its own language"),
            ("transcript.search", r#"{"query":"biển"}"#, "find where something is said"),
            ("transcript.removePauses", r#"{"minSeconds":1.5,"keepSeconds":0.5}"#, "shorten long gaps, once you know they are empty"),
            ("transcript.removeFillers", "{}", "remove filler words; review the result for lost rhythm"),
        ],
    },
    Topic {
        id: "comedy",
        title: "Comedy",
        principles: &[
            "The laugh comes from timing, a reaction and silence. Find those in the footage before looking for anything to add.",
            "Expectation first: the viewer needs to know what should happen in order to enjoy what does.",
            "Show the cause, wait, then show the face. Cutting to the reaction early gives the joke away.",
            "End on the laugh or just before it. Whatever explains it afterwards takes it back.",
            "No automatic English meme captions on Vietnamese footage, nor stickers to mark the funny place. When words are needed, use the humour and language of the people in it.",
            "Laugh with the person. If the joke depends on somebody's embarrassment, the brief or that person has to allow it.",
        ],
        ask: &["Does it work with everything I added switched off?", "How long can the look be held before it stops being funny?", "Who is the joke on?"],
        commands: &[
            ("story.blinkPoints", r#"{"clip":12,"minPause":0.2}"#, "the ends of phrases and movements, where timing is decided"),
            ("timeline.roll", r#"{"left":12,"right":13,"deltaFrames":4}"#, "hold the reaction back a few frames"),
            ("clip.insertFrameHoldSegment", r#"{"clip":12,"seconds":1}"#, "a held frame, when stopping is the joke"),
        ],
    },
    Topic {
        id: "titles-and-captions",
        title: "Titles and captions",
        principles: &[
            "Write on screen only what is neither seen nor heard: a name, a place, a year, a line of speech that cannot be made out.",
            "Captions serve understanding. Break them at phrases, two lines at most, long enough to be read aloud, clear of faces.",
            "Say it in the language of the film, with every diacritic. Check that the font draws ế, ỗ and ự properly.",
            "One typeface, one size for each kind of text. The person's own words or handwriting beat a slogan.",
            "Word-by-word bouncing captions suit few films, and no quiet one. Use them when they were asked for.",
        ],
        ask: &[
            "What would be unclear without this text?",
            "Is every name spelled as its owner spells it?",
            "Can it be read once, calmly, on the screen it is meant for?",
        ],
        commands: &[
            (
                "graphics.template.apply",
                r#"{"template":"builtin:title-centered","values":{"title":"Đà Lạt, tháng Chạp"},"time":0,"track":"auto"}"#,
                "a plain title",
            ),
            ("transcript.createCaptions", r#"{"maxChars":32,"lines":2}"#, "captions from the transcript"),
            ("captions.list", r#"{"track":"C1"}"#, "read them through and correct them"),
            ("captions.setStyle", r#"{"track":"C1","size":54,"outline":3}"#, "their look"),
            ("layout.check", "{}", "overlaps and safe areas"),
        ],
    },
    Topic {
        id: "review",
        title: "Reviewing a cut",
        principles: &[
            "Come to it as a stranger: first what it felt like and where attention went, only then why, and last how to mend it.",
            "Look from several seats: the person who asked, a viewer who knows nobody, whoever is on screen, the sound alone, the picture alone.",
            "A finding has a time, what is wrong, why it matters for this brief and how it is known. \"Could be tighter\" is not one.",
            "Say also what works, so that the next version does not lose it.",
            "Measurements raise questions. Go and look at the place before you call it a fault.",
            "Check the promises: protected moments whole, directions kept, every claim covered, names right.",
        ],
        ask: &["Where did I stop believing it?", "What is the weakest ten seconds?", "Does the ending land, or does the film merely stop?"],
        commands: &[
            ("editorial.review", r#"{"version":"v1"}"#, "what can be measured, and the questions that cannot"),
            ("story.board", r#"{"path":"cut.png"}"#, "one frame for each shot of the cut"),
            ("mix.check", "{}", "the sound"),
            ("file.exportMedia", r#"{"path":"review.mp4","draft":true,"wait":true}"#, "a copy for somebody who can watch and listen"),
        ],
    },
    Topic {
        id: "revision",
        title: "Revising",
        principles: &[
            "One hypothesis for each round: \"the ending rushes, so the last shot gets its silence back\". Then see whether that became true.",
            "Change what the finding is about and leave the rest. Decisions nobody questioned, and edits made by hand, stay.",
            "Mend the cause. A dull middle is often a missing question at the beginning, not a lack of cuts.",
            "Keep the old version and compare. Newer is not better, and going back is a respectable result.",
            "When two rounds have not settled it, stop and show the person both, saying in a sentence how they differ.",
        ],
        ask: &[
            "What do I expect to be better, and what might this break?",
            "Is this a problem of this cut, of the plan, or of the brief?",
            "Has the person asked for this, or have I grown tired of it?",
        ],
        commands: &[
            ("editorial.revise", r#"{"version":"v1","hypothesis":"…","patch":[]}"#, "change the plan and build the next version"),
            ("editorial.compare", "{}", "what differs between versions"),
            (
                "editorial.blindTest",
                r#"{"make":{"films":[{"name":"trip","a":"cut-1.mp4","b":"cut-2.mp4"}],"folder":"blind"}}"#,
                "judge two versions without knowing which is newer",
            ),
            ("edit.undo", "{}", "take the last step back"),
        ],
    },
    Topic {
        id: "taste",
        title: "The person's taste",
        principles: &[
            "Their films, their yes and their no are better evidence of taste than any genre. Write down what they accepted, rejected and changed themselves.",
            "One reaction is about one cut. Call it a preference when it has come up again or they have said it in general.",
            "\"Less cheesy\", \"đời thường\", \"đừng làm màu\" ask for restraint in everything at once: effects, titles, music and emphasis.",
            "What is in fashion is not a default. Beat cuts, zooms and pop-up captions need a reason like anything else.",
            "Offer one choice they did not ask for if it is good, name it, and make it easy to refuse.",
        ],
        ask: &["Is this what they like, or what I usually do?", "What did they change by hand last time?", "Which of their words am I stretching?"],
        commands: &[
            ("editorial.taste", "{}", "what is known of their preferences, and from where"),
            ("editorial.brief", "{}", "the directions in force for this film"),
        ],
    },
    Topic {
        id: "limits",
        title: "What may not be claimed",
        principles: &[
            "Never say you watched or listened if you saw only frames, a transcript or measurements. Say what you had: \"from 24 stills and the transcript\".",
            "Numbers are proxies, not emotions. A loudness curve is not excitement and a cut rate is not tension.",
            "The loudest moment is not the best one. The shot with the most detected faces is not the most important one.",
            "Do not name a person, a feeling or a relationship as a fact because a frame suggests it. Ask, or mark it as a guess.",
            "Do not invent events, quotations, dates or places to complete a story. If a beat has no footage, leave it open and say so.",
            "Say what was not checked and what stays uncertain, also when nobody asks.",
            "\"Finished\" means that it meets the brief as far as could be checked. Whether it is moving is for the people it was made for.",
        ],
        ask: &[
            "Which sentence in my report could I not defend with a note?",
            "What would the person assume that I did, but I did not?",
            "What should they look or listen to themselves before sharing it?",
        ],
        commands: &[
            ("editorial.status", "{}", "what was looked at, what is open, what comes next"),
            ("editorial.finish", r#"{"version":"v1"}"#, "a summary with what remains uncertain"),
        ],
    },
];

fn commands_json(list: &[(&str, &str, &str)]) -> Vec<Value> {
    list.iter()
        .map(|(c, p, why)| {
            let mut v = json!({"command": c, "why": why});
            if !p.is_empty() {
                v["params"] = serde_json::from_str(p).unwrap_or_else(|_| json!(p));
            }
            v
        })
        .collect()
}

fn topic_json(t: &Topic) -> Value {
    let decide: Vec<Value> = DECISIONS.iter().filter(|d| d.2 == t.id).map(|d| json!({"when": d.0, "question": d.1})).collect();
    let mut v = json!({"topic": t.id, "title": t.title, "principles": t.principles, "ask": t.ask, "commands": commands_json(t.commands)});
    if !decide.is_empty() {
        v["decide"] = json!(decide);
    }
    v
}

fn genre_json(g: &Genre) -> Value {
    json!({
        "genre": g.id,
        "title": g.title,
        "expects": g.expects,
        "structures": g.structures.iter().map(|(name, how)| json!({"name": name, "how": how})).collect::<Vec<_>>(),
        "moments": g.moments,
        "pacing": g.pacing,
        "sound": g.sound,
        "mistakes": g.mistakes,
        "visual": g.visual,
        "reviewQuestions": g.questions,
    })
}

fn index() -> Value {
    json!({
        "stages": STAGES.iter().map(|(name, what, commands)| json!({"stage": name, "for": what, "commands": commands})).collect::<Vec<_>>(),
        "decide": DECISIONS.iter().map(|d| json!({"when": d.0, "question": d.1, "topic": d.2})).collect::<Vec<_>>(),
        "topics": TOPICS.iter().map(|t| json!({"topic": t.id, "title": t.title})).collect::<Vec<_>>(),
        "genres": GENRES.iter().map(|g| g.id).collect::<Vec<_>>(),
        "whenNot": WHEN_NOT,
        "use": "editorial.playbook {\"topic\": \"music\"} for one topic, {\"genre\": [\"family\", \"travel\"]} for the strategy of a genre or a mixture; editorial.status says where this project stands",
    })
}

fn ids<'a>(all: impl Iterator<Item = &'a str>) -> String {
    all.collect::<Vec<_>>().join(", ")
}

/// The genres `named`: by id, or by the words for them.
fn genres_p(named: &[String]) -> Result<Vec<&'static Genre>> {
    let mut out: Vec<&'static Genre> = Vec::new();
    for n in named {
        let hits = genre(n).map_or_else(|| find(n), |g| vec![g]);
        if hits.is_empty() {
            return Err(bad(
                CMD,
                format!("no genre `{}`; there are {}. A film that fits none needs none: topic \"story\" helps", short(n, 40), ids(GENRES.iter().map(|g| g.id))),
            ));
        }
        for g in hits {
            if !out.iter().any(|x| x.id == g.id) {
                out.push(g);
            }
        }
    }
    Ok(out)
}

fn playbook(_: &mut Session, p: &Value) -> Result<Value> {
    only(p, &["topic", "genre"], CMD)?;
    let topic = text_p(p, "topic", 60, CMD)?.filter(|t| !t.is_empty());
    let named = texts_p(p, "genre", CMD)?.filter(|g| !g.is_empty());
    if topic.is_none() && named.is_none() {
        return Ok(index());
    }
    let mut out = match topic {
        None => json!({}),
        Some(t) => {
            let found = TOPICS.iter().find(|x| x.id.eq_ignore_ascii_case(&t));
            topic_json(found.ok_or_else(|| bad(CMD, format!("no topic `{}`; there are {}", short(&t, 40), ids(TOPICS.iter().map(|x| x.id)))))?)
        }
    };
    if let Some(named) = named {
        let genres = genres_p(&named)?;
        out["genres"] = json!(genres.iter().copied().map(genre_json).collect::<Vec<_>>());
        if genres.len() > 1 {
            out["mixture"] = json!(format!(
                "{} together: let one lead. Its audience, structure and pace are the film's; the others lend moments, sound and manner. The one that leads is the one the person would name first if asked \
                 what they made; where two disagree (order, sound, effects), follow it, or the brief when that says otherwise.",
                ids(genres.iter().map(|g| g.id))
            ));
        }
    }
    Ok(out)
}

/// The playbook in one page of Markdown: the order of work, the seven questions, the limits and
/// what else can be asked for. For clients that read a resource instead of running a command.
pub fn guide_text() -> String {
    let mut s = String::from("# Editing with judgement\n\n");
    s.push_str(WHEN_NOT);
    s.push_str("\n\nFilmagic measures, keeps, checks and builds. You look, interpret, choose and criticise. `editorial.status` says at any time where the work stands and what comes next.\n\n## The work\n\n");
    for (n, (name, what, commands)) in STAGES.iter().enumerate() {
        let list = commands.iter().map(|c| format!("`{c}`")).collect::<Vec<_>>().join(", ");
        s.push_str(&format!("{}. **{name}**: {what}. {list}\n", n + 1));
    }
    s.push_str("\nCriticise and revise a few times at most, then show the person.\n\n## Ask before deciding\n\n");
    for (when, question, _) in DECISIONS {
        s.push_str(&format!("- {when}: *{question}*\n"));
    }
    s.push_str("\n## Limits\n\n");
    for t in TOPICS.iter().filter(|t| t.id == "limits") {
        for p in t.principles {
            s.push_str(&format!("- {p}\n"));
        }
    }
    s.push_str(
        "\n## Language\n\nKeep the footage's own language, with its diacritics. No automatic English meme captions on Vietnamese footage; comedy comes from timing, reaction and silence, not from stickers.\n",
    );
    s.push_str(&format!(
        "\n## More\n\n`editorial.playbook {{\"topic\": \"…\"}}`: {}.\n\n`editorial.playbook {{\"genre\": \"…\"}}` (or a list, for a mixture): {}.\n",
        ids(TOPICS.iter().map(|t| t.id)),
        ids(GENRES.iter().map(|g| g.id))
    ));
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    const EDITORIAL: &[&str] = &[
        "begin",
        "brief",
        "inspect",
        "annotate",
        "moments",
        "plan",
        "validate",
        "apply",
        "review",
        "revise",
        "compare",
        "status",
        "finish",
        "music",
        "taste",
        "blindTest",
        "playbook",
    ];

    fn run(p: Value) -> Result<Value> {
        playbook(&mut Session::default(), &p)
    }

    /// Of the editorial layer (some are written alongside this), or in the registry.
    fn known(id: &str) -> bool {
        id.strip_prefix("editorial.").map_or_else(|| crate::commands::find(id).is_some(), |n| EDITORIAL.contains(&n))
    }

    #[test]
    fn every_command_named_exists_and_takes_the_example() {
        for (_, _, commands) in STAGES {
            assert!(commands.iter().all(|c| known(c)), "{commands:?}");
        }
        for t in TOPICS {
            for (c, p, why) in t.commands {
                assert!(known(c) && !why.is_empty(), "{}: {c}", t.id);
                let Some(spec) = crate::commands::find(c).filter(|_| !c.starts_with("editorial.") || *c == CMD) else { continue };
                let v: Value = serde_json::from_str(p).unwrap_or_else(|e| panic!("{c}: {p}: {e}"));
                for k in v.as_object().unwrap().keys() {
                    assert!(spec.params.contains(&format!("\"{k}\"")), "{c} takes no `{k}`: {}", spec.params);
                }
            }
        }
        assert!(crate::commands::find("guide.find").is_some());
    }

    #[test]
    fn the_index_leads_to_everything_and_is_compact() {
        let v = run(json!({})).unwrap();
        assert_eq!(run(Value::Null).unwrap(), v);
        assert_eq!(v["stages"].as_array().unwrap().len(), 9);
        assert!(v.to_string().len() < 6000, "{}", v.to_string().len());
        for t in v["topics"].as_array().unwrap() {
            assert_eq!(run(json!({"topic": t["topic"]})).unwrap()["topic"], t["topic"]);
        }
        for g in v["genres"].as_array().unwrap() {
            assert_eq!(run(json!({"genre": g})).unwrap()["genres"][0]["genre"], *g);
        }
        let doc = commands().remove(0).params;
        assert!(TOPICS.iter().all(|t| doc.contains(t.id)), "the parameter doc lists every topic");
    }

    #[test]
    fn the_seven_questions_are_where_they_are_asked() {
        assert_eq!(DECISIONS.len(), 7);
        for (when, question, topic) in DECISIONS {
            let v = run(json!({"topic": topic})).unwrap();
            assert!(v["decide"].as_array().unwrap().iter().any(|d| d["when"] == *when && d["question"] == *question), "{topic}: {v}");
            assert!(guide_text().contains(question));
        }
    }

    #[test]
    fn topics_are_complete_and_say_nothing_twice() {
        let mut said = std::collections::HashSet::new();
        for t in TOPICS {
            assert!(said.insert(t.id) && t.principles.len() >= 5 && t.ask.len() >= 3 && !t.commands.is_empty(), "{}", t.id);
            assert!(
                t.principles.iter().chain(t.ask).all(|p| said.insert(p) && p.chars().count() <= 220),
                "{}: {:?}",
                t.id,
                t.principles.iter().find(|p| p.chars().count() > 220)
            );
        }
        assert_eq!(TOPICS.len(), 16);
    }

    #[test]
    fn a_mixture_gives_each_and_says_how_to_choose() {
        let v = run(json!({"genre": ["family", "travel", "family"]})).unwrap();
        assert_eq!(v["genres"].as_array().unwrap().len(), 2);
        assert!(v["mixture"].as_str().unwrap().contains("family, travel"));
        assert!(run(json!({"genre": "wedding"})).unwrap()["mixture"].is_null());
        assert_eq!(run(json!({"genre": "đám cưới"})).unwrap()["genres"][0]["genre"], "wedding");
        let both = run(json!({"topic": "music", "genre": "sports"})).unwrap();
        assert!(both["topic"] == "music" && both["genres"][0]["genre"] == "sports");
    }

    #[test]
    fn hostile_params_are_errors() {
        for p in [
            json!([]),
            json!("music"),
            json!(3),
            json!({"topics": "music"}),
            json!({"topic": 3}),
            json!({"topic": "nothing"}),
            json!({"topic": "x".repeat(1_000_000)}),
            json!({"topic": "mu\u{0}sic"}),
            json!({"genre": "western"}),
            json!({"genre": {"a": 1}}),
            json!({"genre": [null]}),
            json!({"genre": "\u{301}\u{31B}"}),
            json!({"genre": vec!["family"; 201]}),
            json!({"genre": "đ".repeat(1_000_000)}),
        ] {
            let e = run(p.clone()).map(|v| v.to_string()).unwrap_err().to_string();
            assert!(e.len() < 1000, "{e}");
        }
        for p in [json!({"topic": null, "genre": null}), json!({"topic": " ", "genre": []}), json!({"genre": ""})] {
            assert!(run(p).unwrap()["stages"].is_array());
        }
    }

    #[test]
    fn the_guide_fits_a_page() {
        let g = guide_text();
        assert!(g.len() < 6000, "{} bytes", g.len());
        assert!(g.contains("Never say you watched or listened") && g.contains("UNDERSTAND") && g.contains("limits"));
    }
}

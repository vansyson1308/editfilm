# Editing with intention: the editorial commands

Filmagic can measure footage and make every edit exactly. Neither says what a film should be. The `editorial.*` commands hold what
lies between: what somebody asked for, what is known about the footage and how, what the film is, why each cut is where it is, and
what was wrong with the last version.

This page is for agents (and their authors) that get requests such as *"make something nice out of our trip"* or *"less cheesy"*.
A precise request (*"trim clip 12 by 4 frames"*) needs none of it: run the command it names.

## Who does what

| | Filmagic | The agent or person |
|---|---|---|
| Observation | lays out frames, measures sound and motion, reads transcripts | looks, listens (if it can), writes down what is there |
| Interpretation | keeps it apart from facts, asks how it is known | says what a moment may mean |
| Intention | keeps the person's words and the rules in them | finds the premise |
| Decision | validates each one against the brief, the protected moments and the footage | chooses, with a reason |
| Execution | builds the plan with the ordinary commands, as one undo step | |
| Verification | measures the cut, says what was not checked | watches and criticises |
| Revision | changes only what the patch names | decides what should get better |

Filmagic has no opinion about a film and calls no model. There is no score: a number for how moving a film is would be made up.

## The way through

Every reply carries `stage` and `next` (commands with example parameters and why), so an agent that knows only `editorial.begin`
gets to the end. `editorial.status` gives the same at any time, also in another session: the notebook is saved in the project.

| Stage | Commands |
|---|---|
| understand | `editorial.begin`, `editorial.inspect`, `story.board` (over MCP: the `story_board` tool), `editorial.annotate` |
| select | `editorial.moments` |
| plan | `editorial.plan`, `editorial.music`, `editorial.validate` |
| assemble | `editorial.apply` |
| critique | `story.board`, `file.exportMedia {"draft":true}`, `editorial.review` |
| revise | `editorial.revise`, `editorial.compare` |
| verify, deliver | `editorial.finish`, `file.exportMedia` |

Beside the way: `editorial.playbook` (the craft, by topic and genre; over MCP also the resource `filmagic://editorial`),
`editorial.brief` (add or correct what is known about the wish), `editorial.taste` (what this person likes),
`editorial.reference` (the measurable habits of a finished film), `editorial.blindTest` (let people compare two ways of working).
`command_list {"filter":"editorial"}` gives every parameter.

## An example, from the request to the file

> *Can you make something nice out of these? It's Minh learning to ride. Not too much, keep it real.*

```json
{"id":"editorial.begin","params":{"request":"Can you make something nice out of these? It's Minh learning to ride. Not too much, keep it real.",
  "inferred":{"audience":"family"},"inferredRules":{"music":"restrained","effects":"none"},"genres":["family"]}}
{"id":"file.import","params":{"paths":["ride.mov","garden.mov","guitar.wav"]}}
{"id":"editorial.inspect","params":{}}
```

`editorial.inspect {}` lists the footage without reading it. With an `item` it measures sound level, speech, movement and light
along it and answers `lookAt`, the few places where something changes; with a range as well, more finely. Long footage is measured
as a job, kept in memory by what the file is, so only a changed file is measured again. These are places to look, not findings.

Look (`story_board` with `item`, then closer with `from_seconds`, `to_seconds`, `fps`), and write down what is there:

```json
{"id":"editorial.annotate","params":{"observations":[
  {"item":2,"fromSeconds":9.0,"toSeconds":11.5,"text":"he sits on the ground and his shoulders shake","claim":"observed","basis":"frames"},
  {"item":2,"fromSeconds":9.0,"toSeconds":11.5,"text":"probably laughing","claim":"interpretation","basis":"reasoned","confidence":0.6}]}}
{"id":"editorial.moments","params":{"add":[
  {"title":"the laugh","item":2,"fromSeconds":8.0,"toSeconds":11.8,"standing":"essential","meaning":"it went well",
   "protect":{"picture":true,"sound":true,"reason":"what they will want to hear again"}}]}}
```

The plan is the film as decisions. Shots play in order; everything else hangs on a shot, so it follows when the shot moves:

```json
{"id":"editorial.plan","params":{"set":{
  "premise":"Somebody lets go, and it works",
  "ending":{"kind":"fade","frames":20,"reason":"the afternoon is over"},
  "beats":[{"id":"held","purpose":"he is held","feeling":"safe"},{"id":"free","purpose":"he is not held any more","feeling":"joy"}],
  "shots":[
    {"id":"hold","beat":"held","item":2,"fromSeconds":1.6,"toSeconds":4.2,"reason":"a hand and a voice"},
    {"id":"laugh","beat":"free","moment":"m1","reason":"all of it, from the breath before",
     "cut":{"kind":"J","frames":8,"reason":"we hear it coming"}}],
  "cues":[{"id":"guitar","role":"music","item":4,"from":{"shot":"hold"},"to":{"shot":"laugh","edge":"end"},"gainDb":-14,
           "reason":"a thread","licence":"recorded by the family"}],
  "titles":[{"id":"name","text":"Minh tập xe","at":{"shot":"hold","offsetSeconds":0.2},"seconds":2,"reason":"whose day it is"}]}}}
{"id":"editorial.apply","params":{"name":"Minh, first cut"}}
```

Look at the cut, say what is wrong with it, and change only that:

```json
{"id":"editorial.review","params":{}}
{"id":"editorial.review","params":{"findings":[{"seat":"sound","text":"the laugh is one more thing in the music","basis":"reasoned","decisions":["guitar"]}],
  "strengths":["the laugh is whole, with the breath before it"]}}
{"id":"editorial.revise","params":{"hypothesis":"when the music stops, the laugh is the loudest thing in the film","settles":["f5"],
  "patch":[{"op":"change","id":"guitar","to":{"shot":"hold","edge":"end"}}]}}
{"id":"editorial.compare","params":{}}
{"id":"editorial.finish","params":{}}
{"id":"file.exportMedia","params":{"path":"minh.mp4"}}
```

`editorial.finish` answers a `summary` for the person (what it is about, what was kept whole, what the music is for, what was left
out) and `notChecked`. Tell them both, in a few plain sentences, and ask what feels wrong to them.

## Notes: facts, observations, interpretations

- A note names a stretch of source media (seconds of the file, so it holds whatever the timeline does), a `claim` (`fact`,
  `observed`, `interpretation`) and a `basis` (`frames`, `watched`, `listened`, `transcript`, `measured`, `told`, `reasoned`).
- Say `listened` or `watched` only if you received sound or moving pictures. Frames from `story.board` are `frames`. Numbers from
  `audio.*` and `mix.check` are `measured`. A loud peak is a loud peak, not an important moment.
- Filmagic remembers which stretches it laid out as pictures. A shot from footage nobody looked at gets a warning.
- When a file changes, notes about it are out of date and are marked so; notes about other files are not touched.
- `standing` is a moment's worth to this film. `flaws` (soft, shaky, noisy) are facts beside it and never lower it.
- `protect` is a promise: no plan can drop, trim, retime, mute or cover the moment, or play undipped music over its sound, and
  `editorial.finish` checks the cut itself, hand edits included: whether its clip is whole, runs, is loud enough, has no other
  picture over it and no sound that does not give way. Lift it only when the person agrees.

## Rules

What the person said becomes `rules` (`music`, `originalSound`, `effects`, `slowMotion`, `order`, `memes`, `captions`, `titles`,
`pace`, `maxSeconds`, `targetSeconds`), what you suppose becomes `inferredRules`. A plan that breaks a stated rule is refused. One
that strays from a supposed rule gets a warning. `editorial.brief {"direction":"…"}` reads later remarks, in English or
Vietnamese (*"Đừng làm màu quá, giữ cảm giác đời thường."*), and answers what it understood, which decisions are touched and what it
could not read: check that against the words.

## How a plan is built

- `editorial.apply` makes a sequence of its own through the ordinary commands. One undo takes it back; a step that fails takes
  everything back, and the error names the step.
- Asked again for a plan that is already built, it does nothing and says so. A client that lost the reply can simply repeat.
- A revision copies the cut it improves (`story.shadowCut`) and changes only what differs between the two plans. The version before
  stays as it was. Decisions that did not change keep their clips, ids and whatever was done to them by hand. Clips somebody added
  stay with the shot they lie over, and captions with their words.
- A title, cutaway or cue that was moved, or anything put on another track, counts as changed by hand too.
- If the plan changes something that was also changed by hand, nothing is done and the reply says what. `hands` decides: `"keep"`
  or `"replace"`.
- `treatments` of a shot are ordinary commands from a short list (effects, colour, fit, kind of sound) with `"$clip"` for its clip. Commands
  that touch files or other clips are refused, because a plan can come from somebody else's project.
- `editorial.revise` starts from the plan of a version. If the plan was changed with `editorial.plan` and never built, it is refused
  until those changes are built (`editorial.apply`) or dropped (`editorial.compare {"choose":…}`).
- A finding that a version settled is open again where that version is not in the line: undone, or another branch chosen.
- After four revisions of its own (`maxCycles`) an agent is asked to compare, keep the strongest and show the person. The person's
  words, as `feedback`, start a new count.

For another film from the same footage, write another plan and `editorial.apply {"fresh":true}`. `editorial.compare` says when two
"alternatives" are nearly the same film.

## Things to say to an agent

- *Make a two-minute film of our trip for my parents. No music over the kids talking.*
- *Cut this interview to three minutes. Leave the pauses that mean something.*
- *It feels like an advert. Make it plainer.*
- *Keep the original laugh, remove the dramatic music and make the ending quieter.*
- *Make a second version that starts with the fall, and tell me what is different.*
- *Dựng giúp mình một đoạn ngắn về bữa cơm hôm qua, giữ tiếng nói chuyện, đừng lồng nhạc.*

## Is it any better? Ask people

`editorial.blindTest {"make":…}` takes pairs of films made two ways, copies them under neutral names with the sides drawn by lot,
and writes a rating sheet (emotional engagement, story clarity, naturalness, pacing, sound, authenticity, memorability, visual
coherence, appropriateness, overall preference; ties and comments welcome). `{"read":…}` sums up the sheets people filled in.
Neither Filmagic nor an agent fills in ratings.

## Limits

- Filmagic hands an agent still frames and numbers. Over MCP nobody hears the film or sees it move: that is for a person.
- The questions, principles and genre notes are guidance. No test shows that a film is good; the tests show that decisions become
  the edit they describe and that nothing else changes.
- The check of protected moments reads clips and levels. A mask, a grade to black or an effect that mangles a voice escapes it.
- `editorial.music` finds a steady beat and changes of energy. Free time, changing metre and what a piece feels like are beyond it.
- Directions are read by matching phrases in two languages. What is not understood is listed, not guessed.
- A licence is what somebody wrote down. Filmagic cannot tell whether it is true.

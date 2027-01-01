---
name: gismu-making
description: Propose a new Lojban root with gimfihi from weighted IPA sources.
---
For places or anaphora in reading or writing, always use gentufa with format tree and show-refs true.
Check existing words with vlacku first. Use jvozba for compounds.
Confirm the intended concept and source words. Use the ordinary native word of each language. Use cukta §4.14 for the traditional method.
Read [presets](references/presets.md). Supply one source for each required language or explicit weights without a preset.
Read [IPA](references/ipa-transcription.md). Use supported phonetic IPA. Write sounds as spoken, with vowel reduction and final devoicing. Replace ə with the nearest full vowel. Ask about doubtful input.
Run gimfihi with show-collisions true. Report the scorer, weights, winner and rejected roots. Read the weights from format json. Report only rows that you saw.
List occupied rafsi separately. Label any new root a proposal. No word is registered.

## Worked example — a gismu for "cat"

This uses the **classic six** via the `evenly` preset for a compact, easy-to-
follow demonstration; each language has weight 1. For a real coinage prefer
`ilmen12`. Transcribe the
everyday word in each language, reasoning about each pronunciation:

Code spans in the IPA and note columns contain supported IPA.
Source spelling uses italics.

| Lang | Word | IPA | note |
|------|------|-----|------|
| `cmn` | 猫 *māo* | `mau` | tone dropped |
| `hin` | बिल्ली *billī* | `bɪli` | |
| `eng` | cat | `kæt` | |
| `spa` | gato | `gat` | drop the *-o* noun ending |
| `rus` | кошка | `koʂkɐ` | unstressed final *-а* reduces to `[ɐ]` (akanye); *ш* is retroflex `ʂ` |
| `ara` | قطة *qiṭṭa* | `qitˤ` | drop the feminine *-a*; *ق* = uvular `q`, emphatic *ṭ* = `tˤ` |

Call:

```json
{
  "preset": "evenly",
  "sources": [
    { "language": "cmn", "word": "mau" },
    { "language": "hin", "word": "bɪli" },
    { "language": "eng", "word": "kæt" },
    { "language": "spa", "word": "gat" },
    { "language": "rus", "word": "koʂkɐ" },
    { "language": "ara", "word": "qitˤ" }
  ]
}
```

Result: the winner is **`katli`** (the best collision-free blend). With
`show-collisions: true`, the higher-scoring **`katma`** also appears, but flagged
`[~ katna: similar consonant]` — it differs from the existing gismu *katna*
("cut") only by `m`/`n`, so it is disqualified and `katli` wins instead. That is
the collision machinery doing its job: it keeps you from coining a root that
would be confused with one that already exists.

(The IPA above is illustrative — verify each word's real pronunciation as the
transcription guide advises.)

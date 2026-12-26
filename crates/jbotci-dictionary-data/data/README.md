# Lensisku Dictionary Snapshot

This directory contains the vendored Lensisku cached dictionary exports owned
and compiled by `jbotci-dictionary-data`. Keeping the build inputs inside the
crate makes every Cargo source package complete without reaching back into a
repository checkout.

## Which export is vendored

The snapshot uses the unfiltered English export with `positive_scores_only=false`.
It includes words whose best English definition scores zero or less.

That export comes from the **authenticated** `/api/export/dictionary` route.
The anonymous `/api/export/cached` route cannot serve it, for two independent
reasons found in Lensisku's own sources:

- its nightly job pre-warms only the `positive_scores_only=true` variant
  (`export_all_dictionaries` says so in a comment), so the unfiltered variant
  is never in the cache and the download 404s; and
- Lensisku migration `V151` invalidates every cached row for a language pair on
  *any* definition edit or vote, so English — its most-edited language — is
  effectively never cached at all, in any variant.

The unfiltered export returns every definition of each word, including duplicates and repeat submissions. `jbotci-dictionary-data` embeds one definition per
word, chosen by Lensisku's own ranking — highest vote score, lowest definition
id to break a tie — in
`ImportedDictionary::retain_best_definition_per_word`. The vendored JSON stays
the verbatim export, including definitions that the importer does not select. The
metadata records both counts: `definition_count` for the file's rows,
`entry_count` for the entries actually embedded.

The export also holds rows that are not words. Lensisku's `wiki` word type
marks a free-form article stored in its word table. The importer counts such rows in `definition_count` but never
embeds them, so they reach neither word lookup nor the embedding corpus. A
`wiki` row that carries rafsi or a selma'o fails the import, because dropping
it would silently lose a word-level claim. Any other unknown word type also
fails the import, so that a new word class gets a deliberate classification.

## Refreshing

Refresh the English JSON snapshot with:

```sh
LENSISKU_USERNAME=... LENSISKU_PASSWORD=... cargo run -r -p xtask-full -- vendor-dictionary
```

Credentials are read from the environment, never from the command line, so they
stay out of process listings and shell history. `LENSISKU_TOKEN` is used
directly when set; otherwise the username and password are exchanged for one at
`/api/auth/login`.

Use `cargo run -r -p xtask-full -- vendor-dictionary --check` in CI or review
workflows. It reads only the working tree: it recomputes the vendored file's
SHA-256, definition count, and embedded entry count and fails on any mismatch
with `dictionary-en.metadata.toml`. It needs no credentials and no network.

`--check-upstream` answers the different question of whether Lensisku now
serves an export unlike the committed one. It fetches, so it needs credentials,
and it never rewrites the vendored files.

## Extracted rafsi (`extracted-rafsi-en.json`)

`extracted-rafsi-en.json` contains audited short rafsi from definition and notes prose.
These forms have no structured rafsi record in the snapshot.
The file records its provenance, models, method, and extraction tooling.

`build.rs` merges the table into the parsed snapshot before any index is
built, so the extracted forms are ordinary listed rafsi everywhere
downstream: the rafsi index, `lookup_rafsi`, `short_rafsi_candidates`
availability, lujvo decomposition sources, and every `vlacku` endpoint.

The merge is **fail-closed**. The table was audited against one specific
snapshot, so the build fails, naming the offending word or form, when:

- a listed word is missing from the snapshot;
- a listed word is not a gismu or experimental gismu;
- a listed word already carries structured rafsi other than its own derived
  4-letter form in the snapshot — on *any*
  of its definition rows, selected or not, since upstream attaches rafsi per
  row and a claim may sit on a row best-definition selection drops;
- a listed form is not a CLL-derivable short rafsi of its word;
- a listed form is already claimed by another word's listed rafsi — again on
  any of its definition rows, selected or not — or by an embedded gismu's
  universal rafsi form;
- two listed words claim the same form.

### Refresh protocol

When a snapshot refresh makes the build fail on one of these
checks, **re-audit — never override**:

1. If the snapshot now lists rafsi for a word that also appears in
   `extracted-rafsi-en.json`, compare the two. The snapshot is authoritative:
   delete the word from `extracted-rafsi-en.json`. If the two disagree, say so
   in the commit message so the divergence is on record.
2. If a form is now claimed by another entry, the extracted claim loses unless
   an owner adjudicates otherwise; drop the losing word's form (and the word,
   if that was its only form).
3. If a word vanished or changed word type, drop it.

Do not relax the validations to make a refreshed snapshot build.

### Rafsi classification and selection

Lensisku records rafsi in two columns: `rafsi` for official assignments
and `experimental_rafsi` for experimental ones. The importer keeps each form
with the standing of its column, so the standing belongs to the rafsi, not to
the word. Lensisku also attaches rafsi to each definition rather than to the
word. An entry takes its rafsi from its selected definition only, because the
definitions of one word can be unrelated. So the
experimental rafsi `maz`, which a user-contributed definition of the official
cmavo `ma` proposes, does not reach jbotci's `ma`. The fail-closed audit still
reads every row, so it is deliberately stricter than the rafsi index: the
extracted table can never claim `maz`, but gimfihi reports `maz` as free
because no selected definition holds it. If one row lists the same form in both
columns, the form is official, and the entry holds it once. A word whose own
standing is experimental cannot hold an official rafsi, so the import rejects
such a row, also when the form is in both columns.
Lensisku also lists a gismu's 4-letter rafsi (the gismu minus its final vowel)
as a structured rafsi. jbotci derives that form itself, so the importer
discards exactly the derived form, before it applies the rules for the columns.

Short-rafsi availability uses the standing of each listed claim.
An official claim takes priority over experimental claims on the same form.
If only experimental claims exist, the result reports all those claimants.
Derived forms do not count as listed claims.

### Re-audits on record

On 2026-10-30, we audited the 34,316-row Lensisku export dated
2026-10-30T17:00:44Z. We removed `nunmu` because its structured experimental
rafsi now include `nu'u`, which agrees with the extracted claim.
We removed `tonzo` because the new experimental gismu `tombo` claims `to'o`.
The structured claim takes priority under the refresh protocol.
The author of both words confirmed that `tombo`, the newer word, takes `to'o`.

We also removed `xe'e` from `xekce` because the existing experimental cmavo
`xe'e` now lists that form. We retained `xec` for `xekce`.
The remaining 30 extracted words retain 32 forms.

We compared every definition row, including rows that best-definition selection drops.
We also examined all 11 new experimental gismu and 24 new experimental cmavo.
Only `kekna`, `mevmi`, and `tombo` list structured rafsi among those new words.
Their short forms are `fe'e`, `mev`, and `to'o`, respectively.
Of those forms, only `to'o` conflicts with the extracted table.

On 2026-12-24, we audited the 34,753-row Lensisku export dated
2026-12-24T13:26:11Z. We removed `dolna` because definition 72693 now lists
the experimental rafsi `dol`. We removed `tende` because definition 52737 now
lists the experimental rafsi `te'e`. Both structured claims agree with the
extracted claims. The remaining 28 extracted words retain 30 forms.

We compared every definition row, including rows that best-definition selection drops.
We also examined all 35 new experimental gismu and 19 new experimental cmavo.
Only `bofcu`, `podjo`, `sa'a'a`, and `si'i'i` list short rafsi among those new words.
Their short forms are `boc`, `pod`, `saf`, and `sif`, respectively.
None of those forms conflicts with the extracted table.

The notes of `sfopu` no longer propose `fop` and `fo'u`. No other word claims
these forms, and the refresh protocol has no rule for a proposal that leaves
the prose. We retained both forms.

On 2026-12-26, we audited the 34,783-row Lensisku export dated
2026-12-26T16:08:25Z. We compared every definition row with the export of
2026-12-24. No word gained or lost a listed rafsi, and no new root appeared.
The extracted table does not change: 28 words retain 30 forms.

The export has a second definition of `canzi`, 92602, in Chinese. It has the
same score as definition 90570, so best-definition selection keeps the older
English definition.

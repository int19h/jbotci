# Lojban language server and editor integration

`jbotci lsp --stdio` provides the language server through the CLI binary.
The server uses `async-lsp` for the protocol adapter.
The VS Code extension connects to that process.

## Components

The implementation separates document analysis from the protocol:

- `crates/jbotci-ide` provides document snapshots and queries.
- `apps/jbotci/src/lsp.rs` handles JSON-RPC over standard input and output.
- `editors/vscode` provides the VS Code client and language configuration.
- `crates/jbotci-web-core` supplies the shared morphology and syntax analysis.

The IDE crate uses no input/output, asynchronous runtime, or `lsp-types`.
It keeps queries separate from transport and position encoding.
It uses the same language libraries as the web application.
The server does not require `jbotci-server`.

## Document analysis

A snapshot is an immutable analysis of one document version.
`WordSnapshot` holds the source, version, line index, recovered words and semantic tokens.
Hover, highlighting and word or rafsi boundary hints can use it as soon as the word index is ready.
These requests neither start syntax analysis nor wait for it.
`DocumentSnapshot` shares those words and adds syntax and diagnostics.
Completion needs this snapshot.
The first request for structure brackets starts a bracket walk.
The first selection or folding request starts a separate region walk.
Requests for the same revision share each walk and its result.
Cancelling one request leaves shared work available for other readers.
An edit or close stops work on the old revision.

The server accepts incremental text changes and applies them as source edits.
If morphology errors exclude syntax diagnostics, the server reports those errors before it builds the word index.
In that case, syntax runs only when a feature needs it.
Otherwise the server waits for the full syntax analysis.
The server starts analysis immediately on open.
After an edit it waits up to 200 ms from scheduling before starting syntax work.
A pull or feature request that needs syntax ends the wait early.
The server never guesses that an edit cleared every error.
A pull requests the final report for the revision open at dispatch.
A pull on a closed document returns an empty report without a result ID.
An edit, close or reopen invalidates a pending pull with error -32801.
Pull clients request diagnostics after edits. The server never sends a workspace diagnostic refresh request.
When the server reads a feature request, it stores the open revision.
If no document is open, the result is null.
A later open does not change that result.
If the document changes or closes before the reply, the server returns error -32801.
The error message is "document changed or closed".
The server does not compute that reply again.
If a required stage fails, the server returns error -32603.
The error message is "document analysis failed".
Results from earlier stages remain available.
If the client cancels the request, the server returns error -32800.
The error message is "Client cancelled the request".
A later edit cannot change a reply that the server already sent.
If analysis fails before a report is ready, a push client receives an analysis warning at the start of the document.
A final morphology report remains valid if a later feature fails.

A source span is a range in the original text.
The shared analysis preserves source spans through morphology and syntax recovery.
Queries use these spans to address the original document.
A broken parse can still provide diagnostics and syntax features.

## Permissive lexer

The morphology parser has a fixed separator set in `segment::is_separator`.
It includes whitespace, period characters, and these punctuation characters:

```text
? ! ; : - ( ) [ ] { } < > " « » “ ” ‘ ⟨ ⟩ ⦗ ⦘ ⁅ ⁆ ⦇ ⦈ ⟦ ⟧ ⦉ ⦊ ⟪ ⟫
```

That set applies in both strict and permissive modes.

The dialect configuration controls an additional permissive tier.
Unicode punctuation, symbols, emoji, and emoji components act as word separators, except for explicitly reserved characters.
`PERMISSIVE_IGNORABLE_RESERVED_CHARACTERS` lists the reservations:

- Period and comma.
- ASCII digits and `$`.
- Subscript digits U+2080 to U+2089 and signs U+208A to U+208B.
- Brackets U+2E24 to U+2E25 and non-breaking hyphen U+2011.

Latin apostrophe spellings have a separate reservation.
`LATIN_APOSTROPHE_CHARACTERS` holds that set.
`normalize_latin_apostrophe` maps each spelling to ASCII `'`.
U+2018 is not in the set.
It stays a word break in strict mode and in permissive mode.

The reservations restrict only the additional tier.
ASCII hyphen remains a separator in both modes.
Strict mode reports `InvalidCharacter` for characters that only the permissive tier accepts.
A punctuation character inside a word, such as `@`, can split that word in permissive mode.

The segmenter uses the original text and keeps source spans.
It does not strip characters before analysis.
When it ignores additional characters, it emits one Advice diagnostic with code `morphology.advice.ignored-characters`.
The diagnostic counts only those characters and labels the first one.
The language server presents Advice as Hint.
The lexer does not identify Markdown regions such as URLs, code fences, or HTML.

## Position mapping

`LineIndex` maps byte, character, and UTF-16 offsets to line and column positions.
The protocol adapter negotiates UTF-8 or UTF-16 with the client.
UTF-16 is the fallback encoding.

The index handles CRLF line endings and characters outside the basic multilingual plane.
The analysis creates `SourceSpan` values with byte and character offsets and empty optional `start` and `end` line positions.
`LineIndex` supplies the client positions.
Queries keep source offsets separate from protocol positions.
The adapter converts positions at the protocol boundary.

## Diagnostics

The server supports pull diagnostics and push diagnostics.
Pull diagnostics answer client requests.
Push diagnostics send notifications without a diagnostic request.
The server selects the route from client capabilities.

Morphology and syntax diagnostics share the `jbotci-diagnostics` model.
The adapter maps Error to Error, Warning to Warning, and Advice to Hint.
The adapter uses the primary label for the range and exposes other labels as related information.
Diagnostic notes use the shared text segments for Markdown or text output.
The adapter retains diagnostic codes and identifies the phase in `source`, such as `jbotci/morphology` or `jbotci/syntax`.

### Expected alternatives

The underlying expectation set and the detailed note must contain the complete expected alternatives.
A scoped summary must have the complete detailed note beside it.
Name each alternative by the rule whose next element remains unconsumed.
Do not name it by an ancestor whose earlier fields are already complete.
This naming rule applies to both the summary and the detailed note.

`syntax_expectation_summary_constructs` limits the summary to constructs relevant to the enclosing scope, free modifiers, and end of input.
When the expectation set contains a construct relevant to that scope, it applies this filter.
`syntax_detailed_segments` presents the full expectation set without this filter.
The summary and the detailed note can therefore contain different numbers of alternatives.

## Hover

Hover finds the word at the cursor through recovered morphology spans.
The dictionary supplies definitions, glosses, places, and rafsi where available.
The hover range covers the dictionary unit that the card describes.
Card headings put the word classification, including cmavo selma'o, on the headword line.
The shared renderer omits layout-only labels.

The renderer handles word groups as follows:

- A dictionary-attested cmavo sequence replaces the constituent card with the longest contiguous sequence that contains the cursor.
- When a ZEI compound has its own dictionary card, the renderer uses that card. Otherwise it uses the component cards.
- When a lujvo has a dictionary entry, the renderer uses that entry. Otherwise it uses the decomposition and the component cards.
- A fu'ivla without a dictionary entry receives morphology information.
- A cmevla receives morphology information.
- A foreign quotation payload receives no hover card.

Contiguity comes from the morphology word stream.
Only whitespace and periods can separate spans in a dictionary-attested cmavo sequence.
Equal-length candidates retain source order.
The shared sequence index derives its keys from morphology, independently of dictionary tags.
Compact, spaced, and mixed headwords use the same component keys.

The dictionary index also serves the web Blocks view.
Blocks uses a global longest-first partition, but hover selects the sequence around the cursor.
For `ba pu ba`, Blocks groups `ba pu`, while hover on the final `ba` describes `pu ba`.

## Completion

Completion combines grammar expectations, dictionary entries, and document-local names.
The parser supplies reason groups for continuations, nested constructs, and constructs that end before another starts.
It supplies expectations for both incomplete and completed source prefixes through `expected_continuations_with_time_limit`.
`SyntaxExpectation` groups typed tokens under `ContinueCurrent`, `StartNested`, or `EndThenStart` reasons.

The cursor query edits one morphology word, or it inserts text at a gap.
When the cursor is inside a word, an Extend edit replaces that whole word.
The prefix is the text from the start of the word through the cursor.
When the cursor is on the shared boundary of two words, the query offers only the Extend edit for the left word.
When the cursor is at the start of a separate word, a Continue edit replaces that word.
The prefix of that edit is empty.

When the cursor is at the end of a complete word and a break follows, the query keeps the Extend edit.
The end of the text counts as a break for this choice.
The query also offers a Continue edit that inserts one leading space, including after a digit.
In a gap, the query inserts at the cursor.
Completion can still replace a word that `si` erased from the parse.
The reader checks whether the cursor is in an erased quote before it offers an edit.
Completed-word continuations rank before prefix extensions.
When the replacement changes the reading of a neighboring word, the query drops that candidate.

The neighbor comparison includes commas and the periods in a digit sequence.
For example, replacing the `1` in `1.2` with `pa` would remove the decimal point from the reading.
A failed spelling is text that the reader tried as one word and rejected, such as `cmau`.
When no recognized word is at the cursor, the query can replace a failed spelling.
At the start of the spelling, a Continue edit replaces it.
Inside the spelling or at its end, an Extend edit replaces it.
At the start and inside, the spelling must fill the text between two separators, apart from commas at its edges.
It must contain only characters that can form a word, so a digit or an emoji in that text rules out the edit.
The diagnostic can highlight only one character of the spelling, but the edit covers all of it.
Text joined to a failed spelling by a separator, such as `.i` in `mi klma.i`, keeps its own completions.
When the reader cannot establish one spelling or a gap, the query offers no items.

Expected cmavo and selma'o expand to their words.
Expected brivla and selbri words expand to dictionary brivla.
Expected pro-sumti and letter words expand to the KOhA and BY sets.
Expected quotations expand to quotation-opening cmavo.
`EndOfInput` and named expectations add no candidates.
Expected cmevla use names from the document.
The dictionary supplies normalized prefix ranges through its sorted word index.
A foreign quotation payload receives no completion.
The empty space in that payload and the end of the payload also receive no completion.
A payload with a missing closer also receives no completion.
A closer that does not repeat the opening word also receives no completion.
An unrestricted word quotation uses an unfiltered word list.

The grammar query has a one-second time limit.
The syntax API separates complete expectations from timeout and recovery-limit errors.
A complete empty list means that the grammar offers no continuation.
The IDE returns `CompletionResult::Complete` or `CompletionResult::Incomplete`, with candidates inside each variant.
Callers must match the variant before they can use its candidates.

If grammar work stops early, the IDE retains morphology-valid candidates and reports the cause through `CompletionIncompleteReason`.
A cancelled IDE query returns Incomplete with no candidates.
The result also records the source of each candidate.
The LSP drops results from cancelled requests.

The LSP always returns a `CompletionList`.
When grammar work stops early, it sets `isIncomplete` to `true`.
Clients can then request completion on the next keystroke.
Fallback items say `morphology only: grammar completion did not finish` in their detail text.
Complete lists set `isIncomplete` to `false`.

Clients can set `initializationOptions.completionGrammarTimeLimitMs` to an unsigned millisecond count.
An omitted value uses the one-second default.
An explicit `null` disables the limit, and zero reports an immediate timeout.
Semantic tests pass `null` explicitly, and timeout tests pass zero.
Timing tests remain separate from semantic tests and keep their existing thresholds and CI activation rules.

If the completion worker fails for the current document, the server returns JSON-RPC error `-32603`.
A closed document returns `null`. A successful search with no matches returns an empty list.

To diagnose a missing list, set `JBOTCI_TRACE_COMPLETION=1` before you start the server.
Each `LSP completion` line on stderr contains a JSON object with the request ID.
The first line records the URI, cursor, open epoch, generation and version.
The worker records the grammar stop reason or `null` for a complete list.
The server records the join outcome when it receives the worker result.
A panic before the grammar result leaves no grammar line.
The trace includes file paths. Remove the variable to turn it off.

The adapter inserts bare words without automatic pause periods.
It assigns completion kinds and reason text.
Brivla use Function, pro-sumti use Variable, cmavo and letter words use Keyword, cmevla use Value, and terminators use Operator.
The label description contains the short gloss.
Dictionary documentation resolves through `completionItem/resolve`.

## Semantic tokens

Semantic tokens are spans with morphology-derived highlighting categories.
The categories cover word classes and groups of selma'o.
The protocol adapter returns full-document tokens.
The token modifier list is empty.

The tokenizer uses morphology spans rather than spaces or regular expressions.
It therefore handles text without spaces between words.
Position conversion uses the negotiated client encoding.

## Inlays and tree regions

Inlays add labels at source positions without changing the text.
The server supports structure brackets, word boundaries, and rafsi boundaries.
Each kind has an independent configuration value.

The VS Code extension passes `jbotci.inlays` as `initializationOptions.inlays`:

```json
{
  "structureBrackets": true,
  "wordBoundaries": false,
  "rafsiBoundaries": true
}
```

`structureBrackets` also accepts a profile object with `profile`, `maxNestingDepth`, and `constructs`.
The server accepts `initializationOptions.structureInlays` and emits a deprecation warning.
It refuses initialization that supplies both shapes.

Structure brackets use source fragments from the recovered syntax tree.
Selection ranges provide nested source regions for Expand and Shrink Selection.
Folding ranges provide source regions for code folding.
A parenthetical that opens with `to` or `to'i` folds through the matching `toi`.
An `i` or a `ni'o` inside that pair stays inside the fold.

## Reference and place analysis

`GeneratedReferenceAnalysis::analyze` accepts a completely valid `GeneratedTextSyntax`.
Its syntax index records node parents, depth, preorder, and source spans.
Reference edges record targets and the rules that resolve them.
Place analysis provides frames, sumti assignments, and queries such as `frames_for_node` and `first_argument_for_place`.

When `try_into_valid()` succeeds for the whole tree, the recovered tree renderer adds references.
A recovery error anywhere prevents reference and place analysis throughout the document.
The language server provides morphology and syntax features without this analysis.
See [#408](https://github.com/int19h/jbotci/issues/408) for work on analysis of recovered trees.

## VS Code and Markdown

The extension registers `.jbo` files as Lojban.
Its word pattern includes apostrophes and commas.
Files ending in `.jbo.md` retain the Markdown language and built-in Markdown features.

The extension adds Lojban providers to eligible Markdown documents.
`jbotci.enableInAllMarkdown` enables these providers for all Markdown documents.
URLs, code fences, and HTML can produce diagnostics because the server analyzes them as Lojban text.

The server path comes from `jbotci.serverPath` or `PATH`.
When an eligible document opens, the extension starts the server.
See [the extension README](../editors/vscode/README.md) for configuration and packaging commands.

## Tests

IDE tests cover document queries, position conversion, diagnostics, completion, highlights, inlays, and tree regions.
Protocol tests drive `jbotci lsp` through standard input and output.
The tests cover initialization, document changes, requests, and response positions.

Position tests include multibyte and astral characters.
Completion tests exercise grammar filtering and morphology boundaries.
Expectation changes require the same review as parser fixture changes.

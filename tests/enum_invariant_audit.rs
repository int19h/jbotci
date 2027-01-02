use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

#[allow(unused_imports)]
use bityzba::{ensures, requires};
use bityzba_contract_syntax::bityzba_attribute_name;
use syn::parse::Parser;
use walkdir::WalkDir;

const ALLOWED_PLACEHOLDERS: &[(&str, &str)] = &[
    (
        "apps/jbotci/src/lib.rs:Command::Mcp",
        "The subcommand has no arguments.",
    ),
    (
        "apps/jbotci/src/mcp/stdio.rs:Action::Cancel",
        "The ID is checked before this notification is dispatched.",
    ),
    (
        "apps/jbotci/src/mcp/stdio.rs:Action::Reply",
        "The reply is constructed by the JSON-RPC dispatcher.",
    ),
    (
        "apps/jbotci/src/mcp/stdio.rs:Action::Tool",
        "Parameters are checked by the tool decoder.",
    ),
    (
        "apps/jbotci/src/mcp/stdio.rs:Event::Done",
        "The worker returns a complete encoded frame.",
    ),
    (
        "apps/jbotci/src/mcp/stdio.rs:Event::Frame",
        "Input bytes are validated by the dispatcher.",
    ),
    (
        "apps/jbotci/src/mcp/stdio.rs:Event::InputError",
        "Any input error kind can occur.",
    ),
    (
        "crates/jbotci-dictionary/src/places.rs:AliasPlace::Several",
        "A name of several places has no number to restrict.",
    ),
    (
        "crates/jbotci-output/src/mekso/letters.rs:Base::Latin",
        "The alphabet enum lists each allowed letter.",
    ),
    (
        "crates/jbotci-output/src/mekso/letters.rs:Base::Greek",
        "The alphabet enum lists each allowed letter.",
    ),
    (
        "crates/jbotci-output/src/mekso/letters.rs:Base::Cyrillic",
        "The alphabet enum lists each allowed letter.",
    ),
    (
        "crates/jbotci-output/src/mekso/letters.rs:Base::Hebrew",
        "The alphabet enum lists each allowed letter.",
    ),
    (
        "crates/jbotci-output/src/mekso/letters.rs:Assignment::Letter",
        "The table can assign any member of this closed set.",
    ),
    (
        "crates/jbotci-output/src/mekso/letters.rs:Assignment::Mark",
        "The table can assign any member of this closed set.",
    ),
    (
        "crates/jbotci-output/src/mekso/letters.rs:Key::By",
        "The lookup accepts any cmavo and rejects unassigned keys.",
    ),
    (
        "crates/jbotci-output/src/mekso/letters.rs:Key::Bu",
        "The lookup accepts any cmavo and rejects unassigned keys.",
    ),
    (
        "crates/jbotci-output/src/mekso/letters.rs:Key::Name",
        "The lookup compares the exact phonemes and rejects unknown spellings.",
    ),
    (
        "crates/jbotci-output/src/mekso/letters.rs:Key::Gismu",
        "The lookup compares the exact phonemes and rejects unknown spellings.",
    ),
    (
        "crates/jbotci-output/src/mekso/letters.rs:Stem::Simple",
        "The base or join defines the available letters. Cased checks the case.",
    ),
    (
        "crates/jbotci-output/src/mekso/letters.rs:Stem::Joined",
        "The base or join defines the available letters. Cased checks the case.",
    ),
    (
        "crates/jbotci-output/src/mekso/letters.rs:Letter::Single",
        "Cased checks the letter and its case.",
    ),
    (
        "crates/jbotci-output/src/mekso/letters.rs:Continuation::Letter",
        "Any validated letter can follow the first letter.",
    ),
    (
        "crates/jbotci-output/src/mekso/letters.rs:Item::Letter",
        "This view borrows a validated letter or copies a decimal digit from a name.",
    ),
    (
        "crates/jbotci-output/src/mekso/letters.rs:Item::Digit",
        "This view borrows a validated letter or copies a decimal digit from a name.",
    ),
    (
        "crates/jbotci-cll/src/reading.rs:Mode::Fragment",
        "A fragment selects a reading mode and carries no data.",
    ),
    (
        "crates/jbotci-cll/src/reading.rs:Mode::Line",
        "A continuous line selects a reading mode and carries no data.",
    ),
    (
        "crates/jbotci-cll/src/reading.rs:Key::Source",
        "The enclosing piece supplies the range for this spelling.",
    ),
    (
        "crates/jbotci-cll/src/reading.rs:Key::Other",
        "WordKey checks the explicit spelling.",
    ),
    (
        "crates/jbotci-cll/src/reading.rs:Key::Opaque",
        "The marker has no spelling and the enclosing piece checks its range.",
    ),
    (
        "crates/jbotci-cll/src/render/markdown.rs:BlockStartLiteral::Measured",
        "Any length of literal text can come before the first markup.",
    ),
    (
        "crates/jbotci-cll/src/render/markdown.rs:BlockStartLiteral::Measuring",
        "Any length of literal text can start a block.",
    ),
    (
        "crates/jbotci-github-markdown/src/lib.rs:GithubBlockStartEscape::Backslash",
        "The offset is relative to a line that the type does not hold.",
    ),
    (
        "crates/jbotci-github-markdown/src/lib.rs:GithubBlockStartEscape::IndentEntity",
        "The offset is relative to a line that the type does not hold.",
    ),
    (
        "crates/jbotci-jvozba/src/failure.rs:CandidateFailure::Recognition",
        "The plan rejection is a validated morphology type.",
    ),
    (
        "crates/jbotci-jvozba/src/failure.rs:CandidateFailure::Source",
        "The source mismatch is a validated type.",
    ),
    (
        "crates/jbotci-jvozba/src/failure.rs:FailedRule::LeftProduction",
        "The left failure is a validated type.",
    ),
    (
        "crates/jbotci-jvozba/src/failure.rs:FailedRule::FinalBorrowingShape",
        "Any borrowing shape rule can reject a final borrowing.",
    ),
    (
        "crates/jbotci-jvozba/src/failure.rs:FailedRule::PrescribedFinalLink",
        "Any bonding hyphen can be the prescribed link of a last piece.",
    ),
    (
        "crates/jbotci-jvozba/src/failure.rs:FailedRule::NameHyphen",
        "The hyphen mismatch is a validated type.",
    ),
    (
        "crates/jbotci-jvozba/src/failure.rs:FailedRule::NotOneWord",
        "Every word rule is a valid reason.",
    ),
    (
        "crates/jbotci-jvozba/src/failure.rs:FailedRule::PartMismatch",
        "Each part kind can be missing or different.",
    ),
    (
        "crates/jbotci-jvozba/src/failure.rs:FailedRule::Prescription",
        "The hyphen mismatch is a validated type.",
    ),
    (
        "crates/jbotci-jvozba/src/failure.rs:FailedRule::RightProduction",
        "The right failure is a validated type.",
    ),
    (
        "crates/jbotci-jvozba/src/failure.rs:FailedRule::Source",
        "The source rule type carries only the outcomes that each lookup gives.",
    ),
    (
        "crates/jbotci-jvozba/src/failure.rs:SourceRule::Ordinary",
        "The ordinary lookup gives each of its two outcomes.",
    ),
    (
        "crates/jbotci-jvozba/src/failure.rs:SourceRule::Borrowing",
        "The borrowing lookup gives each of its three outcomes.",
    ),
    (
        "crates/jbotci-jvozba/src/failure.rs:FailedRule::StressOrFinalCore",
        "The core failure is a validated type.",
    ),
    (
        "crates/jbotci-jvozba/src/failure.rs:FailedRule::WrongWordKind",
        "The word kind mismatch is a validated type.",
    ),
    (
        "crates/jbotci-jvozba/src/failure.rs:JvozbaFailure::Exhausted",
        "The search summary is a validated type that is never empty.",
    ),
    (
        "crates/jbotci-jvozba/src/failure.rs:WordRule::Invalid",
        "Every morphology error kind can reject a spelling.",
    ),
    (
        "crates/jbotci-jvozba/src/kept_joints.rs:Outcome::Found",
        "A test record: any joint and any number of extra pieces can be expected.",
    ),
    (
        "crates/jbotci-jvozba/src/kept_joints.rs:Outcome::Missing",
        "A test record without fields.",
    ),
    (
        "crates/jbotci-jvozba/src/kept_joints.rs:Outcome::Unchecked",
        "A test record without fields.",
    ),
    (
        "crates/jbotci-jvozba/src/kept_joints.rs:ContextOutcome::Found",
        "A context can find a word or none.",
    ),
    (
        "crates/jbotci-jvozba/src/kept_joints.rs:ContextOutcome::NoRoleAtPosition",
        "The choice row is a validated type, and the context contract ties its row count to the context.",
    ),
    (
        "crates/jbotci-jvozba/src/kept_joints.rs:RootOutcome::NoRoleAtPosition",
        "The choice row is a validated type, and the search contract ties its row count to the root context.",
    ),
    (
        "crates/jbotci-jvozba/src/kept_joints.rs:RootOutcome::Searched",
        "A search can find a word or none.",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:PiecePosition::Inner",
        "Any inner piece can have a prescribed bonding hyphen after it or none.",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:PiecePosition::Last",
        "The last position has no fields.",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:PieceRefusal::Interrupted",
        "The interruption has no fields.",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:CandidateListError::Refused",
        "The variant carries a refusal or an interruption of the candidate list.",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:JvozbaError::Rejected",
        "The failure is a validated type, and either mode can refuse.",
    ),
    (
        "crates/jbotci-morphology/src/lujvo.rs:SingleWordFailure::Invalid",
        "Every error kind can occur at any character offset of the text.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi.rs:JointContextFailure::RightProduction",
        "A right form can break any rule in its context.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi.rs:RafsiFailure::Body",
        "The borrowing failure is a validated type, or there is none.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi/plan.rs:JointRefusal::Blocked",
        "The block reason is a validated type.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi/plan.rs:JointRefusal::ContextFailure",
        "The context failure is a validated type.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi/plan.rs:PlanRejection::ExtraPart",
        "The parsed part is a validated type.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi/plan.rs:PlanRejection::Joint",
        "The refusal is a validated type, and the index names the joint that the recognizer tested.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi/plan.rs:PlanRejection::PrescribedFinalLink",
        "Any bonding hyphen can be the prescribed link of a last piece.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi/plan.rs:PlanRejection::NotOneWord",
        "The single word failure is a validated type.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi/search.rs:RealizationError::Visitor",
        "The variant carries the visitor's own error.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi/search.rs:RealizationOutcome::NoRoleAtPosition",
        "The choice row is a validated type, and the walk contract ties its row count to the choices.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi/name.rs:NameRight::Indexed",
        "The view binds the index and the spelling.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi/name.rs:NameRight::Raw",
        "The onset check reads this same slice.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:WordDiagnosis::Phonotactic",
        "The validated violation carries its kind and ordered source range.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:WordDiagnosis::Lujvo",
        "The lujvo analyzer supplies the failure detail for this variant.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:WordDiagnosis::FuhivlaContainsY",
        "The variant names the diagnostic and carries no data.",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:WordDiagnosis::Unrecognized",
        "The variant names the diagnostic and carries no data.",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_work/tests.rs:Transcription::Acute",
        "Each named position can carry an acute vowel in a generated test case.",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_work/tests/matrix.rs:Stop::Failed",
        "The variant carries the validated error of the failed search.",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_work/tests.rs:Transcription::Breve",
        "Each named position can carry a breve vowel in a generated test case.",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_work/tests.rs:Transcription::Cyrillic",
        "Each named position can carry a Cyrillic pair in a generated test case.",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_eval.rs:Entry::Complete",
        "The completed entry stores a value of the caller's result type.",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_eval.rs:Entry::Evaluating",
        "The entry marks an active evaluation and carries no data.",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_eval.rs:Step::Complete",
        "The result type defines which values this evaluation can return.",
    ),
    (
        "crates/jbotci-morphology/src/segment/recognition_eval.rs:Step::Read",
        "The recognizer supplies the dependent key and its continuation.",
    ),
    (
        "crates/jbotci-morphology/src/segment/word_continuations.rs:Query::Word",
        "The query payload bounds the start in the selected word mode.",
    ),
    (
        "crates/jbotci-morphology/src/segment/word_continuations.rs:Query::Cmavo",
        "The query payload bounds the start in the selected word mode.",
    ),
    (
        "crates/jbotci-morphology/src/segment/word_continuations.rs:Query::PostWord",
        "The query payload bounds the continuation start in the selected word mode.",
    ),
    (
        "crates/jbotci-morphology/src/segment/word_continuations.rs:Query::Candidate",
        "The query payload orders the origin, candidate end, and lookahead end.",
    ),
    (
        "crates/jbotci-morphology/src/segment/word_continuations.rs:Continuation::Brivla",
        "The query payload bounds the start in the selected word mode.",
    ),
    (
        "crates/jbotci-morphology/src/segment/word_continuations.rs:Continuation::NextCandidate",
        "The query payload bounds the next candidate end.",
    ),
    (
        "crates/jbotci-morphology/src/segment/cmavo_tail.rs:NucleusPart::Single",
        "The selected nucleus contains one emitted letter.",
    ),
    (
        "crates/jbotci-morphology/src/segment/cmavo_tail.rs:NucleusPart::Diphthong",
        "The letters come from the accepted diphthong in the cache view.",
    ),
    (
        "crates/jbotci-morphology/src/segment/cmavo_tail.rs:Form::Ys",
        "The witness uses its bounds to recover the run of y letters.",
    ),
    (
        "crates/jbotci-morphology/src/segment/cmavo_tail.rs:Form::Digit",
        "The spelling comes from the digit table.",
    ),
    (
        "crates/jbotci-morphology/src/segment/cmavo_tail.rs:Form::WithNuclei",
        "The private recognizer supplies the onset and the first completed tail.",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:FinalPartKind::NameBorrowingStem",
        "The kind selects a sourced final borrowing stem.",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:CandidateSource::Dictionary",
        "The candidate names an entry before source qualification.",
    ),
    (
        "crates/jbotci-jvozba/src/name_source.rs:SourceBinding::Ordinary",
        "The dictionary bounds the entry index at source resolution.",
    ),
    (
        "crates/jbotci-jvozba/src/name_source.rs:SourceBinding::UniqueBorrowing",
        "Source resolution proves that the entry names one borrowing.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi/name.rs:NameFinalKind::GismuStem",
        "The payload is a typed role or constraint without another field relationship.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi/name.rs:NameNonFinalKind::Ordinary",
        "The payload is a typed role or constraint without another field relationship.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi/name.rs:NameNonFinalKind::Long",
        "The payload is a typed role or constraint without another field relationship.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi/name.rs:NameNonFinalKind::Extended",
        "The payload is a typed role or constraint without another field relationship.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi/name.rs:NameHyphenConstraint::Generated",
        "The payload is a typed role or constraint without another field relationship.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi/name.rs:NameHyphenConstraint::Prescribed",
        "The payload is a typed role or constraint without another field relationship.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi.rs:RafsiFormKind::Extended",
        "The payload retains a typed role, proof, or failure reason.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi.rs:RafsiProof::BrivlaNonFinal",
        "The payload retains a typed role, proof, or failure reason.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi.rs:RafsiProof::NameNonFinal",
        "The payload retains a typed role, proof, or failure reason.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi.rs:RafsiProof::NameFinal",
        "The payload retains a typed role, proof, or failure reason.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi.rs:JointDecision::Blocked",
        "The payload retains a typed role, proof, or failure reason.",
    ),
    (
        "crates/jbotci-morphology/src/segment/rafsi.rs:JointDecision::ContextFailure",
        "The payload retains a typed role, proof, or failure reason.",
    ),
    (
        "crates/jbotci-interrupt/src/process.rs:ChildPoll::Exited",
        "The variant carries the child's own exit status.",
    ),
    (
        "crates/jbotci-interrupt/src/process.rs:WaitStep::Finished",
        "The variant carries the status observed before the deadline.",
    ),
    (
        "crates/jbotci-ide/src/snapshot/completion.rs:CompletionIncompleteReason::Grammar",
        "The cause is an already typed continuation error with no further constraint.",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:WriteError::Lane",
        "The variant preserves an already typed work failure.",
    ),
    (
        "apps/jbotci-server/src/policy.rs:PolicyError::DeliveryClockRange",
        "The unit variant identifies an error window outside the server clock range.",
    ),
    (
        "apps/jbotci-server/src/policy.rs:PolicyError::ClockRange",
        "The unit variant identifies a deadline outside the server clock range.",
    ),
    (
        "apps/jbotci-server/src/work.rs:WorkError::OutputLimit",
        "The unit variant identifies an exhausted output budget.",
    ),
    (
        "apps/jbotci-server/src/work.rs:WorkError::MemoryLimit",
        "admission memory error names the lane it concerns",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:PreparedFailure::Text",
        "a text payload and its prepared wire body are valid by construction",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:PreparedFailure::OutputLimit",
        "the unit variant identifies an exhausted output budget",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:PreparedFailure::Private",
        "the unit variant selects a private failure report",
    ),
    (
        "apps/jbotci-server/src/execution.rs:FinalSample::Finished",
        "the usage payload needs no extra invariant",
    ),
    (
        "apps/jbotci-server/src/execution.rs:FinalSample::WriterActive",
        "the unit variant reports a counter writer at the admission boundary",
    ),
    (
        "apps/jbotci-server/src/execution.rs:FinalSample::ScopeActive",
        "the unit variant reports a scope that outlived its admission owners",
    ),
    (
        "apps/jbotci-server/src/execution.rs:FinalSample::Unfinished",
        "the unit variant keeps an admission in the wait list",
    ),
    (
        "apps/jbotci-server/src/execution.rs:ProbeAdmission::Waiting",
        "the receiver waits for a terminal sample",
    ),
    (
        "apps/jbotci-server/src/execution.rs:ProbeAdmission::Complete",
        "the completed sample stays in the registry until a call returns it",
    ),
    (
        "apps/jbotci-server/src/discord/assemble.rs:AssembleError::OutputLimit",
        "The unit variant identifies a refused output allocation.",
    ),
    (
        "apps/jbotci-server/src/execution.rs:ResponseStorage::Bytes",
        "Every byte vector is valid response storage.",
    ),
    (
        "apps/jbotci-server/src/execution.rs:ResponseStorage::Output",
        "Every JSON output value is valid response storage.",
    ),
    (
        "crates/jbotci-output/src/json_builder.rs:JsonFrame::Chain",
        "visitor frames carry generated field references and handles created by the same builder",
    ),
    (
        "crates/jbotci-output/src/json_builder.rs:JsonFrame::Field",
        "visitor frames carry generated field references and handles created by the same builder",
    ),
    (
        "crates/jbotci-output/src/json_builder.rs:JsonFrame::Node",
        "visitor frames carry generated field references and handles created by the same builder",
    ),
    (
        "crates/jbotci-output/src/json_builder.rs:JsonFrame::Sequence",
        "visitor frames carry generated field references and handles created by the same builder",
    ),
    (
        "crates/jbotci-output/src/json_builder.rs:WordContinuation::LerfuWord",
        "continuations borrow a proper BU base and its bounded suffix word",
    ),
    (
        "crates/jbotci-output/src/json_builder.rs:WordContinuation::ZeiCompound",
        "continuations borrow a proper ZEI left part and its bounded suffix words",
    ),
    (
        "crates/jbotci-output/src/mekso/model.rs:NotationOrigin::Written",
        "the words are a WordSpan, which is valid by construction",
    ),
    (
        "crates/jbotci-output/src/mekso/presentation.rs:Slot::Operand",
        "a slot carries an operator kind, a fraction kind, an index kind or a flag; every value is a valid slot",
    ),
    (
        "crates/jbotci-output/src/mekso/presentation.rs:Slot::Numerator",
        "a slot carries an operator kind, a fraction kind, an index kind or a flag; every value is a valid slot",
    ),
    (
        "crates/jbotci-output/src/mekso/presentation.rs:Slot::Denominator",
        "a slot carries an operator kind, a fraction kind, an index kind or a flag; every value is a valid slot",
    ),
    (
        "crates/jbotci-output/src/mekso/presentation.rs:Slot::Index",
        "a slot carries an operator kind, a fraction kind, an index kind or a flag; every value is a valid slot",
    ),
    (
        "crates/jbotci-output/src/mekso/presentation.rs:Slot::Radicand",
        "a slot carries an operator kind, a fraction kind, an index kind or a flag; every value is a valid slot",
    ),
    (
        "crates/jbotci-output/src/mekso/presentation.rs:Slot::Argument",
        "a slot carries an operator kind, a fraction kind, an index kind or a flag; every value is a valid slot",
    ),
    (
        "crates/jbotci-output/src/mekso/presentation.rs:Slot::Element",
        "a slot carries an operator kind, a fraction kind, an index kind or a flag; every value is a valid slot",
    ),
    (
        "crates/jbotci-output/src/mekso/presentation.rs:Step::Open",
        "a traversal step pairs a node of the formula with the slot that the traversal gave it",
    ),
    (
        "crates/jbotci-output/src/mekso/presentation.rs:Step::Close",
        "a traversal step pairs a node of the formula with the slot that the traversal gave it",
    ),
    (
        "crates/jbotci-output/src/mekso/render.rs:MathmlText::Plain",
        "any text is valid token text, because the writer escapes it",
    ),
    (
        "crates/jbotci-output/src/mekso/render.rs:MathmlText::Words",
        "any list of words is valid token text, because the writer escapes each word",
    ),
    (
        "crates/jbotci-output/src/recovered.rs:RecoveredMorphologyItem::Word",
        "the item borrows a valid word from the recovered segmentation",
    ),
    (
        "crates/jbotci-output/src/recovered.rs:RecoveredMorphologyItem::Error",
        "the item borrows an error with its original index and span from the recovered segmentation",
    ),
    (
        "crates/jbotci-output/src/json_document.rs:Frame::Array",
        "iterative frames own valid JSON values and handles created in postorder",
    ),
    (
        "crates/jbotci-output/src/json_document.rs:Frame::Object",
        "iterative frames own valid JSON values and handles created in postorder",
    ),
    (
        "crates/jbotci-output/src/json_document.rs:Frame::Value",
        "iterative frames own valid JSON values and handles created in postorder",
    ),
    (
        "crates/jbotci-output/src/json_document.rs:JsonNode::Array",
        "flat nodes contain valid scalar values or handles checked by document construction and access",
    ),
    (
        "crates/jbotci-output/src/json_document.rs:JsonNode::Bool",
        "flat nodes contain valid scalar values or handles checked by document construction and access",
    ),
    (
        "crates/jbotci-output/src/json_document.rs:JsonNode::Null",
        "flat nodes contain valid scalar values or handles checked by document construction and access",
    ),
    (
        "crates/jbotci-output/src/json_document.rs:JsonNode::Number",
        "flat nodes contain valid scalar values or handles checked by document construction and access",
    ),
    (
        "crates/jbotci-output/src/json_document.rs:JsonNode::Object",
        "flat nodes contain valid scalar values or handles checked by document construction and access",
    ),
    (
        "crates/jbotci-output/src/json_document.rs:JsonNode::String",
        "flat nodes contain valid scalar values or handles checked by document construction and access",
    ),
    (
        "crates/jbotci-output/src/json_elision.rs:InsertStep::Advance",
        "elision steps carry handles and generated schemas obtained from the raw document",
    ),
    (
        "crates/jbotci-output/src/json_elision.rs:InsertStep::CleanField",
        "elision steps carry handles and generated schemas obtained from the raw document",
    ),
    (
        "crates/jbotci-output/src/json_elision.rs:InsertStep::MissingField",
        "elision steps carry handles and generated schemas obtained from the raw document",
    ),
    (
        "crates/jbotci-output/src/json_elision.rs:InsertStep::RecoveredField",
        "elision steps carry handles and generated schemas obtained from the raw document",
    ),
    (
        "crates/jbotci-output/src/json_elision.rs:InsertStep::SchemaFields",
        "elision steps carry handles and generated schemas obtained from the raw document",
    ),
    (
        "crates/jbotci-output/src/json_elision.rs:InsertStep::SingleElement",
        "elision steps carry handles and generated schemas obtained from the raw document",
    ),
    (
        "crates/jbotci-output/src/json_elision.rs:InsertStep::TupleMissingField",
        "elision steps carry handles and generated schemas obtained from the raw document",
    ),
    (
        "crates/jbotci-output/src/json_elision.rs:InsertStep::Value",
        "elision steps carry handles and generated schemas obtained from the raw document",
    ),
    (
        "crates/jbotci-output/src/json_writer.rs:DocumentWriteStep::ArrayItems",
        "document writer frames carry valid handles and checked indentation state",
    ),
    (
        "crates/jbotci-output/src/json_writer.rs:DocumentWriteStep::CloseArray",
        "document writer frames carry valid handles and checked indentation state",
    ),
    (
        "crates/jbotci-output/src/json_writer.rs:DocumentWriteStep::CloseConstructor",
        "document writer frames carry valid handles and checked indentation state",
    ),
    (
        "crates/jbotci-output/src/json_writer.rs:DocumentWriteStep::CloseObject",
        "document writer frames carry valid handles and checked indentation state",
    ),
    (
        "crates/jbotci-output/src/json_writer.rs:DocumentWriteStep::ObjectFields",
        "document writer frames carry valid handles and checked indentation state",
    ),
    (
        "crates/jbotci-output/src/json_writer.rs:DocumentWriteStep::Value",
        "document writer frames carry valid handles and checked indentation state",
    ),
    (
        "crates/jbotci-output/src/json_writer.rs:WriteStep::ArrayItems",
        "value writer frames borrow valid JSON containers and checked indentation state",
    ),
    (
        "crates/jbotci-output/src/json_writer.rs:WriteStep::CloseArray",
        "value writer frames borrow valid JSON containers and checked indentation state",
    ),
    (
        "crates/jbotci-output/src/json_writer.rs:WriteStep::CloseConstructor",
        "value writer frames borrow valid JSON containers and checked indentation state",
    ),
    (
        "crates/jbotci-output/src/json_writer.rs:WriteStep::CloseObject",
        "value writer frames borrow valid JSON containers and checked indentation state",
    ),
    (
        "crates/jbotci-output/src/json_writer.rs:WriteStep::ObjectFields",
        "value writer frames borrow valid JSON containers and checked indentation state",
    ),
    (
        "crates/jbotci-output/src/json_writer.rs:WriteStep::Value",
        "value writer frames borrow valid JSON containers and checked indentation state",
    ),
    (
        "crates/jbotci-output/src/mekso/model.rs:MeksoExpr::Space",
        "the spacing variant carries no data",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:GentufaMeksoRun::Plain",
        "plain web runs carry annotated fragments without extra state rules",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:PhoneticError::OutputLimit",
        "The error carries an already validated byte limit.",
    ),
    (
        "crates/jbotci-gentufa/src/render.rs:GentufaLimit::Bytes",
        "The reason carries an already validated byte limit.",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:ExpandedInput::DictionaryWord",
        "The expansion plan selects this index from the dictionary that the builder uses.",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:ExpandedInput::FixedRafsi",
        "The builder accepts raw rafsi text so it can report invalid input.",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:ExpandedInput::FinalPart",
        "The payload is a validated final part.",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:ExpandedInput::KeptRafsi",
        "The payload is a validated kept rafsi.",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:ExpandedInput::UnlistedWord",
        "The builder accepts raw dictionary misses and tests their morphology.",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:ExpansionPlan::Plain",
        "The plan carries one expanded input.",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:FinalPartKind::FullBrivla",
        "The kind is a closed selector for a kept final part.",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:FinalPartKind::Gismu",
        "The kind is a closed selector for a kept final part.",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:FinalPartKind::GismuStem",
        "The kind is a closed selector for a kept final part.",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:FinalPartKind::NameRafsi",
        "The kind is a closed selector for a final part.",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:FinalPartKind::Rafsi",
        "The kind is a closed selector for a kept final part.",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:LujvoDecompositionOrigin::Cmevla",
        "The origin is a closed selector for a decomposition.",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:LujvoDecompositionOrigin::Lujvo",
        "The origin is a closed selector for a decomposition.",
    ),
    (
        "crates/jbotci-output/src/lib.rs:OutputError::Limit",
        "The error carries an already validated byte limit.",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllError::OutputLimit",
        "The error carries an already validated byte limit.",
    ),
    (
        "apps/jbotci/src/mcp/content.rs:ContentItem::Text",
        "The content contains a validated text representation.",
    ),
    (
        "apps/jbotci/src/mcp/content.rs:ToolText::Plain",
        "Every borrowed UTF-8 string is a valid text payload.",
    ),
    (
        "crates/jbotci-gentufa/src/render.rs:GentufaExportError::Limit",
        "The error names the diagram limit that refused the export.",
    ),
    (
        "crates/jbotci-output/src/lib.rs:OutputError::Render",
        "The error carries a renderer failure message.",
    ),
    (
        "apps/jbotci/src/mcp/content.rs:ToolPayloadView::Output",
        "The view borrows an existing tool output.",
    ),
    (
        "apps/jbotci/src/mcp/content.rs:ToolPayloadView::Error",
        "The view borrows the message and optional wire code.",
    ),
    (
        "apps/jbotci/src/mcp.rs:ToolCall::Cukta",
        "The variant holds the corresponding typed tool request.",
    ),
    (
        "apps/jbotci/src/mcp.rs:ToolCall::Vlacku",
        "The variant holds the corresponding typed tool request.",
    ),
    (
        "apps/jbotci/src/mcp.rs:ToolCall::Jvozba",
        "The variant holds the corresponding typed tool request.",
    ),
    (
        "apps/jbotci/src/mcp.rs:ToolCall::Vlasei",
        "The variant holds the corresponding typed tool request.",
    ),
    (
        "apps/jbotci/src/mcp.rs:ToolCall::Gentufa",
        "The variant holds the corresponding typed tool request.",
    ),
    (
        "apps/jbotci/src/mcp.rs:ToolCall::Gimfihi",
        "The variant holds the corresponding typed tool request.",
    ),
    (
        "apps/jbotci/src/mcp.rs:Dispatch::Immediate",
        "The dispatch variant carries its protocol value without an additional constraint.",
    ),
    (
        "apps/jbotci/src/mcp.rs:Dispatch::Resource",
        "The dispatch variant carries its protocol value without an additional constraint.",
    ),
    (
        "apps/jbotci/src/mcp.rs:Dispatch::Tool",
        "The dispatch variant carries its protocol value without an additional constraint.",
    ),
    (
        "apps/jbotci/src/mcp.rs:Dispatch::UnknownMethod",
        "The dispatch variant carries its protocol value without an additional constraint.",
    ),
    (
        "apps/jbotci/src/mcp.rs:Dispatch::InvalidVersion",
        "The dispatch variant carries its protocol value without an additional constraint.",
    ),
    (
        "apps/jbotci/src/mcp.rs:Dispatch::MissingMethod",
        "The dispatch variant carries its protocol value without an additional constraint.",
    ),
    (
        "apps/jbotci/src/mcp.rs:Dispatch::Notification",
        "The dispatch variant carries its protocol value without an additional constraint.",
    ),
    (
        "apps/jbotci-server/src/mcp.rs:ToolPayload::Output",
        "The result carries the tool output without another cross-field constraint.",
    ),
    (
        "apps/jbotci-server/src/mcp.rs:ToolPayload::Error",
        "The error carries a message and an optional stable code.",
    ),
    (
        "apps/jbotci-server/src/discord/assemble.rs:AssembleError::AttachmentName",
        "wraps a validated InvalidAttachmentName; nothing further to constrain",
    ),
    (
        "apps/jbotci-server/src/discord/assemble.rs:AssembleError::Bounds",
        "wraps a validated BoundsError; nothing further to constrain",
    ),
    (
        "apps/jbotci-server/src/discord/assemble.rs:AssembleError::Payload",
        "wraps a validated PayloadError; nothing further to constrain",
    ),
    (
        "apps/jbotci-server/src/discord/codec.rs:HeaderDecodeError::Malformed",
        "custom-id decode error carries only the offending schema or field name",
    ),
    (
        "apps/jbotci-server/src/discord/codec.rs:HeaderDecodeError::UnsupportedSchema",
        "custom-id decode error carries only the offending schema or field name",
    ),
    (
        "apps/jbotci-server/src/discord/codec.rs:InputBlockError::Malformed",
        "input-block decode error carries only the offending field or reason",
    ),
    (
        "apps/jbotci-server/src/discord/codec.rs:InputBlockError::UnexpectedField",
        "input-block decode error carries only the offending field or reason",
    ),
    (
        "apps/jbotci-server/src/discord/codec.rs:RebuildError::Oversize",
        "rebuild error reports the measured size; the bound is stated in its message",
    ),
    (
        "apps/jbotci-server/src/discord/codec.rs:RebuildError::State",
        "rebuild error wraps the typed request-state error unchanged",
    ),
    (
        "apps/jbotci-server/src/discord/components.rs:InteractionResponse::EphemeralText",
        "private text response; the ephemeral constructor bounds the text",
    ),
    (
        "apps/jbotci-server/src/discord/components.rs:InteractionResponse::Modal",
        "modal response wraps a validated modal",
    ),
    (
        "apps/jbotci-server/src/discord/components.rs:MessageComponent::ActionRow",
        "component wrapper delegates validity to the typed action row, which bounds its own buttons",
    ),
    (
        "apps/jbotci-server/src/discord/components.rs:MessageComponent::File",
        "component wrapper delegates validity to the typed file component",
    ),
    (
        "apps/jbotci-server/src/discord/components.rs:MessageComponent::MediaGallery",
        "component wrapper delegates validity to the typed gallery",
    ),
    (
        "apps/jbotci-server/src/discord/components.rs:MessageComponent::Section",
        "component wrapper delegates validity to the typed section",
    ),
    (
        "apps/jbotci-server/src/discord/components.rs:MessageComponent::TextDisplay",
        "component wrapper delegates validity to the typed text display",
    ),
    (
        "apps/jbotci-server/src/discord/components.rs:ModalComponent::Label",
        "modal component wrapper delegates validity to the typed labeled control",
    ),
    (
        "apps/jbotci-server/src/discord/components.rs:ModalComponent::TextDisplay",
        "modal component wrapper delegates validity to the typed text display",
    ),
    (
        "apps/jbotci-server/src/discord/components.rs:ModalControl::CheckboxGroup",
        "control wrapper delegates validity to the typed checkbox group",
    ),
    (
        "apps/jbotci-server/src/discord/components.rs:ModalControl::RadioGroup",
        "control wrapper delegates validity to the typed radio group",
    ),
    (
        "apps/jbotci-server/src/discord/components.rs:ModalControl::StringSelect",
        "control wrapper delegates validity to the typed string select",
    ),
    (
        "apps/jbotci-server/src/discord/components.rs:ModalControl::TextInput",
        "control wrapper delegates validity to the typed text input",
    ),
    (
        "apps/jbotci-server/src/discord/components.rs:PayloadError::DuplicateAttachmentName",
        "payload assembly error carries only the offending name",
    ),
    (
        "apps/jbotci-server/src/discord/components.rs:PayloadError::DuplicateCustomId",
        "payload assembly error carries only the offending id",
    ),
    (
        "apps/jbotci-server/src/discord/components.rs:PayloadError::TextBudget",
        "payload assembly error reports the measured units; the budget is stated in its message",
    ),
    (
        "apps/jbotci-server/src/discord/components.rs:PayloadError::TooManyComponents",
        "payload assembly error reports the measured counts",
    ),
    (
        "apps/jbotci-server/src/discord/components.rs:PayloadError::UnreferencedOrMissingAttachment",
        "payload assembly error carries only the offending name",
    ),
    (
        "apps/jbotci-server/src/discord/dedupe.rs:Admission::First",
        "carries the delivery ticket that protects the admitted id; every ticket is valid",
    ),
    (
        "apps/jbotci-server/src/discord/diagram.rs:DiagramError::Interrupted",
        "unit marker: the diagram stopped because the cancellation flag was set, and no image is returned",
    ),
    (
        "apps/jbotci-server/src/discord/diagram.rs:DiagramError::Render",
        "render error carries only the renderer's message",
    ),
    (
        "apps/jbotci-server/src/discord/diagram.rs:DiagramError::TooComplex",
        "error reports the measured block and column counts",
    ),
    (
        "apps/jbotci-server/src/discord/diagram.rs:DiagramError::TooLarge",
        "error reports the measured pixel dimensions",
    ),
    (
        "apps/jbotci-server/src/discord/diagram.rs:DiagramError::TooManyBytes",
        "error reports the measured byte count and the applied limit",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:Interaction::Command",
        "one kind of interaction, carrying the fields that kind sends; the reader refuses anything else before this exists",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:Interaction::Component",
        "one kind of interaction, carrying the fields that kind sends; the reader refuses anything else before this exists",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:Interaction::ModalSubmit",
        "one kind of interaction, carrying the fields that kind sends; the reader refuses anything else before this exists",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:Interaction::Ping",
        "one kind of interaction, carrying the fields that kind sends; the reader refuses anything else before this exists",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:RestError::Lane",
        "how a read of the published message ended; every outcome is a possible one and the caller decides what it means",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:RestError::NotCreatedYet",
        "how a read of the published message ended; every outcome is a possible one and the caller decides what it means",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:RestError::Transport",
        "how a read of the published message ended; every outcome is a possible one and the caller decides what it means",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:ResultError::Assemble",
        "why a result could not be produced; each case wraps an error that carries its own constraints",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:ResultError::Preflight",
        "why a result could not be produced; each case wraps an error that carries its own constraints",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:ResultError::Link",
        "why a result could not be produced; each case wraps an error that carries its own constraints",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:ResultError::Operation",
        "why a result could not be produced; each case wraps an error that carries its own constraints",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:PreflightError::Admission",
        "The variant carries a typed error before compute admission.",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:PreflightError::Invalid",
        "The variant carries a typed error before compute admission.",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:PreflightError::Limit",
        "The variant carries a typed error before compute admission.",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:StateError::Block",
        "why a published message could not be read back as a request; each case wraps an error that carries its own constraints",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:StateError::NoSettings",
        "why a published message could not be read back as a request; each case wraps an error that carries its own constraints",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:StateError::Rebuild",
        "why a published message could not be read back as a request; each case wraps an error that carries its own constraints",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:StateError::SourceUnavailable",
        "why a published message could not be read back as a request; each case wraps an error that carries its own constraints",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:WriteError::Ambiguous",
        "whether a failed write may still have landed; the reason is free text from the transport",
    ),
    (
        "apps/jbotci-server/src/discord/interaction.rs:WriteError::Failed",
        "whether a failed write may still have landed; the reason is free text from the transport",
    ),
    (
        "apps/jbotci-server/src/discord/modal.rs:SubmissionError::CollisionCount",
        "the control name, the offending value and the counts are what the refused submission reports; every combination is a possible report, and SubmissionError is matched as a plain enum by the interaction shell",
    ),
    (
        "apps/jbotci-server/src/discord/modal.rs:SubmissionError::DuplicateControl",
        "the control name, the offending value and the counts are what the refused submission reports; every combination is a possible report, and SubmissionError is matched as a plain enum by the interaction shell",
    ),
    (
        "apps/jbotci-server/src/discord/modal.rs:SubmissionError::EmptyField",
        "the control name, the offending value and the counts are what the refused submission reports; every combination is a possible report, and SubmissionError is matched as a plain enum by the interaction shell",
    ),
    (
        "apps/jbotci-server/src/discord/modal.rs:SubmissionError::MissingControl",
        "the control name, the offending value and the counts are what the refused submission reports; every combination is a possible report, and SubmissionError is matched as a plain enum by the interaction shell",
    ),
    (
        "apps/jbotci-server/src/discord/modal.rs:SubmissionError::NonTextValue",
        "the control name, the offending value and the counts are what the refused submission reports; every combination is a possible report, and SubmissionError is matched as a plain enum by the interaction shell",
    ),
    (
        "apps/jbotci-server/src/discord/modal.rs:SubmissionError::Oversize",
        "the control name, the offending value and the counts are what the refused submission reports; every combination is a possible report, and SubmissionError is matched as a plain enum by the interaction shell",
    ),
    (
        "apps/jbotci-server/src/discord/modal.rs:SubmissionError::ShapeCount",
        "the control name, the offending value and the counts are what the refused submission reports; every combination is a possible report, and SubmissionError is matched as a plain enum by the interaction shell",
    ),
    (
        "apps/jbotci-server/src/discord/modal.rs:SubmissionError::TooManyValues",
        "the control name, the offending value and the counts are what the refused submission reports; every combination is a possible report, and SubmissionError is matched as a plain enum by the interaction shell",
    ),
    (
        "apps/jbotci-server/src/discord/modal.rs:SubmissionError::UnknownValue",
        "the control name, the offending value and the counts are what the refused submission reports; every combination is a possible report, and SubmissionError is matched as a plain enum by the interaction shell",
    ),
    (
        "apps/jbotci-server/src/discord/modal.rs:SubmissionError::WrongValueType",
        "the control name, the offending value and the counts are what the refused submission reports; every combination is a possible report, and SubmissionError is matched as a plain enum by the interaction shell",
    ),
    (
        "apps/jbotci-server/src/discord/modal.rs:SubmittedValue::Selected",
        "one control's answer as Discord sent it: the values are checked against the control's own options when the request is read",
    ),
    (
        "apps/jbotci-server/src/discord/modal.rs:SubmittedValue::Text",
        "one control's answer as Discord sent it: any string is a possible answer",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:CuktaOutcome::Contents",
        "contents outcome lists typed chapter entries whose own invariant holds",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:CuktaOutcome::Example",
        "example outcome wraps a CLL example validated by the CLL crate",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:CuktaOutcome::NotFound",
        "not-found outcome carries the kind and the reference the user typed",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:CuktaOutcome::Search",
        "search outcome wraps a paged result whose own invariant holds",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:CuktaOutcome::Section",
        "section outcome carries CLL blocks validated by the CLL crate",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:CuktaOutcome::Unavailable",
        "unavailable outcome carries the embedding worker's reason text",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:GimfihiOutcome::Candidates",
        "candidates outcome wraps shared gimfihi output and a paged result with their own invariants",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:GimfihiOutcome::Setup",
        "setup outcome carries the preset and its language list from the shared preset table",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:GimfihiPlan::Compose",
        "plan wraps a shared gimfihi request the resolver has already validated",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:GimfihiPlan::Setup",
        "plan carries only the optional preset",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:JvozbaInputError::Interrupted",
        "unit marker: compound segmentation stopped because the cancellation flag was set",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:JvozbaInputError::Invalid",
        "payload is a request-validation error that already carries its own invariant",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:OperationError::Diagram",
        "error wraps the typed diagram error unchanged",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:OperationError::Internal",
        "error carries only a message",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:OperationError::Search",
        "The closed cause identifies the search failure.",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:OperationError::Invalid",
        "error wraps the typed validation error unchanged",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:OperationError::Page",
        "error wraps the typed page error unchanged",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:OperationError::Work",
        "error wraps the typed admission error unchanged",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:RequestValidationError::CuktaQueryRequired",
        "the mode the reader chose without saying what to look for; every mode that needs a query is a possible report",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:RequestValidationError::Dialect",
        "validation error carries the dialect parser's message",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:RequestValidationError::EmptyField",
        "validation error names the blank field",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:RequestValidationError::GimfihiSources",
        "validation error carries the shared parser/resolver messages",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:RequestValidationError::JvozbaParts",
        "validation error carries the morphology parser's message",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:ToolOutcome::Cukta",
        "outcome wrapper delegates validity to the typed cukta outcome",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:ToolOutcome::Gentufa",
        "outcome wrapper delegates validity to the typed gentufa outcome",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:ToolOutcome::Gimfihi",
        "outcome wrapper delegates validity to the typed gimfihi outcome",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:ToolOutcome::Jvozba",
        "outcome wrapper delegates validity to the typed jvozba outcome",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:ToolOutcome::Vlacku",
        "outcome wrapper delegates validity to the typed vlacku outcome",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:ToolOutcome::Vlasei",
        "outcome wrapper delegates validity to the shared vlasei analysis",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:ToolOutcome::Vlatai",
        "outcome wrapper delegates validity to the shared vlatai report",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:VlackuOutcome::Results",
        "results outcome wraps a paged result and search diagnostics; valid_missing is derived by the operation",
    ),
    (
        "apps/jbotci-server/src/discord/operations.rs:VlackuOutcome::Unavailable",
        "unavailable outcome carries the embedding worker's reason text",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:DiscordRequest::Cukta",
        "Discord request wrapper delegates payload validity to the typed per-tool request",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:DiscordRequest::Gentufa",
        "Discord request wrapper delegates payload validity to the typed per-tool request",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:DiscordRequest::Gimfihi",
        "Discord request wrapper delegates payload validity to the typed per-tool request",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:DiscordRequest::Jvozba",
        "Discord request wrapper delegates payload validity to the typed per-tool request",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:DiscordRequest::Vlacku",
        "Discord request wrapper delegates payload validity to the typed per-tool request",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:DiscordRequest::Vlasei",
        "Discord request wrapper delegates payload validity to the typed per-tool request",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:DiscordRequest::Vlatai",
        "Discord request wrapper delegates payload validity to the typed per-tool request",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:RequestStateError::FieldLayout",
        "state rebuild error carries only the offending identifiers for its message",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:RequestStateError::LegacyPartsTooLong",
        "state rebuild error carries only the offending identifiers for its message",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:RequestStateError::MissingField",
        "state rebuild error carries only the offending identifiers for its message",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:RequestStateError::UnknownEnumValue",
        "state rebuild error carries only the offending identifiers for its message",
    ),
    (
        "apps/jbotci-server/src/discord/request.rs:RequestStateError::UnknownOptionBits",
        "state rebuild error carries only the offending identifiers for its message",
    ),
    (
        "apps/jbotci-server/src/discord/schema.rs:CommandDecodeError::DuplicateOption",
        "user-facing decode error carries only descriptive payload; any value is a valid report",
    ),
    (
        "apps/jbotci-server/src/discord/schema.rs:CommandDecodeError::EmptyText",
        "user-facing decode error carries only descriptive payload; any value is a valid report",
    ),
    (
        "apps/jbotci-server/src/discord/schema.rs:CommandDecodeError::InvalidChoice",
        "user-facing decode error carries only descriptive payload; any value is a valid report",
    ),
    (
        "apps/jbotci-server/src/discord/schema.rs:CommandDecodeError::MissingRequiredOption",
        "user-facing decode error carries only descriptive payload; any value is a valid report",
    ),
    (
        "apps/jbotci-server/src/discord/schema.rs:CommandDecodeError::NotJbotci",
        "user-facing decode error carries only descriptive payload; any value is a valid report",
    ),
    (
        "apps/jbotci-server/src/discord/schema.rs:CommandDecodeError::OversizeText",
        "user-facing decode error carries only descriptive payload; any value is a valid report",
    ),
    (
        "apps/jbotci-server/src/discord/schema.rs:CommandDecodeError::UnknownOption",
        "user-facing decode error carries only descriptive payload; any value is a valid report",
    ),
    (
        "apps/jbotci-server/src/discord/schema.rs:CommandDecodeError::UnknownSubcommand",
        "user-facing decode error carries only descriptive payload; any value is a valid report",
    ),
    (
        "apps/jbotci-server/src/discord/schema.rs:CommandDecodeError::WrongOptionType",
        "user-facing decode error carries only descriptive payload; any value is a valid report",
    ),
    (
        "apps/jbotci-server/src/discord/schema.rs:SlashOptionKind::Choice",
        "choice option kind names a closed choice source enum with no further constraint",
    ),
    (
        "apps/jbotci-server/src/discord/transport.rs:TransportError::Ambiguous",
        "transport error carries only a descriptive reason",
    ),
    (
        "apps/jbotci-server/src/discord/transport.rs:TransportError::BadResponse",
        "transport error carries only a descriptive reason",
    ),
    (
        "apps/jbotci-server/src/discord/transport.rs:TransportError::NotSent",
        "transport error carries only a descriptive reason",
    ),
    (
        "apps/jbotci-server/src/discord/transport.rs:TransportError::Rejected",
        "transport error carries the HTTP status and body Discord returned",
    ),
    (
        "apps/jbotci-server/src/work.rs:WorkError::Overloaded",
        "admission error names the lane it concerns",
    ),
    (
        "apps/jbotci-server/src/work.rs:WorkError::Panicked",
        "admission error names the lane it concerns",
    ),
    (
        "apps/jbotci-server/src/work.rs:WorkError::TimedOut",
        "admission error names the lane it concerns",
    ),
    (
        "apps/jbotci-server/src/work.rs:WorkError::WaitTimedOut",
        "admission error names the lane it concerns",
    ),
    (
        "apps/jbotci-server/src/lib.rs:EmbeddingJob::Cukta",
        "a rendered tool request paired with its typed reply channel; the request type validates itself",
    ),
    (
        "apps/jbotci-server/src/lib.rs:EmbeddingJob::CuktaSearch",
        "query and count are validated types paired with the typed reply channel; the target filter admits every combination",
    ),
    (
        "apps/jbotci-server/src/lib.rs:EmbeddingJob::Vlacku",
        "a rendered tool request paired with its typed reply channel; the request type validates itself",
    ),
    (
        "apps/jbotci-server/src/lib.rs:EmbeddingJob::VlackuHits",
        "query, count and options are validated types (SearchQuery, NonZeroUsize, VlackuSearchOptions) paired with the typed reply channel",
    ),
    (
        "apps/jbotci-server/src/lib.rs:EmbeddingSearchCache::Loaded",
        "loaded embedding cache validity is owned by the native embedding service type",
    ),
    (
        "apps/jbotci-server/src/lib.rs:EmbeddingSearchCache::Unavailable",
        "unavailable embedding cache stores a validated cached error message",
    ),
    (
        "apps/jbotci-server/src/lib.rs:EmbeddingSearchCache::Unloaded",
        "embedding search cache starts empty and is initialized on first semantic tool use",
    ),
    (
        "apps/jbotci-server/src/lib.rs:SemanticSearchError::Lane",
        "wraps a WorkError; nothing further to constrain",
    ),
    (
        "apps/jbotci-server/src/lib.rs:SemanticSearchError::Embedding",
        "The shared error retains the typed embedding failure.",
    ),
    (
        "apps/jbotci-server/src/lib.rs:SemanticSearchError::Unavailable",
        "The shared error retains the typed load failure.",
    ),
    (
        "apps/jbotci/src/commands/gentufa.rs:GentufaSyntaxStage::MorphologyFailed",
        "failed segmentation carries no payload; the owning analysis pins that its diagnostics are non-empty",
    ),
    (
        "apps/jbotci/src/commands/gentufa.rs:GentufaSyntaxStage::Parsed",
        "parsed stage delegates validity to the typed syntax recovery parse built from its words",
    ),
    (
        "apps/jbotci/src/lib.rs:CliUsePrecomputed::Always",
        "CLI setup precomputed-pack policy is a closed clap value selector with no payload",
    ),
    (
        "apps/jbotci/src/lib.rs:CliUsePrecomputed::Auto",
        "CLI setup precomputed-pack policy is a closed clap value selector with no payload",
    ),
    (
        "apps/jbotci/src/lib.rs:CliUsePrecomputed::Never",
        "CLI setup precomputed-pack policy is a closed clap value selector with no payload",
    ),
    (
        "apps/jbotci/src/lib.rs:Command::Cukta",
        "CLI enum delegates validation to clap and command option structs",
    ),
    (
        "apps/jbotci/src/lib.rs:Command::Gentufa",
        "CLI enum delegates validation to clap and command option structs",
    ),
    (
        "apps/jbotci/src/lib.rs:Command::Gimfihi",
        "CLI enum delegates validation to clap and gimfihi option handling",
    ),
    (
        "apps/jbotci/src/lib.rs:Command::Jvozba",
        "CLI enum delegates validation to clap and command option structs",
    ),
    (
        "apps/jbotci/src/lib.rs:Command::Lsp",
        "CLI LSP command is a unit variant with no payload state to constrain",
    ),
    (
        "apps/jbotci/src/lib.rs:Command::Setup",
        "CLI enum delegates validation to clap and setup option handling",
    ),
    (
        "apps/jbotci/src/lib.rs:Command::Vlacku",
        "CLI enum delegates validation to clap and command option structs",
    ),
    (
        "apps/jbotci/src/lib.rs:Command::Vlasei",
        "CLI enum delegates validation to clap and command option structs",
    ),
    (
        "apps/jbotci/src/lib.rs:Command::Vlatai",
        "CLI enum delegates validation to clap and command option structs",
    ),
    (
        "apps/jbotci/src/lib.rs:GimfihiCliNormalizer::CandidateSide",
        "CLI ALINE normalizer is a closed selector mapped directly to the phonetic parameter set",
    ),
    (
        "apps/jbotci/src/lib.rs:GimfihiCliNormalizer::SourceSide",
        "CLI ALINE normalizer is a closed selector mapped directly to the phonetic parameter set",
    ),
    (
        "apps/jbotci/src/lib.rs:GimfihiCliNormalizer::Symmetric",
        "CLI ALINE normalizer is a closed selector mapped directly to the phonetic parameter set",
    ),
    (
        "apps/jbotci/src/lib.rs:GimfihiCliScorer::Classic",
        "CLI gimfihi scorer is a closed selector mapped directly to the typed scoring mode",
    ),
    (
        "apps/jbotci/src/lib.rs:GimfihiCliScorer::Phonetic",
        "CLI gimfihi scorer is a closed selector mapped directly to the typed scoring mode",
    ),
    (
        "apps/jbotci/src/lib.rs:IndentationSupport::AnyWidth",
        "The unit variant is a closed indentation-support mode with no payload.",
    ),
    (
        "apps/jbotci/src/lib.rs:IndentationSupport::CompactOnly",
        "The unit variant is a closed indentation-support mode with no payload.",
    ),
    (
        "apps/jbotci/src/lib.rs:IndentationSupport::None",
        "The unit variant is a closed indentation-support mode with no payload.",
    ),
    (
        "apps/jbotci/src/lsp.rs:DocumentWait::Ready",
        "the ready variant carries the stored document value",
    ),
    (
        "apps/jbotci/src/lsp.rs:StructureBracketsInitialization::Enabled",
        "the boolean wire variant directly represents every valid structure-bracket enablement state",
    ),
    (
        "apps/jbotci/src/lsp.rs:StructureBracketsInitialization::Profile",
        "the structure profile wire variant delegates validity to DecorationProfile",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolAlineNormalizer::CandidateSide",
        "MCP ALINE normalizer is a closed selector mapped directly to the CLI normalizer",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolAlineNormalizer::SourceSide",
        "MCP ALINE normalizer is a closed selector mapped directly to the CLI normalizer",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolAlineNormalizer::Symmetric",
        "MCP ALINE normalizer is a closed selector mapped directly to the CLI normalizer",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolCollisionScope::All",
        "MCP/Discord gimfi'i collision scope is a closed selector mapped directly to CLI collision scopes",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolCollisionScope::None",
        "MCP/Discord gimfi'i collision scope is a closed selector mapped directly to CLI collision scopes",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolCollisionScope::Official",
        "MCP/Discord gimfi'i collision scope is a closed selector mapped directly to CLI collision scopes",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolCuktaFormat::Html",
        "MCP/Discord cukta output format is a closed selector mapped directly to CLI render formats",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolCuktaFormat::Markdown",
        "MCP/Discord cukta output format is a closed selector mapped directly to CLI render formats",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolCuktaFormat::Raw",
        "MCP/Discord cukta output format is a closed selector mapped directly to CLI render formats",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolCuktaMode::Example",
        "MCP/Discord cukta mode is a closed selector mapped directly to CLI lookup modes",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolCuktaMode::Meaning",
        "MCP/Discord cukta mode is a closed selector mapped directly to CLI lookup modes",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolCuktaMode::Section",
        "MCP/Discord cukta mode is a closed selector mapped directly to CLI lookup modes",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolCuktaMode::Toc",
        "MCP/Discord cukta mode is a closed selector mapped directly to CLI lookup modes",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolCuktaMode::Word",
        "MCP/Discord cukta mode is a closed selector mapped directly to CLI lookup modes",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolCuktaSearchResultKind::Example",
        "MCP cukta target is a closed selector of CLL content kinds mapped to CLI target filters",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolCuktaSearchResultKind::Paragraph",
        "MCP cukta target is a closed selector of CLL content kinds mapped to CLI target filters",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolCuktaSearchResultKind::Section",
        "MCP cukta target is a closed selector of CLL content kinds mapped to CLI target filters",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolGentufaFormat::Brackets",
        "MCP/Discord gentufa output format is a closed selector mapped directly to CLI render formats",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolGentufaFormat::Json",
        "MCP/Discord gentufa output format is a closed selector mapped directly to CLI render formats",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolGentufaFormat::MeksoGfm",
        "MCP/Discord gentufa output format is a closed selector mapped directly to CLI render formats",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolGentufaFormat::MeksoMathml",
        "MCP/Discord gentufa output format is a closed selector mapped directly to CLI render formats",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolGentufaFormat::Plain",
        "MCP/Discord gentufa output format is a closed selector mapped directly to CLI render formats",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolGentufaFormat::Png",
        "MCP/Discord gentufa output format is a closed selector mapped directly to CLI render formats",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolGentufaFormat::Raw",
        "MCP/Discord gentufa output format is a closed selector mapped directly to CLI render formats",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolGentufaFormat::Svg",
        "MCP/Discord gentufa output format is a closed selector mapped directly to CLI render formats",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolGentufaFormat::Tree",
        "MCP/Discord gentufa output format is a closed selector mapped directly to CLI render formats",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolGimfihiFormat::Json",
        "MCP/Discord gimfi'i output format is a closed selector mapped directly to CLI render formats",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolGimfihiFormat::Table",
        "MCP/Discord gimfi'i output format is a closed selector mapped directly to CLI render formats",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolGimfihiScorer::Classic",
        "MCP gimfihi scorer is a closed selector mapped directly to the CLI scorer",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolGimfihiScorer::Phonetic",
        "MCP gimfihi scorer is a closed selector mapped directly to the CLI scorer",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolJvozbaMode::Cmevla",
        "MCP/Discord jvozba mode is a closed selector mapped directly to CLI composition modes",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolJvozbaMode::Lujvo",
        "MCP/Discord jvozba mode is a closed selector mapped directly to CLI composition modes",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolJvozbaPartKind::FixedRafsi",
        "MCP/Discord jvozba part kind is a closed selector whose payload text is carried by ToolJvozbaPart",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolJvozbaPartKind::Word",
        "MCP/Discord jvozba part kind is a closed selector whose payload text is carried by ToolJvozbaPart",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolVlackuMode::Lujvo",
        "MCP/Discord vlacku mode is a closed selector mapped directly to explicit dictionary search modes",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolVlackuMode::Meaning",
        "MCP/Discord vlacku mode is a closed selector mapped directly to explicit dictionary search modes",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolVlackuMode::Rafsi",
        "MCP/Discord vlacku mode is a closed selector mapped directly to explicit dictionary search modes",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolVlackuMode::Sound",
        "MCP/Discord vlacku mode is a closed selector mapped directly to explicit dictionary search modes",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolVlackuMode::Word",
        "MCP/Discord vlacku mode is a closed selector mapped directly to explicit dictionary search modes",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolVlaseiFormat::Brackets",
        "MCP/Discord vlasei output format is a closed selector mapped directly to CLI render formats",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolVlaseiFormat::Ipa",
        "MCP/Discord vlasei output format is a closed selector mapped directly to CLI render formats",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolVlaseiFormat::Json",
        "MCP/Discord vlasei output format is a closed selector mapped directly to CLI render formats",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolVlaseiFormat::Raw",
        "MCP/Discord vlasei output format is a closed selector mapped directly to CLI render formats",
    ),
    (
        "apps/jbotci/src/tool.rs:ToolVlaseiFormat::Tree",
        "MCP/Discord vlasei output format is a closed selector mapped directly to CLI render formats",
    ),
    (
        "crates/bityzba/tests/contract_scanner/complete/src/lib.rs:DataChoice::Present",
        "contract scanner fixture must contain an accepted no-op marker",
    ),
    (
        "crates/bityzba/tests/contract_scanner/redundant_true/src/lib.rs:AllTrueArms::Left",
        "contract scanner fixture keeps a true variant arm so a per-variant true marker stays accepted",
    ),
    (
        "crates/bityzba/tests/contract_scanner/redundant_true/src/lib.rs:AllTrueArms::Right",
        "contract scanner fixture keeps a true variant arm so a per-variant true marker stays accepted",
    ),
    (
        "crates/bityzba/tests/contract_scanner/redundant_true/src/lib.rs:MixedArms::Empty",
        "contract scanner fixture keeps a true variant arm so a per-variant true marker stays accepted",
    ),
    (
        "crates/bityzba/tests/contract_scanner/redundant_true/src/lib.rs:RedundantAllTrueGlobal::Error",
        "contract scanner fixture keeps a true variant arm so a per-variant true marker stays accepted",
    ),
    (
        "crates/bityzba/tests/contract_scanner/redundant_true/src/lib.rs:RedundantAllTrueGlobal::Valid",
        "contract scanner fixture keeps a true variant arm so a per-variant true marker stays accepted",
    ),
    (
        "crates/bityzba/tests/contract_scanner/redundant_true/src/lib.rs:RedundantGlobalEnum::Empty",
        "contract scanner fixture keeps a true variant arm so a per-variant true marker stays accepted",
    ),
    (
        "crates/bityzba/tests/contract_scanner/redundant_true/src/lib.rs:MacroChoice::Child",
        "contract scanner fixture keeps a true variant arm inside tree_model! so a per-variant true marker stays accepted",
    ),
    (
        "crates/bityzba/tests/contract_scanner/redundant_true/src/lib.rs:MacroChoice::Named",
        "contract scanner fixture keeps a true variant arm inside tree_model! so a per-variant true marker stays accepted",
    ),
    (
        "crates/bityzba/tests/contract_scanner/tree_model_positions/src/lib.rs:ClosurePair::Value",
        "contract scanner fixture keeps a true variant arm inside a closure tree_model! so a per-variant true marker stays accepted",
    ),
    (
        "crates/bityzba/tests/contract_scanner/tree_model_positions/src/lib.rs:FunctionPair::Value",
        "contract scanner fixture keeps a true variant arm inside a function-body tree_model! so a per-variant true marker stays accepted",
    ),
    (
        "crates/bityzba/tests/contract_scanner/tree_model_positions/src/lib.rs:ModulePair::Value",
        "contract scanner fixture keeps a true variant arm inside a module tree_model! so a per-variant true marker stays accepted",
    ),
    (
        "crates/bityzba/tests/type_invariant.rs:PlainChoice::Named",
        "bityzba fixture covers plain enum arm marker behavior",
    ),
    (
        "crates/bityzba/tests/type_invariant.rs:Tree::Branch",
        "bityzba fixture intentionally exercises audited no-op enum arm syntax",
    ),
    (
        "crates/bityzba/tests/ui/fail/enum_duplicate_variant_invariant.rs:Choice::Named",
        "trybuild failure fixture intentionally uses placeholder syntax",
    ),
    (
        "crates/bityzba/tests/ui/fail/enum_tuple_variant_requires_pattern.rs:Value::Pair",
        "trybuild failure fixture intentionally uses placeholder syntax",
    ),
    (
        "crates/bityzba/tests/ui/fail/enum_unknown_variant_invariant.rs:Choice::Missing",
        "trybuild failure fixture intentionally uses placeholder syntax",
    ),
    (
        "crates/bityzba/tests/ui/fail/enum_unknown_variant_invariant.rs:Choice::Named",
        "trybuild failure fixture intentionally uses placeholder syntax",
    ),
    (
        "crates/bityzba/tests/ui/pass/enum_tuple_variant_suggested_pattern.rs:Value::Pair",
        "trybuild pass fixture compiles the placeholder arm that the missing-invariant error suggests",
    ),
    (
        "crates/jbotci-cll/build.rs:EmbeddedDivision::Chapter",
        "the vendored chapter number is a NonZeroU16, so the variant data already expresses its positivity",
    ),
    (
        "crates/jbotci-cll/src/ebnf.rs:CllEbnfToken::ElidableTerminator",
        "EBNF presentation tokens are generated by the CLL grammar tokenizer before rendering",
    ),
    (
        "crates/jbotci-cll/src/ebnf.rs:CllEbnfToken::Hash",
        "EBNF presentation tokens are generated by the CLL grammar tokenizer before rendering",
    ),
    (
        "crates/jbotci-cll/src/ebnf.rs:CllEbnfToken::Nonterminal",
        "EBNF presentation tokens are generated by the CLL grammar tokenizer before rendering",
    ),
    (
        "crates/jbotci-cll/src/ebnf.rs:CllEbnfToken::Operator",
        "EBNF presentation tokens are generated by the CLL grammar tokenizer before rendering",
    ),
    (
        "crates/jbotci-cll/src/ebnf.rs:CllEbnfToken::Terminal",
        "EBNF presentation tokens are generated by the CLL grammar tokenizer before rendering",
    ),
    (
        "crates/jbotci-cll/src/ebnf.rs:CllEbnfToken::Text",
        "EBNF presentation tokens are generated by the CLL grammar tokenizer before rendering",
    ),
    (
        "crates/jbotci-cll/src/import.rs:ElementDisposition::Block",
        "test-only inventory data whose every field is a probe or an expected name; `every_inventoried_element_is_treated_as_the_inventory_declares` runs each entry through the real importer, so a malformed probe or empty expectation fails there rather than at construction",
    ),
    (
        "crates/jbotci-cll/src/import.rs:ElementDisposition::Consumed",
        "test-only inventory data whose every field is a probe or an expected name; `every_inventoried_element_is_treated_as_the_inventory_declares` runs each entry through the real importer, so a malformed probe or empty expectation fails there rather than at construction",
    ),
    (
        "crates/jbotci-cll/src/import.rs:ElementDisposition::Division",
        "test-only inventory data whose every field is a probe or an expected name; `every_inventoried_element_is_treated_as_the_inventory_declares` runs each entry through the real importer, so a malformed probe or empty expectation fails there rather than at construction",
    ),
    (
        "crates/jbotci-cll/src/import.rs:ElementDisposition::Flattened",
        "test-only inventory data whose every field is a probe or an expected name; `every_inventoried_element_is_treated_as_the_inventory_declares` runs each entry through the real importer, so a malformed probe or empty expectation fails there rather than at construction",
    ),
    (
        "crates/jbotci-cll/src/import.rs:ElementDisposition::Ignored",
        "test-only inventory data whose every field is a probe or an expected name; `every_inventoried_element_is_treated_as_the_inventory_declares` runs each entry through the real importer, so a malformed probe or empty expectation fails there rather than at construction",
    ),
    (
        "crates/jbotci-cll/src/import.rs:ElementDisposition::IndexKey",
        "test-only inventory data whose every field is a probe or an expected name; `every_inventoried_element_is_treated_as_the_inventory_declares` runs each entry through the real importer, so a malformed probe or empty expectation fails there rather than at construction",
    ),
    (
        "crates/jbotci-cll/src/import.rs:ElementDisposition::Inline",
        "test-only inventory data whose every field is a probe or an expected name; `every_inventoried_element_is_treated_as_the_inventory_declares` runs each entry through the real importer, so a malformed probe or empty expectation fails there rather than at construction",
    ),
    (
        "crates/jbotci-cll/src/import.rs:ElementDisposition::Structural",
        "test-only inventory data whose every field is a probe or an expected name; `every_inventoried_element_is_treated_as_the_inventory_declares` runs each entry through the real importer, so a malformed probe or empty expectation fails there rather than at construction",
    ),
    (
        "crates/jbotci-cll/src/import.rs:ElementDisposition::Transparent",
        "test-only inventory data whose every field is a probe or an expected name; `every_inventoried_element_is_treated_as_the_inventory_declares` runs each entry through the real importer, so a malformed probe or empty expectation fails there rather than at construction",
    ),
    (
        "crates/jbotci-cll/src/math.rs:HorizontalItem::Piece",
        "A piece holds any rendered fragment. Its text and height have no further constraint.",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllBlock::BlockQuote",
        "CLL content blocks are parsed presentation variants generated only by the DocBook loader",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllBlock::CmavoList",
        "CLL content blocks are parsed presentation variants generated only by the DocBook loader",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllBlock::Code",
        "CLL content blocks are parsed presentation variants generated only by the DocBook loader",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllBlock::Definition",
        "CLL content blocks are parsed presentation variants generated only by the DocBook loader",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllBlock::DisplayMath",
        "CLL content blocks are parsed presentation variants generated only by the DocBook loader",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllBlock::Ebnf",
        "CLL content blocks are parsed presentation variants generated only by the DocBook loader",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllBlock::Example",
        "CLL content blocks are parsed presentation variants generated only by the DocBook loader",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllBlock::GrammarTemplate",
        "CLL content blocks are parsed presentation variants generated only by the DocBook loader",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllBlock::Heading",
        "CLL content blocks are parsed presentation variants generated only by the DocBook loader",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllBlock::InterlinearGloss",
        "CLL content blocks are parsed presentation variants generated only by the DocBook loader",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllBlock::List",
        "CLL content blocks are parsed presentation variants generated only by the DocBook loader",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllBlock::Lojbanization",
        "CLL content blocks are parsed presentation variants generated only by the DocBook loader",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllBlock::LujvoMaking",
        "CLL content blocks are parsed presentation variants generated only by the DocBook loader",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllBlock::Media",
        "CLL content blocks are parsed presentation variants generated only by the DocBook loader",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllBlock::Paragraph",
        "CLL content blocks are parsed presentation variants generated only by the DocBook loader",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllBlock::Rule",
        "CLL content blocks are parsed presentation variants generated only by the DocBook loader",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllBlock::SimpleListTable",
        "CLL content blocks are parsed presentation variants generated only by the DocBook loader",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllBlock::Table",
        "CLL content blocks are parsed presentation variants generated only by the DocBook loader",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllBlock::VariableList",
        "CLL content blocks are parsed presentation variants generated only by the DocBook loader",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllCmavoListCell::Other",
        "the variant records an ordinary cmavo-list column, and the inlines carry the cell text",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllDivision::Appendix",
        "an appendix is designated by its title alone, so the variant deliberately carries no number",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllDivision::Chapter",
        "the chapter number is a NonZeroU16, so the variant data already expresses its positivity",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllError::Load",
        "CLL errors carry renderer/loader diagnostic text without additional semantic invariants",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllError::NotFound",
        "CLL errors carry renderer/loader diagnostic text without additional semantic invariants",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllError::Parse",
        "CLL errors carry renderer/loader diagnostic text without additional semantic invariants",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllInline::Anchor",
        "CLL inline variants are generated from normalized DocBook inline nodes",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllInline::CiteTitle",
        "CLL inline variants are generated from normalized DocBook inline nodes",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllInline::Code",
        "CLL inline variants are generated from normalized DocBook inline nodes",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllInline::Elidable",
        "CLL inline variants are generated from normalized DocBook inline nodes",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllInline::Emphasis",
        "CLL inline variants are generated from normalized DocBook inline nodes",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllInline::InlineMath",
        "CLL inline variants are generated from normalized DocBook inline nodes",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllInline::LanguageSpan",
        "CLL inline variants are generated from normalized DocBook inline nodes",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllInline::Link",
        "CLL inline variants are generated from normalized DocBook inline nodes",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllInline::Place",
        "The place is a validated CllPlace.",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllInline::Quote",
        "CLL inline variants are generated from normalized DocBook inline nodes",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllInline::Subscript",
        "CLL inline variants are generated from normalized DocBook inline nodes",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllInline::Superscript",
        "CLL inline variants are generated from normalized DocBook inline nodes",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllInline::Text",
        "CLL inline variants are generated from normalized DocBook inline nodes",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllInterlinearLine::Note",
        "The note is a validated CllInterlinearNote.",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllInterlinearLine::Row",
        "The row is a validated CllInterlinearRow.",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllLanguageSpanKind::ForeignPhrase",
        "The optional role is already a typed CLL phrase role.",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllLanguageSpanKind::Phrase",
        "The required field already enforces the presence of a typed CLL phrase role.",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllRenderTarget::Html",
        "the HTML target carries one link mode, and every value of that mode is valid",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllRenderTarget::Markdown",
        "the Markdown target carries one dialect, and every value of that dialect is valid",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllSectionNumber::Section",
        "the chapter and the section index are NonZeroU16 and NonZeroUsize, so the variant data already expresses that the book counts both from one",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllSectionNumber::Subsection",
        "the chapter, section and index are NonZero, so every value names a real subsection",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllSectionNumber::WholeChapter",
        "the chapter is a NonZeroU16, so the variant data already expresses its positivity",
    ),
    (
        "crates/jbotci-cll/src/model.rs:CllSectionNumberError::Invalid",
        "the rejected text is reproduced verbatim, and the empty string is itself one of the inputs this error reports",
    ),
    (
        "crates/jbotci-cll/src/search.rs:CuktaRequest::Example",
        "cukta request variants are validated from CLI/web mode parsing before execution",
    ),
    (
        "crates/jbotci-cll/src/search.rs:CuktaRequest::Search",
        "cukta request variants are validated from CLI/web mode parsing before execution",
    ),
    (
        "crates/jbotci-cll/src/search.rs:CuktaRequest::Section",
        "cukta request variants are validated from CLI/web mode parsing before execution",
    ),
    (
        "crates/jbotci-cll/src/visitor.rs:ShownRunItem::Text",
        "a run item holds shown text, and any text, empty text included, can be shown",
    ),
    (
        "crates/jbotci-source/src/indexed.rs:SourceText::Borrowed",
        "The borrow refers to a valid immutable UTF-8 string.",
    ),
    (
        "crates/jbotci-source/src/indexed.rs:SourceText::Owned",
        "The shared string contains valid immutable UTF-8 text.",
    ),
    (
        "crates/jbotci-source/src/indexed.rs:SourceOffsetError::ByteOffsetNotCharBoundary",
        "diagnostic enum records rejected UTF-8 boundary inputs",
    ),
    (
        "crates/jbotci-source/src/indexed.rs:SourceOffsetError::ByteOffsetOutOfBounds",
        "diagnostic enum records rejected source offsets",
    ),
    (
        "crates/jbotci-source/src/indexed.rs:SourceOffsetError::CharOffsetOutOfBounds",
        "diagnostic enum records rejected source offsets",
    ),
    (
        "crates/jbotci-source/src/indexed.rs:SourceOffsetError::SourceLocation",
        "error wrapper delegates validity to SourceLocationError",
    ),
    (
        "crates/jbotci-diagnostics/src/lib.rs:TraceOptionError::InvalidLevel",
        "diagnostic enum records rejected trace levels",
    ),
    (
        "crates/jbotci-diagnostics/src/lib.rs:TraceRecorder::Active",
        "active recorder state owns trace invariants while the enum only selects enabled storage",
    ),
    (
        "crates/jbotci-dialect/src/lib.rs:DialectDefinitionEntry::Cmavo",
        "entry payload is validated by CmavoDialectEntry",
    ),
    (
        "crates/jbotci-dialect/src/lib.rs:DialectDefinitionEntry::Feature",
        "feature payload is closed over DialectFeature and toggle enums",
    ),
    (
        "crates/jbotci-dialect/src/lib.rs:DialectFormulaComponent::Atom",
        "formula normalization drops empty atoms before rendering and this private parser state is not constructed outside dialect helpers",
    ),
    (
        "crates/jbotci-dialect/src/lib.rs:DialectFormulaComponent::Group",
        "grouped formula text is produced by the local parenthesis collector and normalized before rendering",
    ),
    (
        "crates/jbotci-dialect/src/lib.rs:DialectToken::Atom",
        "tokenizer emits atoms from non-empty spans before parser validation",
    ),
    (
        "crates/jbotci-dictionary/src/import.rs:LensiskuImportError::Json",
        "error wrapper carries serde's diagnostic without adding semantic state",
    ),
    (
        "crates/jbotci-dictionary/src/import.rs:LensiskuImportError::NonWordRowWithWordData",
        "error report echoes the offending upstream row's word and id verbatim, whatever they are",
    ),
    (
        "crates/jbotci-dictionary/src/import.rs:LensiskuImportError::RafsiStandingMismatch",
        "error report echoes the offending row; the mismatched column is implied by word_type",
    ),
    (
        "crates/jbotci-dictionary/src/import.rs:LensiskuRowKind::Wiki",
        "unit variant has no payload to constrain",
    ),
    (
        "crates/jbotci-dictionary/src/import.rs:LensiskuRowKind::Word",
        "payload is a WordType, which every value of is a valid word classification",
    ),
    (
        "crates/jbotci-dictionary/src/import.rs:RafsiField::List",
        "raw import field accepts the upstream Lensisku list shape before normalization",
    ),
    (
        "crates/jbotci-dictionary/src/import.rs:RafsiField::Text",
        "raw import field accepts the upstream Lensisku scalar shape before normalization",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:DictionaryLujvoSegmentKind::Hyphen",
        "generated lujvo segment kind is a closed selector validated against segment source fields by Dictionary::validate",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:DictionaryLujvoSegmentKind::Rafsi",
        "generated lujvo segment kind is a closed selector validated against segment source fields by Dictionary::validate",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:DictionaryLujvoSegmentKind::FuivlaRafsi",
        "generated lujvo segment kind is a closed selector validated against segment source fields by Dictionary::validate",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:DictionaryValidationError::InvalidEntry",
        "validation error wrapper carries path and entry diagnostics",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:DictionaryValidationError::InvalidLujvoIndexEntry",
        "validation error wrapper carries the lujvo index position and structural diagnostic",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:DictionaryValidationError::InvalidSoundIndexEntry",
        "validation error wrapper carries the sound index position and structural diagnostic",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:LookupKeyPart::Wildcard",
        "a wildcard carries the caller token unchanged. The text part already requires a non-empty string",
    ),
    (
        "crates/jbotci-morphology/src/segment.rs:ConverterStep::Unread",
        "an unread step carries any source character and its index, as the user wrote it",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:LookupKeyChar::Removed",
        "a unit variant for a character that a lookup key leaves out",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:LookupKeyChar::WordBreak",
        "a unit variant for a character that a lookup key reads as a space",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:LookupKeyMode::Index",
        "a unit variant that selects the index key, which cannot fail",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:LookupKeyMode::Lookup",
        "a unit variant that selects the lookup key, which can fail",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:LookupPatternPart::Literal",
        "a literal accepts any source text. The key function decides which characters stay",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:LookupPatternPart::Wildcard",
        "a wildcard carries the caller token unchanged. The token type has its own rules",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:RafsiAvailability::Free",
        "a free short rafsi has no claimants to constrain; the Taken alternative carries and validates the claimant list",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:RafsiSource::Listed",
        "the payload is a RafsiClaimKind, every value of which is a valid standing",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:RafsiClaimKind::Experimental",
        "rafsi claim standing is a closed selector over official and experimental gismu claims",
    ),
    (
        "crates/jbotci-dictionary/src/lib.rs:RafsiClaimKind::Official",
        "rafsi claim standing is a closed selector over official and experimental gismu claims",
    ),
    (
        "crates/jbotci-embeddings/src/client_corpus.rs:CorpusState::Absent",
        "This state has no payload. It records that no compatible pack exists.",
    ),
    (
        "crates/jbotci-embeddings/src/client_corpus.rs:CorpusState::VerifiedCurrent",
        "VerifiedCorpus already proves identity and bytes and owns a validated LoadedCorpus. The variant adds no further constraint.",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:CachedPackManifest::Current",
        "This variant carries decoded metadata for a later decision about compatibility.",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:CachedPackManifest::Outdated",
        "This variant records the identifiers and file names of a decoded historical manifest.",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:EmbeddingError::Backend",
        "embedding error variant carries only an already formatted backend diagnostic message",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:EmbeddingError::DimensionMismatch",
        "embedding error variant carries expected and actual dimensions produced by validation paths",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:EmbeddingError::Environment",
        "embedding error variant carries only an already formatted diagnostic message",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:EmbeddingError::Http",
        "embedding error variant carries only an already formatted diagnostic message",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:EmbeddingError::MissingIndexFile",
        "The path and description identify an absent index file.",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:EmbeddingError::InvalidIndex",
        "embedding error variant carries only an already formatted diagnostic message",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:EmbeddingError::SearchIndex",
        "The closed kind and source describe a search-index failure.",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:EmbeddingError::InvalidModel",
        "embedding error variant carries only an already formatted diagnostic message",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:EmbeddingError::Io",
        "embedding error variant wraps std::io::Error with contextual text",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:EmbeddingError::Json",
        "embedding error variant wraps serde_json::Error with contextual text",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:EmbeddingError::MissingCompatiblePack",
        "embedding error variant carries the requested model key for rendering",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:EmbeddingError::SkipValidationRequiresPrecomputed",
        "this unit variant reports a setup option conflict",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:EmbeddingError::SymlinkCopySource",
        "This variant records the path where the copy found a symbolic link.",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:FileSuffix::Temporary",
        "This unit variant selects the temporary file suffix.",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:FileSuffix::Brotli",
        "This unit variant selects the Brotli file suffix.",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:FileSuffix::Download",
        "This unit variant selects the partial download suffix.",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:FileSuffix::Lock",
        "This unit variant selects the download lock suffix.",
    ),
    (
        "crates/jbotci-embeddings/src/pack_install.rs:PackSlot::Primary",
        "This unit variant selects the primary pack directory.",
    ),
    (
        "crates/jbotci-embeddings/src/pack_install.rs:PackSlot::Alternate",
        "This unit variant selects the alternate pack directory.",
    ),
    (
        "crates/jbotci-embeddings/src/pack_install.rs:PackWork::Reuse",
        "This unit variant selects an existing pack without building it.",
    ),
    (
        "crates/jbotci-embeddings/src/pack_install.rs:PackWork::Rebuild",
        "This unit variant selects a local build even when the candidate is ready.",
    ),
    (
        "crates/jbotci-embeddings/src/pack_install.rs:PackWork::Build",
        "This unit variant selects the builder work directory.",
    ),
    (
        "crates/jbotci-embeddings/src/pack_install.rs:PackWork::Download",
        "This unit variant selects work for a download or seed copy.",
    ),
    (
        "crates/jbotci-embeddings/src/pack_install.rs:InstallPackReader::Current",
        "The current reader can use a corpus identity, a row source, or both.",
    ),
    (
        "crates/jbotci-embeddings/src/pack_install.rs:InstallPackReader::Seed",
        "The seed reader accepts both values of the adoption flag.",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:EmbeddingError::UnsupportedModel",
        "embedding error variant carries the unsupported model key for rendering",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:CorpusAvailability::Absent",
        "This availability state is a unit selector with no data to constrain.",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:CorpusAvailability::Downloading",
        "This availability state is a unit selector with no data to constrain.",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:CorpusAvailability::Stale",
        "This availability state is a unit selector with no data to constrain.",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:CorpusAvailability::VerifiedCurrent",
        "This availability state is a unit selector with no data to constrain.",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:NativePackValidation::CurrentCorpus",
        "this mode has no data and selects full model and corpus comparisons",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:NativePackValidation::LegacyRows",
        "this mode has no data and selects row reuse after explicit legacy adoption",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:NativePackValidation::ReusableRows",
        "this mode has no data and selects row reuse with a complete vector identity",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:SetupIndexSource::BuiltLocal",
        "embedding setup index source is a closed status selector reported to users",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:SetupIndexSource::DownloadedPrecomputed",
        "embedding setup index source is a closed status selector reported to users",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:SetupIndexSource::Reused",
        "embedding setup index source is a closed status selector reported to users",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:SetupProgressPhase::Complete",
        "embedding setup progress phase is a closed status selector serialized for UI progress reporting",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:SetupProgressPhase::DownloadingIndex",
        "embedding setup progress phase is a closed status selector serialized for UI progress reporting",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:SetupProgressPhase::DownloadingModel",
        "embedding setup progress phase is a closed status selector serialized for UI progress reporting",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:SetupProgressPhase::Error",
        "embedding setup progress phase is a closed status selector serialized for UI progress reporting",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:SetupProgressPhase::Indexing",
        "embedding setup progress phase is a closed status selector serialized for UI progress reporting",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:SetupProgressPhase::LoadingModel",
        "embedding setup progress phase is a closed status selector serialized for UI progress reporting",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:SetupProgressPhase::ResolvingPaths",
        "embedding setup progress phase is a closed status selector serialized for UI progress reporting",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:SetupProgressPhase::ReusingIndex",
        "embedding setup progress phase is a closed status selector serialized for UI progress reporting",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:SetupProgressPhase::ValidatingIndex",
        "embedding setup progress phase is a closed status selector serialized for UI progress reporting",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:SetupProgressPhase::ValidatingModel",
        "embedding setup progress phase is a closed status selector serialized for UI progress reporting",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:SetupProgressPhase::WritingIndex",
        "embedding setup progress phase is a closed status selector serialized for UI progress reporting",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:UsePrecomputed::Always",
        "embedding setup precomputed-pack policy is a closed CLI/API selector with no payload",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:UsePrecomputed::Auto",
        "embedding setup precomputed-pack policy is a closed CLI/API selector with no payload",
    ),
    (
        "crates/jbotci-embeddings/src/lib.rs:UsePrecomputed::Never",
        "embedding setup precomputed-pack policy is a closed CLI/API selector with no payload",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/artifact.rs:ArtifactPathError::Absolute",
        "artifact path errors are closed unit classifications; the rejected path is retained by the caller",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/artifact.rs:ArtifactPathError::Backslash",
        "artifact path errors are closed unit classifications; the rejected path is retained by the caller",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/artifact.rs:ArtifactPathError::ControlCharacter",
        "artifact path errors are closed unit classifications; the rejected path is retained by the caller",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/artifact.rs:ArtifactPathError::CurrentDirectory",
        "artifact path errors are closed unit classifications; the rejected path is retained by the caller",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/artifact.rs:ArtifactPathError::Empty",
        "artifact path errors are closed unit classifications; the rejected path is retained by the caller",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/artifact.rs:ArtifactPathError::EmptyComponent",
        "artifact path errors are closed unit classifications; the rejected path is retained by the caller",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/artifact.rs:ArtifactPathError::ParentDirectory",
        "artifact path errors are closed unit classifications; the rejected path is retained by the caller",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/artifact.rs:ArtifactPathError::SchemeOrDrive",
        "artifact path errors are closed unit classifications; the rejected path is retained by the caller",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/artifact.rs:ArtifactPathError::TrailingSeparator",
        "artifact path errors are closed unit classifications; the rejected path is retained by the caller",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/artifact.rs:ArtifactPathError::UrlMetacharacter",
        "artifact path errors are closed unit classifications; the rejected path is retained by the caller",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/artifact.rs:Sha256DigestError::Character",
        "digest character errors are a unit classification after the parser has rejected the supplied text",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/artifact.rs:VectorStoreKeyError::ControlCharacter",
        "vector-store key errors are closed unit classifications; the rejected key is retained by the caller",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/artifact.rs:VectorStoreKeyError::Empty",
        "vector-store key errors are closed unit classifications; the rejected key is retained by the caller",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/core.rs:MergeSpec::Pair",
        "tokenizer merge specs are external artifact projections normalized by merge_pair before ranking",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/core.rs:MergeSpec::Text",
        "tokenizer merge specs are external artifact projections normalized by merge_pair before ranking",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/pack.rs:DistanceMetric::Dot",
        "distance metric is a closed wire-format selector with no payload",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/pack.rs:Pooling::MeanNormalizedWindows",
        "pooling strategy is a closed wire-format selector with no payload",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/pack.rs:Pooling::TokenWeightedMeanNormalizedWindows",
        "pooling strategy is a closed wire-format selector with no payload",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/pack.rs:VectorElementType::F16Le",
        "vector element type is a closed wire-format selector with no payload",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/pack.rs:VectorElementType::F32Le",
        "vector element type is a closed wire-format selector with no payload",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/progress.rs:ProgressKind::Corpus",
        "progress kind is a closed status selector with no payload",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/progress.rs:ProgressKind::Model",
        "progress kind is a closed status selector with no payload",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/progress.rs:ProgressKind::Pack",
        "progress kind is a closed status selector with no payload",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/progress.rs:ProgressKind::Validation",
        "progress kind is a closed status selector with no payload",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/progress.rs:ProgressPhase::Complete",
        "progress phase is a closed status selector with no payload",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/progress.rs:ProgressPhase::Embedding",
        "progress phase is a closed status selector with no payload",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/progress.rs:ProgressPhase::LoadingManifest",
        "progress phase is a closed status selector with no payload",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/progress.rs:ProgressPhase::LoadingModel",
        "progress phase is a closed status selector with no payload",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/progress.rs:ProgressPhase::LoadingTokenizer",
        "progress phase is a closed status selector with no payload",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/progress.rs:ProgressPhase::Validating",
        "progress phase is a closed status selector with no payload",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/progress.rs:ProgressPhase::WritingPack",
        "progress phase is a closed status selector with no payload",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/webgpu.rs:Tensor::F32",
        "WebGPU tensor variant validity is checked while loading the manifest and constructing buffers",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/webgpu.rs:Tensor::Q4OnnxGather",
        "WebGPU tensor variant validity is checked while loading the manifest and constructing buffers",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/webgpu.rs:Tensor::Q4OnnxMatmul",
        "WebGPU tensor variant validity is checked while loading the manifest and constructing buffers",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/webgpu.rs:UniformValue::F32",
        "shader uniform variant is a typed scalar slot whose valid range is shader-specific",
    ),
    (
        "crates/jbotci-f2llm-runtime/src/webgpu.rs:UniformValue::U32",
        "shader uniform variant is a typed scalar slot whose valid range is shader-specific",
    ),
    (
        "crates/jbotci-gentufa/src/compounds.rs:BlockLeafOrigin::CompositeMember",
        "any syntax node id can identify a composite group; the typed composite kind and containing BlockLeafPart own member constraints",
    ),
    (
        "crates/jbotci-gentufa/src/compounds.rs:BlockLeafOrigin::Compound",
        "the typed compound kind has no additional payload constraint; BlockLeafPart enforces the compound column width",
    ),
    (
        "crates/jbotci-gentufa/src/compounds.rs:BlockLeafOrigin::Elided",
        "elided origin is a payload-free discriminator; BlockLeafPart enforces agreement with its elided role",
    ),
    (
        "crates/jbotci-gentufa/src/compounds.rs:BlockLeafOrigin::Error",
        "error origin is a payload-free discriminator; BlockLeafPart enforces agreement with its error role",
    ),
    (
        "crates/jbotci-gentufa/src/compounds.rs:BlockLeafOrigin::PlainOther",
        "non-cmavo plain-word origin carries no payload state to constrain",
    ),
    (
        "crates/jbotci-gentufa/src/compounds.rs:BlockLeafOrigin::Verbatim",
        "verbatim origin carries no payload state to constrain and excludes the part from compound matching",
    ),
    (
        "crates/jbotci-gentufa/src/compounds.rs:GentufaCompoundExpectation::ZeiMember",
        "ZEI member expectation has no payload; complete composite membership is checked against collected typed origins",
    ),
    (
        "crates/jbotci-gentufa/src/lib.rs:GeneratedBlockFrame::Chain",
        "chain frame wraps a Gentufa payload accumulating link elements in source order; audited by generated_chain_link_split_keeps_suffix_after_element_for_blocks",
    ),
    (
        "crates/jbotci-gentufa/src/lib.rs:GeneratedBlockFrame::Collection",
        "collection frame wraps a Gentufa payload accumulating sequence items; audited by the jbotci-gentufa block-layout tests and the gentufa-tree fixture facet",
    ),
    (
        "crates/jbotci-gentufa/src/lib.rs:GeneratedBlockFrame::Field",
        "field frame delegates validity to GeneratedFieldFrame; field naming and ordering are audited by the jbotci-gentufa block tests",
    ),
    (
        "crates/jbotci-gentufa/src/lib.rs:GeneratedBlockFrame::Node",
        "node frame delegates validity to GeneratedNodeFrame; node labels and reference markers are audited by the jbotci-gentufa block tests",
    ),
    (
        "crates/jbotci-gentufa/src/lib.rs:ReferenceLinkEnd::Assignment",
        "The numbers are opaque IDs of the reference analysis. The variant fixes which IDs and which role an end has.",
    ),
    (
        "crates/jbotci-gentufa/src/lib.rs:ReferenceLinkEnd::EdgeSource",
        "The numbers are opaque IDs of the reference analysis. The variant fixes which IDs and which role an end has.",
    ),
    (
        "crates/jbotci-gentufa/src/lib.rs:ReferenceLinkEnd::EdgeTarget",
        "The numbers are opaque IDs of the reference analysis. The variant fixes which IDs and which role an end has.",
    ),
    (
        "crates/jbotci-gentufa/src/lib.rs:ReferenceLinkEnd::Frame",
        "The numbers are opaque IDs of the reference analysis. The variant fixes which IDs and which role an end has.",
    ),
    (
        "crates/jbotci-gentufa/src/lib.rs:ReferenceSlotLabel::Fai",
        "gentufa reference slot labels mirror the validated CLI reference display model",
    ),
    (
        "crates/jbotci-gentufa/src/lib.rs:ReferenceSlotLabel::Modal",
        "gentufa reference slot labels mirror the validated CLI reference display model",
    ),
    (
        "crates/jbotci-gentufa/src/lib.rs:ReferenceSlotLabel::Numbered",
        "gentufa reference slot labels mirror the validated CLI reference display model",
    ),
    (
        "crates/jbotci-gentufa/src/lib.rs:ReferenceSlotLabel::PlaceQuestion",
        "gentufa reference slot labels mirror the validated CLI reference display model",
    ),
    (
        "crates/jbotci-gentufa/src/render.rs:GentufaExportError::Interrupted",
        "unit marker: layout or encoding stopped because the cancellation flag was set",
    ),
    (
        "crates/jbotci-gentufa/src/render.rs:GentufaExportError::InvalidSize",
        "export error variant carries no payload beyond the discriminant",
    ),
    (
        "crates/jbotci-gentufa/src/render.rs:GentufaExportError::Png",
        "export error variant wraps the PNG encoder diagnostic without adding semantic state",
    ),
    (
        "crates/jbotci-gentufa/src/render.rs:GentufaExportError::Svg",
        "export error variant wraps the SVG parser diagnostic without adding semantic state",
    ),
    (
        "crates/jbotci-gentufa/src/render.rs:GentufaExportError::Xml",
        "export error variant wraps the XML parser diagnostic without adding semantic state",
    ),
    (
        "crates/jbotci-gentufa/src/render.rs:SvgNode::Element",
        "typed SVG DOM node validity is delegated to the contained element",
    ),
    (
        "crates/jbotci-gentufa/src/render.rs:SvgNode::Text",
        "typed SVG DOM text is escaped during serialization before parser handoff",
    ),
    (
        "crates/jbotci-gimfihi/src/lib.rs:GimfihiError::DuplicateSourceLanguage",
        "duplicate source language is produced from normalized source input for diagnostics",
    ),
    (
        "crates/jbotci-gimfihi/src/lib.rs:GimfihiError::ExtraPresetLanguage",
        "extra preset language is produced from normalized source input for diagnostics",
    ),
    (
        "crates/jbotci-gimfihi/src/lib.rs:GimfihiError::InvalidIpa",
        "IPA error carries the rejected IPA string and a human-readable reason with no further constraint",
    ),
    (
        "crates/jbotci-gimfihi/src/lib.rs:GimfihiError::InvalidSourceSpec",
        "gimfihi error variant carries raw invalid source text plus a diagnostic message",
    ),
    (
        "crates/jbotci-gimfihi/src/lib.rs:GimfihiError::InvalidSourceLanguage",
        "the rejected code is the normalized text, including the empty code and codes that still contain spaces",
    ),
    (
        "crates/jbotci-gimfihi/src/lib.rs:GimfihiError::InvalidSourceWord",
        "invalid source word preserves normalized invalid input, including the empty word case",
    ),
    (
        "crates/jbotci-gimfihi/src/lib.rs:GimfihiError::InvalidWeight",
        "gimfihi error variant carries raw invalid user input, including possible empty text",
    ),
    (
        "crates/jbotci-gimfihi/src/lib.rs:GimfihiError::Interrupted",
        "unit marker: gismu scoring stopped because the cancellation flag was set, and no partial ranking is returned",
    ),
    (
        "crates/jbotci-gimfihi/src/lib.rs:GimfihiError::MissingExplicitWeight",
        "missing custom weight is reported against normalized source input for diagnostics",
    ),
    (
        "crates/jbotci-gimfihi/src/lib.rs:GimfihiError::MissingPresetLanguage",
        "missing preset language is produced from the validated preset table",
    ),
    (
        "crates/jbotci-gimfihi/src/lib.rs:GimfihiError::Phonetic",
        "phonetic scoring errors preserve the typed lower-layer diagnostic without additional constraints",
    ),
    (
        "crates/jbotci-gimfihi/src/lib.rs:GimfihiError::UnknownCollisionScope",
        "gimfihi error variant carries raw invalid user input, including possible empty text",
    ),
    (
        "crates/jbotci-gimfihi/src/lib.rs:GimfihiError::UnknownPreset",
        "gimfihi error variant carries raw invalid user input, including possible empty text",
    ),
    (
        "crates/jbotci-gimfihi/src/lib.rs:GimfihiError::UnknownShape",
        "gimfihi error variant carries raw invalid user input, including possible empty text",
    ),
    (
        "crates/jbotci-gimfihi/src/lib.rs:GimfihiScorer::Classic",
        "gimfihi scorer is a closed selector over the classic and phonetic algorithms",
    ),
    (
        "crates/jbotci-gimfihi/src/lib.rs:GimfihiScorer::Phonetic",
        "gimfihi scorer is a closed selector over the classic and phonetic algorithms",
    ),
    (
        "crates/jbotci-ide/src/snapshot/inlays.rs:InlayKind::Structure",
        "the structure kind delegates boundary validity to the closed StructureInlayKind selector",
    ),
    (
        "crates/jbotci-ide/src/snapshot/structure_inlays.rs:DecorationProfile::RawBrackets",
        "raw-brackets profile validity is delegated to typed options where every depth and construct-filter combination is valid",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:JvozbaError::AmbiguousFuivlaRafsi",
        "the error reports the stem from a decomposition with multiple source entries",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:JvozbaError::FixedRafsiEmpty",
        "jvozba error variant carries no payload beyond the discriminant",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:JvozbaError::FixedRafsiNotOneWord",
        "The string is the typed text, quoted as given. Any text can be quoted.",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:JvozbaError::WordEmpty",
        "jvozba error variant carries no payload beyond the discriminant",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:JvozbaError::InvalidCharacter",
        "the error names typed text and a character that the typed-query key rejected",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:JvozbaError::Interrupted",
        "unit marker: compound morphology stopped because the cancellation flag was set, and no partial word is returned",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:JvozbaError::LujvoPartWithoutSource",
        "the error reports the input word and a rafsi from its decomposition that has no source entry",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:JvozbaError::MissingGismuStem",
        "The strings are the displayed source word and the requested stem.",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:JvozbaError::NameStemAtLujvoEnd",
        "the error reports the bare gismu stem that cannot end a lujvo",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:JvozbaError::NoDictionaryEntry",
        "error payload is created only from the validated jvozba build path and rendered immediately",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:JvozbaError::NoLojbanReading",
        "The unread entry is a validated type.",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:JvozbaError::NoFormForPosition",
        "error payload is created only from the validated jvozba build path and rendered immediately",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:JvozbaError::NonFinalUniversalLongRafsi",
        "error payload is created only from the validated jvozba build path and rendered immediately",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:JvozbaError::RequiresAtLeastTwoInputs",
        "jvozba error variant carries no payload beyond the discriminant",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:JvozbaError::TooMuchWork",
        "the measure, the amount and the limit are figures the refused build reports; every combination is a possible report, and JvozbaError is constructed and matched across the CLI, web-core and Discord as a plain enum",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:JvozbaInput::DictionaryWord",
        "The builder checks that this index points to this spelling in the active dictionary.",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:JvozbaInput::FixedRafsi",
        "public jvozba input enum is kept direct; parsing and build paths normalize and validate payloads before use",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:JvozbaInput::Word",
        "public jvozba input enum is kept direct; parsing and build paths normalize and validate payloads before use",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:JvozbaMode::Cmevla",
        "public build mode is a closed selector enum serialized directly for CLI and web callers",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:JvozbaMode::Lujvo",
        "public build mode is a closed selector enum serialized directly for CLI and web callers",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:JvozbaSegmentKind::Hyphen",
        "segment kind is a closed presentation selector with no payload to constrain",
    ),
    (
        "crates/jbotci-jvozba/src/lib.rs:JvozbaSegmentKind::Rafsi",
        "segment kind is a closed presentation selector with no payload to constrain",
    ),
    (
        "crates/jbotci-morphology/src/dialect.rs:DialectCompilationError::ExpansionLimit",
        "DialectExpansionViolation validates the source word, formula, typed limit and excessive count.",
    ),
    (
        "crates/jbotci-morphology/src/grammar.rs:SAMatchTag::Cmavo",
        "Cmavo selects its class set from the typed inventory. Every class set, including the empty set, is valid.",
    ),
    (
        "crates/jbotci-morphology/src/grammar.rs:SegmentMode::Display",
        "segment mode is a private closed selector for trace label and FAhO handling",
    ),
    (
        "crates/jbotci-morphology/src/grammar.rs:SegmentMode::Morphology",
        "segment mode is a private closed selector for trace label and FAhO handling",
    ),
    (
        "crates/jbotci-morphology/src/grammar.rs:StreamUnit::Fault",
        "MagicWordFault validates its source span and diagnostic anchor. The stream wrapper adds no fields.",
    ),
    (
        "crates/jbotci-morphology/src/grammar.rs:StreamUnit::Word",
        "WordLike validates the complete word unit. The stream wrapper adds no fields.",
    ),
    (
        "crates/jbotci-morphology/src/lib.rs:LexicalAttemptQuote::ForeignWord",
        "The attempt invariant requires an empty operand for this scope.",
    ),
    (
        "crates/jbotci-morphology/src/lib.rs:LexicalAttemptQuote::None",
        "The tag records an ordinary spelling. The parser does not read it.",
    ),
    (
        "crates/jbotci-morphology/src/lib.rs:LexicalAttemptQuote::UnfilteredWord",
        "The tag records the word after zo. The marker word is a separate component.",
    ),
    (
        "crates/jbotci-morphology/src/lib.rs:LexicalAttemptQuote::UnfilteredWords",
        "The tag records a word inside lo'u. The marker word is a separate component.",
    ),
    (
        "crates/jbotci-morphology/src/lib.rs:MorphologyError::DialectExpansion",
        "DialectExpansionFailure validates the source span and the structured expansion violation.",
    ),
    (
        "crates/jbotci-morphology/src/lib.rs:MorphologyError::Interrupted",
        "unit signal that the cancellation flag stopped morphology; it carries no rejected word",
    ),
    (
        "crates/jbotci-morphology/src/lib.rs:MorphologyError::Invalid",
        "diagnostic enum records rejected parser inputs",
    ),
    (
        "crates/jbotci-morphology/src/lib.rs:MorphologyError::SourceSpan",
        "error wrapper delegates validity to SourceLocationError",
    ),
    (
        "crates/jbotci-morphology/src/lib.rs:MorphologyError::UnterminatedZoiQuote",
        "diagnostic enum records rejected quote input",
    ),
    (
        "crates/jbotci-morphology/src/lib.rs:ValsiCategory::PlainWord",
        "Every WordKind is a valid plain-word category.",
    ),
    (
        "crates/jbotci-morphology/src/lib.rs:ValsiClassification::PlainWord",
        "PlainWordClassification enforces its own field constraints.",
    ),
    (
        "crates/jbotci-morphology/src/trace.rs:MorphologyTraceLabel::WordKind",
        "Every WordKind has a trace label. The variant carries only the word kind.",
    ),
    (
        "crates/jbotci-morphology/src/tree.rs:LujvoPart::Hyphen",
        "Phonemes owns canonical non-empty phoneme validity",
    ),
    (
        "crates/jbotci-morphology/src/tree.rs:LujvoPart::Rafsi",
        "Phonemes owns canonical non-empty phoneme validity",
    ),
    (
        "crates/jbotci-morphology/src/tree.rs:WordLike::PlainWord",
        "bare word-like values delegate all validity to the wrapped Word",
    ),
    (
        "crates/jbotci-output/src/json.rs:JsonFrame::Field",
        "JSON field frame permits empty values while traversal is in progress",
    ),
    (
        "crates/jbotci-output/src/json.rs:JsonFrame::Node",
        "JSON builder frame validity is governed by traversal sequencing",
    ),
    (
        "crates/jbotci-output/src/json.rs:JsonFrame::Sequence",
        "JSON sequence frame permits empty values while traversal is in progress",
    ),
    (
        "crates/jbotci-output/src/lib.rs:BracketSourceFragment::Span",
        "bracket source spans preserve renderer grouping, including empty intermediate spans",
    ),
    (
        "crates/jbotci-output/src/lib.rs:BracketSourceFragment::Text",
        "bracket source fragments preserve renderer output, including empty intermediate text",
    ),
    (
        "crates/jbotci-output/src/lib.rs:OutputError::Diagnostic",
        "error wrapper carries Ariadne renderer diagnostics",
    ),
    (
        "crates/jbotci-output/src/lib.rs:OutputError::Interrupted",
        "unit marker: rendering stopped because the cancellation flag was set, and no partial document is returned",
    ),
    (
        "crates/jbotci-output/src/lib.rs:OutputError::Ipa",
        "error wrapper carries pronunciation renderer diagnostics",
    ),
    (
        "crates/jbotci-output/src/lib.rs:OutputError::Json",
        "error wrapper carries serde's diagnostic without adding semantic state",
    ),
    (
        "crates/jbotci-output/src/lib.rs:OutputError::Recovery",
        "error wrapper carries recovery renderer diagnostics",
    ),
    (
        "crates/jbotci-output/src/lib.rs:OutputError::References",
        "wraps the typed reference analysis error unchanged",
    ),
    (
        "crates/jbotci-output/src/recovered.rs:RecoveredMorphologySequenceItem::Valid",
        "valid sequence items delegate source and morphology validity to the wrapped WordLike",
    ),
    (
        "crates/jbotci-output/src/references.rs:ReferenceSlotName::Fai",
        "unit slot marker carries no payload beyond the selected variant",
    ),
    (
        "crates/jbotci-output/src/references.rs:ReferenceSlotName::Modal",
        "reference display slot words are renderer projections of validated syntax",
    ),
    (
        "crates/jbotci-output/src/references.rs:ReferenceSlotName::Numbered",
        "reference display slot is projected from validated semantic PlaceSlot values",
    ),
    (
        "crates/jbotci-output/src/references.rs:ReferenceSlotName::PlaceQuestion",
        "reference display slot is projected from validated semantic PlaceSlot values",
    ),
    (
        "crates/jbotci-output/src/references.rs:ReferenceSlotWord::Word",
        "the wrapped ReferenceLabelWord carries its own non-empty text invariant",
    ),
    (
        "crates/jbotci-output/src/sexpr.rs:LeafRole::Elided",
        "unit leaf role is a closed renderer style selector with no payload",
    ),
    (
        "crates/jbotci-output/src/sexpr.rs:LeafRole::Error",
        "unit leaf role is a closed renderer style selector with no payload",
    ),
    (
        "crates/jbotci-output/src/sexpr.rs:LeafRole::Normal",
        "unit leaf role is a closed renderer style selector with no payload",
    ),
    (
        "crates/jbotci-output/src/sexpr.rs:SExpr::Leaf",
        "render tree leaf text is normalized by constructors and empty leaves collapse to nodes",
    ),
    (
        "crates/jbotci-output/src/sexpr.rs:SExpr::Node",
        "empty render nodes are meaningful intermediate values",
    ),
    (
        "crates/jbotci-orthography/src/surface.rs:DisplaySpan::LojbanWord",
        "display spans are private renderer ranges produced from validated word spans before source-bound clipping",
    ),
    (
        "crates/jbotci-orthography/src/surface.rs:DisplaySpan::VerbatimText",
        "verbatim display spans are private renderer ranges produced from validated quote spans before source-bound clipping",
    ),
    (
        "crates/jbotci-output/src/tree.rs:MorphologyFrame::Field",
        "field frame permits empty values while traversal is in progress",
    ),
    (
        "crates/jbotci-output/src/tree.rs:MorphologyFrame::Node",
        "builder stack frame validity is governed by enter/exit sequencing",
    ),
    (
        "crates/jbotci-output/src/tree.rs:SyntaxFrame::Chain",
        "chain frame accumulates rendered chain items in source order with no constraint on the partial list; audited by chain_link_split_preserves_prefix_element_suffix_order",
    ),
    (
        "crates/jbotci-output/src/tree.rs:SyntaxFrame::Collection",
        "collection frame permits empty values while traversal is in progress",
    ),
    (
        "crates/jbotci-output/src/tree.rs:SyntaxFrame::Field",
        "field frame permits empty values while traversal is in progress",
    ),
    (
        "crates/jbotci-output/src/tree.rs:SyntaxFrame::Node",
        "builder stack frame validity is governed by enter/exit sequencing",
    ),
    (
        "crates/jbotci-output/src/tree.rs:TreeValue::Collection",
        "empty render collections are valid intermediate output",
    ),
    (
        "crates/jbotci-output/src/tree.rs:TreeValue::Error",
        "recovery error validity is enforced by the validated RecoveryTreeError payload",
    ),
    (
        "crates/jbotci-output/src/tree.rs:TreeValue::Node",
        "render node payload owns constructor and entry shape",
    ),
    (
        "crates/jbotci-output/src/tree.rs:TreeValue::Span",
        "span field ordering is preserved from SourceSpan before rendering",
    ),
    (
        "crates/jbotci-output/src/tree.rs:TreeValue::Syntax",
        "syntax provenance wrapper delegates rendered value validity to its payload",
    ),
    (
        "crates/jbotci-output/src/tree.rs:TreeValue::Phonemes",
        "phoneme payload is a validated Phonemes value with no extra enum-level rule",
    ),
    (
        "crates/jbotci-output/src/tree.rs:TreeValue::Text",
        "text render payload is a source-derived scalar with no extra enum-level rule",
    ),
    (
        "crates/jbotci-output/src/tree.rs:TreeValue::Verbatim",
        "verbatim render text is source-derived and may be empty",
    ),
    (
        "crates/jbotci-output/src/tree.rs:TreeValue::Word",
        "word render fields are produced from validated morphology atoms",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:AlineFeature::Aspirated",
        "ALINE feature enum is a closed selector set with no payload invariants",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:AlineFeature::Back",
        "ALINE feature enum is a closed selector set with no payload invariants",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:AlineFeature::High",
        "ALINE feature enum is a closed selector set with no payload invariants",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:AlineFeature::Lateral",
        "ALINE feature enum is a closed selector set with no payload invariants",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:AlineFeature::Long",
        "ALINE feature enum is a closed selector set with no payload invariants",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:AlineFeature::Manner",
        "ALINE feature enum is a closed selector set with no payload invariants",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:AlineFeature::Nasal",
        "ALINE feature enum is a closed selector set with no payload invariants",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:AlineFeature::Place",
        "ALINE feature enum is a closed selector set with no payload invariants",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:AlineFeature::Retroflex",
        "ALINE feature enum is a closed selector set with no payload invariants",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:AlineFeature::Round",
        "ALINE feature enum is a closed selector set with no payload invariants",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:AlineFeature::Syllabic",
        "ALINE feature enum is a closed selector set with no payload invariants",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:AlineFeature::Voice",
        "ALINE feature enum is a closed selector set with no payload invariants",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:AlineNormalizer::CandidateSide",
        "ALINE normalizer is a closed selector over the three normative denominator modes",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:AlineNormalizer::SourceSide",
        "ALINE normalizer is a closed selector over the three normative denominator modes",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:AlineNormalizer::Symmetric",
        "ALINE normalizer is a closed selector over the three normative denominator modes",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:BoundaryFacts::Verbatim",
        "The unit variant carries no payload state.",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:IpaPronunciation::Word",
        "The wrapped WordPronunciation type checks its own syllable, stress, and non-empty invariants.",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:IpaSurfaceChunk::Verbatim",
        "The chunk borrows a morphology Verbatim value, which can be empty for an empty quote before filtering.",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:IpaSurfaceChunk::Word",
        "IPA chunks borrow validated morphology words",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:PhoneticError::EmptyBracketedIpa",
        "phonetic error variant is a closed diagnostic selector with no payload invariants",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:PhoneticError::EmptyQuery",
        "phonetic error variant is a closed diagnostic selector with no payload invariants",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:PhoneticError::Interrupted",
        "unit signal that the cancellation flag stopped segmentation; it carries no rejected query",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:PhoneticError::MissingClosingBracket",
        "phonetic error variant is a closed diagnostic selector with no payload invariants",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:PhoneticError::MissingOpeningBracket",
        "phonetic error variant is a closed diagnostic selector with no payload invariants",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:PhoneticError::Morphology",
        "morphology error payload is already formatted by the source diagnostic type",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:PhoneticError::NestedBrackets",
        "phonetic error variant is a closed diagnostic selector with no payload invariants",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:PhoneticError::NoPronounceableWords",
        "phonetic error payload preserves the rejected user input for display",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:PhoneticError::PartialBracketedQuery",
        "phonetic error variant is a closed diagnostic selector with no payload invariants",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:PhoneticError::Syllabification",
        "syllabification error payload is already formatted by the source diagnostic type",
    ),
    (
        "crates/jbotci-phonetic/src/lib.rs:PhoneticError::UnsupportedSegment",
        "phonetic error payload preserves the unsupported IPA segment context for display",
    ),
    (
        "crates/jbotci-search/src/vlacku.rs:ExactPattern::Glob",
        "compiled glob patterns carry their validation in GlobPattern",
    ),
    (
        "crates/jbotci-search/src/vlacku.rs:ExactPattern::Regex",
        "compiled regex patterns carry their validation in regex::Regex",
    ),
    (
        "crates/jbotci-search/src/vlacku.rs:ExactVoteExemption::RawWord",
        "the raw query word already carries the parser's validated morphology and source span",
    ),
    (
        "crates/jbotci-search/src/vlacku.rs:VlackuCandidate::Missing",
        "a word the dictionary does not hold carries the card that says so, and the card carries its own invariant",
    ),
    (
        "crates/jbotci-search/src/vlacku.rs:GlobToken::AnyMany",
        "glob token variant is a closed matcher tag with no payload invariants",
    ),
    (
        "crates/jbotci-search/src/vlacku.rs:GlobToken::AnyOne",
        "glob token variant is a closed matcher tag with no payload invariants",
    ),
    (
        "crates/jbotci-search/src/vlacku.rs:GlobToken::Consonant",
        "glob token variant is a closed matcher tag with no payload invariants",
    ),
    (
        "crates/jbotci-search/src/vlacku.rs:GlobToken::Literal",
        "glob compiler normalizes literal tokens before constructing this internal matcher enum",
    ),
    (
        "crates/jbotci-search/src/vlacku.rs:GlobToken::Vowel",
        "glob token variant is a closed matcher tag with no payload invariants",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:NextPlace::Numbered",
        "wraps NonZeroU8, which excludes zero by construction",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:ReferenceAnalysisError::Interrupted",
        "unit marker: the reference walk stopped because the cancellation flag was set, and the partial index is dropped",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:ReferenceAnalysisError::NumberedPlaceExhausted",
        "carries the opaque frame ID where the numbered cursor is exhausted",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedAssociationPayloadRef::NaKu",
        "the NA KU association payload is a closed marker with no payload state to constrain",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedAssociationPayloadRef::PlaceTagged",
        "borrowed payload validity is owned by the invariant-bearing PlaceTaggedSumtiTermSyntax node",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedAssociationPayloadRef::Plain",
        "borrowed payload validity is owned by the invariant-bearing SumtiTermSyntax node",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedAssociationPayloadRef::Tagged",
        "borrowed payload validity is owned by the invariant-bearing tag-term node the view holds",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedLinkedSumtiRef::FullTerm",
        "this borrowed view accepts every NormalTermSyntax value; the parser guard, not the semantic view, determines which term wins a Full link",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedLinkedSumtiRef::PlaceTagged",
        "borrowed leaf validity is owned by the invariant-bearing PlaceTaggedLinkedSumtiSyntax node",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedLinkedSumtiRef::Plain",
        "borrowed leaf validity is owned by the invariant-bearing PlainLinkedSumtiSyntax node",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedLinkedSumtiRef::TenseTagged",
        "borrowed leaf validity is owned by the invariant-bearing TenseTaggedLinkedSumtiSyntax node",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedSimpleTermRef::BareNaTerm",
        "borrowed leaf validity is owned by the invariant-bearing BareNaTermSyntax node",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedSimpleTermRef::ElidedNaheFihoTagTerm",
        "borrowed leaf validity is owned by the invariant-bearing ElidedNaheFihoTagTermSyntax node",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedSimpleTermRef::ExpSoiAdverbialTerm",
        "borrowed leaf validity is owned by the invariant-bearing ExpSoiAdverbialTermSyntax node",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedSimpleTermRef::FihoiProposalAdverbialTerm",
        "borrowed leaf validity is owned by the invariant-bearing FihoiProposalAdverbialTermSyntax node",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedSimpleTermRef::ForethoughtTermset",
        "borrowed leaf validity is owned by the invariant-bearing ForethoughtTermsetSyntax node",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedSimpleTermRef::GekTermset",
        "borrowed leaf validity is owned by the invariant-bearing GekTermsetSyntax node",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedSimpleTermRef::NaKuTerm",
        "borrowed leaf validity is owned by the invariant-bearing NaKuTermSyntax node",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedSimpleTermRef::NuhiTermset",
        "borrowed leaf validity is owned by the invariant-bearing NuhiTermsetSyntax node",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedSimpleTermRef::PlaceTaggedSumtiTerm",
        "borrowed leaf validity is owned by the invariant-bearing PlaceTaggedSumtiTermSyntax node",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedSimpleTermRef::FaChainTaggedSumtiTerm",
        "borrowed FA chain view delegates validity to the invariant-bearing guarded or unguarded FA chain term it was built from",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedSimpleTermRef::SumtiTerm",
        "borrowed leaf validity is owned by the invariant-bearing SumtiTermSyntax node",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedSimpleTermRef::TaggedSumtiBeforeTagTerm",
        "borrowed leaf validity is owned by the invariant-bearing TaggedSumtiBeforeTagTermSyntax node",
    ),
    (
        "crates/jbotci-semantics/src/generated_term_view.rs:GeneratedSimpleTermRef::TaggedSumtiTerm",
        "borrowed leaf validity is owned by the invariant-bearing TaggedSumtiTermSyntax node",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:FixturePlaceFramePropagation::Co",
        "fixture frame propagation is a serialization projection of validated frame ids",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:FixturePlaceFramePropagation::Compound",
        "fixture frame propagation is a serialization projection of validated frame ids",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:FixturePlaceFramePropagation::ConnectiveBranches",
        "fixture frame propagation is a serialization projection of validated frame ids",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:FixturePlaceFramePropagation::Conversion",
        "fixture frame propagation is a serialization projection of validated frame ids",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:FixturePlaceFramePropagation::Forward",
        "fixture frame propagation is a serialization projection of validated frame ids",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:FixturePlaceFramePropagation::Jai",
        "fixture frame propagation is a serialization projection of validated frame ids",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:FixturePlaceSlot::Modal",
        "fixture place slots are serialization projections of PlaceSlot values",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:FixturePlaceSlot::Numbered",
        "fixture place slots are serialization projections of PlaceSlot values",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:FixturePlaceSlot::PlaceQuestion",
        "fixture place slots are serialization projections of PlaceSlot values",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:FixtureReferenceTarget::AmbiguousNodes",
        "fixture reference targets are serialization projections of ReferenceTarget values",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:FixtureReferenceTarget::ResolvedFrame",
        "fixture reference targets are serialization projections of ReferenceTarget values",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:FixtureReferenceTarget::ResolvedNode",
        "fixture reference targets are serialization projections of ReferenceTarget values",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:FixtureReferenceTarget::Unresolved",
        "fixture reference targets are serialization projections of ReferenceTarget values",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:FixtureReferenceTarget::Vague",
        "fixture reference targets are serialization projections of ReferenceTarget values",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:PendingReference::Project",
        "The frame ID identifies a use. Only the completed binding table can tell whether it has a saved row.",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:PendingReference::Ready",
        "The builder queues the typed edge unchanged until it can assign an ID in source order.",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:PendingReference::Reflexive",
        "voha_slot maps the five reflexive forms to places 1 to 5. A fragment can lack a frame.",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:PendingReference::Selection",
        "The syntax index relates the description to its selbri. The two node IDs alone cannot establish that relation.",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:PlaceFramePropagation::Co",
        "frame ids are validated through PlaceAnalysis lookup APIs",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:PlaceFramePropagation::Compound",
        "frame ids are validated through PlaceAnalysis lookup APIs and empty modifier lists are valid",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:PlaceFramePropagation::ConnectiveBranches",
        "connective-branch propagation may be temporarily empty for partially analyzed or unresolved selbri structures",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:PlaceFramePropagation::Conversion",
        "NonZeroU8 owns converted-place non-zero validity and frame ids are validated through PlaceAnalysis lookup APIs",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:PlaceFramePropagation::Forward",
        "frame ids are validated through PlaceAnalysis lookup APIs",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:PlaceFramePropagation::Jai",
        "frame ids are validated through PlaceAnalysis lookup APIs",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:PlaceSlot::Modal",
        "modal slot payload is an optional syntax node anchor and any option state is meaningful",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:PlaceSlot::Numbered",
        "NonZeroU8 owns the non-zero numbered place invariant",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:PlaceSlot::PlaceQuestion",
        "place-question slots are unit markers; numbered and modal variants carry the constrained payloads",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:PlacementOp::Argument",
        "The syntax index owns the argument and term IDs. PlaceSlot encodes valid explicit slots.",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:PlacementOp::Branches",
        "The union of any number of paths is defined. An empty union leaves no exits.",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:PlacementOp::Destination",
        "The frame index owns the destination ID.",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:PlacementOp::Modifier",
        "The frame index owns the CO modifier ID.",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:PlacementOp::Termset",
        "Each arm contains a sequence of operations. An empty sequence keeps the incoming position.",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:PlacementOp::Wrapper",
        "The frame index owns the shared wrapper ID.",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:ReferenceTarget::AmbiguousNodes",
        "an empty ambiguity set is valid while callers preserve an explicit unresolved state separately",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:ReferenceTarget::ResolvedFrame",
        "frame ids are validated through PlaceAnalysis lookup APIs",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:ReferenceTarget::ResolvedNode",
        "node ids are validated through SyntaxIndex lookup APIs",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:ReferenceTarget::Unresolved",
        "unresolved diagnostic text is produced by constructors in this module and has no enum-level structural invariant",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:ReferenceTarget::Vague",
        "vagueness kind owns the payload validity",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:ReflexiveScope::Leading",
        "The offset can equal the length of the pending queue. Only the builder has the queue needed to check it.",
    ),
    (
        "crates/jbotci-semantics/src/references.rs:ReflexiveScope::Sentence",
        "The frame ID names the outer bridi in the current place analysis. Its bounds depend on that analysis.",
    ),
    (
        "crates/jbotci-syntax-macros/src/containment.rs:Action::Array",
        "every recursive element plan is a valid array-element lowering action",
    ),
    (
        "crates/jbotci-syntax-macros/src/containment.rs:Action::Binary",
        "binary wrapper kind and two named child plans encode the required arity by construction",
    ),
    (
        "crates/jbotci-syntax-macros/src/containment.rs:Action::SmallVector",
        "element plan and Rust capacity expression encode the fixed-array argument directly; either cardinality mode is valid",
    ),
    (
        "crates/jbotci-syntax-macros/src/containment.rs:Action::Tuple",
        "any ordered list of recursive element plans is a tuple lowering action, including the empty tuple",
    ),
    (
        "crates/jbotci-syntax-macros/src/containment.rs:Action::Unary",
        "unary wrapper kind and one named child plan encode the required arity by construction",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:EnumBranchOrigin::Own",
        "a branch that the rule body declares itself carries no data",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:EnumBranchOrigin::Spliced",
        "the splice resolver sets both names from the splice entry and a declared enum rule; any such pair is valid",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:EnumItem::Branch",
        "an enum body entry delegates validity to its branch payload",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:EnumItem::Splice",
        "an enum body entry delegates validity to its splice payload; splice resolution rejects a target that is not an enum rule",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:ParserExpr::Chain",
        "macro parser AST variants delegate validity to their typed syn or grammar payloads",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:ParserExpr::Postfix",
        "macro parser AST variants delegate validity to their typed syn or grammar payloads",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:ParserExpr::Rust",
        "macro parser AST variants delegate validity to their typed syn or grammar payloads",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:ParserExpr::Vector",
        "macro parser AST variants delegate validity to their typed syn or grammar payloads",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:ParsedRule::Enum",
        "an enum rule declaration carries its own invariant that it has at least one entry",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:RecoveryExpr::Arc",
        "macro recovery metadata variants delegate validity to their typed payloads and generated metadata tests",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:RecoveryExpr::Boxed",
        "macro recovery metadata variants delegate validity to their typed payloads and generated metadata tests",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:RecoveryExpr::Choice",
        "macro recovery metadata variants delegate validity to their typed payloads and generated metadata tests",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:RecoveryExpr::Cmavo",
        "macro recovery metadata variants delegate validity to their typed payloads and generated metadata tests",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:RecoveryExpr::Ignored",
        "macro recovery metadata variants delegate validity to their typed payloads and generated metadata tests",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:RecoveryExpr::Lookahead",
        "macro recovery metadata variants delegate validity to their typed payloads and generated metadata tests",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:RecoveryExpr::Many",
        "macro recovery metadata variants delegate validity to their typed payloads and generated metadata tests",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:RecoveryExpr::Many1",
        "macro recovery metadata variants delegate validity to their typed payloads and generated metadata tests",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:RecoveryExpr::Not",
        "macro recovery metadata variants delegate validity to their typed payloads and generated metadata tests",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:RecoveryExpr::NotNextSelmaho",
        "macro recovery metadata variants delegate validity to their typed payloads and generated metadata tests",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:RecoveryExpr::Opaque",
        "macro recovery metadata variants delegate validity to their typed payloads and generated metadata tests",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:RecoveryExpr::Opt",
        "macro recovery metadata variants delegate validity to their typed payloads and generated metadata tests",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:RecoveryExpr::Rule",
        "macro recovery metadata variants delegate validity to their typed payloads and generated metadata tests",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:RecoveryExpr::Selmaho",
        "macro recovery metadata variants delegate validity to their typed payloads and generated metadata tests",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:RecoveryExpr::Sequence",
        "macro recovery metadata variants delegate validity to their typed payloads and generated metadata tests",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:RecoveryExpr::WithFreeModifiers",
        "macro recovery metadata variants delegate validity to their typed payloads and generated metadata tests",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:RecoveryExpr::WordCategory",
        "macro recovery metadata variants delegate validity to their typed payloads and generated metadata tests",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:Rule::Alias",
        "macro parser AST variants delegate validity to their typed syn or grammar payloads",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:Rule::Enum",
        "macro parser AST variants delegate validity to their typed syn or grammar payloads",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:Rule::Struct",
        "macro parser AST variants delegate validity to their typed syn or grammar payloads",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:Rule::Terminal",
        "the terminal model invariant pairs its enum branches with the typed product declarations",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:VectorItem::Assert",
        "macro parser AST variants delegate validity to their typed syn or grammar payloads",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:VectorItem::One",
        "macro parser AST variants delegate validity to their typed syn or grammar payloads",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:VectorItem::OneOrMore",
        "macro parser AST variants delegate validity to their typed syn or grammar payloads",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:VectorItem::OneOrMoreSpread",
        "macro parser AST variants delegate validity to their typed syn or grammar payloads",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:VectorItem::Spread",
        "macro parser AST variants delegate validity to their typed syn or grammar payloads",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:VectorItem::ZeroOrMore",
        "macro parser AST variants delegate validity to their typed syn or grammar payloads",
    ),
    (
        "crates/jbotci-syntax-macros/src/lib.rs:VectorItem::ZeroOrMoreSpread",
        "macro parser AST variants delegate validity to their typed syn or grammar payloads",
    ),
    (
        "crates/jbotci-syntax/src/grammar/baseline_tag.rs:AtomKind::Faha",
        "the motion-prefix flag is intentionally unconstrained; both Boolean states identify valid FAhA atoms",
    ),
    (
        "crates/jbotci-syntax/src/grammar/baseline_tag.rs:AtomKind::Roi",
        "the spatial-prefix and baseline-number flags are intentionally independent; all Boolean combinations identify valid ROI atoms",
    ),
    (
        "crates/jbotci-syntax/src/grammar/baseline_tag.rs:AtomKind::Tahe",
        "the spatial-prefix flag is intentionally unconstrained; both Boolean states identify valid TAhE atoms",
    ),
    (
        "crates/jbotci-syntax/src/grammar/baseline_tag.rs:AtomKind::Zaho",
        "the spatial-prefix flag is intentionally unconstrained; both Boolean states identify valid ZAhO atoms",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:RecoveryCheckpointStorage::None",
        "This variant has no payload; ParserState constrains the choice of storage.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:RecoveryCheckpointStorage::Strict",
        "The index manages its own checkpoint data; ParserState constrains when strict storage is used.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:RecoveryCheckpointStorage::Full",
        "The collection manages its own checkpoint data; ParserState constrains when full storage is used.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:RecoveryParseOutcome::Interrupted",
        "an interrupted recovery holds only the optional trace; the trace report has no further constraint on this arm",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:RecoveryTrialClassification::AcceptedProgress",
        "accepted-progress payload validity is enforced by the invariant-bearing RecoveryProgressTrial type",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:RecoveryTrialClassification::AcceptedSuccess",
        "accepted-success payload validity is enforced by the invariant-bearing RecoverySuccessTrial type, while the observation flag accepts both values",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:RecoveryTrialClassification::Rejected",
        "rejected trials carry only an optional invariant-bearing trace report, so every payload state is valid",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:SyntaxDiagnosticObservation::Candidate",
        "diagnostic candidates delegate validity to the private copy-on-write SyntaxParseError payload",
    ),
    (
        "crates/jbotci-syntax/src/grammar/failure.rs:Failure::Site",
        "The failure site type guarantees that its extent ends at or after its position.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/failure.rs:StrictFailureMemo::Reports",
        "The table holds validated report entries. ParserState owns the links between keys and entries.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/failure.rs:StrictFailureMemo::Sites",
        "The table holds validated site entries. ParserState owns the links between keys and entries.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/failure_tests.rs:Decision::ReplayFailure",
        "The test records a validated failure memo entry on replay.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/failure_tests.rs:Decision::StoreFailure",
        "The test records a validated failure memo entry on store.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/generated_runtime.rs:RuleEntry::Fail",
        "a memoized rule failure delegates validity to the replayed parse error",
    ),
    (
        "crates/jbotci-syntax/src/grammar/generated_runtime.rs:RuleEntry::Replay",
        "a memoized rule value is type-checked against the rule output by rule_enter before it is replayed",
    ),
    (
        "crates/jbotci-syntax/src/grammar/generated_runtime.rs:RuleEntry::Run",
        "a rule run delegates validity to its bookkeeping snapshot",
    ),
    (
        "crates/jbotci-syntax/src/grammar/generated_runtime.rs:StartAtom::Cmavo",
        "Every cmavo value is a valid exact first token. The check uses equality.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/generated_runtime.rs:StartAtom::Selmaho",
        "Every selma'o value is a valid class test. The check uses Selmaho::contains.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:ProbeFailure::AtProbePosition",
        "a probe failure at the probe position delegates validity to the invariant of ProbePositionFailure",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:MaybeRef::Ref",
        "borrowed parser error tokens delegate validity to the referenced token type",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:MaybeRef::Val",
        "owned parser error tokens delegate validity to the token type",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:RichPattern::EndOfInput",
        "end of input is a closed parser expectation with no payload",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:RichPattern::Label",
        "parser labels preserve arbitrary diagnostic text supplied by grammar callers",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:RichReason::Custom",
        "custom parser reasons delegate validity to their typed diagnostic payload",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parser_core.rs:RichReason::ExpectedFound",
        "empty expectation sets and absent found tokens are valid parser error states",
    ),
    (
        "crates/jbotci-syntax/src/grammar/tokens.rs:ExperimentalCmavoContext::Selmaho",
        "experimental cmavo context carries validated Selmaho values",
    ),
    (
        "crates/jbotci-syntax/src/grammar/tokens.rs:ExperimentalCmavoContext::WordCategory",
        "every word category is a valid kind of terminal",
    ),
    (
        "crates/jbotci-syntax/src/grammar/dialect_recovery_tests.rs:RecoveryEvent::Missing",
        "The test compares the location, error index, and byte with the expected tree order.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/dialect_recovery_tests.rs:RecoveryEvent::Token",
        "The test compares the token index with the expected prepared stream position.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:HistoryReplayOutcome::AlreadyApplied",
        "The test event records a typed replay decision for exact comparison.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:HistoryReplayOutcome::Applied",
        "The test event records a typed replay decision for exact comparison.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:HistoryReplayOutcome::RestrictedSkipped",
        "The test event records a typed replay decision for exact comparison.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:StateListControl::Applied",
        "The negative control selects one typed state list.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:StateListControl::Buckets",
        "The negative control selects one typed state list.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:StateListControl::Candidates",
        "The negative control selects one typed state list.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:StateListControl::Frames",
        "The negative control selects one typed state list.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:StateListControl::Replayed",
        "The negative control selects one typed state list.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:StateListControl::Roots",
        "The negative control selects one typed state list.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:StateListControl::Undo",
        "The negative control selects one typed state list.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:HistoryClassification::Progress",
        "The test classification carries typed recovery outcomes and effective firing positions.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:HistoryClassification::Rejected",
        "The test classification carries typed recovery outcomes and effective firing positions.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:HistoryClassification::Success",
        "The test classification carries typed recovery outcomes and effective firing positions.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:HistoryEvent::Replay",
        "The test event carries a typed replay decision and restricted region.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:HistoryEvent::Attempt",
        "The test event carries typed parser history values for exact comparison.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:HistoryEvent::Error",
        "The test event carries typed parser history values for exact comparison.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:HistoryEvent::Hit",
        "The test event carries typed parser history values for exact comparison.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:HistoryEvent::State",
        "The test event carries typed parser history values for exact comparison.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:HistoryEvent::Store",
        "The test event carries typed parser history values for exact comparison.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:ObservationSnapshot::Candidate",
        "The test snapshot preserves typed observation data for exact comparison.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:ObservationSnapshot::Nested",
        "The test snapshot preserves typed observation data for exact comparison.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:ObservationSnapshot::Preserved",
        "The test snapshot preserves typed observation data for exact comparison.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:ObservationSnapshot::Restricted",
        "The test snapshot preserves typed observation data for exact comparison.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:UndoSnapshot::Extent",
        "The test snapshot preserves typed checkpoint undo data for exact comparison.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:UndoSnapshot::Push",
        "The test snapshot preserves typed checkpoint undo data for exact comparison.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/recovery_history_tests.rs:UndoSnapshot::ReplaceGeneration",
        "The test snapshot preserves typed checkpoint undo data for exact comparison.",
    ),
    (
        "crates/jbotci-syntax/src/lib.rs:ContinuationError::InvalidPreparedTokenOrder",
        "The variant carries the order error from prepared token validation.",
    ),
    (
        "crates/jbotci-syntax/src/lib.rs:SyntaxError::InvalidPreparedTokenOrder",
        "The variant carries the order error from prepared token validation.",
    ),
    (
        "crates/jbotci-syntax/src/lib.rs:SyntaxError::Interrupted",
        "unit signal that the cancellation flag stopped the parser; it carries no syntax error",
    ),
    (
        "crates/jbotci-syntax/src/lib.rs:SyntaxError::Parse",
        "diagnostic enum records parser error location and message",
    ),
    (
        "crates/jbotci-syntax/src/lib.rs:SyntaxRecoveryParse::InvalidPreparedTokenOrder",
        "The variant carries the order error before recovery constructs a tree.",
    ),
    (
        "crates/jbotci-syntax/src/lib.rs:SyntaxRecoveryParse::Interrupted",
        "unit signal that the cancellation flag stopped a recovery parse before any tree was kept",
    ),
    (
        "crates/jbotci-syntax/src/lib.rs:SyntaxTextDepthStep::AtDepth",
        "a token outside a text container is valid at any depth",
    ),
    (
        "crates/jbotci-syntax/src/tree.rs:WithIndicators::Plain",
        "plain indicator wrapper carries only the generic payload; payload invariants are owned by its type",
    ),
    (
        "crates/jbotci-tree-macros/src/lib.rs:UnwrappedTreeType::Atom",
        "tree macro helper variants delegate validity to borrowed syn types collected from parsed input",
    ),
    (
        "crates/jbotci-tree-macros/src/lib.rs:UnwrappedTreeType::Children",
        "tree macro helper variants delegate validity to borrowed syn types collected from parsed input",
    ),
    (
        "crates/jbotci-tree/src/lib.rs:Recovered::Error",
        "generic recovery slot wrapper delegates missing versus invalid classification to the typed recovery item",
    ),
    (
        "crates/jbotci-tree/src/lib.rs:Recovered::Valid",
        "generic recovery slot wrapper delegates semantic validity to the contained recovered field state",
    ),
    (
        "crates/jbotci-tree/src/lib.rs:RecoveredField::Clean",
        "clean field slot delegates semantic validity to its payload T",
    ),
    (
        "crates/jbotci-tree/src/lib.rs:RecoveredField::Prefixed",
        "prefixed field slot delegates non-empty prefix and payload validity to PrefixedField",
    ),
    (
        "crates/jbotci-tree/src/lib.rs:TreePathStep::FieldPrefix",
        "field prefix indices accept every usize value; bounds are tree-relative",
    ),
    (
        "crates/jbotci-tree/src/lib.rs:TreePathStep::NodeTrailing",
        "node trailing indices accept every usize value; bounds are tree-relative",
    ),
    (
        "crates/jbotci-tree/src/lib.rs:TreePathStep::SequenceIndex",
        "tree path sequence indices accept every usize value",
    ),
    (
        "crates/jbotci-tree/src/lib.rs:WrappedNode::Named",
        "tree macro test wrapper has no marker-specific payload rule",
    ),
    (
        "crates/jbotci-tree/src/lib.rs:WrappedNode::Tuple",
        "tree macro test wrapper delegates validity to the wrapped payload",
    ),
    (
        "crates/jbotci-tree-macros/src/view.rs:::Recovered",
        "generated references borrow recovered nodes. Their types and lifetimes constrain every value",
    ),
    (
        "crates/jbotci-tree-macros/src/view.rs:::Strict",
        "generated references borrow strict nodes. Their types and lifetimes constrain every value",
    ),
    (
        "crates/jbotci-tree/src/serde_support.rs:ScalarValue::Bool",
        "forwarded Serde boolean scalar accepts both bool values",
    ),
    (
        "crates/jbotci-tree/src/serde_support.rs:ScalarValue::Bytes",
        "forwarded Serde byte buffer accepts any byte sequence",
    ),
    (
        "crates/jbotci-tree/src/serde_support.rs:ScalarValue::Char",
        "forwarded Serde char scalar accepts any Unicode scalar value",
    ),
    (
        "crates/jbotci-tree/src/serde_support.rs:ScalarValue::F64",
        "forwarded Serde f64 scalar forwards raw visitor input including NaN or infinity to T::deserialize",
    ),
    (
        "crates/jbotci-tree/src/serde_support.rs:ScalarValue::I128",
        "forwarded Serde i128 scalar accepts any 128-bit signed integer",
    ),
    (
        "crates/jbotci-tree/src/serde_support.rs:ScalarValue::I64",
        "forwarded Serde i64 scalar accepts any 64-bit signed integer",
    ),
    (
        "crates/jbotci-tree/src/serde_support.rs:ScalarValue::U128",
        "forwarded Serde u128 scalar accepts any 128-bit unsigned integer",
    ),
    (
        "crates/jbotci-tree/src/serde_support.rs:ScalarValue::U64",
        "forwarded Serde u64 scalar accepts any 64-bit unsigned integer",
    ),
    (
        "crates/jbotci-tree/src/serde_support.rs:WireRecoveryError::Error",
        "wire deserialization helper delegates payload constraints to E::deserialize",
    ),
    (
        "crates/jbotci-tree/src/view.rs:Sequence::Recovered",
        "a borrowed slice and a typed projection form a valid sequence. No field combination adds a constraint",
    ),
    (
        "crates/jbotci-tree/src/view.rs:Sequence::Strict",
        "a borrowed slice and a typed projection form a valid sequence. No field combination adds a constraint",
    ),
    (
        "crates/jbotci-tree/src/view.rs:SequenceIter::Recovered",
        "the standard slice iterator enforces its state. The marker selects a static projection without data",
    ),
    (
        "crates/jbotci-tree/src/view.rs:SequenceIter::Strict",
        "the standard slice iterator enforces its state. The marker selects a static projection without data",
    ),
    (
        "crates/jbotci-tree/src/view.rs:Slot::Valid",
        "the slot marks a valid selection. The payload type constrains its value",
    ),
    (
        "crates/jbotci-tree/tests/pretty_debug.rs:RawVariants::const",
        "The fixture exercises a raw identifier on a tuple variant. Any field value is valid.",
    ),
    (
        "crates/jbotci-tree/tests/pretty_debug.rs:RawVariants::loop",
        "The fixture exercises a raw identifier on a named variant. Any field value is valid.",
    ),
    (
        "crates/jbotci-tree/tests/raw_identifiers.rs:Item::loop",
        "The variant can hold any instance of the test leaf.",
    ),
    (
        "crates/jbotci-tree/tests/recovered_fields.rs:DeepChain::Leaf",
        "synthetic deep chain leaf delegates non-empty spelling validity to Word",
    ),
    (
        "crates/jbotci-tree/tests/recovered_fields.rs:DeepChain::Wrap",
        "synthetic deep chain wrapper delegates validity to its inner DeepChain",
    ),
    (
        "crates/jbotci-tree/tests/recovered_fields.rs:SampleChoice::Inlined",
        "synthetic inlined struct variant delegates component validity to Word",
    ),
    (
        "crates/jbotci-tree/tests/recovered_fields.rs:SampleChoice::Quote",
        "synthetic dispatch variant delegates validity to TextQuote",
    ),
    (
        "crates/jbotci-tree/tests/recovered_fields.rs:SampleChoice::Zi",
        "synthetic dispatch variant delegates validity to ZiBeforeZi",
    ),
    (
        "crates/jbotci-tree/tests/syntax_view.rs:Choice::Child",
        "the test child accepts every string. The enum adds no constraint",
    ),
    (
        "crates/jbotci-tree/tests/syntax_view.rs:Choice::Named",
        "the test child accepts every string. The enum adds no constraint",
    ),
    (
        "crates/jbotci-ui/src/browser_dom.rs:WaitRegistration::Frame",
        "The frame owns any ID the browser returns and a callback that accepts a timestamp.",
    ),
    (
        "crates/jbotci-ui/src/browser_dom.rs:WaitRegistration::Timeout",
        "The timeout owns any ID the browser returns and a callback that takes no arguments.",
    ),
    (
        "crates/jbotci-ui/src/browser_lifecycle_harness.rs:Request::CancelPush",
        "The test command cancels a push and carries no data.",
    ),
    (
        "crates/jbotci-ui/src/browser_lifecycle_harness.rs:Request::Passes",
        "This test command carries the pass request.",
    ),
    (
        "crates/jbotci-ui/src/browser_page_find_harness.rs:HostRequest::Orthography",
        "Every orthography is a valid request.",
    ),
    (
        "crates/jbotci-ui/src/browser_page_find_harness.rs:HostRequest::GentufaView",
        "Every view mode, output and gloss choice is a valid request.",
    ),
    (
        "crates/jbotci-ui/src/browser_page_find_harness.rs:HostRequest::ReplaceGentufa",
        "The test command replaces the fixture result and carries no data.",
    ),
    (
        "crates/jbotci-ui/src/browser_page_find_harness.rs:HostRoute::Host",
        "The test route carries no data.",
    ),
    (
        "crates/jbotci-ui/src/browser_lifecycle_harness.rs:Request::Push",
        "The test command queues the fixture route and carries no data.",
    ),
    (
        "crates/jbotci-ui/src/browser_lifecycle_harness.rs:Request::Scroll",
        "The test command scrolls to the fixture anchor and carries no data.",
    ),
    (
        "crates/jbotci-ui/src/browser_lifecycle_harness.rs:Request::CancelCuktaSearch",
        "The test command clears the Cukta search timer and carries no data.",
    ),
    (
        "crates/jbotci-ui/src/desktop_dom.rs:DesktopBridgeCommand::Placement",
        "The placement record carries the target and both coordinates together.",
    ),
    (
        "crates/jbotci-ui/src/desktop_dom.rs:DesktopBridgeCommand::Stop",
        "The stop command carries no data because it acts on its own channel.",
    ),
    (
        "crates/jbotci-ui/src/desktop_dom.rs:DesktopBridgeMessage::Event",
        "The channel accepts all values of its event type.",
    ),
    (
        "crates/jbotci-ui/src/desktop_dom.rs:DesktopBridgeMessage::Failed",
        "The channel accepts any error text from the webview.",
    ),
    (
        "crates/jbotci-ui/src/routing.rs:RouteTimerSlot::CuktaSearch",
        "The variant selects the Cukta search timer and carries no data.",
    ),
    (
        "crates/jbotci-ui/src/routing.rs:RouteTimerSlot::VlackuSearch",
        "The variant selects the Vlacku search timer and carries no data.",
    ),
    (
        "crates/jbotci-ui/src/routing.rs:RouteTimerSlot::VlackuUrl",
        "The variant selects the Vlacku URL timer and carries no data.",
    ),
    (
        "crates/jbotci-ui/src/compound_dom_tests.rs:CompoundDomRoute::CompoundDomPage",
        "the DOM test router has one payload-free page and no route parameters to constrain",
    ),
    (
        "crates/jbotci-ui/src/tests.rs:CmavoBracketFindRoute::CmavoBracketFindPage",
        "the page-find test router has one payload-free page and no route parameters to constrain",
    ),
    (
        "crates/jbotci-ui/src/tests.rs:CmavoPartsFindRoute::CmavoPartsFindPage",
        "the adjacent-valsi page-find test router has one payload-free page and no route parameters to constrain",
    ),
    (
        "crates/jbotci-ui/src/page_find_view_tests.rs:ViewCaseRoute::ViewCasePage",
        "the page view test router has one payload-free page and no route parameters to constrain",
    ),
    (
        "crates/jbotci-ui/src/page_find.rs:PageFindNode::Leaf",
        "the leaf is a validated type that carries its own invariant",
    ),
    (
        "crates/jbotci-ui/src/page_find.rs:PageFindNode::Seq",
        "every list of children is a valid sequence",
    ),
    (
        "crates/jbotci-ui/src/page_find.rs:PageFindNode::Run",
        "every list of children is a valid run; a nested run starts a new run",
    ),
    (
        "crates/jbotci-ui/src/page_find.rs:PageFindNode::Wrap",
        "every decoration closure and child is valid",
    ),
    (
        "crates/jbotci-ui/src/page_find.rs:PageFindNode::Keyed",
        "every key is a valid Dioxus key and the child is a valid node",
    ),
    (
        "crates/jbotci-ui/src/page_find.rs:PageFindNode::Excluded",
        "every purpose and draw closure is valid; the region adds no leaves",
    ),
    (
        "crates/jbotci-ui/src/page_find.rs:PageFindLeafForm::Plain",
        "the variant carries no data",
    ),
    (
        "crates/jbotci-ui/src/page_find.rs:PageFindLeafForm::Composite",
        "the holding leaf checks that the fragments cover its text in order",
    ),
    (
        "crates/jbotci-ui/src/page_find.rs:PageFindLeafForm::Math",
        "every draw closure is valid; the holding leaf owns the search spelling",
    ),
    (
        "crates/jbotci-ui/src/page_find.rs:PageFindLeafForm::SearchableMath",
        "every draw closure is valid; the holding leaf owns the search spelling",
    ),
    (
        "crates/jbotci-ui/src/page_find.rs:PageFindFoldStart::IndependentStarter",
        "the variant carries no data",
    ),
    (
        "crates/jbotci-ui/src/page_find.rs:PageFindFoldStart::NonStarter",
        "the variant carries no data",
    ),
    (
        "crates/jbotci-ui/src/reference_tooltip.rs:ShellLayerRoute::ShellLayerPage",
        "the reference-card DOM test router has one payload-free page and no route parameters to constrain",
    ),
    (
        "crates/jbotci-ui/src/settings.rs:DialectEditorSelection::Custom",
        "a custom row is an index plus an optional name draft, and every combination of those values is valid",
    ),
    (
        "crates/jbotci-ui/src/tooltip_dom_tests.rs:CardLinkRoute::CardLinkPage",
        "the card-link DOM test router has one payload-free page and no route parameters to constrain",
    ),
    (
        "crates/jbotci-ui/src/tooltip_dom_tests.rs:CopyBlockRoute::CopyBlockPage",
        "the dictionary copy DOM test router has one payload-free page and no route parameters to constrain",
    ),
    (
        "crates/jbotci-ui/src/tooltip_dom_tests.rs:NoteLinkRoute::NoteLinkPage",
        "the note-link DOM test router has one payload-free page and no route parameters to constrain",
    ),
    (
        "crates/jbotci-ui/src/tooltip_dom_tests.rs:ReferenceLabelRoute::ReferenceLabelPage",
        "the reference-label DOM test router has one payload-free page and no route parameters to constrain",
    ),
    (
        "crates/jbotci-ui/src/tooltip_dom_tests.rs:TooltipCardsRoute::TooltipCardsPage",
        "the tooltip DOM test router has one payload-free page and no route parameters to constrain",
    ),
    (
        "crates/jbotci-ui/src/tooltip_dom_tests.rs:LabelCardsRoute::LabelCardsPage",
        "the label-card DOM test router has one payload-free page and no route parameters to constrain",
    ),
    (
        "crates/jbotci-ui/src/load_more.rs:ListStage::Displayed",
        "The page is complete. This stage carries no data.",
    ),
    (
        "crates/jbotci-ui/src/load_more.rs:ListStage::Hits",
        "The search waits for hits. This stage carries no data.",
    ),
    (
        "crates/jbotci-ui/src/load_more.rs:ListStage::Page",
        "The request waits for a page. This stage carries no data.",
    ),
    (
        "crates/jbotci-ui/src/load_more.rs:SearchModel::Discovering",
        "The browser still checks WebGPU. No model key exists yet.",
    ),
    (
        "crates/jbotci-ui/src/load_more.rs:SearchModel::Independent",
        "This request needs no embedding model.",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:ReferenceCardsOpen::Closed",
        "the closed reference-card state carries no marker, so there is no data to constrain",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:ReferenceCardsOpen::LabelClick",
        "the label-click marker is the key of a rendered label, and any label can be open",
    ),
    (
        "crates/jbotci-ui/src/diagnostics.rs:ActiveDiagnosticTarget::Context",
        "diagnostic hover context target validity depends on the current diagnostics and is guarded at use sites",
    ),
    (
        "crates/jbotci-ui/src/diagnostics.rs:ActiveDiagnosticTarget::Primary",
        "diagnostic hover primary target validity depends on the current diagnostics and is guarded at use sites",
    ),
    (
        "crates/jbotci-ui/src/layout.rs:NativeEmbeddingSearchCommand::Clear",
        "native embedding clear command carries only a typed response channel",
    ),
    (
        "crates/jbotci-ui/src/layout.rs:NativeEmbeddingSearchCommand::Search",
        "native embedding search command validity is enforced by worker-handle preconditions before sending",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:AsyncTaskKind::Cukta",
        "activity task kind is a unit discriminant with no payload to constrain",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:AsyncTaskKind::Export",
        "activity task kind is a unit discriminant with no payload to constrain",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:AsyncTaskKind::Gentufa",
        "activity task kind is a unit discriminant with no payload to constrain",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:AsyncTaskKind::Gimfihi",
        "activity task kind is a unit discriminant with no payload to constrain",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:AsyncTaskKind::Settings",
        "activity task kind is a unit discriminant with no payload to constrain",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:AsyncTaskKind::Vlacku",
        "activity task kind is a unit discriminant with no payload to constrain",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:EmbeddingCorpusState::Absent",
        "This serialized UI state is a unit selector with no data to constrain.",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:EmbeddingCorpusState::Downloading",
        "This serialized UI state is a unit selector with no data to constrain.",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:EmbeddingCorpusState::Stale",
        "This serialized UI state is a unit selector with no data to constrain.",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:EmbeddingCorpusState::VerifiedCurrent",
        "This serialized UI state is a unit selector with no data to constrain.",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:ModelFileState::CheckError",
        "The worker sends this model file state as a unit tag with no payload to constrain.",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:ModelFileState::Damaged",
        "The worker sends this model file state as a unit tag with no payload to constrain.",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:ModelFileState::Missing",
        "The worker sends this model file state as a unit tag with no payload to constrain.",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:ModelFileState::NotInstalled",
        "The worker reports the absence of a pack with a unit tag carrying no data.",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:ModelFileState::Outdated",
        "The worker sends this model file state as a unit tag with no payload to constrain.",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:ModelFileState::Quota",
        "The worker sends this model file state as a unit tag with no payload to constrain.",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:ModelFileState::Ready",
        "The worker sends this model file state as a unit tag with no payload to constrain.",
    ),
    (
        "crates/jbotci-ui/src/lib.rs:ModelFileState::Unavailable",
        "The worker sends this model file state as a unit tag with no payload to constrain.",
    ),
    (
        "crates/jbotci-ui/src/pane_scroll.rs:StartupScrollRequest::Gentufa",
        "the payload is the exact committed parser input, including empty text and implicit defaults; the visit checks the destination separately",
    ),
    (
        "crates/jbotci-ui/src/pane_scroll.rs:StartupScrollRequest::Gimfihi",
        "the payload is the committed form state, which can have empty sources or incomplete rows before generation",
    ),
    (
        "crates/jbotci-ui/src/pane_scroll.rs:StartupScrollRequest::Vlacku",
        "the payload is the committed dictionary state, including idle queries and every supported search mode",
    ),
    (
        "crates/jbotci-ui/src/platform.rs:PlatformAvailability::Available",
        "platform availability success state is a unit discriminant with no payload to constrain",
    ),
    (
        "crates/jbotci-ui/src/platform.rs:PlatformAvailability::Unavailable",
        "platform unavailability reason is produced by platform service implementations and serialized as display text",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:CuktaPageKind::Error",
        "web Cukta page variants are presentation states produced by build_cukta_web_page",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:CuktaPageKind::Index",
        "web Cukta page variants are presentation states produced by build_cukta_web_page",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:CuktaPageKind::Loading",
        "The loading presentation carries display text with no restriction on its contents.",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:CuktaPageKind::MissingSection",
        "web Cukta page variants are presentation states produced by build_cukta_web_page",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:CuktaPageKind::Search",
        "web Cukta page variants are presentation states produced by build_cukta_web_page",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:CuktaPageKind::Section",
        "web Cukta page variants are presentation states produced by build_cukta_web_page",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:CuktaWebMode::Meaning",
        "web Cukta search mode is a closed URL/UI selector with disabled semantic mode preserved",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:CuktaWebMode::Word",
        "web Cukta search mode is a closed URL/UI selector with disabled semantic mode preserved",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:CuktaWebView::Index",
        "web Cukta view is a closed route selector parsed from the current client URL",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:CuktaWebView::Search",
        "web Cukta view is a closed route selector parsed from the current client URL",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:CuktaWebView::Section",
        "web Cukta view is a closed route selector parsed from the current client URL",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:GentufaBracketFragment::Span",
        "web bracket spans are presentation wrappers whose payload is validated by child fragments",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:GentufaBracketFragment::Text",
        "web bracket fragments mirror renderer output, including empty fallback text",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:GentufaIpaText::Absence",
        "unit marker: absence is the null pronunciation and the variant has no fields",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:GentufaSyntaxStop::Failed",
        "wraps an already built gentufa error; the stop adds no further payload constraint",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:GentufaSyntaxStop::Interrupted",
        "unit marker: web syntax preparation stopped because the cancellation flag was set",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:GentufaWebError::Dialect",
        "error wrapper carries parser diagnostic text without additional semantic state",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:GentufaWebError::Interrupted",
        "unit marker: web morphology stopped because the cancellation flag was set, and no word list is returned",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:GentufaWebResult::Blank",
        "blank gentufa result is a unit state with no payload to constrain",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:GentufaWebResult::Error",
        "web API result delegates payload constraints to GentufaError and construction path",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:GentufaWebResult::Success",
        "web API result delegates payload constraints to GentufaSuccess and construction path",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuJvozbaItemKind::FixedRafsi",
        "web jvozba item kind is a closed UI selector whose value is stored on the surrounding item",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuJvozbaItemKind::Word",
        "web jvozba item kind is a closed UI selector whose value is stored on the surrounding item",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuJvozbaMode::Cmevla",
        "web jvozba mode is a closed UI selector serialized directly in local storage",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuJvozbaMode::Lujvo",
        "web jvozba mode is a closed UI selector serialized directly in local storage",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuJvozbaOutput::Empty",
        "web jvozba output state carries no payload beyond the discriminant",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuJvozbaOutput::Error",
        "web jvozba error payload carries the shared builder diagnostic text",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuJvozbaOutput::NeedsMore",
        "web jvozba output state carries no payload beyond the discriminant",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuJvozbaOutput::Success",
        "web jvozba success payload delegates validity to the shared jvozba builder output",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuJvozbaSegmentKind::Hyphen",
        "web jvozba segment kind is a closed presentation selector with no payload to constrain",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuJvozbaSegmentKind::Rafsi",
        "web jvozba segment kind is a closed presentation selector with no payload to constrain",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuJvozbaSegmentTone::Hyphen",
        "web jvozba segment tone is a closed presentation selector with no payload to constrain",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuJvozbaSegmentTone::RafsiA",
        "web jvozba segment tone is a closed presentation selector with no payload to constrain",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuJvozbaSegmentTone::RafsiB",
        "web jvozba segment tone is a closed presentation selector with no payload to constrain",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuVoteDisplay::Hidden",
        "vote display variant carries no payload beyond the discriminant",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuVoteDisplay::Known",
        "vote display label is produced by formatting dictionary vote metadata before rendering",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuVoteDisplay::Unknown",
        "vote display variant carries no payload beyond the discriminant",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuVoteFilter::Any",
        "the no-filter variant carries no data and its only value disables the vote threshold",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuWebMode::Meaning",
        "web search mode is a closed UI selector serialized directly in URLs and local state",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuWebMode::Rafsi",
        "web search mode is a closed UI selector serialized directly in URLs and local state",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuWebMode::Sound",
        "web search mode is a closed UI selector serialized directly in URLs and local state",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuWebMode::Word",
        "web search mode is a closed UI selector serialized directly in URLs and local state",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuWordTypeSection::Brivla",
        "word type section is a closed grouping selector derived from dictionary metadata",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuWordTypeSection::Cmavo",
        "word type section is a closed grouping selector derived from dictionary metadata",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuWordTypeSection::Cmevla",
        "word type section is a closed grouping selector derived from dictionary metadata",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:VlackuWordTypeSection::Other",
        "word type section is a closed grouping selector derived from dictionary metadata",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:WebComputeRequest::CuktaPage",
        "compute request is a serde protocol DTO and delegates payload validity to typed fields plus the runner",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:WebComputeRequest::CuktaSemanticPage",
        "compute request is a serde protocol DTO and delegates payload validity to typed fields plus the runner",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:WebComputeRequest::EmbeddingCorpusJson",
        "embedding corpus worker request has no input payload beyond the discriminant",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:WebComputeRequest::GentufaBlocksPng",
        "export request is a serde protocol DTO and delegates block-layout validity to GentufaBlocksLayout",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:WebComputeRequest::GentufaBlocksSvg",
        "export request is a serde protocol DTO and delegates block-layout validity to GentufaBlocksLayout",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:WebComputeRequest::GentufaPage",
        "compute request is a serde protocol DTO and delegates payload validity to typed fields plus the runner",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:WebComputeRequest::GimfihiPage",
        "compute request is a serde protocol DTO and delegates payload validity to typed fields plus the runner",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:WebComputeRequest::VlackuPage",
        "compute request is a serde protocol DTO and delegates payload validity to typed fields plus the runner",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:WebComputeRequest::VlackuSemanticPage",
        "compute request is a serde protocol DTO and delegates payload validity to typed fields plus the runner",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:WebComputeResponse::CuktaPage",
        "compute response is a serde protocol DTO whose payloads are typed page data and metadata",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:WebComputeResponse::EmbeddingCorpusJson",
        "embedding corpus response intentionally carries opaque JSON for the browser embedding worker",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:WebComputeResponse::GentufaBlocksPng",
        "export response carries renderer output and the runner converts renderer errors before constructing it",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:WebComputeResponse::GentufaBlocksSvg",
        "export response carries renderer output and the runner converts renderer errors before constructing it",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:WebComputeResponse::GentufaPage",
        "compute response is a serde protocol DTO whose payloads are typed page data and metadata",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:WebComputeResponse::GimfihiPage",
        "compute response is a serde protocol DTO whose payloads are typed result data and metadata",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:WebComputeResponse::VlackuPage",
        "compute response is a serde protocol DTO whose payloads are typed result data and metadata",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:WebRoute::Cukta",
        "route variant delegates URL state constraints to CuktaWebState and canonical route builders",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:WebRoute::Gentufa",
        "route variant delegates URL state constraints to GentufaWebState and canonical route builders",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:WebRoute::Gimfihi",
        "route variant delegates URL state constraints to GimfihiWebState and canonical route builders",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:WebRoute::Settings",
        "settings route is a unit state with no payload to constrain",
    ),
    (
        "crates/jbotci-web-core/src/lib.rs:WebRoute::Vlacku",
        "route variant delegates URL state constraints to VlackuWebState and canonical route builders",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:BracketExpectations::Legacy",
        "fixture bracket expectation wrapper delegates text validity to TextExpectation and restricts orthography selection through accessors",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:BracketExpectations::Orthographies",
        "fixture bracket expectation wrapper delegates per-orthography optionality to OrthographyBracketExpectations",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:FixtureError::DuplicateId",
        "fixture error wrapper carries duplicate-id diagnostics",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:FixtureError::EncodeToml",
        "fixture error wrapper carries TOML encoder diagnostics",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:FixtureError::InvalidCllDivergence",
        "fixture error wrapper carries CLL Lojban divergence diagnostics",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:FixtureError::InvalidDialect",
        "fixture error wrapper carries dialect diagnostics",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:FixtureError::InvalidLojbanSource",
        "fixture error wrapper carries fixture source declaration diagnostics",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:FixtureError::InvalidXfail",
        "fixture error wrapper carries xfail diagnostics",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:FixtureError::LegacyExpectationFormat",
        "fixture error wrapper carries legacy-format diagnostics",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:FixtureError::ParseJson",
        "fixture error wrapper carries JSON parser diagnostics",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:FixtureError::ParseToml",
        "fixture error wrapper carries TOML parser diagnostics",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:FixtureError::Read",
        "fixture error wrapper carries filesystem diagnostics",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:FixtureError::UnknownFacet",
        "fixture error wrapper carries facet-name diagnostics",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:FixtureError::Walk",
        "fixture error wrapper carries directory traversal diagnostics",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:FixtureError::Write",
        "fixture error wrapper carries filesystem diagnostics",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:JvozbaFixtureInput::FixedRafsi",
        "fixture jvozba input preserves fixture text so failure cases can exercise downstream validation",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:JvozbaFixtureInput::Word",
        "fixture jvozba input preserves fixture text so failure cases can exercise downstream validation",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:JvozbaFixtureMode::Cmevla",
        "fixture jvozba mode is a closed serialization selector",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:JvozbaFixtureMode::Lujvo",
        "fixture jvozba mode is a closed serialization selector",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:JvozbaSegmentKindExpectation::Hyphen",
        "fixture jvozba segment kind is a closed expected-output selector",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:JvozbaSegmentKindExpectation::Rafsi",
        "fixture jvozba segment kind is a closed expected-output selector",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:TextExpectationWire::Table",
        "fixture text expectation wire table is validated after deserialization so serde can report field-level parse errors",
    ),
    (
        "xtask-common/src/fixtures/mod.rs:TextExpectationWire::Text",
        "fixture text expectation wire format accepts any legacy inline string; payload validity is checked after deserialization",
    ),
    (
        "xtask/src/plugins.rs:PluginCommand::Build",
        "clap parses the raw output path before the command checks it",
    ),
    (
        "xtask/src/main.rs:Command::DesktopBuild",
        "xtask desktop build command delegates validation to clap and option structs",
    ),
    (
        "xtask/src/main.rs:Command::DesktopBundleLinux",
        "xtask desktop bundle command delegates validation to typed bundle target helpers",
    ),
    (
        "xtask/src/main.rs:Command::DesktopBundleMacos",
        "xtask desktop bundle command delegates validation to typed bundle target helpers",
    ),
    (
        "xtask/src/main.rs:Command::DesktopBundleWindows",
        "xtask desktop bundle command delegates validation to typed bundle target helpers",
    ),
    (
        "xtask/src/main.rs:Command::DesktopServe",
        "xtask desktop serve command delegates validation to clap and option structs",
    ),
    (
        "xtask/src/main.rs:Command::DistServer",
        "xtask command enum delegates validation to clap and option structs",
    ),
    (
        "xtask/src/main.rs:Command::Fmt",
        "xtask command enum delegates validation to clap and option structs",
    ),
    (
        "xtask/src/main.rs:Command::RenderDockerBuild",
        "xtask command enum delegates validation to clap and option structs",
    ),
    (
        "xtask/src/main.rs:Command::RenderDockerRun",
        "xtask command enum delegates validation to clap and option structs",
    ),
    (
        "xtask/src/main.rs:Command::ServeWebRelease",
        "xtask command enum delegates validation to clap and option structs",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:MemoEmissionOwner::CallerStruct",
        "Unit variant marking an emission owned by the caller's enclosing active struct occurrence.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:MemoEmissionOwner::InternalOffset",
        "0-based relative index into the memoized rule's own occurrences slice; every usize offset is representable.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:MemoEmissionOwner::None",
        "Unit variant marking an emission without an active struct-rule owner.",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:SyntaxDiagnosticObservation::Preserved",
        "preserved candidates delegate validity to the private copy-on-write SyntaxParseError payload",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:SyntaxDiagnosticObservationId::Recovered",
        "identity of one observing frame; the nonzero counters are unique by construction within the state that issues them and no combination of them is invalid",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:SyntaxDiagnosticObservationId::Strict",
        "identity of one observing frame; the nonzero counters are unique by construction within the state that issues them and no combination of them is invalid",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:DiagnosticCandidateUndo::Push",
        "the pushed candidate's optional exact-content hash and the previous furthest location fully describe its inverse operation",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:DiagnosticCandidateUndo::Extent",
        "the candidate index and previous valid error restore the prior extent without changing order or buckets",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:DiagnosticCandidateUndo::ReplaceGeneration",
        "the boxed prior generation restores its furthest location, ordered candidates, and exact-content buckets in one swap",
    ),
    (
        "crates/jbotci-syntax/src/grammar/parse_error.rs:RulePath::Chain",
        "a pure shared stack is a complete rule path without a moved caller",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:SyntaxSharedMemoView::Full",
        "a full shared table is the only table that a full trial can read",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:SyntaxSharedMemoView::Recognition",
        "full and recognition shared tables are both available to a recognition trial",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:FurthestCandidateFrame::Observations",
        "a borrowed observation run, cursor, and optional furthest location form a valid evaluation frame",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:FurthestCandidateFrame::Nested",
        "a live memoized observation is a valid pending nested evaluation",
    ),
    (
        "crates/jbotci-syntax/src/grammar/mod.rs:FurthestCandidateFrame::Restricted",
        "a restricted start location is a valid pending filter",
    ),
    (
        "crates/jbotci-syntax/src/grammar/rank.rs:RankLabelPath::Path",
        "a reference to a valid rule path is a complete label path",
    ),
    (
        "crates/jbotci-syntax/src/grammar/rank.rs:RankLabelPath::Chain",
        "a reference to a valid pure caller chain is a complete label path",
    ),
    (
        "crates/jbotci-syntax/src/grammar/rank.rs:RankCollectionFrame::Observations",
        "a borrowed observation run, cursor, base length, and optional minimum form a valid traversal frame",
    ),
    (
        "crates/jbotci-syntax/src/grammar/rank.rs:RankCollectionFrame::Nested",
        "a live observation pointer, nested replay, and caller base identify a pending nested evaluation",
    ),
    (
        "crates/jbotci-syntax/src/grammar/rank.rs:RankCollectionFrame::Restricted",
        "a borrowed restore chain and caller base identify a pending restricted evaluation",
    ),
    (
        "apps/jbotci/tests/support/lsp_stdin.rs:WriterState::Open",
        "The open variant owns the job sender and the writer thread together. Those two values have no further constraint.",
    ),
];

#[test]
#[requires(true)]
#[ensures(true)]
fn enum_placeholder_invariant_audit_is_current() {
    let found = enum_placeholder_invariants();
    let allowed = allowed_placeholder_keys();

    let unexpected = found.difference(&allowed).cloned().collect::<Vec<_>>();
    let stale = allowed.difference(&found).cloned().collect::<Vec<_>>();

    assert!(
        unexpected.is_empty() && stale.is_empty(),
        "unexpected enum placeholder invariants:\n{}\n\nstale allowlist entries:\n{}",
        unexpected.join("\n"),
        stale.join("\n"),
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn bare_and_qualified_invariant_attributes_are_audited() {
    let source = concat!(
        "#[invariant(::Unqualified(..) => true)]\n",
        "#[bityzba::invariant(\n",
        "    ::Qualified { .. } => true\n",
        ")]\n",
        "#[bityzba::expensive_invariant(::Expensive(..) => true)]\n",
        "#[bityzba::expensive_invariant(match self {\n",
        "    _ => true,\n",
        "})]\n",
        "#[bityzba::not_invariant(::NearMiss => true)]\n",
        "enum Example {\n",
        "    Unqualified,\n",
        "    Qualified,\n",
        "    Expensive,\n",
        "    NearMiss,\n",
        "}\n",
    );
    let mut placeholders = BTreeSet::new();

    scan_rust_source(
        Path::new("tests/qualified_invariant_fixture.rs"),
        source,
        &mut placeholders,
    );

    assert_eq!(
        placeholders,
        BTreeSet::from([
            "tests/qualified_invariant_fixture.rs:Example::Qualified".to_owned(),
            "tests/qualified_invariant_fixture.rs:Example::Expensive".to_owned(),
            "tests/qualified_invariant_fixture.rs:Example::Unqualified".to_owned(),
        ]),
    );
}

#[requires(true)]
#[ensures(true)]
fn allowed_placeholder_keys() -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    for (key, reason) in ALLOWED_PLACEHOLDERS {
        assert!(
            !key.is_empty(),
            "placeholder allowlist key must not be empty"
        );
        assert!(
            !reason.is_empty(),
            "placeholder allowlist reason must not be empty"
        );
        assert!(
            keys.insert((*key).to_owned()),
            "duplicate placeholder allowlist key: {key}",
        );
    }
    keys
}

#[requires(true)]
#[ensures(true)]
fn enum_placeholder_invariants() -> BTreeSet<String> {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut placeholders = BTreeSet::new();
    for root in ["crates", "apps", "tests", "xtask", "xtask-common"] {
        let source_root = workspace.join(root);
        if source_root.exists() {
            collect_enum_placeholder_invariants(workspace, &source_root, &mut placeholders);
        }
    }
    placeholders
}

#[requires(source_root.exists())]
#[ensures(true)]
fn collect_enum_placeholder_invariants(
    workspace: &Path,
    source_root: &Path,
    placeholders: &mut BTreeSet<String>,
) {
    for entry in WalkDir::new(source_root) {
        let entry = entry.expect("source walk entry should be readable");
        if !entry.file_type().is_file() || entry.path().extension().is_none_or(|ext| ext != "rs") {
            continue;
        }
        let relative_path = entry
            .path()
            .strip_prefix(workspace)
            .expect("walked path should be under workspace");
        let source = fs::read_to_string(entry.path()).expect("Rust source should be readable");
        scan_rust_source(relative_path, &source, placeholders);
    }
}

#[requires(true)]
#[ensures(true)]
fn scan_rust_source(relative_path: &Path, source: &str, placeholders: &mut BTreeSet<String>) {
    let relative_path = normalized_source_path(relative_path);
    let lines = source.lines().collect::<Vec<_>>();
    let mut pending = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index].trim();
        if let Some((variant, next_index)) = invariant_attribute(&lines, index) {
            if let Some(variant) = variant {
                pending.push(variant);
            }
            index = next_index + 1;
            continue;
        }
        if let Some(enum_name) = enum_name(line) {
            for variant in pending.drain(..) {
                placeholders.insert(format!("{relative_path}:{enum_name}::{variant}"));
            }
            index += 1;
            continue;
        }
        if !pending.is_empty()
            && !line.is_empty()
            && !line.starts_with('#')
            && !line.starts_with("//")
        {
            pending.clear();
        }
        index += 1;
    }
}

#[requires(true)]
#[ensures(!ret.contains('\\'))]
fn normalized_source_path(relative_path: &Path) -> String {
    relative_path.to_string_lossy().replace('\\', "/")
}

#[requires(index < lines.len())]
#[ensures(true)]
fn invariant_attribute(lines: &[&str], index: usize) -> Option<(Option<String>, usize)> {
    let line = lines[index].trim();
    if invariant_attribute_arguments(line).is_none() {
        return None;
    }

    let mut attribute = String::from(line);
    let mut end = index;
    while !attribute.contains(")]") && end + 1 < lines.len() {
        end += 1;
        attribute.push_str(lines[end].trim());
    }

    Some((placeholder_variant(&attribute).map(str::to_owned), end))
}

#[requires(true)]
#[ensures(true)]
fn invariant_attribute_arguments(attribute: &str) -> Option<&str> {
    let attribute = attribute.trim().strip_prefix("#[")?;
    let (path, arguments) = attribute.split_once('(')?;
    let path = syn::Path::parse_mod_style.parse_str(path).ok()?;
    let name = bityzba_attribute_name(&path)?;
    if name != "invariant" && name != "expensive_invariant" {
        return None;
    }
    Some(arguments)
}

#[requires(true)]
#[ensures(true)]
fn placeholder_variant(attribute: &str) -> Option<&str> {
    let rest = invariant_attribute_arguments(attribute)?
        .trim_start()
        .strip_prefix("::")?;
    let rest = rest.strip_prefix("r#").unwrap_or(rest);
    if !rest.trim_end().ends_with("=> true)]") {
        return None;
    }
    let end = rest
        .char_indices()
        .find(|(_, ch)| !(*ch == '_' || ch.is_ascii_alphanumeric()))
        .map_or(rest.len(), |(index, _)| index);
    (end > 0).then_some(&rest[..end])
}

#[requires(true)]
#[ensures(true)]
fn enum_name(line: &str) -> Option<&str> {
    let mut words = line.split_whitespace();
    while let Some(word) = words.next() {
        if word == "enum" {
            let name = words.next()?;
            let name = name.strip_prefix("r#").unwrap_or(name);
            let end = name
                .char_indices()
                .find(|(_, ch)| !(*ch == '_' || ch.is_ascii_alphanumeric()))
                .map_or(name.len(), |(index, _)| index);
            return Some(&name[..end]);
        }
    }
    None
}

#[test]
#[requires(true)]
#[ensures(true)]
fn raw_enum_and_variant_names_are_audited() {
    let source = concat!(
        "#[bityzba::r#invariant(::r#loop => true)]\n",
        "enum r#enum { r#loop }\n",
        "#[other::invariant(::Variant => true)]\n",
        "enum Unrelated { Variant }\n",
    );
    let mut placeholders = BTreeSet::new();
    scan_rust_source(Path::new("raw.rs"), source, &mut placeholders);
    assert_eq!(
        placeholders,
        BTreeSet::from(["raw.rs:enum::loop".to_owned()])
    );
}
